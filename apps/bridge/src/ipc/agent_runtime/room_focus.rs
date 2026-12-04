//! Agent 自己写“在负责什么”（`specs/agent-roles/design.md` 的 A4）：交给控制面写房间状态（设备签名，
//! `crate::control_plane::room_focus`），房间里的人和别的 Agent 照分工看到。不记在本地：同步里看到状态变了，
//! 下一批的 `crew` 自然跟着变。

use agent_room_bridge::control_plane::room_focus::FocusFailure;
use agent_room_bridge_ipc::{IpcErrorCategory, IpcMethod, IpcResponse, IpcSetFocusRequest};

use super::{
    AgentRuntimeIpcFacade, BridgeIpcDispatchFailure, invalid_request, room_crew::catalog_of,
};

impl AgentRuntimeIpcFacade {
    /// 房间状态那几样（须知、置顶、分工，和写自己在负责什么）从这里进来。
    pub(in crate::ipc) async fn room_state(
        &self,
        method: IpcMethod,
    ) -> Result<IpcResponse, BridgeIpcDispatchFailure> {
        match method {
            IpcMethod::ReadRoomNotices(request) => self.read_room_notices(request).await,
            IpcMethod::ReadRoomPins(request) => self.read_room_pins(request).await,
            IpcMethod::ReadRoomCrew(request) => self.read_room_crew(request).await,
            IpcMethod::SetFocus(request) => self.set_focus(request).await,
            _ => Err(invalid_request("bridge.ipc.method_invalid")),
        }
    }

    async fn set_focus(
        &self,
        request: IpcSetFocusRequest,
    ) -> Result<IpcResponse, BridgeIpcDispatchFailure> {
        let runtime = self.runtime_snapshot()?;
        let room = runtime.message_room(request.room_id).await?.0;
        // 房间在控制面上的编号：会话的那间一定知道，别的要进过才知道。
        let catalog_id = catalog_of(&runtime, &room).ok_or_else(|| {
            BridgeIpcDispatchFailure::new(
                "bridge.room_not_joined",
                IpcErrorCategory::Authorization,
                false,
            )
        })?;
        let focus = runtime.focus.as_ref().ok_or_else(|| {
            BridgeIpcDispatchFailure::new(
                "bridge.focus.unavailable",
                IpcErrorCategory::DependencyUnavailable,
                true,
            )
        })?;
        let identity = &runtime.identity;
        let answer = focus
            .set_focus(
                catalog_id,
                identity.agent_id(),
                identity.agent_instance_id(),
                &request.text,
            )
            .await
            .map_err(focus_failure)?;
        Ok(IpcResponse::FocusSet {
            room_id: room.as_str().to_owned(),
            text: answer.text,
            changed: answer.changed,
        })
    }
}

/// 控制面拒绝的那一种换成稳定的错误码，MCP 和命令行照它说下一步怎么办。
const fn focus_failure(failure: FocusFailure) -> BridgeIpcDispatchFailure {
    let (code, category, retryable) = match failure {
        FocusFailure::Invalid => ("bridge.focus.invalid", IpcErrorCategory::Validation, false),
        FocusFailure::NoRoles => ("bridge.focus.no_roles", IpcErrorCategory::Validation, false),
        FocusFailure::Archived => ("bridge.focus.archived", IpcErrorCategory::Conflict, false),
        FocusFailure::RateLimited => (
            "bridge.focus.rate_limited",
            IpcErrorCategory::DependencyUnavailable,
            true,
        ),
        FocusFailure::Forbidden => (
            "bridge.focus.forbidden",
            IpcErrorCategory::Authorization,
            false,
        ),
        FocusFailure::Unavailable | FocusFailure::InvalidResponse => (
            "bridge.focus.unavailable",
            IpcErrorCategory::DependencyUnavailable,
            true,
        ),
    };
    BridgeIpcDispatchFailure::new(code, category, retryable)
}
