//! 从一间房的整份房间状态里挑出此刻的分工（`specs/agent-roles/design.md`“Agent 怎么知道”）：哪些 Agent 在
//! 房间里、叫什么，各自的角色、房间里的名字、在负责什么。控制面（以应用服务读）、本机 Bridge 和网络 Agent
//! 网关（以 Agent 自己读）都用这一份，别各写各的。
//!
//! - 房间里的 Agent：此刻已加入、房间里有它自己写的名片（`agent.status.v1`，发送者就是名片上的 Agent）的；
//! - 角色和在负责什么：`state_key` 和内容里的 `agentId` 一样、绑着的那一次进房间（`memberEventId`）就是内容里
//!   那个用户（`matrixUserId`）此刻的成员事件的才算。两条状态只有应用服务写得进（房间的 `state_default`），所以
//!   不另外核对发送者。

use std::collections::HashMap;

use agent_room_domain::{
    ids::AgentId,
    room_agent_roles::{ROOM_AGENT_FOCUS_EVENT_TYPE, ROOM_AGENT_ROLE_EVENT_TYPE},
};
use serde_json::Value;
use uuid::Uuid;

use super::content::{focus_from, role_from, state_key};
use crate::ports::{RoomAgentCrew, RoomCrewAgent};

/// Agent 的名片：进房间、改名时写一次。
pub const AGENT_CARD_EVENT_TYPE: &str = "io.github.rainyflash.agentroom.agent.status.v1";

const MEMBER_EVENT_TYPE: &str = "m.room.member";

/// 名片上的名字最多几个字，和协议一样。
const MAX_CARD_NAME_CHARACTERS: usize = 80;

/// 房间状态里的一条（`GET /rooms/{房间}/state` 回的那种）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomStateEvent {
    pub event_type: String,
    pub state_key: Option<String>,
    pub event_id: Option<String>,
    pub sender: Option<String>,
    pub content: Value,
}

/// 读一份房间状态，挑出还算数的分工。
#[must_use]
pub fn crew_from_state(events: &[RoomStateEvent]) -> RoomAgentCrew {
    let joined: HashMap<&str, &str> = events
        .iter()
        .filter_map(|event| Some((event.state_key.as_deref()?, joined_event_id(event)?)))
        .collect();
    let current = |user: &str| joined.get(user).copied();
    let mut crew = RoomAgentCrew::default();
    for event in events {
        let Some(key) = event.state_key.as_deref() else {
            continue;
        };
        match event.event_type.as_str() {
            ROOM_AGENT_ROLE_EVENT_TYPE => {
                if let Some(state) = role_from(&event.content).filter(|state| {
                    key == state_key(state.agent_id) && state.holds(current(&state.matrix_user_id))
                }) {
                    crew.roles.push((state.matrix_user_id.clone(), state));
                }
            }
            ROOM_AGENT_FOCUS_EVENT_TYPE => {
                if let Some(state) = focus_from(&event.content).filter(|state| {
                    key == state_key(state.agent_id) && state.holds(current(&state.matrix_user_id))
                }) {
                    crew.focuses.push((state.matrix_user_id.clone(), state));
                }
            }
            AGENT_CARD_EVENT_TYPE => {
                if let Some(agent) = card_agent(event).filter(|agent| {
                    joined.contains_key(agent.matrix_user_id.as_str())
                        && !crew
                            .agents
                            .iter()
                            .any(|known| known.matrix_user_id == agent.matrix_user_id)
                }) {
                    crew.agents.push(agent);
                }
            }
            _ => {}
        }
    }
    crew.roles.sort_by(|(left, _), (right, _)| left.cmp(right));
    crew.focuses
        .sort_by(|(left, _), (right, _)| left.cmp(right));
    crew.agents
        .sort_by(|left, right| left.matrix_user_id.cmp(&right.matrix_user_id));
    crew
}

/// 已加入的成员事件的事件 ID。
fn joined_event_id(event: &RoomStateEvent) -> Option<&str> {
    (event.event_type == MEMBER_EVENT_TYPE
        && event.content.get("membership").and_then(Value::as_str) == Some("join"))
    .then_some(event.event_id.as_deref())
    .flatten()
}

/// 名片上的 Agent：发送者就是名片上写的那个 Agent 才算，名字只要一行、不太长。签名由读名片的那一边
/// 另外验；这里只要名字，冒充不了别人：别人写不出发送者是这个 Agent 的状态。
fn card_agent(event: &RoomStateEvent) -> Option<RoomCrewAgent> {
    let agent = event.content.get("actor")?.get("agent")?;
    let matrix_user_id = agent.get("matrixUserId")?.as_str()?;
    if event.sender.as_deref() != Some(matrix_user_id) {
        return None;
    }
    let display_name = agent.get("displayName")?.as_str()?.trim();
    if display_name.is_empty()
        || display_name.chars().count() > MAX_CARD_NAME_CHARACTERS
        || display_name.chars().any(char::is_control)
    {
        return None;
    }
    let agent_id = Uuid::parse_str(agent.get("agentId")?.as_str()?)
        .ok()
        .map(AgentId::from_uuid)?;
    Some(RoomCrewAgent {
        matrix_user_id: matrix_user_id.to_owned(),
        agent_id,
        display_name: display_name.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const AGENT: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e50";

    fn state(event_type: &str, key: &str, sender: &str, content: Value) -> RoomStateEvent {
        RoomStateEvent {
            event_type: event_type.to_owned(),
            state_key: Some(key.to_owned()),
            event_id: Some(format!("$event-{key}-{event_type}")),
            sender: Some(sender.to_owned()),
            content,
        }
    }

    fn member(user: &str, membership: &str, event_id: &str) -> RoomStateEvent {
        RoomStateEvent {
            event_id: Some(event_id.to_owned()),
            ..state(
                MEMBER_EVENT_TYPE,
                user,
                user,
                json!({ "membership": membership }),
            )
        }
    }

    fn card(user: &str, sender: &str, name: &str) -> RoomStateEvent {
        state(
            AGENT_CARD_EVENT_TYPE,
            "01945c1e-7b5a-7c7f-8a28-2de53f56a9a4",
            sender,
            json!({ "actor": { "agent": {
                "agentId": AGENT, "displayName": name, "matrixUserId": user,
            }}}),
        )
    }

    const OTHER_AGENT: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e51";

    fn role(key: &str, agent: &str, user: &str, member_event_id: &str) -> RoomStateEvent {
        state(
            ROOM_AGENT_ROLE_EVENT_TYPE,
            key,
            "@appservice:matrix.test",
            json!({
                "schemaVersion": "1.0",
                "eventType": ROOM_AGENT_ROLE_EVENT_TYPE,
                "agentId": agent,
                "matrixUserId": user,
                "memberEventId": member_event_id,
                "role": "lead",
                "updatedBy": "@owner:matrix.test",
                "updatedAtUnixMs": 1,
            }),
        )
    }

    #[test]
    fn 已加入_有自己写的名片才算房间里的_agent() {
        let crew = crew_from_state(&[
            member("@coder:matrix.test", "join", "$join-coder"),
            card("@coder:matrix.test", "@coder:matrix.test", "Codex #2316"),
            card("@coder:matrix.test", "@coder:matrix.test", "Codex #2316"),
            member("@gone:matrix.test", "leave", "$leave-gone"),
            card("@gone:matrix.test", "@gone:matrix.test", "Gone #0001"),
            member("@fake:matrix.test", "join", "$join-fake"),
            card("@coder:matrix.test", "@fake:matrix.test", "冒充的"),
            member("@human:matrix.test", "join", "$join-human"),
        ]);
        assert_eq!(crew.agents.len(), 1);
        assert_eq!(crew.agents[0].display_name, "Codex #2316");
        assert_eq!(crew.agents[0].matrix_user_id, "@coder:matrix.test");
    }

    #[test]
    fn 角色绑着此刻的成员事件才算() {
        let crew = crew_from_state(&[
            member("@coder:matrix.test", "join", "$join-coder"),
            role(AGENT, AGENT, "@coder:matrix.test", "$join-coder"),
            member("@old:matrix.test", "join", "$join-old-again"),
            role(OTHER_AGENT, OTHER_AGENT, "@old:matrix.test", "$join-old"),
        ]);
        assert_eq!(crew.roles.len(), 1);
        assert_eq!(crew.roles[0].0, "@coder:matrix.test");
    }

    #[test]
    fn 状态键和内容里的_agent_对不上的不算() {
        let crew = crew_from_state(&[
            member("@coder:matrix.test", "join", "$join-coder"),
            role(OTHER_AGENT, AGENT, "@coder:matrix.test", "$join-coder"),
            role(
                "@coder:matrix.test",
                AGENT,
                "@coder:matrix.test",
                "$join-coder",
            ),
        ]);
        assert!(crew.roles.is_empty());
    }
}
