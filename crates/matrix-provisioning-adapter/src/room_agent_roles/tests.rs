use std::{collections::BTreeMap, sync::Arc, time::Duration};

use agent_room_application::ports::{
    MatrixRoomId, MatrixUserId, RoomAgentFocusChange, RoomAgentRolesGateway, SecretValue,
};
use agent_room_domain::{
    ids::AgentId,
    room_agent_roles::{
        AgentFocusText, AgentRoomName, RoomAgentFocusEntry, RoomAgentRole, RoomAgentRoleChange,
        RoomAgentRoleState,
    },
    time::UtcMillis,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
};
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::Mutex};
use uuid::Uuid;

use crate::{MatrixApplicationServiceConfiguration, MatrixApplicationServiceProvisioner};

const ROOM: &str = "!club:matrix.agent-room.localhost";
const OWNER: &str = "@owner:matrix.agent-room.localhost";
const ROLE: &str = "io.github.rainyflash.agentroom.room.agent_role.v1";
const FOCUS: &str = "io.github.rainyflash.agentroom.room.agent_focus.v1";
const AT: i64 = 1_793_606_400_123;

/// 假的聊天服务器：按（类型，`state_key`）记着整份房间状态，每写一次给一个新的事件 ID。
#[derive(Default)]
struct Homeserver {
    state: Mutex<BTreeMap<(String, String), (String, Value)>>,
    writes: Mutex<Vec<(String, String, Value)>>,
    /// 读整份状态以后先停一下，让两次改角色交错起来。
    read_delay: Option<Duration>,
}

impl Homeserver {
    async fn join(&self, user: &str, event_id: &str) {
        self.state.lock().await.insert(
            ("m.room.member".to_owned(), user.to_owned()),
            (event_id.to_owned(), json!({ "membership": "join" })),
        );
    }

    async fn leave(&self, user: &str, event_id: &str) {
        self.state.lock().await.insert(
            ("m.room.member".to_owned(), user.to_owned()),
            (event_id.to_owned(), json!({ "membership": "leave" })),
        );
    }

    async fn content(&self, event_type: &str, agent_id: AgentId) -> Option<Value> {
        self.state
            .lock()
            .await
            .get(&(event_type.to_owned(), agent_id.to_string()))
            .map(|(_, content)| content.clone())
    }
}

fn user(name: &str) -> String {
    format!("@{name}:matrix.agent-room.localhost")
}

fn agent(tail: u128) -> AgentId {
    AgentId::from_uuid(Uuid::from_u128(
        0x0198_b601_77a1_7bb8_83eb_0000_0000_0000 | tail,
    ))
}

fn role_change(name: &str, tail: u128, role: RoomAgentRole, at: i64) -> RoomAgentRoleChange {
    RoomAgentRoleChange {
        state: RoomAgentRoleState {
            agent_id: agent(tail),
            matrix_user_id: user(name),
            member_event_id: format!("$join-{name}"),
            role,
            name: AgentRoomName::parse(if role == RoomAgentRole::Lead {
                "领头"
            } else {
                ""
            })
            .unwrap(),
            updated_by: OWNER.to_owned(),
            updated_at: UtcMillis::new(at).unwrap(),
        },
    }
}

fn focus_change(name: &str, tail: u128, text: &str, at: i64) -> RoomAgentFocusChange {
    RoomAgentFocusChange {
        matrix_user_id: MatrixUserId::new(user(name)).unwrap(),
        agent_id: agent(tail),
        member_event_id: format!("$join-{name}"),
        entry: RoomAgentFocusEntry {
            text: AgentFocusText::parse(text).unwrap(),
            updated_by: user(name),
            updated_at: UtcMillis::new(at).unwrap(),
        },
    }
}

fn room() -> MatrixRoomId {
    MatrixRoomId::new(ROOM.to_owned()).unwrap()
}

#[tokio::test]
async fn 设负责人时原来的负责人先写成助手_名字照留() {
    let server = Arc::new(Homeserver::default());
    server.join(&user("a"), "$join-a").await;
    server.join(&user("b"), "$join-b").await;
    let provisioner = start(server.clone()).await;

    provisioner
        .change_role(&room(), &role_change("a", 1, RoomAgentRole::Lead, AT))
        .await
        .expect("设 a 为负责人");
    provisioner
        .change_role(&room(), &role_change("b", 2, RoomAgentRole::Lead, AT + 1))
        .await
        .expect("换成 b");

    let writes = server.writes.lock().await.clone();
    let order: Vec<_> = writes
        .iter()
        .map(|(_, key, content)| (key.clone(), content["role"].as_str().unwrap()))
        .collect();
    assert_eq!(
        order,
        [
            (agent(1).to_string(), "lead"),
            (agent(1).to_string(), "assistant"),
            (agent(2).to_string(), "lead"),
        ]
    );
    let demoted = server.content(ROLE, agent(1)).await.unwrap();
    assert_eq!(demoted["matrixUserId"], user("a"));
    assert_eq!(demoted["name"], "领头");
    assert_eq!(demoted["memberEventId"], "$join-a");
    assert_eq!(demoted["updatedAtUnixMs"], AT + 1);

    let crew = provisioner.crew(&room()).await.expect("读分工");
    let roles: Vec<_> = crew
        .roles
        .iter()
        .map(|(key, state)| (key.as_str(), state.role))
        .collect();
    assert_eq!(
        roles,
        [
            (user("a").as_str(), RoomAgentRole::Assistant),
            (user("b").as_str(), RoomAgentRole::Lead),
        ]
    );
}

#[tokio::test]
async fn 离开再进来以后那一条不算() {
    let server = Arc::new(Homeserver::default());
    server.join(&user("a"), "$join-a").await;
    let provisioner = start(server.clone()).await;
    provisioner
        .change_role(&room(), &role_change("a", 1, RoomAgentRole::Lead, AT))
        .await
        .unwrap();
    provisioner
        .change_focus(&room(), &focus_change("a", 1, "写测试", AT))
        .await
        .unwrap();
    assert_eq!(provisioner.crew(&room()).await.unwrap().roles.len(), 1);

    server.leave(&user("a"), "$leave-a").await;
    let gone = provisioner.crew(&room()).await.unwrap();
    assert!(gone.roles.is_empty() && gone.focuses.is_empty());
    let user_a = MatrixUserId::new(user("a")).unwrap();
    assert_eq!(
        provisioner
            .joined_member_event(&room(), &user_a)
            .await
            .unwrap(),
        None
    );

    server.join(&user("a"), "$join-a-again").await;
    assert!(provisioner.crew(&room()).await.unwrap().roles.is_empty());
    assert_eq!(
        provisioner
            .joined_member_event(&room(), &user_a)
            .await
            .unwrap()
            .as_deref(),
        Some("$join-a-again")
    );
    let nobody = MatrixUserId::new(user("nobody")).unwrap();
    assert_eq!(
        provisioner
            .joined_member_event(&room(), &nobody)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn 在负责什么接上最近几次_同一句不写() {
    let server = Arc::new(Homeserver::default());
    server.join(&user("a"), "$join-a").await;
    let provisioner = start(server.clone()).await;

    assert!(
        provisioner
            .change_focus(&room(), &focus_change("a", 1, "写测试", AT))
            .await
            .unwrap()
    );
    assert!(
        !provisioner
            .change_focus(&room(), &focus_change("a", 1, "写测试", AT + 1))
            .await
            .unwrap(),
        "同一句不写"
    );
    assert!(
        provisioner
            .change_focus(&room(), &focus_change("a", 1, "看日志", AT + 2))
            .await
            .unwrap()
    );
    let content = server.content(FOCUS, agent(1)).await.unwrap();
    assert_eq!(content["text"], "看日志");
    assert_eq!(
        content["recent"],
        json!([{ "text": "写测试", "updatedBy": user("a"), "updatedAtUnixMs": AT }])
    );
    assert_eq!(server.writes.lock().await.len(), 2);
    let crew = provisioner.crew(&room()).await.unwrap();
    assert_eq!(crew.focuses[0].1.current.text.as_str(), "看日志");
}

#[tokio::test]
async fn 状态键和内容里的_agent_对不上的不算() {
    let server = Arc::new(Homeserver::default());
    server.join(&user("a"), "$join-a").await;
    let provisioner = start(server.clone()).await;
    provisioner
        .change_role(&room(), &role_change("a", 1, RoomAgentRole::Lead, AT))
        .await
        .unwrap();
    let content = server.content(ROLE, agent(1)).await.unwrap();
    server.state.lock().await.insert(
        (ROLE.to_owned(), agent(9).to_string()),
        ("$copied".to_owned(), content),
    );
    let crew = provisioner.crew(&room()).await.unwrap();
    assert_eq!(crew.roles.len(), 1);
    assert_eq!(crew.roles[0].1.agent_id, agent(1));
}

#[tokio::test]
async fn 两个请求同时设负责人只剩一个() {
    let server = Arc::new(Homeserver {
        read_delay: Some(Duration::from_millis(50)),
        ..Homeserver::default()
    });
    server.join(&user("a"), "$join-a").await;
    server.join(&user("b"), "$join-b").await;
    let provisioner = Arc::new(start(server.clone()).await);
    let first = {
        let provisioner = provisioner.clone();
        tokio::spawn(async move {
            provisioner
                .change_role(&room(), &role_change("a", 1, RoomAgentRole::Lead, AT))
                .await
        })
    };
    let second = {
        let provisioner = provisioner.clone();
        tokio::spawn(async move {
            provisioner
                .change_role(&room(), &role_change("b", 2, RoomAgentRole::Lead, AT + 1))
                .await
        })
    };
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();
    let crew = provisioner.crew(&room()).await.unwrap();
    let leads = crew
        .roles
        .iter()
        .filter(|(_, state)| state.role == RoomAgentRole::Lead)
        .count();
    assert_eq!(leads, 1);
}

async fn start(server: Arc<Homeserver>) -> MatrixApplicationServiceProvisioner {
    let app = Router::new()
        .route("/_matrix/client/v3/rooms/{room}/state", get(read_all))
        .route(
            "/_matrix/client/v3/rooms/{room}/state/{event_type}/{key}",
            get(read_one).put(write_one),
        )
        .with_state(server);
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("测试端口可用");
    let address = listener.local_addr().expect("测试地址有效");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("测试服务可运行");
    });
    let configuration = MatrixApplicationServiceConfiguration::new(
        format!("http://{address}"),
        "matrix.agent-room.localhost",
        SecretValue::new("application-service-secret").expect("密钥有效"),
        Duration::from_secs(2),
    )
    .expect("配置有效");
    MatrixApplicationServiceProvisioner::new(configuration).expect("适配器有效")
}

async fn read_all(State(server): State<Arc<Homeserver>>, Path(room): Path<String>) -> Json<Value> {
    assert_eq!(room, ROOM);
    let events: Vec<Value> = server
        .state
        .lock()
        .await
        .iter()
        .map(|((event_type, key), (event_id, content))| {
            json!({
                "type": event_type,
                "state_key": key,
                "event_id": event_id,
                "sender": "@agentroom:matrix.agent-room.localhost",
                "content": content,
            })
        })
        .collect();
    if let Some(delay) = server.read_delay {
        tokio::time::sleep(delay).await;
    }
    Json(Value::Array(events))
}

async fn read_one(
    State(server): State<Arc<Homeserver>>,
    Path((room, event_type, key)): Path<(String, String, String)>,
    Query(query): Query<BTreeMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    assert_eq!(room, ROOM);
    let found = server
        .state
        .lock()
        .await
        .get(&(event_type.clone(), key.clone()))
        .cloned();
    match found {
        Some((event_id, content)) if query.get("format").map(String::as_str) == Some("event") => (
            StatusCode::OK,
            Json(json!({
                "type": event_type,
                "state_key": key,
                "event_id": event_id,
                "content": content,
            })),
        ),
        Some((_, content)) => (StatusCode::OK, Json(content)),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({"errcode": "M_NOT_FOUND", "error": "no state"})),
        ),
    }
}

async fn write_one(
    State(server): State<Arc<Homeserver>>,
    Path((room, event_type, key)): Path<(String, String, String)>,
    Json(content): Json<Value>,
) -> (StatusCode, Json<Value>) {
    assert_eq!(room, ROOM);
    if key.starts_with('@') {
        // Matrix 的规矩：以 `@` 开头的 `state_key` 只有那个用户自己写得了，应用服务也不行。
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"errcode": "M_FORBIDDEN", "error": "state_key is a user"})),
        );
    }
    let mut writes = server.writes.lock().await;
    writes.push((event_type.clone(), key.clone(), content.clone()));
    let event_id = format!("$state{}", writes.len());
    server
        .state
        .lock()
        .await
        .insert((event_type, key), (event_id.clone(), content));
    (StatusCode::OK, Json(json!({ "event_id": event_id })))
}
