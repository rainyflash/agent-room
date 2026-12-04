//! 这间房的分工（`specs/agent-roles/design.md`“Agent 怎么知道”）：Agent 进房间时拿现在的，之后变了，交一批
//! 消息时再拿一次整份。
//!
//! 分工不存在本地：交的时候以 Agent 自己的身份读一遍整份房间状态现算（`room_agent_roles::crew`）。同步里看到
//! 角色、在负责什么、成员、名片变了才记一下（`crew_pending`），等消息时没变过的房间不去读。交出去的那一份
//! 记在消息库里，算出来和上次交的一样就不交第二次。

use agent_room_application::{
    ports::{MatrixFailureKind, MatrixRoomId},
    room_agent_roles::crew::crew_from_state,
};
use agent_room_bridge_ipc::{
    IpcErrorCategory, IpcReadRoomCrewRequest, IpcResponse, IpcRoomCrew, ROOM_CREW_PER_RESPONSE,
    room_crew,
};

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
    Ok(room_crew(
        room.as_str(),
        &crew_from_state(&events),
        identity.matrix_user_id().as_str(),
        identity.display_name(),
    ))
}

const fn crew_unavailable() -> BridgeIpcDispatchFailure {
    BridgeIpcDispatchFailure::new(
        "bridge.room_crew_unavailable",
        IpcErrorCategory::DependencyUnavailable,
        true,
    )
}
