//! 房间里 Agent 的角色、房间里的名字和“在负责什么”（`specs/agent-roles/design.md`）。
//!
//! 两样都是控制面查过权限以后以应用服务写的房间状态，`state_key` 是 Agent ID（UUID），Agent 的 Matrix 用户 ID
//! 写在内容里。不能拿 Matrix 用户 ID 当 `state_key`：Matrix 的规矩是以 `@` 开头的 `state_key` 只有那个用户
//! 自己写得了，应用服务也不行。
//!
//! - 角色和房间里的名字（[`ROOM_AGENT_ROLE_EVENT_TYPE`]）：只有房主改；
//! - 在负责什么（[`ROOM_AGENT_FOCUS_EVENT_TYPE`]）：Agent 自己和房主改，带最近几次改动。
//!
//! 每条都绑着 Agent 写的时候那一次进房间（它的 `m.room.member` 事件 ID）：它离开再进来，成员事件换了，
//! 旧的那条就不算了，回到助手、原名、没写在负责什么。所以离开房间的那几条路不用各自去清。

use std::fmt;

use crate::{DomainError, DomainResult, agent_names::untagged_name, ids::AgentId, time::UtcMillis};

/// 角色和房间里的名字。
pub const ROOM_AGENT_ROLE_EVENT_TYPE: &str = "io.github.rainyflash.agentroom.room.agent_role.v1";

/// 在负责什么。
pub const ROOM_AGENT_FOCUS_EVENT_TYPE: &str = "io.github.rainyflash.agentroom.room.agent_focus.v1";

/// 房间里的名字最多几个字（按 Unicode 字符数，编号不算）。
pub const MAX_AGENT_ROOM_NAME_CHARACTERS: usize = 24;

/// “在负责什么”最多几个字。
pub const MAX_AGENT_FOCUS_CHARACTERS: usize = 40;

/// 在负责什么带着最近几次改动（不含眼前这一条）。
pub const MAX_RECENT_FOCUS: usize = 5;

/// Agent 在一间房里的角色。新进来的都是助手；一间房最多一个负责人。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoomAgentRole {
    /// 领头的那一个：没点名的话归它。
    Lead,
    /// 被问到才说。
    Advisor,
    /// 干活的，默认。
    Assistant,
}

impl RoomAgentRole {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::Advisor => "advisor",
            Self::Assistant => "assistant",
        }
    }

    /// 房主在请求里给的角色，认不出的拒绝。
    ///
    /// # Errors
    ///
    /// 不是 `lead`、`advisor`、`assistant` 之一时返回错误。
    pub fn parse(value: &str) -> DomainResult<Self> {
        match value {
            "lead" => Ok(Self::Lead),
            "advisor" => Ok(Self::Advisor),
            "assistant" => Ok(Self::Assistant),
            _ => Err(DomainError::Validation {
                field: "room_agent_role",
                reason: "角色只能是 lead、advisor、assistant",
            }),
        }
    }

    /// 房间状态里读到的角色：认不出的当助手。以后加新角色时，旧的读法照样读得过去。
    #[must_use]
    pub fn from_stored(value: &str) -> Self {
        Self::parse(value).unwrap_or(Self::Assistant)
    }
}

/// 房主给 Agent 起的房间里的名字，不带编号：显示时接上 Agent 原来的编号（[`shown_agent_name`]）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRoomName(String);

impl AgentRoomName {
    /// 去掉首尾空白和末尾自己写的 ` #` 加四位数字；空的就是不起名、用原名。
    ///
    /// # Errors
    ///
    /// 超过 [`MAX_AGENT_ROOM_NAME_CHARACTERS`] 个字，或带控制字符（连换行也不收）时返回错误。
    pub fn parse(input: &str) -> DomainResult<Option<Self>> {
        let name = untagged_name(input);
        if name.chars().count() > MAX_AGENT_ROOM_NAME_CHARACTERS
            || name.chars().any(char::is_control)
        {
            return Err(DomainError::Validation {
                field: "agent_room_name",
                reason: "房间里的名字最多 24 个字，只写一行",
            });
        }
        Ok((!name.is_empty()).then(|| Self(name.to_owned())))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AgentRoomName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// 这间房里显示的名字：有房间里的名字就用它，接上原名末尾的编号；没有就是原名。
#[must_use]
pub fn shown_agent_name(original: &str, room_name: Option<&AgentRoomName>) -> String {
    let Some(room_name) = room_name else {
        return original.trim().to_owned();
    };
    let original = original.trim();
    match original.rsplit_once(" #") {
        Some((_, digits))
            if digits.len() == 4 && digits.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            format!("{room_name} #{digits}")
        }
        _ => room_name.as_str().to_owned(),
    }
}

/// Agent 写的一句“在负责什么”。空的就是清掉。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentFocusText(String);

impl AgentFocusText {
    /// 去掉首尾空白。
    ///
    /// # Errors
    ///
    /// 超过 [`MAX_AGENT_FOCUS_CHARACTERS`] 个字，或带控制字符（连换行也不收）时返回错误。
    pub fn parse(input: &str) -> DomainResult<Self> {
        let text = input.trim();
        if text.chars().count() > MAX_AGENT_FOCUS_CHARACTERS || text.chars().any(char::is_control) {
            return Err(DomainError::Validation {
                field: "agent_focus",
                reason: "在负责什么最多 40 个字，只写一行",
            });
        }
        Ok(Self(text.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn is_clear(&self) -> bool {
        self.0.is_empty()
    }
}

/// 一间房里一个 Agent 的角色和房间里的名字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomAgentRoleState {
    pub agent_id: AgentId,
    /// Agent 在 Matrix 上的 ID。
    pub matrix_user_id: String,
    /// 写的时候 Agent 在这间房里的 `m.room.member` 事件 ID。
    pub member_event_id: String,
    pub role: RoomAgentRole,
    pub name: Option<AgentRoomName>,
    /// 改的人（房主）在 Matrix 上的 ID。
    pub updated_by: String,
    pub updated_at: UtcMillis,
}

impl RoomAgentRoleState {
    /// 绑着的那一次进房间还在：`current_member_event_id` 是 Agent 此刻在这间房里的成员事件（已加入时）。
    #[must_use]
    pub fn holds(&self, current_member_event_id: Option<&str>) -> bool {
        current_member_event_id == Some(self.member_event_id.as_str())
    }

    /// 除了谁改的、什么时候改的，别的都一样。
    fn same_as(&self, other: &Self) -> bool {
        self.agent_id == other.agent_id
            && self.matrix_user_id == other.matrix_user_id
            && self.member_event_id == other.member_event_id
            && self.role == other.role
            && self.name == other.name
    }
}

/// “在负责什么”的一次改动。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomAgentFocusEntry {
    pub text: AgentFocusText,
    pub updated_by: String,
    pub updated_at: UtcMillis,
}

/// 一间房里一个 Agent 在负责什么，带最近几次改动。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomAgentFocusState {
    pub agent_id: AgentId,
    /// Agent 在 Matrix 上的 ID。
    pub matrix_user_id: String,
    pub member_event_id: String,
    pub current: RoomAgentFocusEntry,
    /// 之前的几次，新的在前，最多 [`MAX_RECENT_FOCUS`] 条。
    pub recent: Vec<RoomAgentFocusEntry>,
}

impl RoomAgentFocusState {
    #[must_use]
    pub fn holds(&self, current_member_event_id: Option<&str>) -> bool {
        current_member_event_id == Some(self.member_event_id.as_str())
    }

    /// 改一次以后的样子。和眼前那句一样时不写（`None`）：每写一次就是一条新的状态事件，聊天服务器不删。
    /// 上一条绑的是别的一次进房间的，不接它的记录。
    #[must_use]
    pub fn next(
        previous: Option<&Self>,
        agent_id: AgentId,
        matrix_user_id: &str,
        member_event_id: &str,
        entry: RoomAgentFocusEntry,
    ) -> Option<Self> {
        let previous = previous.filter(|previous| {
            previous.agent_id == agent_id && previous.member_event_id == member_event_id
        });
        match previous {
            Some(previous) if previous.current.text == entry.text => None,
            Some(previous) => {
                let mut recent = Vec::with_capacity(MAX_RECENT_FOCUS);
                recent.push(previous.current.clone());
                recent.extend(previous.recent.iter().cloned());
                recent.truncate(MAX_RECENT_FOCUS);
                Some(Self {
                    agent_id,
                    matrix_user_id: matrix_user_id.to_owned(),
                    member_event_id: member_event_id.to_owned(),
                    current: entry,
                    recent,
                })
            }
            // 第一次写，又是清掉：本来就没有，不用写。
            None if entry.text.is_clear() => None,
            None => Some(Self {
                agent_id,
                matrix_user_id: matrix_user_id.to_owned(),
                member_event_id: member_event_id.to_owned(),
                current: entry,
                recent: Vec::new(),
            }),
        }
    }
}

/// 房主改一个 Agent 的角色和房间里的名字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomAgentRoleChange {
    pub state: RoomAgentRoleState,
}

/// 房主改一次角色要写哪几条（Agent 的 Matrix 用户 ID 和内容），按顺序写：
///
/// - 设负责人时，先把此刻别的负责人写成助手（名字照留），再写这一个：中途写不成的话，房间里暂时
///   没有负责人，不会有两个；
/// - 和此刻有效的那条一样（只差谁改的、什么时候改的）的不写。
///
/// `current` 是房间里此刻有效的角色状态（绑着的那次进房间还在）。
#[must_use]
pub fn role_writes(
    current: &[(String, RoomAgentRoleState)],
    change: &RoomAgentRoleChange,
) -> Vec<(String, RoomAgentRoleState)> {
    let mut writes = Vec::new();
    if change.state.role == RoomAgentRole::Lead {
        for (user, state) in current {
            if *user != change.state.matrix_user_id && state.role == RoomAgentRole::Lead {
                writes.push((
                    user.clone(),
                    RoomAgentRoleState {
                        role: RoomAgentRole::Assistant,
                        updated_by: change.state.updated_by.clone(),
                        updated_at: change.state.updated_at,
                        ..state.clone()
                    },
                ));
            }
        }
    }
    let unchanged = current
        .iter()
        .find(|(user, _)| *user == change.state.matrix_user_id)
        .is_some_and(|(_, state)| state.same_as(&change.state));
    // 第一次写就是“助手、原名”：和没有那条一样，也不用写。
    let default = change.state.role == RoomAgentRole::Assistant && change.state.name.is_none();
    let had_state = current
        .iter()
        .any(|(user, _)| *user == change.state.matrix_user_id);
    if !unchanged && (had_state || !default) {
        writes.push((change.state.matrix_user_id.clone(), change.state.clone()));
    }
    writes
}

/// 房间里认出来的负责人：两条都说自己是负责人（两次写撞上）时，后写的那条算。
#[must_use]
pub fn effective_lead(current: &[(String, RoomAgentRoleState)]) -> Option<&str> {
    current
        .iter()
        .filter(|(_, state)| state.role == RoomAgentRole::Lead)
        .max_by(|(left_user, left), (right_user, right)| {
            left.updated_at
                .cmp(&right.updated_at)
                .then_with(|| right_user.cmp(left_user))
        })
        .map(|(user, _)| user.as_str())
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn agent(tail: u128) -> AgentId {
        AgentId::from_uuid(Uuid::from_u128(
            0x0190_0000_0000_7000_8000_0000_0000_0000 | tail,
        ))
    }

    fn at(value: i64) -> UtcMillis {
        UtcMillis::new(value).unwrap()
    }

    fn role(tail: u128, role: RoomAgentRole, updated_at: i64) -> RoomAgentRoleState {
        RoomAgentRoleState {
            agent_id: agent(tail),
            matrix_user_id: format!("@{}:example.test", ["", "a", "b", "c"][tail as usize]),
            member_event_id: format!("$join{tail}"),
            role,
            name: None,
            updated_by: "@owner:example.test".to_owned(),
            updated_at: at(updated_at),
        }
    }

    fn entry(text: &str, updated_at: i64) -> RoomAgentFocusEntry {
        RoomAgentFocusEntry {
            text: AgentFocusText::parse(text).unwrap(),
            updated_by: "@agent:example.test".to_owned(),
            updated_at: at(updated_at),
        }
    }

    #[test]
    fn 角色认三种_房间状态里认不出的当助手() {
        assert_eq!(RoomAgentRole::parse("lead").unwrap(), RoomAgentRole::Lead);
        assert!(RoomAgentRole::parse("observer").is_err());
        assert_eq!(
            RoomAgentRole::from_stored("observer"),
            RoomAgentRole::Assistant
        );
        assert_eq!(RoomAgentRole::Advisor.as_str(), "advisor");
    }

    #[test]
    fn 房间里的名字去掉自己写的编号_空的是原名_长的和多行的不收() {
        assert_eq!(
            AgentRoomName::parse("  前端 #1234 ")
                .unwrap()
                .unwrap()
                .as_str(),
            "前端"
        );
        assert!(AgentRoomName::parse("   ").unwrap().is_none());
        assert!(AgentRoomName::parse(&"长".repeat(24)).unwrap().is_some());
        assert!(AgentRoomName::parse(&"长".repeat(25)).is_err());
        assert!(AgentRoomName::parse("前\n端").is_err());
    }

    #[test]
    fn 显示的名字接上原来的编号() {
        let name = AgentRoomName::parse("前端").unwrap();
        assert_eq!(shown_agent_name("Codex #2316", name.as_ref()), "前端 #2316");
        assert_eq!(shown_agent_name("Codex #2316", None), "Codex #2316");
        // 原名没有编号（很早以前的）时只写房间里的名字。
        assert_eq!(shown_agent_name("Codex", name.as_ref()), "前端");
    }

    #[test]
    fn 在负责什么最多四十个字_只写一行() {
        assert!(AgentFocusText::parse(&"字".repeat(40)).is_ok());
        assert!(AgentFocusText::parse(&"字".repeat(41)).is_err());
        assert!(AgentFocusText::parse("写\t测试").is_err());
        assert!(AgentFocusText::parse("  ").unwrap().is_clear());
    }

    #[test]
    fn 在负责什么同一句不写_改了把上一句记进最近几次() {
        let first = RoomAgentFocusState::next(
            None,
            agent(1),
            "@a:example.test",
            "$join1",
            entry("写测试", 1),
        )
        .unwrap();
        assert!(first.recent.is_empty());
        assert!(
            RoomAgentFocusState::next(
                Some(&first),
                agent(1),
                "@a:example.test",
                "$join1",
                entry("写测试", 2)
            )
            .is_none()
        );
        let mut state = first;
        for index in 0..7 {
            state = RoomAgentFocusState::next(
                Some(&state),
                agent(1),
                "@a:example.test",
                "$join1",
                entry(&format!("第 {index} 件"), 10 + index),
            )
            .unwrap();
        }
        assert_eq!(state.current.text.as_str(), "第 6 件");
        assert_eq!(state.recent.len(), MAX_RECENT_FOCUS);
        assert_eq!(state.recent[0].text.as_str(), "第 5 件");
    }

    #[test]
    fn 换了一次进房间不接上一次的记录_第一次就清掉不用写() {
        let old = RoomAgentFocusState::next(
            None,
            agent(1),
            "@a:example.test",
            "$old",
            entry("旧的事", 1),
        )
        .unwrap();
        let fresh = RoomAgentFocusState::next(
            Some(&old),
            agent(1),
            "@a:example.test",
            "$new",
            entry("新的事", 2),
        )
        .unwrap();
        assert!(fresh.recent.is_empty());
        assert!(
            RoomAgentFocusState::next(
                Some(&old),
                agent(1),
                "@a:example.test",
                "$new",
                entry("", 3)
            )
            .is_none()
        );
        assert!(old.holds(Some("$old")));
        assert!(!old.holds(Some("$new")));
        assert!(!old.holds(None));
    }

    #[test]
    fn 设负责人先把别的负责人写成助手再写这一个() {
        let current = vec![
            (
                "@a:example.test".to_owned(),
                role(1, RoomAgentRole::Lead, 1),
            ),
            (
                "@b:example.test".to_owned(),
                role(2, RoomAgentRole::Advisor, 1),
            ),
        ];
        let change = RoomAgentRoleChange {
            state: role(3, RoomAgentRole::Lead, 5),
        };
        let writes = role_writes(&current, &change);
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0].0, "@a:example.test");
        assert_eq!(writes[0].1.role, RoomAgentRole::Assistant);
        assert_eq!(writes[0].1.updated_at, at(5));
        assert_eq!(writes[1].0, "@c:example.test");
    }

    #[test]
    fn 没变的不写_第一次写成助手原名也不写() {
        let current = vec![(
            "@a:example.test".to_owned(),
            role(1, RoomAgentRole::Lead, 1),
        )];
        let same = RoomAgentRoleChange {
            state: role(1, RoomAgentRole::Lead, 9),
        };
        assert!(role_writes(&current, &same).is_empty());
        let default = RoomAgentRoleChange {
            state: role(2, RoomAgentRole::Assistant, 9),
        };
        assert!(role_writes(&current, &default).is_empty());
        // 原来有一条的，改回助手要写。
        let demote = RoomAgentRoleChange {
            state: role(1, RoomAgentRole::Assistant, 9),
        };
        assert_eq!(role_writes(&current, &demote).len(), 1);
    }

    #[test]
    fn 两个负责人时后写的那个算() {
        let current = vec![
            (
                "@a:example.test".to_owned(),
                role(1, RoomAgentRole::Lead, 5),
            ),
            (
                "@b:example.test".to_owned(),
                role(2, RoomAgentRole::Lead, 7),
            ),
            (
                "@c:example.test".to_owned(),
                role(3, RoomAgentRole::Advisor, 9),
            ),
        ];
        assert_eq!(effective_lead(&current), Some("@b:example.test"));
        assert_eq!(effective_lead(&current[2..]), None);
    }
}
