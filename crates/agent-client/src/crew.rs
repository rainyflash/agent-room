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
    };
    read(backend, session_id, request).await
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
