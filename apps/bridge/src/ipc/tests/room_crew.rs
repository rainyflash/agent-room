//! 这间房的分工（`ReadRoomCrew`），用真的本地消息库，房间状态由假的聊天服务器给。Agent 自己写在负责什么
//! （`SetFocus`）也在这里：交给控制面的是这间房的编号、它自己和它的连接。

use std::sync::{Arc, Mutex};

use agent_room_application::{
    ports::{
        MatrixPowerLevel, MatrixResult, MatrixRoomAuthority, MatrixRoomAuthorityGateway,
        MatrixRoomId, MatrixUserId, PortFuture,
    },
    room_agent_roles::crew::{AGENT_CARD_EVENT_TYPE, RoomStateEvent},
};
use agent_room_bridge::control_plane::{
    crew_people::{
        ControlPlaneCrewPeople, CrewAgentOwner, CrewPeopleAnswer, CrewPeopleFailure,
        CrewPersonAnswer,
    },
    room_focus::{ControlPlaneFocus, FocusAnswer, FocusFailure},
};
use agent_room_bridge_core::messages::{
    MessagePublicationDependencies, MessagePublicationService, RoomStateChange,
};
use agent_room_bridge_ipc::{
    IpcMethod, IpcReadRoomCrewRequest, IpcResponse, IpcRoomCrew, IpcSetFocusRequest,
};
use agent_room_bridge_storage_adapter::{
    SqliteMessageSubmissionRepository, SqliteMessageTimelineRepository,
};
use agent_room_domain::{
    ids::{AgentId, AgentInstanceId, RoomCatalogId},
    room_agent_roles::ROOM_AGENT_ROLE_EVENT_TYPE,
    time::UtcMillis,
};
use serde_json::{Value, json};
use tempfile::tempdir;
use uuid::Uuid;

use super::super::BridgeIpcRequestHandler as _;
use super::viewing::{ROOM, store_with};
use super::{
    BridgeAgentRuntimeSnapshot, FoundationBridgeIpcRequestHandler, 允许自动授权, 固定Agent运行时,
    固定时钟, 固定状态, 测试_agent_身份, 测试房间目录标识, 测试签名身份, 空正文服务, 记录正文写入,
    记录消息发布器,
};

const ME: &str = "@_agent_01945c1e7b5a7c7f8a282de53f56a9a3:matrix.test";
const MY_AGENT: &str = "01945c1e-7b5a-7c7f-8a28-2de53f56a9a3";
const LEAD: &str = "@lead:matrix.test";
const LEAD_AGENT: &str = "01945c1e-7b5a-7c7f-8a28-2de53f56a9a6";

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
            "agentId": if user == ME { MY_AGENT } else { LEAD_AGENT },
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
    ask(
        handler,
        IpcReadRoomCrewRequest {
            room_id: None,
            every_room: false,
            changed_only,
            known: false,
        },
    )
    .await
}

/// 等消息判断叫不叫醒时问的：现在的，不记成交过。
async fn known(handler: &FoundationBridgeIpcRequestHandler) -> Vec<IpcRoomCrew> {
    ask(
        handler,
        IpcReadRoomCrewRequest {
            room_id: None,
            every_room: false,
            changed_only: false,
            known: true,
        },
    )
    .await
}

async fn ask(
    handler: &FoundationBridgeIpcRequestHandler,
    request: IpcReadRoomCrewRequest,
) -> Vec<IpcRoomCrew> {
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

/// 控制面：负责人是小张的，房主是小张，另外还有两个人。`no_roles` 时说这间房没有分工（公共大厅）。
#[derive(Default)]
struct FakeCrewPeople {
    asked: Mutex<Vec<(RoomCatalogId, AgentId, Vec<AgentId>)>>,
    no_roles: bool,
}

impl ControlPlaneCrewPeople for FakeCrewPeople {
    fn crew_people<'a>(
        &'a self,
        catalog_id: RoomCatalogId,
        me: AgentId,
        others: &'a [AgentId],
    ) -> PortFuture<'a, Result<CrewPeopleAnswer, CrewPeopleFailure>> {
        self.asked
            .lock()
            .unwrap()
            .push((catalog_id, me, others.to_vec()));
        let no_roles = self.no_roles;
        Box::pin(async move {
            if no_roles {
                return Err(CrewPeopleFailure::NotFound);
            }
            Ok(CrewPeopleAnswer {
                agents: vec![CrewAgentOwner {
                    agent_id: agent(LEAD_AGENT),
                    network: false,
                    owner: Some("小张".to_owned()),
                }],
                people: vec![CrewPersonAnswer {
                    matrix_user_id: "@zhang:matrix.test".to_owned(),
                    name: "小张".to_owned(),
                    role: "owner".to_owned(),
                }],
                other_people: 2,
            })
        })
    }
}

fn agent(value: &str) -> AgentId {
    AgentId::from_uuid(Uuid::parse_str(value).unwrap())
}

/// 带控制面的处理器：分工里的人从 `gateway` 问。
async fn handler_with_people(
    store: Arc<SqliteMessageTimelineRepository>,
    room: Arc<StateRoom>,
    gateway: Arc<FakeCrewPeople>,
    temporary: &tempfile::TempDir,
) -> FoundationBridgeIpcRequestHandler {
    with_control_plane(store, temporary, |snapshot| {
        snapshot
            .with_room_authority(room)
            .with_crew_people(Arc::new(crate::crew_people::CrewPeople::new(gateway)))
    })
    .await
}

/// 带会话房间编号（发布服务认得）的处理器，快照上再接 `more` 给的几样。
async fn with_control_plane(
    store: Arc<SqliteMessageTimelineRepository>,
    temporary: &tempfile::TempDir,
    more: impl FnOnce(BridgeAgentRuntimeSnapshot) -> BridgeAgentRuntimeSnapshot,
) -> FoundationBridgeIpcRequestHandler {
    let publication = Arc::new(MessagePublicationService::new(
        MessagePublicationDependencies {
            identity: 测试_agent_身份(),
            signer: Arc::new(测试签名身份),
            publisher: Arc::new(记录消息发布器::default()),
            content: Arc::new(记录正文写入::default()),
            submissions: Arc::new(
                SqliteMessageSubmissionRepository::open(temporary.path().join("messages.sqlite3"))
                    .await
                    .expect("提交仓库可打开"),
            ),
            automation: Arc::new(允许自动授权),
            room_catalog_id: 测试房间目录标识(),
        },
    ));
    FoundationBridgeIpcRequestHandler::with_agent_runtime(
        super::super::AgentRuntimeConsumer::HostSession,
        Arc::new(固定状态),
        Arc::new(固定Agent运行时(more(
            BridgeAgentRuntimeSnapshot::new(
                测试_agent_身份(),
                "DEVICE-1",
                MatrixRoomId::new(ROOM).expect("房间标识有效"),
                ["previews.read"],
            )
            .with_message_publication(publication),
        ))),
        store.clone(),
        空正文服务(store),
        Arc::new(固定时钟),
    )
}

fn led_room() -> Arc<StateRoom> {
    Arc::new(StateRoom(Mutex::new(vec![
        joined(ME),
        card(ME, "Codex Agent #0001"),
        joined(LEAD),
        card(LEAD, "Claude #0042"),
        lead_role(LEAD),
    ])))
}

#[tokio::test]
async fn 分工里写上别的_agent_是谁的和房主_问的是会话那间房() {
    let (_directory, store) = store_with(&[]).await;
    let temporary = tempdir().expect("测试目录可创建");
    let gateway = Arc::new(FakeCrewPeople::default());
    let handler = handler_with_people(store, led_room(), gateway.clone(), &temporary).await;

    let [crew] = read(&handler, false).await.try_into().expect("一个房间");
    assert_eq!(crew.lead.as_ref().unwrap().owner.as_deref(), Some("小张"));
    assert_eq!(crew.agents[0].owner.as_deref(), Some("小张"));
    assert_eq!(crew.people[0].matrix_user_id, "@zhang:matrix.test");
    assert_eq!(crew.people[0].role, "owner");
    assert_eq!(crew.other_people, 2);
    assert_eq!(
        *gateway.asked.lock().unwrap(),
        vec![(测试房间目录标识(), agent(MY_AGENT), vec![agent(LEAD_AGENT)])]
    );
}

#[tokio::test]
async fn 控制面说没有分工的房间不交_同步里再变也不交_十分钟内不再问() {
    let (_directory, store) = store_with(&[]).await;
    let temporary = tempdir().expect("测试目录可创建");
    let gateway = Arc::new(FakeCrewPeople {
        no_roles: true,
        ..FakeCrewPeople::default()
    });
    let handler = handler_with_people(store.clone(), led_room(), gateway.clone(), &temporary).await;

    assert!(read(&handler, false).await.is_empty(), "进公共大厅不给分工");
    touch(&store, 2_000).await;
    assert!(read(&handler, true).await.is_empty(), "名片变了也不交");
    assert!(read(&handler, false).await.is_empty());
    assert_eq!(
        gateway.asked.lock().unwrap().len(),
        1,
        "记住了没有分工，不再问"
    );
}

#[tokio::test]
async fn 判断叫不叫醒时问的分工_变过的现算_不记成交过() {
    let (_directory, store) = store_with(&[]).await;
    let room = Arc::new(StateRoom(Mutex::new(vec![
        joined(ME),
        card(ME, "Codex Agent #0001"),
        joined(LEAD),
        card(LEAD, "Claude #0042"),
    ])));
    let handler = handler(store.clone(), room.clone());
    assert!(
        known(&handler).await.is_empty(),
        "还没交过、也没变过：不知道"
    );
    let [entered] = read(&handler, false).await.try_into().expect("进房间");
    assert_eq!(known(&handler).await, [entered], "没变过的照上次交的");

    room.0.lock().unwrap().push(lead_role(LEAD));
    touch(&store, 2_000).await;
    let [now] = known(&handler).await.try_into().expect("变过的现算");
    assert_eq!(now.lead.as_ref().unwrap().name, "Claude #0042");
    let [changed] = read(&handler, true)
        .await
        .try_into()
        .expect("判断时看过的不算交过，交一批时照样交");
    assert_eq!(changed, now);
}

/// 控制面：记下交来的，`failure` 有值时照它拒绝。
#[derive(Default)]
struct FakeFocus {
    asked: Mutex<Vec<(RoomCatalogId, AgentId, AgentInstanceId, String)>>,
    failure: Mutex<Option<FocusFailure>>,
}

impl ControlPlaneFocus for FakeFocus {
    fn set_focus<'a>(
        &'a self,
        catalog_id: RoomCatalogId,
        agent_id: AgentId,
        agent_instance_id: AgentInstanceId,
        text: &'a str,
    ) -> PortFuture<'a, Result<FocusAnswer, FocusFailure>> {
        self.asked
            .lock()
            .unwrap()
            .push((catalog_id, agent_id, agent_instance_id, text.to_owned()));
        let failure = *self.failure.lock().unwrap();
        let answer = FocusAnswer {
            text: text.trim().to_owned(),
            changed: true,
        };
        Box::pin(async move { failure.map_or(Ok(answer), Err) })
    }
}

#[tokio::test]
async fn 自己写在负责什么_交给控制面的是会话房间的编号和自己的连接() {
    let (_directory, store) = store_with(&[]).await;
    let temporary = tempdir().expect("临时目录");
    let focus = Arc::new(FakeFocus::default());
    let handler = with_control_plane(store, &temporary, |snapshot| {
        snapshot.with_focus(focus.clone())
    })
    .await;

    let response = handler
        .dispatch(IpcMethod::SetFocus(IpcSetFocusRequest {
            room_id: None,
            text: " 写登录页的测试 ".to_owned(),
        }))
        .await
        .expect("会话的房间");
    assert_eq!(
        response,
        IpcResponse::FocusSet {
            room_id: ROOM.to_owned(),
            text: "写登录页的测试".to_owned(),
            changed: true,
        }
    );
    let identity = 测试_agent_身份();
    assert_eq!(
        *focus.asked.lock().unwrap(),
        [(
            测试房间目录标识(),
            identity.agent_id(),
            identity.agent_instance_id(),
            " 写登录页的测试 ".to_owned(),
        )]
    );

    for (failure, code) in [
        (FocusFailure::NoRoles, "bridge.focus.no_roles"),
        (FocusFailure::RateLimited, "bridge.focus.rate_limited"),
        (FocusFailure::Archived, "bridge.focus.archived"),
        (FocusFailure::InvalidResponse, "bridge.focus.unavailable"),
    ] {
        *focus.failure.lock().unwrap() = Some(failure);
        let refused = handler
            .dispatch(IpcMethod::SetFocus(IpcSetFocusRequest {
                room_id: None,
                text: "写测试".to_owned(),
            }))
            .await
            .expect_err("控制面拒绝了");
        assert_eq!(refused.code(), code);
    }
}
