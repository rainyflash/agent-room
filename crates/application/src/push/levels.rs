//! 每个房间推什么（`specs/ios-app/push.md`“每个房间推什么”）：一个人给一间房设的档存成他账户上的
//! Matrix 推送规则，规则 ID 就是房间号——不推送是 `override` 规则（只认这间房、`actions` 没有
//! `notify`），只推 @ 我、有消息就推是 `room` 规则（`actions` 有没有 `notify`）。没设过的按房间种类取
//! 默认：私聊有消息就推，别的只推 @ 我。
//!
//! 读的时候认得宽：认不出的规则、关着的（`enabled: false`）一律当没有，整份读不出来当什么都没设过。

use std::collections::HashMap;

use agent_room_domain::push::PushRoomLevel;
use serde_json::Value;

use crate::ports::PushRoomKind;

/// 这间房没设过时的档：私聊里 Agent 说的每一句本来就是对你说的，有消息就推；别的房间只推 @ 我。
pub const fn default_level(kind: &PushRoomKind) -> PushRoomLevel {
    match kind {
        PushRoomKind::Direct { .. } => PushRoomLevel::All,
        PushRoomKind::Room | PushRoomKind::Lobby => PushRoomLevel::Mentions,
    }
}

/// 一个人设过档的房间（按 Matrix 房间 ID）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomPushRules {
    levels: HashMap<String, PushRoomLevel>,
}

impl RoomPushRules {
    pub fn empty() -> Self {
        Self::default()
    }

    /// 从 `GET /_matrix/client/v3/pushrules/` 的回答读（`{ "global": { "override": [...], "room": [...] } }`）。
    /// `override` 那条在 Synapse 里排在 `room` 前面，两条都有时照它。
    pub fn parse(ruleset: Option<&Value>) -> Self {
        let mut levels = HashMap::new();
        let Some(global) = ruleset.and_then(|ruleset| ruleset.get("global")) else {
            return Self { levels };
        };
        for rule in rules_of(global, "room") {
            if let Some(room) = room_rule_id(rule) {
                let level = if notifies(rule) {
                    PushRoomLevel::All
                } else {
                    PushRoomLevel::Mentions
                };
                levels.insert(room.to_owned(), level);
            }
        }
        for rule in rules_of(global, "override") {
            if let Some(room) = room_rule_id(rule)
                && !notifies(rule)
                && only_matches_room(rule, room)
            {
                levels.insert(room.to_owned(), PushRoomLevel::Off);
            }
        }
        Self { levels }
    }

    /// 这个人给这间房设过的档；没设过回 `None`。
    pub fn explicit(&self, matrix_room_id: &str) -> Option<PushRoomLevel> {
        self.levels.get(matrix_room_id).copied()
    }

    /// 这间房此刻生效的档：设过的，没设过就是默认。
    pub fn level(&self, matrix_room_id: &str, kind: &PushRoomKind) -> PushRoomLevel {
        self.explicit(matrix_room_id)
            .unwrap_or_else(|| default_level(kind))
    }
}

fn rules_of<'a>(global: &'a Value, kind: &str) -> impl Iterator<Item = &'a Value> {
    global
        .get(kind)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// 规则 ID 是 Matrix 房间号（`!` 开头）、开着的规则；`enabled` 不写当开着。
fn room_rule_id(rule: &Value) -> Option<&str> {
    let id = rule.get("rule_id").and_then(Value::as_str)?;
    let enabled = rule.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    (enabled && id.starts_with('!') && id.contains(':')).then_some(id)
}

/// `actions` 里有 `notify`。
fn notifies(rule: &Value) -> bool {
    rule.get("actions")
        .and_then(Value::as_array)
        .is_some_and(|actions| actions.iter().any(|action| action == "notify"))
}

/// `override` 规则只认这一间房（`room_id` 完全等于它），别的条件一样都没有：不然它可能只静音了这间房
/// 里的某一种事件，不能当成整间房不推送。
fn only_matches_room(rule: &Value, room: &str) -> bool {
    let Some([condition]) = rule
        .get("conditions")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    else {
        return false;
    };
    condition.get("kind").and_then(Value::as_str) == Some("event_match")
        && condition.get("key").and_then(Value::as_str) == Some("room_id")
        && condition.get("pattern").and_then(Value::as_str) == Some(room)
}

#[cfg(test)]
mod tests {
    use agent_room_domain::push::PushRoomLevel;
    use serde_json::json;

    use super::{RoomPushRules, default_level};
    use crate::ports::PushRoomKind;

    const ROOM: &str = "!room:agentroom.chat";
    const QUIET: &str = "!quiet:agentroom.chat";
    const LOUD: &str = "!loud:agentroom.chat";

    fn muted(room: &str) -> serde_json::Value {
        json!({
            "rule_id": room,
            "default": false,
            "enabled": true,
            "conditions": [{ "kind": "event_match", "key": "room_id", "pattern": room }],
            "actions": [],
        })
    }

    #[test]
    fn reads_the_three_levels_from_room_and_override_rules() {
        let ruleset = json!({
            "global": {
                "override": [
                    { "rule_id": ".m.rule.master", "default": true, "enabled": false, "conditions": [], "actions": [] },
                    { "rule_id": "io.github.rainyflash.agentroom.mention", "enabled": true, "conditions": [], "actions": ["notify"] },
                    muted(ROOM),
                ],
                "room": [
                    { "rule_id": QUIET, "default": false, "enabled": true, "actions": [] },
                    { "rule_id": LOUD, "default": false, "enabled": true, "actions": ["notify", { "set_tweak": "sound", "value": "default" }] },
                    { "rule_id": ROOM, "default": false, "enabled": true, "actions": ["notify"] },
                ],
                "underride": [{ "rule_id": ".m.rule.encrypted", "default": true, "enabled": true, "actions": ["notify"] }],
            }
        });
        let rules = RoomPushRules::parse(Some(&ruleset));
        assert_eq!(
            rules.explicit(ROOM),
            Some(PushRoomLevel::Off),
            "override 压过 room"
        );
        assert_eq!(rules.explicit(QUIET), Some(PushRoomLevel::Mentions));
        assert_eq!(rules.explicit(LOUD), Some(PushRoomLevel::All));
        assert_eq!(rules.explicit("!other:agentroom.chat"), None);
    }

    #[test]
    fn element_style_mutes_count_but_partial_or_disabled_rules_do_not() {
        let mut element = muted(ROOM);
        element["actions"] = json!(["dont_notify"]);
        let mut partial = muted(QUIET);
        partial["conditions"]
            .as_array_mut()
            .expect("数组")
            .push(json!({ "kind": "event_match", "key": "type", "pattern": "m.reaction" }));
        let mut disabled = muted(LOUD);
        disabled["enabled"] = json!(false);
        let ruleset = json!({ "global": { "override": [element, partial, disabled] } });
        let rules = RoomPushRules::parse(Some(&ruleset));
        assert_eq!(rules.explicit(ROOM), Some(PushRoomLevel::Off));
        assert_eq!(rules.explicit(QUIET), None, "只静音了一种事件");
        assert_eq!(rules.explicit(LOUD), None, "关着的");
    }

    #[test]
    fn nothing_written_means_the_room_default() {
        let direct = PushRoomKind::Direct {
            person: "@ann:s".to_owned(),
            agent: "@agent:s".to_owned(),
        };
        assert_eq!(default_level(&direct), PushRoomLevel::All);
        assert_eq!(default_level(&PushRoomKind::Room), PushRoomLevel::Mentions);
        assert_eq!(default_level(&PushRoomKind::Lobby), PushRoomLevel::Mentions);
        for ruleset in [
            None,
            Some(json!({})),
            Some(json!({ "global": { "room": "x" } })),
        ] {
            let rules = RoomPushRules::parse(ruleset.as_ref());
            assert_eq!(rules, RoomPushRules::empty());
            assert_eq!(rules.level(ROOM, &direct), PushRoomLevel::All);
            assert_eq!(
                rules.level(ROOM, &PushRoomKind::Room),
                PushRoomLevel::Mentions
            );
        }
        let ruleset =
            json!({ "global": { "room": [{ "rule_id": "not-a-room", "actions": ["notify"] }] } });
        assert_eq!(RoomPushRules::parse(Some(&ruleset)), RoomPushRules::empty());
    }
}
