//! 两条房间状态的内容怎么写、怎么读（`packages/protocol/schema/v1/agent-room.schema.json` 的
//! `RoomAgentRoleState`、`RoomAgentFocusState`）。控制面写、Bridge 和网关读都用这一份，别各写各的。
//!
//! 读不懂的整条不算（类型不对、缺字段、太长）；角色认不出的当助手。`state_key` 是 Agent ID（[`state_key`]），
//! Agent 的 Matrix 用户 ID 在内容里：以 `@` 开头的 `state_key` 只有那个用户自己写得了。

use agent_room_domain::{
    ids::AgentId,
    room_agent_roles::{
        AgentFocusText, AgentRoomName, MAX_RECENT_FOCUS, ROOM_AGENT_FOCUS_EVENT_TYPE,
        ROOM_AGENT_ROLE_EVENT_TYPE, RoomAgentFocusEntry, RoomAgentFocusState, RoomAgentRole,
        RoomAgentRoleState,
    },
    time::UtcMillis,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// 角色那一条写成房间状态的内容。没起名字时不带 `name`。
#[must_use]
pub fn role_content(state: &RoomAgentRoleState) -> Value {
    let mut content = json!({
        "schemaVersion": "1.0",
        "eventType": ROOM_AGENT_ROLE_EVENT_TYPE,
        "agentId": state.agent_id.to_string(),
        "matrixUserId": state.matrix_user_id,
        "memberEventId": state.member_event_id,
        "role": state.role.as_str(),
        "updatedBy": state.updated_by,
        "updatedAtUnixMs": state.updated_at.value(),
    });
    if let Some(name) = &state.name {
        content["name"] = Value::from(name.as_str());
    }
    content
}

/// 读角色那一条。
#[must_use]
pub fn role_from(content: &Value) -> Option<RoomAgentRoleState> {
    let object = content.as_object()?;
    if object.get("eventType").and_then(Value::as_str) != Some(ROOM_AGENT_ROLE_EVENT_TYPE) {
        return None;
    }
    let name = match object.get("name") {
        None | Some(Value::Null) => None,
        Some(value) => Some(AgentRoomName::parse(value.as_str()?).ok()??),
    };
    Some(RoomAgentRoleState {
        agent_id: agent_id(object)?,
        matrix_user_id: matrix_user(object, "matrixUserId")?,
        member_event_id: member_event_id(object)?,
        role: RoomAgentRole::from_stored(object.get("role")?.as_str()?),
        name,
        updated_by: matrix_user(object, "updatedBy")?,
        updated_at: unix_ms(object)?,
    })
}

/// 在负责什么那一条写成房间状态的内容。
#[must_use]
pub fn focus_content(state: &RoomAgentFocusState) -> Value {
    let mut content = entry_content(&state.current);
    content["schemaVersion"] = Value::from("1.0");
    content["eventType"] = Value::from(ROOM_AGENT_FOCUS_EVENT_TYPE);
    content["agentId"] = Value::from(state.agent_id.to_string());
    content["matrixUserId"] = Value::from(state.matrix_user_id.as_str());
    content["memberEventId"] = Value::from(state.member_event_id.as_str());
    content["recent"] = Value::Array(state.recent.iter().map(entry_content).collect());
    content
}

/// 读在负责什么那一条。最近几次里读不懂的那几条跳过，不让整条作废。
#[must_use]
pub fn focus_from(content: &Value) -> Option<RoomAgentFocusState> {
    let object = content.as_object()?;
    if object.get("eventType").and_then(Value::as_str) != Some(ROOM_AGENT_FOCUS_EVENT_TYPE) {
        return None;
    }
    let recent = match object.get("recent") {
        None => Vec::new(),
        Some(value) => value
            .as_array()?
            .iter()
            .filter_map(|entry| entry.as_object().and_then(entry_from))
            .take(MAX_RECENT_FOCUS)
            .collect(),
    };
    Some(RoomAgentFocusState {
        agent_id: agent_id(object)?,
        matrix_user_id: matrix_user(object, "matrixUserId")?,
        member_event_id: member_event_id(object)?,
        current: entry_from(object)?,
        recent,
    })
}

/// 两条状态的 `state_key`：Agent ID。读的一边也要核对它和内容里的 `agentId` 一样。
#[must_use]
pub fn state_key(agent_id: AgentId) -> String {
    agent_id.to_string()
}

fn entry_content(entry: &RoomAgentFocusEntry) -> Value {
    json!({
        "text": entry.text.as_str(),
        "updatedBy": entry.updated_by,
        "updatedAtUnixMs": entry.updated_at.value(),
    })
}

fn entry_from(object: &Map<String, Value>) -> Option<RoomAgentFocusEntry> {
    Some(RoomAgentFocusEntry {
        text: AgentFocusText::parse(object.get("text")?.as_str()?).ok()?,
        updated_by: matrix_user(object, "updatedBy")?,
        updated_at: unix_ms(object)?,
    })
}

fn agent_id(object: &Map<String, Value>) -> Option<AgentId> {
    Uuid::parse_str(object.get("agentId")?.as_str()?)
        .ok()
        .map(AgentId::from_uuid)
}

fn member_event_id(object: &Map<String, Value>) -> Option<String> {
    let value = object.get("memberEventId")?.as_str()?;
    (value.starts_with('$') && value.len() <= 255).then(|| value.to_owned())
}

fn matrix_user(object: &Map<String, Value>, field: &str) -> Option<String> {
    let value = object.get(field)?.as_str()?;
    (value.starts_with('@') && value.contains(':') && value.len() <= 255).then(|| value.to_owned())
}

fn unix_ms(object: &Map<String, Value>) -> Option<UtcMillis> {
    UtcMillis::new(object.get("updatedAtUnixMs")?.as_i64()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent() -> AgentId {
        AgentId::from_uuid(Uuid::parse_str("0198b601-77a1-7bb8-83eb-a8fe68c97e50").unwrap())
    }

    fn entry(text: &str, at: i64) -> RoomAgentFocusEntry {
        RoomAgentFocusEntry {
            text: AgentFocusText::parse(text).unwrap(),
            updated_by: "@agent:example.test".to_owned(),
            updated_at: UtcMillis::new(at).unwrap(),
        }
    }

    #[test]
    fn 角色写出去再读回来一样_没名字时不带name() {
        let state = RoomAgentRoleState {
            agent_id: agent(),
            matrix_user_id: "@coder:example.test".to_owned(),
            member_event_id: "$join".to_owned(),
            role: RoomAgentRole::Lead,
            name: AgentRoomName::parse("前端").unwrap(),
            updated_by: "@owner:example.test".to_owned(),
            updated_at: UtcMillis::new(1_764_720_000_000).unwrap(),
        };
        assert_eq!(role_from(&role_content(&state)), Some(state.clone()));
        let nameless = RoomAgentRoleState {
            name: None,
            ..state
        };
        let content = role_content(&nameless);
        assert!(content.get("name").is_none());
        assert_eq!(role_from(&content), Some(nameless));
    }

    #[test]
    fn 认不出的角色当助手_别的类型和坏字段整条不算() {
        let mut content = json!({
            "schemaVersion": "1.0",
            "eventType": ROOM_AGENT_ROLE_EVENT_TYPE,
            "agentId": agent().to_string(),
            "matrixUserId": "@coder:example.test",
            "memberEventId": "$join",
            "role": "observer",
            "updatedBy": "@owner:example.test",
            "updatedAtUnixMs": 1,
        });
        assert_eq!(role_from(&content).unwrap().role, RoomAgentRole::Assistant);
        content["name"] = Value::from("前\n端");
        assert!(role_from(&content).is_none());
        content["name"] = Value::Null;
        content["eventType"] = Value::from(ROOM_AGENT_FOCUS_EVENT_TYPE);
        assert!(role_from(&content).is_none());
        assert!(role_from(&json!({})).is_none());
    }

    #[test]
    fn 在负责什么写出去再读回来一样_最近几次里坏的跳过() {
        let state = RoomAgentFocusState {
            agent_id: agent(),
            matrix_user_id: "@coder:example.test".to_owned(),
            member_event_id: "$join".to_owned(),
            current: entry("写登录页的测试", 3),
            recent: vec![entry("看日志", 2), entry("", 1)],
        };
        let mut content = focus_content(&state);
        assert_eq!(focus_from(&content), Some(state.clone()));
        content["recent"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "text": 5 }));
        assert_eq!(focus_from(&content), Some(state));
    }
}
