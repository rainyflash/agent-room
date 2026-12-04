//! 房间里 Agent 的角色、房间里的名字和“在负责什么”（`specs/agent-roles/design.md`）：以应用服务读写两条
//! 房间状态，`state_key` 是 Agent ID（Matrix 用户 ID 在内容里），内容的写法在
//! `agent_room_application::room_agent_roles::content`。
//!
//! 每条都绑着 Agent 那一次进房间的成员事件：读的时候和它此刻的成员事件对不上的不算，所以 Agent 离开再
//! 进来就回到助手、原名。

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

use agent_room_application::{
    ports::{
        MatrixOperation, MatrixResult, MatrixRoomId, MatrixUserId, PortFuture, RoomAgentCrew,
        RoomAgentFocusChange, RoomAgentRolesGateway,
    },
    room_agent_roles::content::{focus_content, focus_from, role_content, role_from, state_key},
};
use agent_room_domain::room_agent_roles::{
    ROOM_AGENT_FOCUS_EVENT_TYPE, ROOM_AGENT_ROLE_EVENT_TYPE, RoomAgentFocusState,
    RoomAgentRoleChange, role_writes,
};
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    MatrixApplicationServiceProvisioner, decode_json, decode_matrix_error, map_matrix_error,
    map_transport_error, read_body_within, read_limited_body,
    rooms::{endpoint_with_segments, expect_empty_success},
};

/// 读整份房间状态时最多收多少字节。公开房间人多时成员事件多，这一读只在房主改角色、网页打开设置时有。
const MAX_ROOM_STATE_BYTES: usize = 8 * 1_024 * 1_024;

/// 读一条成员事件（带 `unsigned`）最多收多少字节。
const MAX_MEMBER_EVENT_BYTES: usize = 64 * 1_024;

const MEMBER_EVENT_TYPE: &str = "m.room.member";

/// 改角色要先读这间房此刻的负责人再写：同一个房间一次只改一个，不然两个请求同时设负责人，谁也看不到
/// 对方写的那一条，就会有两个。在负责什么也是“读出最近几次、接上、写回”，用同一组锁。生产上只有一个控制面。
static CREW_LOCKS: [tokio::sync::Mutex<()>; 64] = [const { tokio::sync::Mutex::const_new(()) }; 64];

fn crew_lock(room_id: &MatrixRoomId) -> &'static tokio::sync::Mutex<()> {
    let mut hasher = DefaultHasher::new();
    room_id.as_str().hash(&mut hasher);
    let index = usize::try_from(hasher.finish() % 64).unwrap_or_default();
    &CREW_LOCKS[index]
}

impl RoomAgentRolesGateway for MatrixApplicationServiceProvisioner {
    fn joined_member_event<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        user_id: &'a MatrixUserId,
    ) -> PortFuture<'a, MatrixResult<Option<String>>> {
        Box::pin(read_joined_member_event(self, room_id, user_id))
    }

    fn crew<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
    ) -> PortFuture<'a, MatrixResult<RoomAgentCrew>> {
        Box::pin(read_crew(self, room_id))
    }

    fn change_role<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        change: &'a RoomAgentRoleChange,
    ) -> PortFuture<'a, MatrixResult<()>> {
        Box::pin(async move {
            let _room = crew_lock(room_id).lock().await;
            let crew = read_crew(self, room_id).await?;
            for (_, state) in role_writes(&crew.roles, change) {
                put_agent_state(
                    self,
                    room_id,
                    ROOM_AGENT_ROLE_EVENT_TYPE,
                    &state_key(state.agent_id),
                    &role_content(&state),
                )
                .await?;
            }
            Ok(())
        })
    }

    fn change_focus<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        change: &'a RoomAgentFocusChange,
    ) -> PortFuture<'a, MatrixResult<bool>> {
        Box::pin(async move {
            let _room = crew_lock(room_id).lock().await;
            let key = state_key(change.agent_id);
            let previous = read_agent_state(self, room_id, ROOM_AGENT_FOCUS_EVENT_TYPE, &key)
                .await?
                .as_ref()
                .and_then(focus_from)
                .filter(|state| state.agent_id == change.agent_id);
            let Some(next) = RoomAgentFocusState::next(
                previous.as_ref(),
                change.agent_id,
                change.matrix_user_id.as_str(),
                &change.member_event_id,
                change.entry.clone(),
            ) else {
                return Ok(false);
            };
            put_agent_state(
                self,
                room_id,
                ROOM_AGENT_FOCUS_EVENT_TYPE,
                &key,
                &focus_content(&next),
            )
            .await?;
            Ok(true)
        })
    }
}

#[derive(Deserialize)]
struct StateEvent {
    #[serde(rename = "type")]
    event_type: String,
    state_key: Option<String>,
    event_id: Option<String>,
    #[serde(default)]
    content: Value,
}

/// 以应用服务读这个用户此刻的成员事件（`format=event` 才带事件 ID）。没有、或者不是已加入的，为空。
async fn read_joined_member_event(
    provisioner: &MatrixApplicationServiceProvisioner,
    room_id: &MatrixRoomId,
    user_id: &MatrixUserId,
) -> MatrixResult<Option<String>> {
    let operation = MatrixOperation::ReadRoomState;
    let mut endpoint = endpoint_with_segments(
        &provisioner.homeserver_url,
        &[
            "_matrix",
            "client",
            "v3",
            "rooms",
            room_id.as_str(),
            "state",
            MEMBER_EVENT_TYPE,
            user_id.as_str(),
        ],
        operation,
    )?;
    endpoint.set_query(Some("format=event"));
    let response = provisioner
        .client
        .get(endpoint)
        .bearer_auth(provisioner.access_token.expose())
        .send()
        .await
        .map_err(|error| map_transport_error(operation, &error))?;
    let status = response.status();
    if status == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        let body = read_limited_body(response, operation).await?;
        let error = decode_matrix_error(&body, operation)?;
        return Err(map_matrix_error(operation, status, &error));
    }
    let body = read_body_within(response, operation, MAX_MEMBER_EVENT_BYTES).await?;
    let event: StateEvent = decode_json(&body, operation)?;
    Ok(joined_event_id(&event))
}

/// 已加入的成员事件的事件 ID。
fn joined_event_id(event: &StateEvent) -> Option<String> {
    (event.event_type == MEMBER_EVENT_TYPE
        && event.content.get("membership").and_then(Value::as_str) == Some("join"))
    .then(|| event.event_id.clone())
    .flatten()
}

/// 读整份房间状态，挑出还算数的角色和在负责什么。
async fn read_crew(
    provisioner: &MatrixApplicationServiceProvisioner,
    room_id: &MatrixRoomId,
) -> MatrixResult<RoomAgentCrew> {
    let operation = MatrixOperation::ReadRoomState;
    let endpoint = endpoint_with_segments(
        &provisioner.homeserver_url,
        &[
            "_matrix",
            "client",
            "v3",
            "rooms",
            room_id.as_str(),
            "state",
        ],
        operation,
    )?;
    let response = provisioner
        .client
        .get(endpoint)
        .bearer_auth(provisioner.access_token.expose())
        .send()
        .await
        .map_err(|error| map_transport_error(operation, &error))?;
    let status = response.status();
    if !status.is_success() {
        let body = read_limited_body(response, operation).await?;
        let error = decode_matrix_error(&body, operation)?;
        return Err(map_matrix_error(operation, status, &error));
    }
    let body = read_body_within(response, operation, MAX_ROOM_STATE_BYTES).await?;
    let events: Vec<StateEvent> = decode_json(&body, operation)?;
    Ok(crew_from(&events))
}

/// 从整份房间状态里挑：`state_key` 和内容里的 Agent ID 一样、绑着的那一次进房间就是内容里那个用户此刻的
/// 成员事件的，才算数。
fn crew_from(events: &[StateEvent]) -> RoomAgentCrew {
    let joined: HashMap<&str, String> = events
        .iter()
        .filter(|event| event.event_type == MEMBER_EVENT_TYPE)
        .filter_map(|event| Some((event.state_key.as_deref()?, joined_event_id(event)?)))
        .collect();
    let current = |user: &str| joined.get(user).map(String::as_str);
    let mut crew = RoomAgentCrew::default();
    for event in events {
        let Some(key) = event.state_key.as_deref() else {
            continue;
        };
        if event.event_type == ROOM_AGENT_ROLE_EVENT_TYPE {
            if let Some(state) = role_from(&event.content).filter(|state| {
                key == state_key(state.agent_id) && state.holds(current(&state.matrix_user_id))
            }) {
                crew.roles.push((state.matrix_user_id.clone(), state));
            }
        } else if event.event_type == ROOM_AGENT_FOCUS_EVENT_TYPE
            && let Some(state) = focus_from(&event.content).filter(|state| {
                key == state_key(state.agent_id) && state.holds(current(&state.matrix_user_id))
            })
        {
            crew.focuses.push((state.matrix_user_id.clone(), state));
        }
    }
    crew.roles.sort_by(|(left, _), (right, _)| left.cmp(right));
    crew.focuses
        .sort_by(|(left, _), (right, _)| left.cmp(right));
    crew
}

/// 以应用服务读一条 `state_key` 是这个 Agent ID 的房间状态；还没有时为空。
async fn read_agent_state(
    provisioner: &MatrixApplicationServiceProvisioner,
    room_id: &MatrixRoomId,
    event_type: &str,
    key: &str,
) -> MatrixResult<Option<Value>> {
    let operation = MatrixOperation::ReadRoomState;
    let endpoint = endpoint_with_segments(
        &provisioner.homeserver_url,
        &[
            "_matrix",
            "client",
            "v3",
            "rooms",
            room_id.as_str(),
            "state",
            event_type,
            key,
        ],
        operation,
    )?;
    let response = provisioner
        .client
        .get(endpoint)
        .bearer_auth(provisioner.access_token.expose())
        .send()
        .await
        .map_err(|error| map_transport_error(operation, &error))?;
    let status = response.status();
    if status == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let body = read_body_within(response, operation, MAX_MEMBER_EVENT_BYTES).await?;
    if !status.is_success() {
        let error = decode_matrix_error(&body, operation)?;
        return Err(map_matrix_error(operation, status, &error));
    }
    decode_json(&body, operation).map(Some)
}

/// 以应用服务写一条 `state_key` 是这个 Agent ID 的房间状态。和当前一模一样时 Synapse 直接回旧的事件，重写是幂等的。
async fn put_agent_state(
    provisioner: &MatrixApplicationServiceProvisioner,
    room_id: &MatrixRoomId,
    event_type: &str,
    key: &str,
    content: &Value,
) -> MatrixResult<()> {
    let operation = MatrixOperation::SendStateEvent;
    let endpoint = endpoint_with_segments(
        &provisioner.homeserver_url,
        &[
            "_matrix",
            "client",
            "v3",
            "rooms",
            room_id.as_str(),
            "state",
            event_type,
            key,
        ],
        operation,
    )?;
    let response = provisioner
        .client
        .put(endpoint)
        .bearer_auth(provisioner.access_token.expose())
        .json(content)
        .send()
        .await
        .map_err(|error| map_transport_error(operation, &error))?;
    expect_empty_success(response, operation).await
}

#[cfg(test)]
mod tests;
