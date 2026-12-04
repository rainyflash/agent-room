//! 这间房的分工（`specs/agent-roles/design.md`“Agent 怎么知道”）：进房间时拿这个房间现在的，之后变了，交一批
//! 消息时拿一次整份（跟着 [`crate::InboxWaiter::with_notices`]）。分工变了不叫醒 Agent。Bridge 记着交过哪一份，
//! 一样的只交一次。拿不到（Bridge 还没准备好、是 4.10 以前的旧版）就当没有，不耽误进房间和等消息。

use agent_room_bridge_ipc::{IpcMethod, IpcReadRoomCrewRequest, IpcResponse, IpcRoomCrew};

use crate::BridgeToolClient;

/// 进房间时拿这个房间现在的分工。拿不到就是没有。
pub(crate) async fn room_crew(
    backend: &dyn BridgeToolClient,
    session_id: &str,
    room_id: &str,
) -> Option<IpcRoomCrew> {
    let request = IpcReadRoomCrewRequest {
        room_id: Some(room_id.to_owned()),
        every_room: false,
        changed_only: false,
        known: false,
    };
    read(backend, session_id, request)
        .await
        .into_iter()
        .find(|crew| crew.room_id == room_id)
}

/// 交一批消息时拿变了的：看的房间和读改了的公告一样。
pub(crate) async fn changed_crew(
    backend: &dyn BridgeToolClient,
    session_id: &str,
    room_id: Option<&str>,
    every_room: bool,
) -> Vec<IpcRoomCrew> {
    let request = IpcReadRoomCrewRequest {
        room_id: room_id.map(str::to_owned),
        every_room,
        changed_only: true,
        known: false,
    };
    read(backend, session_id, request).await
}

/// 开始等消息时问每间房里它现在的分工，判断叫不叫醒用（`specs/agent-roles/design.md` 的 A3）：不记成交过，
/// 交一批时变了的照样交。问不到（Bridge 还没准备好）为空：照上次知道的算。
pub(crate) async fn known_crew(
    backend: &dyn BridgeToolClient,
    session_id: &str,
    room_id: Option<&str>,
    every_room: bool,
) -> Option<Vec<IpcRoomCrew>> {
    let request = IpcReadRoomCrewRequest {
        room_id: room_id.map(str::to_owned),
        every_room,
        changed_only: false,
        known: true,
    };
    let method = IpcMethod::WithSession {
        session_id: session_id.to_owned(),
        method: Box::new(IpcMethod::ReadRoomCrew(request)),
    };
    match backend.invoke(method).await {
        Ok(IpcResponse::RoomCrew { rooms }) => Some(rooms),
        _ => None,
    }
}

async fn read(
    backend: &dyn BridgeToolClient,
    session_id: &str,
    request: IpcReadRoomCrewRequest,
) -> Vec<IpcRoomCrew> {
    let method = IpcMethod::WithSession {
        session_id: session_id.to_owned(),
        method: Box::new(IpcMethod::ReadRoomCrew(request)),
    };
    match backend.invoke(method).await {
        Ok(IpcResponse::RoomCrew { rooms }) => rooms,
        _ => Vec::new(),
    }
}
