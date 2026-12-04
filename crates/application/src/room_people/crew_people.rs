//! 给 Agent 的“分工”里的人（`specs/agent-roles/design.md` 的 A2b）：房间里别的 Agent 是谁的，房主和管理员
//! 叫什么、Matrix 用户 ID 是什么，别的人有几个。
//!
//! 网页的那两个接口（成员的名字、Agent 的主人）要人的登录；这里给 Agent：本机 Agent 经 Bridge 用设备签名问，
//! 网络 Agent 由网关在控制面里直接问。规则和那两个接口一样，只是“看的人”换成问的那个 Agent：它得此刻在这间
//! 房里（按服务器的记录，和 Agent 的主人那一问同一个查法）。只有私人房间（连同子房间、公开房间）有角色，
//! 公共大厅、私聊当作没有。

use std::sync::Arc;

use agent_room_domain::{
    ids::{AgentId, PrincipalId, RoomCatalogId},
    private_rooms::{PrivateRoomMember, PrivateRoomMembershipStatus},
};

use super::{
    MAX_AGENT_OWNER_CANDIDATES, RoomPeopleFailure, RoomPeopleResult, repository, shown,
    shown_display_name,
};
use crate::ports::{
    PortFuture, PrivateRoomStore, RoomAgentKind, RoomAgentOwnerRecord, RoomPeopleDirectory,
};

/// 一次最多列几个房主、管理员；别的只给个数。公开房间里管理员可能不少，Agent 要的是照谁定的规矩。
pub const MAX_CREW_PEOPLE: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadCrewPeople {
    pub catalog_id: RoomCatalogId,
    /// 问的那个 Agent：得此刻在这间房里。
    pub asking_agent: AgentId,
    /// 本机 Agent 经设备签名问时，这台设备的账户：问的 Agent 得是它的。网关替网络 Agent 问时不给。
    pub device_principal: Option<PrincipalId>,
    /// 还想知道是谁的那几个 Agent（房间里别的 Agent）；不在这间房里的不回答。
    pub agent_ids: Vec<AgentId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrewPersonRole {
    Owner,
    Admin,
}

impl CrewPersonRole {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
        }
    }
}

/// 分工里的一个人：房主或管理员。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrewPerson {
    pub matrix_user_id: String,
    pub display_name: String,
    pub role: CrewPersonRole,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrewPeople {
    /// 问到的 Agent 是谁的，名字已经照给别人看的样子处理过。
    pub agents: Vec<RoomAgentOwnerRecord>,
    /// 房主在前，再是管理员；最多 [`MAX_CREW_PEOPLE`] 个。
    pub people: Vec<CrewPerson>,
    /// 已加入的人里没列出来的有几个。
    pub other_people: u32,
}

pub trait RoomCrewPeopleUseCases: Send + Sync {
    fn crew_people(&self, request: ReadCrewPeople) -> PortFuture<'_, RoomPeopleResult<CrewPeople>>;
}

pub struct RoomCrewPeopleService {
    people: Arc<dyn RoomPeopleDirectory>,
    private_rooms: Arc<dyn PrivateRoomStore>,
}

impl RoomCrewPeopleService {
    pub fn new(
        people: Arc<dyn RoomPeopleDirectory>,
        private_rooms: Arc<dyn PrivateRoomStore>,
    ) -> Self {
        Self {
            people,
            private_rooms,
        }
    }

    async fn crew_people_internal(&self, request: ReadCrewPeople) -> RoomPeopleResult<CrewPeople> {
        // 连同问的那个 Agent 一起，一次最多问 [`MAX_AGENT_OWNER_CANDIDATES`] 个。
        if request.agent_ids.len() >= MAX_AGENT_OWNER_CANDIDATES {
            return Err(RoomPeopleFailure::TooMany);
        }
        let snapshot = self
            .private_rooms
            .find_by_catalog(request.catalog_id)
            .await
            .map_err(|error| repository(&error))?
            .ok_or(RoomPeopleFailure::NotFound)?;
        let mut asked = vec![request.asking_agent];
        for id in &request.agent_ids {
            if !asked.contains(id) {
                asked.push(*id);
            }
        }
        let owners = self
            .people
            .agent_owners(request.catalog_id, &asked)
            .await
            .map_err(|error| repository(&error))?;
        let asking = owners
            .iter()
            .find(|record| record.agent_id == request.asking_agent)
            .ok_or(RoomPeopleFailure::NotFound)?;
        if let Some(principal) = request.device_principal {
            let owned = asking.kind == RoomAgentKind::Local
                && asking
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.principal_id == principal);
            if !owned {
                return Err(RoomPeopleFailure::NotFound);
            }
        }
        let agents = owners
            .into_iter()
            .filter(|record| request.agent_ids.contains(&record.agent_id))
            .map(|record| RoomAgentOwnerRecord {
                owner: record.owner.map(shown),
                admitted_by: record.admitted_by.map(shown),
                ..record
            })
            .collect();
        let room = snapshot.room();
        let joined = |principal: PrincipalId| {
            room.member(principal)
                .is_some_and(|member| member.status() == PrivateRoomMembershipStatus::Joined)
        };
        let mut in_charge: Vec<(PrincipalId, CrewPersonRole)> = Vec::new();
        if joined(room.owner_principal_id()) {
            in_charge.push((room.owner_principal_id(), CrewPersonRole::Owner));
        }
        in_charge.extend(
            room.members()
                .map(PrivateRoomMember::principal_id)
                .filter(|principal| joined(*principal) && room.is_admin(*principal))
                .map(|principal| (principal, CrewPersonRole::Admin)),
        );
        in_charge.truncate(MAX_CREW_PEOPLE);
        let joined_count = room
            .members()
            .filter(|member| member.status() == PrivateRoomMembershipStatus::Joined)
            .count();
        let other_people =
            u32::try_from(joined_count.saturating_sub(in_charge.len())).unwrap_or(u32::MAX);
        let ids: Vec<PrincipalId> = in_charge.iter().map(|(principal, _)| *principal).collect();
        let accounts = if ids.is_empty() {
            Vec::new()
        } else {
            self.people
                .accounts(&ids)
                .await
                .map_err(|error| repository(&error))?
        };
        let people = in_charge
            .into_iter()
            .filter_map(|(principal, role)| {
                let account = accounts
                    .iter()
                    .find(|account| account.principal_id == principal)?;
                Some(CrewPerson {
                    matrix_user_id: account.matrix_user_id.clone(),
                    display_name: shown_display_name(&account.display_name),
                    role,
                })
            })
            .collect();
        Ok(CrewPeople {
            agents,
            people,
            other_people,
        })
    }
}

impl RoomCrewPeopleUseCases for RoomCrewPeopleService {
    fn crew_people(&self, request: ReadCrewPeople) -> PortFuture<'_, RoomPeopleResult<CrewPeople>> {
        Box::pin(self.crew_people_internal(request))
    }
}
