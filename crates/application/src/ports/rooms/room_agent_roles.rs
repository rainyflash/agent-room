//! 房间里 Agent 的角色、房间里的名字和“在负责什么”（`specs/agent-roles/design.md`）都是房间状态，由控制面
//! 查过权限以后以应用服务写：私人房间的 `state_default` 只有应用服务够得着。

use agent_room_domain::{
    ids::AgentId,
    room_agent_roles::{
        RoomAgentFocusEntry, RoomAgentFocusState, RoomAgentRoleChange, RoomAgentRoleState,
    },
};

use super::{MatrixResult, MatrixRoomId, MatrixUserId, PortFuture};

/// 一间房里此刻还算数的角色和在负责什么：绑着的那一次进房间还在（Agent 没离开过）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomAgentCrew {
    /// `state_key`（Agent 的 Matrix 用户 ID）和那一条。
    pub roles: Vec<(String, RoomAgentRoleState)>,
    pub focuses: Vec<(String, RoomAgentFocusState)>,
    /// 此刻在房间里、写了名片的 Agent，按 Matrix 用户 ID 排。
    pub agents: Vec<RoomCrewAgent>,
}

/// 房间里的一个 Agent：名片上的原名（带编号）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomCrewAgent {
    pub matrix_user_id: String,
    pub agent_id: AgentId,
    pub display_name: String,
}

/// 改一次“在负责什么”。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomAgentFocusChange {
    pub matrix_user_id: MatrixUserId,
    pub agent_id: AgentId,
    /// Agent 此刻在这间房里的成员事件。
    pub member_event_id: String,
    pub entry: RoomAgentFocusEntry,
}

pub trait RoomAgentRolesGateway: Send + Sync {
    /// 这个用户此刻在这间房里已加入时，他的 `m.room.member` 事件 ID；没加入（离开、被踢、受邀还没进）
    /// 时为空。
    fn joined_member_event<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        user_id: &'a MatrixUserId,
    ) -> PortFuture<'a, MatrixResult<Option<String>>>;

    /// 以应用服务读整份房间状态，挑出还算数的角色和在负责什么。
    fn crew<'a>(&'a self, room_id: &'a MatrixRoomId)
    -> PortFuture<'a, MatrixResult<RoomAgentCrew>>;

    /// 照房间此刻的角色算出要写的几条（`room_agent_roles::role_writes`），按顺序写。同一个房间一次只改一个：
    /// 两个请求同时设负责人时，后一个要看得到前一个写下的。
    fn change_role<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        change: &'a RoomAgentRoleChange,
    ) -> PortFuture<'a, MatrixResult<()>>;

    /// 读这个 Agent 那一条，照 `RoomAgentFocusState::next` 接上最近几次再写；和眼前一样的不写。回有没有写。
    fn change_focus<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        change: &'a RoomAgentFocusChange,
    ) -> PortFuture<'a, MatrixResult<bool>>;
}
