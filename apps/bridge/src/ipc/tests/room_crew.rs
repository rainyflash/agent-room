//! 这间房的分工（`ReadRoomCrew`），用真的本地消息库，房间状态由假的聊天服务器给。

use std::sync::{Arc, Mutex};

use agent_room_application::{
    ports::{
        MatrixPowerLevel, MatrixResult, MatrixRoomAuthority, MatrixRoomAuthorityGateway,
        MatrixRoomId, MatrixUserId, PortFuture,
    },
    room_agent_roles::crew::{AGENT_CARD_EVENT_TYPE, RoomStateEvent},
};
use agent_room_bridge_core::messages::RoomStateChange;
use agent_room_bridge_ipc::{IpcMethod, IpcReadRoomCrewRequest, IpcResponse, IpcRoomCrew};
use agent_room_bridge_storage_adapter::SqliteMessageTimelineRepository;
use agent_room_domain::{room_agent_roles::ROOM_AGENT_ROLE_EVENT_TYPE, time::UtcMillis};
use serde_json::{Value, json};

use super::super::BridgeIpcRequestHandler as _;
use super::viewing::{ROOM, store_with};
use super::{
    BridgeAgentRuntimeSnapshot, FoundationBridgeIpcRequestHandler, 固定Agent运行时, 固定时钟,
    固定状态, 测试_agent_身份, 空正文服务,
};

const ME: &str = "@_agent_01945c1e7b5a7c7f8a282de53f56a9a3:matrix.test";
const LEAD: &str = "@lead:matrix.test";

/// 假的聊天服务器：这个 Agent 在房间里，整份房间状态照 `state` 给。
struct StateRoom(Mutex<Vec<RoomStateEvent>>);

impl MatrixRoomAuthorityGateway for StateRoom {
    fn inspect_room_authority<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        _user_id: &'a MatrixUserId,
    ) -> PortFuture<'a, MatrixResult<MatrixRoomAuthority>> {
        Box::pin(async { Ok(MatrixRoomAuthority::joined(MatrixPowerLevel::Finite(0))) })
    }

    fn room_state_events<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
    ) -> PortFuture<'a, MatrixResult<Vec<RoomStateEvent>>> {
        assert_eq!(room_id.as_str(), ROOM);
        let events = self.0.lock().unwrap().clone();
        Box::pin(async move { Ok(events) })
    }
}

fn state(
    event_type: &str,
    key: &str,
    event_id: &str,
    sender: &str,
    content: Value,
) -> RoomStateEvent {
    RoomStateEvent {
        event_type: event_type.to_owned(),
        state_key: Some(key.to_owned()),
        event_id: Some(event_id.to_owned()),
        sender: Some(sender.to_owned()),
        content,
    }
}

fn joined(user: &str) -> RoomStateEvent {
    state(
        "m.room.member",
        user,
        &format!("$join-{user}"),
        user,
        json!({"membership": "join"}),
    )
}

fn card(user: &str, name: &str) -> RoomStateEvent {
    state(
        AGENT_CARD_EVENT_TYPE,
        &format!("instance-{user}"),
        &format!("$card-{user}"),
        user,
        json!({"actor": {"agent": {
            "agentId": "01945c1e-7b5a-7c7f-8a28-2de53f56a9a3",
            "displayName": name,
            "matrixUserId": user,
        }}}),
    )
}

fn lead_role(user: &str) -> RoomStateEvent {
    state(
        ROOM_AGENT_ROLE_EVENT_TYPE,
        "01945c1e-7b5a-7c7f-8a28-2de53f56a9a5",
        "$role",
        "@appservice:matrix.test",
        json!({
            "schemaVersion": "1.0",
            "eventType": ROOM_AGENT_ROLE_EVENT_TYPE,
            "agentId": "01945c1e-7b5a-7c7f-8a28-2de53f56a9a5",
            "matrixUserId": user,
            "memberEventId": format!("$join-{user}"),
            "role": "lead",
            "updatedBy": "@owner:matrix.test",
            "updatedAtUnixMs": 1,
        }),
    )
}

fn handler(
    store: Arc<SqliteMessageTimelineRepository>,
    room: Arc<StateRoom>,
) -> FoundationBridgeIpcRequestHandler {
    FoundationBridgeIpcRequestHandler::with_agent_runtime(
        super::super::AgentRuntimeConsumer::HostSession,
        Arc::new(固定状态),
        Arc::new(固定Agent运行时(
            BridgeAgentRuntimeSnapshot::new(
                测试_agent_身份(),
                "DEVICE-1",
                MatrixRoomId::new(ROOM).expect("房间标识有效"),
                ["previews.read"],
            )
            .with_room_authority(room),
        )),
        store.clone(),
        空正文服务(store),
        Arc::new(固定时钟),
    )
}

/// 同步里看到会改分工的状态（固定时钟是 1000，记在它以后才算交过以后又变了）。
async fn touch(store: &SqliteMessageTimelineRepository, at_ms: i64) {
    store
        .record_room_state(
            &[RoomStateChange {
                room_id: MatrixRoomId::new(ROOM).expect("房间标识有效"),
                name: None,
                membership: None,
                notice: None,
                parent_notice: None,
                pins: None,
                crew_touched: true,
            }],
            UtcMillis::new(at_ms).expect("时间有效"),
        )
        .await
        .expect("可以记");
}

async fn read(handler: &FoundationBridgeIpcRequestHandler, changed_only: bool) -> Vec<IpcRoomCrew> {
    let request = IpcReadRoomCrewRequest {
        room_id: None,
        every_room: false,
        changed_only,
    };
    match handler
        .dispatch(IpcMethod::ReadRoomCrew(request))
        .await
        .expect("可以读分工")
    {
        IpcResponse::RoomCrew { rooms } => rooms,
        other => panic!("读分工必须返回分工：{other:?}"),
    }
}

#[tokio::test]
async fn 进房间拿现在的分工_没变不再交_变了交一次整份() {
    let (_directory, store) = store_with(&[]).await;
    let room = Arc::new(StateRoom(Mutex::new(vec![
        joined(ME),
        card(ME, "Codex Agent #0001"),
        joined(LEAD),
        card(LEAD, "Claude #0042"),
    ])));
    let handler = handler(store.clone(), room.clone());

    let [entered] = read(&handler, false).await.try_into().expect("一个房间");
    assert_eq!(entered.you.name, "Codex Agent #0001");
    assert_eq!(entered.you.role, "assistant");
    assert!(entered.lead.is_none());
    assert_eq!(entered.agents.len(), 1);
    assert!(
        read(&handler, true).await.is_empty(),
        "进房间时交过了，同步里也没再变"
    );

    room.0.lock().unwrap().push(lead_role(LEAD));
    touch(&store, 2_000).await;
    let [changed] = read(&handler, true).await.try_into().expect("变了交一次");
    assert_eq!(changed.lead.as_ref().unwrap().name, "Claude #0042");
    assert!(changed.guide.contains("from the lead, Claude #0042"));
    assert!(read(&handler, true).await.is_empty(), "交过一次就不再交");

    // 同步里看到了变化，算出来却和上次交的一样（比如有人换了昵称）：不交。
    touch(&store, 3_000).await;
    assert!(read(&handler, true).await.is_empty());
}
