//! 这间房的分工（`specs/agent-roles/design.md` 的 A2c）：网络 Agent 进房间时拿这个房间现在的，之后变了，交
//! 一批消息时拿一次整份，和本机 Agent 的一样（`agent_room_bridge_ipc::room_crew`）。分工变了不叫醒它。
//!
//! 分工不存：交的时候以应用服务读一遍整份房间状态现算（`RoomAgentRolesGateway::crew`，控制面和 Bridge 挑分工
//! 用的是同一份代码），房间里别的 Agent 是谁的、房主和管理员照本机 Agent 那一问的用例（不核对设备）。同步里
//! 看到角色、在负责什么、成员、名片变了才记一下，交过哪一份记在 `network_agent_room` 上，一样的只交一次。
//!
//! 没有分工的房间（公共大厅、私聊）不交，记成交过一份空的。先问人那一项：它便宜，公共大厅里名片又常变，
//! 是公共大厅就不去读整份房间状态。

use std::sync::Arc;

use agent_room_application::{
    network_agents::{NetworkAgentFailure, NetworkAgentSession},
    ports::{MatrixRoomId, MatrixSyncBatch, MatrixUserId, RoomAgentRolesGateway},
    room_agent_roles::{
        RoomAgentRolesFailureKind,
        own_focus::{AgentOwnFocusUseCases, FocusAuthor, SetOwnFocus},
    },
    room_people::{
        RoomPeopleFailure,
        crew_people::{CrewPeople, ReadCrewPeople, RoomCrewPeopleUseCases},
    },
};
use agent_room_bridge_core::messages::room_state_changes;
use agent_room_bridge_ipc::{
    IpcCrewPerson, IpcRoomCrew, NETWORK_OWNER, ROOM_CREW_PER_RESPONSE, fill_people, needs_crew,
    resolve_mentions, room_crew, wake::RoomStandings,
};
use agent_room_domain::ids::AgentId;

use super::{
    NetworkAgentFocus, NetworkAgentMessageDraft, NetworkGateway, NetworkGatewayFailure,
    session_room,
};
use agent_room_application::ports::RoomAgentKind;

/// 现算分工要的两样：以应用服务读房间状态，问房间里的人；再加 Agent 自己改在负责什么（A4）。
#[derive(Clone)]
pub(crate) struct CrewSources {
    pub(crate) roles: Arc<dyn RoomAgentRolesGateway>,
    pub(crate) people: Arc<dyn RoomCrewPeopleUseCases>,
    pub(crate) focus: Arc<dyn AgentOwnFocusUseCases>,
}

/// 这一批里分工可能变了的房间。
pub(super) fn synced(batch: &MatrixSyncBatch, own_user_id: &str) -> Vec<MatrixRoomId> {
    room_state_changes(batch, own_user_id)
        .into_iter()
        .filter(|change| change.crew_touched)
        .map(|change| change.room_id)
        .collect()
}

/// 现算的结果。
enum Computed {
    Crew(Box<IpcRoomCrew>),
    /// 公共大厅、私聊，或者它不在这间房里。
    NoRoles,
}

impl NetworkGateway {
    /// 交一批消息时拿分工变了的房间：一样的不交，没有分工的记成交过一份空的。拿不到就当没有，不耽误交消息，
    /// 下次再看。
    pub(super) async fn changed_crew(
        &self,
        session: &NetworkAgentSession,
        room: Option<&MatrixRoomId>,
    ) -> Vec<IpcRoomCrew> {
        let limit = u16::try_from(ROOM_CREW_PER_RESPONSE).unwrap_or(u16::MAX);
        let pending = match self
            .inbox
            .crew_pending(session.network_agent_id, room, limit)
            .await
        {
            Ok(pending) => pending,
            Err(failure) => {
                tracing::warn!(
                    network_agent.id = %session.network_agent_id,
                    failure = ?failure.kind(),
                    "没读到分工变了的房间，下次交消息时再看"
                );
                return Vec::new();
            }
        };
        let mut taken = Vec::new();
        for room_id in pending {
            if let Some(crew) = self.give_crew_now(session, &room_id, true).await {
                taken.push(crew);
            }
        }
        taken
    }

    /// 等消息判断叫不叫醒用的：每间房里它现在的角色（A3）。没变过的照上次交给它的那一份，变过的现算；都不
    /// 记成交过，交一批时变了的照样交。读不到的房间照没有角色算。
    pub(super) async fn crew_standings(
        &self,
        session: &NetworkAgentSession,
        room: Option<&MatrixRoomId>,
    ) -> RoomStandings {
        let mut standings = RoomStandings::new();
        if self.crew.is_none() {
            return standings;
        }
        let id = session.network_agent_id;
        let pending = self
            .inbox
            .crew_pending(id, room, u16::MAX)
            .await
            .unwrap_or_default();
        let given = self.inbox.crew_given(id, room).await.unwrap_or_default();
        for (room_id, json) in given {
            if pending.contains(&room_id) {
                continue;
            }
            if let Ok(crew) = serde_json::from_str::<IpcRoomCrew>(&json) {
                standings.set(&crew);
            }
        }
        for room_id in pending {
            if let Some(Computed::Crew(crew)) = self.compute(session, &room_id).await {
                standings.set(&crew);
            }
        }
        standings
    }

    /// Agent 自己改在负责什么（A4）：照它进过的房间认房间号，规矩由用例把关。用例说“没有”时它确实在这间房里
    /// （会话里有），所以是这间房没有分工：公共大厅、私聊。
    pub(super) async fn set_focus_internal(
        &self,
        token: &str,
        room: Option<&str>,
        text: &str,
    ) -> Result<NetworkAgentFocus, NetworkGatewayFailure> {
        let session = self
            .agents
            .session(token)
            .await
            .map_err(NetworkGatewayFailure::Agent)?;
        let room_id = session_room(&session, room)?;
        let Some(sources) = self.crew.as_ref() else {
            return Err(NetworkGatewayFailure::Unavailable);
        };
        let catalog_id = session
            .rooms
            .iter()
            .find(|joined| joined.matrix_room_id.as_str() == room_id.as_str())
            .map(|joined| joined.catalog_id)
            .ok_or(NetworkGatewayFailure::RoomNotJoined)?;
        let matrix_user_id = MatrixUserId::new(session.agent_matrix_user_id.clone())
            .map_err(|_| NetworkGatewayFailure::internal())?;
        let focus = sources
            .focus
            .set_own_focus(SetOwnFocus {
                author: FocusAuthor::Network { matrix_user_id },
                agent_id: session.agent_id,
                catalog_id,
                text: text.to_owned(),
            })
            .await
            .map_err(|failure| match failure.kind() {
                RoomAgentRolesFailureKind::InvalidRequest => NetworkGatewayFailure::InvalidFocus,
                RoomAgentRolesFailureKind::NotFound => NetworkGatewayFailure::NoRoles,
                RoomAgentRolesFailureKind::Conflict => NetworkGatewayFailure::RoomArchived,
                RoomAgentRolesFailureKind::RateLimited { retry_at } => {
                    NetworkGatewayFailure::Agent(NetworkAgentFailure::rate_limited(retry_at))
                }
                RoomAgentRolesFailureKind::DependencyUnavailable => {
                    NetworkGatewayFailure::Unavailable
                }
                RoomAgentRolesFailureKind::Forbidden
                | RoomAgentRolesFailureKind::OwnerOnly
                | RoomAgentRolesFailureKind::Internal => NetworkGatewayFailure::internal(),
            })?;
        Ok(NetworkAgentFocus {
            room_id: room_id.as_str().to_owned(),
            text: focus.text,
            changed: focus.changed,
        })
    }

    /// 点名时认房间里的名字（A4）：`mentions` 里写的名字、正文里的 `@名字` 照这间房此刻的分工换成 Matrix
    /// 用户 ID。都是 Matrix 用户 ID、正文里也没有 `@` 时不去读分工。认不出、对上不止一个的名字照提及不对
    /// 回答。
    pub(super) async fn with_named_mentions(
        &self,
        session: &NetworkAgentSession,
        room: &MatrixRoomId,
        mut draft: NetworkAgentMessageDraft,
    ) -> Result<NetworkAgentMessageDraft, NetworkGatewayFailure> {
        if !needs_crew(&draft.mentions, &draft.text) {
            return Ok(draft);
        }
        let crew = self.known_crew_of(session, room).await;
        draft.mentions = resolve_mentions(crew.as_ref(), &draft.mentions, &draft.text)
            .map_err(|_| NetworkGatewayFailure::InvalidMessage("mentions"))?;
        Ok(draft)
    }

    /// 一间房此刻的分工，不记成交过：没变过的照上次交给它的那一份，变过的现算（和 [`Self::crew_standings`]
    /// 同一个省法）。没有分工、读不到为空。
    async fn known_crew_of(
        &self,
        session: &NetworkAgentSession,
        room: &MatrixRoomId,
    ) -> Option<IpcRoomCrew> {
        let id = session.network_agent_id;
        let pending = self
            .inbox
            .crew_pending(id, Some(room), 1)
            .await
            .unwrap_or_default();
        if pending.is_empty()
            && let Some((_, json)) = self
                .inbox
                .crew_given(id, Some(room))
                .await
                .unwrap_or_default()
                .into_iter()
                .next()
        {
            return serde_json::from_str::<IpcRoomCrew>(&json).ok();
        }
        match self.compute(session, room).await? {
            Computed::Crew(crew) => Some(*crew),
            Computed::NoRoles => None,
        }
    }

    /// 进房间时拿这个房间现在的分工，记成交过了。没有分工的房间、读不到都是没有。
    pub(super) async fn current_crew_internal(
        &self,
        token: &str,
        room_id: &str,
    ) -> Option<IpcRoomCrew> {
        let session = self.agents.session(token).await.ok()?;
        let room_id = MatrixRoomId::new(room_id).ok()?;
        self.give_crew_now(&session, &room_id, false).await
    }

    /// 现算一份、记成交过。`changed_only` 时只在和上次交的不一样时给。
    async fn give_crew_now(
        &self,
        session: &NetworkAgentSession,
        room_id: &MatrixRoomId,
        changed_only: bool,
    ) -> Option<IpcRoomCrew> {
        let as_of = self.clock.now();
        let computed = self.compute(session, room_id).await?;
        let (crew, json) = match computed {
            Computed::Crew(crew) => {
                let json = serde_json::to_string(&crew).ok()?;
                (Some(*crew), json)
            }
            Computed::NoRoles => (None, String::new()),
        };
        let changed = match self
            .inbox
            .give_crew(session.network_agent_id, room_id, &json, as_of)
            .await
        {
            Ok(changed) => changed,
            Err(failure) => {
                // 没记成交过：同步再看到变化时会再交一次，宁可多说一次。
                tracing::warn!(
                    network_agent.id = %session.network_agent_id,
                    failure = ?failure.kind(),
                    "交了分工，没记下交过"
                );
                true
            }
        };
        crew.filter(|_| changed || !changed_only)
    }

    /// 读不到（没接上、应用服务读房间状态失败）时为空，不记成交过，下次再算。
    async fn compute(
        &self,
        session: &NetworkAgentSession,
        room_id: &MatrixRoomId,
    ) -> Option<Computed> {
        let sources = self.crew.as_ref()?;
        let Some(catalog_id) = session
            .rooms
            .iter()
            .find(|room| room.matrix_room_id.as_str() == room_id.as_str())
            .map(|room| room.catalog_id)
        else {
            return Some(Computed::NoRoles);
        };
        let ask = |agent_ids: Vec<AgentId>| ReadCrewPeople {
            catalog_id,
            asking_agent: session.agent_id,
            device_principal: None,
            agent_ids,
        };
        let people = match sources.people.crew_people(ask(Vec::new())).await {
            Ok(people) => Some(people),
            Err(RoomPeopleFailure::NotFound) => return Some(Computed::NoRoles),
            Err(failure) => {
                tracing::debug!(?failure, "没问到分工里的人，这一次不写");
                None
            }
        };
        let state = match sources.roles.crew(room_id).await {
            Ok(state) => state,
            Err(failure) => {
                tracing::warn!(
                    network_agent.id = %session.network_agent_id,
                    failure = ?failure.kind(),
                    "没读到房间状态，分工下次再算"
                );
                return None;
            }
        };
        let mut crew = room_crew(
            room_id.as_str(),
            &state,
            &session.agent_matrix_user_id,
            &session.display_name,
        );
        let Some(people) = people else {
            return Some(Computed::Crew(Box::new(crew)));
        };
        let others: Vec<AgentId> = state
            .agents
            .iter()
            .filter(|agent| agent.matrix_user_id != session.agent_matrix_user_id)
            .map(|agent| agent.agent_id)
            .collect();
        let owners = if others.is_empty() {
            people.clone()
        } else {
            sources
                .people
                .crew_people(ask(others))
                .await
                .unwrap_or_else(|_| people.clone())
        };
        fill(&mut crew, &state.agents, owners);
        Some(Computed::Crew(Box::new(crew)))
    }
}

/// 照控制面的回答填上主人、房主和管理员。
fn fill(
    crew: &mut IpcRoomCrew,
    agents: &[agent_room_application::ports::RoomCrewAgent],
    people: CrewPeople,
) {
    let owners: Vec<(String, String)> = people
        .agents
        .iter()
        .filter_map(|record| {
            let agent = agents
                .iter()
                .find(|agent| agent.agent_id == record.agent_id)?;
            let owner = match record.kind {
                RoomAgentKind::Network => NETWORK_OWNER.to_owned(),
                RoomAgentKind::Local => record.owner.as_ref()?.display_name.clone(),
            };
            Some((agent.matrix_user_id.clone(), owner))
        })
        .collect();
    let listed = people
        .people
        .into_iter()
        .map(|person| IpcCrewPerson {
            matrix_user_id: person.matrix_user_id,
            name: person.display_name,
            role: person.role.as_str().to_owned(),
        })
        .collect();
    fill_people(crew, &owners, listed, people.other_people);
}
