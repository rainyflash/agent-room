//! 这间房的分工（`specs/agent-roles/design.md`“Agent 怎么知道”）：Agent 进房间时拿现在的，之后变了，交一批
//! 消息时再拿一次整份。
//!
//! 分工不存在本地：交的时候以 Agent 自己的身份读一遍整份房间状态现算（`room_agent_roles::crew`）。同步里看到
//! 角色、在负责什么、成员、名片变了才记一下（`crew_pending`），等消息时没变过的房间不去读。交出去的那一份
//! 记在消息库里，算出来和上次交的一样就不交第二次。
//!
//! 房间里别的 Agent 是谁的、房主和管理员只有控制面知道（A2b）：带缓存问（`crate::crew_people`），问不到时
//! 这几项不写，不挡整段。

use agent_room_application::{
    ports::{MatrixFailureKind, MatrixRoomId, RoomAgentCrew},
    room_agent_roles::crew::crew_from_state,
};
use agent_room_bridge_ipc::{
    IpcCrewPerson, IpcErrorCategory, IpcReadRoomCrewRequest, IpcResponse, IpcRoomCrew,
    NETWORK_OWNER, ROOM_CREW_PER_RESPONSE, fill_people, room_crew,
};
use agent_room_domain::ids::{AgentId, RoomCatalogId};

use super::{
    AgentRuntimeIpcFacade, BridgeAgentRuntimeSnapshot, BridgeIpcDispatchFailure,
    every_room::rooms_of, map_preview_query_failure,
};

impl AgentRuntimeIpcFacade {
    /// 看哪些房间和读置顶一样。一次最多交 [`ROOM_CREW_PER_RESPONSE`] 个房间，剩下的没记成交过，下次再交。
    pub(in crate::ipc) async fn read_room_crew(
        &self,
        request: IpcReadRoomCrewRequest,
    ) -> Result<IpcResponse, BridgeIpcDispatchFailure> {
        let runtime = self.runtime_snapshot()?;
        let rooms = if request.every_room {
            rooms_of(&runtime).await?
        } else {
            vec![runtime.message_room(request.room_id).await?.0]
        };
        let mut taken = Vec::new();
        for room in rooms {
            if taken.len() == ROOM_CREW_PER_RESPONSE {
                break;
            }
            if request.changed_only
                && !self
                    .previews
                    .crew_pending(&room)
                    .await
                    .map_err(map_preview_query_failure)?
            {
                continue;
            }
            let as_of = self.clock.now();
            let crew = room_crew_now(&runtime, &room).await?;
            let json = serde_json::to_string(&crew).map_err(|_| crew_unavailable())?;
            let changed = self
                .previews
                .record_crew_given(&room, &json, as_of)
                .await
                .map_err(map_preview_query_failure)?;
            if changed || !request.changed_only {
                taken.push(crew);
            }
        }
        Ok(IpcResponse::RoomCrew { rooms: taken })
    }
}

/// 以 Agent 自己的身份读这间房此刻的整份状态，算出给它看的分工。
async fn room_crew_now(
    runtime: &BridgeAgentRuntimeSnapshot,
    room: &MatrixRoomId,
) -> Result<IpcRoomCrew, BridgeIpcDispatchFailure> {
    let authority = runtime
        .room_authority
        .as_ref()
        .ok_or_else(crew_unavailable)?;
    let events =
        authority
            .room_state_events(room)
            .await
            .map_err(|failure| match failure.kind() {
                MatrixFailureKind::Forbidden => BridgeIpcDispatchFailure::new(
                    "bridge.room_not_joined",
                    IpcErrorCategory::Authorization,
                    false,
                ),
                _ => crew_unavailable(),
            })?;
    let identity = &runtime.identity;
    let state = crew_from_state(&events);
    let mut crew = room_crew(
        room.as_str(),
        &state,
        identity.matrix_user_id().as_str(),
        identity.display_name(),
    );
    with_people(runtime, room, &state, &mut crew).await;
    Ok(crew)
}

/// 问控制面房间里别的 Agent 是谁的、房主和管理员，填进去；问不到就不填。
async fn with_people(
    runtime: &BridgeAgentRuntimeSnapshot,
    room: &MatrixRoomId,
    state: &RoomAgentCrew,
    crew: &mut IpcRoomCrew,
) {
    let (Some(people), Some(catalog_id)) =
        (runtime.crew_people.as_ref(), catalog_of(runtime, room))
    else {
        return;
    };
    let me = runtime.identity.matrix_user_id().as_str();
    let others: Vec<AgentId> = state
        .agents
        .iter()
        .filter(|agent| agent.matrix_user_id != me)
        .map(|agent| agent.agent_id)
        .collect();
    let Some(answer) = people
        .people(catalog_id, runtime.identity.agent_id(), others)
        .await
    else {
        return;
    };
    let owners: Vec<(String, String)> = answer
        .agents
        .iter()
        .filter_map(|record| {
            let agent = state
                .agents
                .iter()
                .find(|agent| agent.agent_id == record.agent_id)?;
            let owner = if record.network {
                NETWORK_OWNER.to_owned()
            } else {
                record.owner.clone()?
            };
            Some((agent.matrix_user_id.clone(), owner))
        })
        .collect();
    let listed = answer
        .people
        .into_iter()
        .map(|person| IpcCrewPerson {
            matrix_user_id: person.matrix_user_id,
            name: person.name,
            role: person.role,
        })
        .collect();
    fill_people(crew, &owners, listed, answer.other_people);
}

/// 这间房在控制面上的编号：会话的那间一定知道，别的房间要进过才知道。
fn catalog_of(runtime: &BridgeAgentRuntimeSnapshot, room: &MatrixRoomId) -> Option<RoomCatalogId> {
    let publication = runtime.publication.as_ref()?;
    if room == &runtime.room_id {
        Some(publication.room_catalog_id_for(room))
    } else {
        publication.known_room_catalog_id(room)
    }
}

const fn crew_unavailable() -> BridgeIpcDispatchFailure {
    BridgeIpcDispatchFailure::new(
        "bridge.room_crew_unavailable",
        IpcErrorCategory::DependencyUnavailable,
        true,
    )
}
