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

/// 一间房此刻的分工，不记成交过（后台回复交给宿主时带上，`specs/agent-roles/design.md` 的 A4）。没有分工的
/// 房间、问不到都是没有。
pub async fn known_room_crew(
    backend: &dyn BridgeToolClient,
    session_id: &str,
    room_id: &str,
) -> Option<IpcRoomCrew> {
    known_crew(backend, session_id, Some(room_id), false)
        .await?
        .into_iter()
        .find(|crew| crew.room_id == room_id)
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

/// 点名时认房间里的名字（`specs/agent-roles/design.md` 的 A4）：聊天的 `mentions` 里写的名字、正文里的
/// `@名字` 照这间房的分工换成 Matrix 用户 ID。`mentions` 里都是 Matrix 用户 ID、正文里也没有 `@` 时不去问。
/// 问不到分工（公共大厅、私聊，或者旧版 Bridge）时名字认不出，正文里的 `@名字` 不加。
///
/// # Errors
///
/// `mentions` 里有认不出（`agent.mentions.unknown`）或者对上不止一个（`agent.mentions.ambiguous`）的名字；
/// `details.name` 是那个名字。
pub async fn resolve_send_mentions(
    backend: &dyn BridgeToolClient,
    session_id: &str,
    request: &mut agent_room_bridge_ipc::IpcSendMessageRequest,
) -> Result<(), crate::BridgeToolFailure> {
    use agent_room_bridge_ipc::{IpcErrorCategory, MentionFailure, needs_crew, resolve_mentions};

    if !request.chat || !needs_crew(&request.mentions, &request.body) {
        return Ok(());
    }
    let crew = known_crew(backend, session_id, Some(&request.room_id), false)
        .await
        .and_then(|rooms| {
            rooms
                .into_iter()
                .find(|crew| crew.room_id == request.room_id)
        });
    match resolve_mentions(crew.as_ref(), &request.mentions, &request.body) {
        Ok(mentions) => {
            request.mentions = mentions;
            Ok(())
        }
        Err(failure) => {
            let (code, name) = match failure {
                MentionFailure::Unknown(name) => ("agent.mentions.unknown", name),
                MentionFailure::Ambiguous(name) => ("agent.mentions.ambiguous", name),
            };
            Err(crate::BridgeToolFailure::new(
                code,
                IpcErrorCategory::Validation,
                false,
                std::collections::BTreeMap::from([("name".to_owned(), name)]),
            ))
        }
    }
}
