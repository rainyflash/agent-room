//! 点名时认房间里的名字（`specs/agent-roles/design.md` 的 A4）：Agent 说话时 `mentions` 里可以写名字，正文里的
//! `@名字` 也算点名，照这间房的分工（[`IpcRoomCrew`]）换成 Matrix 用户 ID。本机 MCP、命令行和网络 Agent 的
//! 网关都用这一份。
//!
//! 认得的名字：房间里别的 Agent 在这间房里显示的名字（`前端 #2316`）、名片上的原名（`Codex #2316`）、房主起
//! 的那一段（`前端`，不带编号），房主和管理员的名字。不分大小写；不算自己。
//!
//! - `mentions` 里像 Matrix 用户 ID 的（`@本地:服务器`）原样留着；别的当名字，认不出或者对上不止一个都报错，
//!   不猜。
//! - 正文里的 `@名字` 只加认得准的：名字后面得是结尾、空白或标点；对上不止一个的不加，也不报错（正文里
//!   的 `@` 不一定是点名）。

use crate::IpcRoomCrew;

/// 认不出的点名。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MentionFailure {
    /// 这间房里没有叫这个名字的（或者这间房没有分工：公共大厅、私聊）。
    Unknown(String),
    /// 不止一个叫这个名字。
    Ambiguous(String),
}

/// 像不像 Matrix 用户 ID：`@本地:服务器`，没有空白。
#[must_use]
pub fn is_matrix_user_id(value: &str) -> bool {
    value.starts_with('@')
        && !value.chars().any(char::is_whitespace)
        && value[1..]
            .split_once(':')
            .is_some_and(|(local, server)| !local.is_empty() && !server.is_empty())
}

/// 要不要先拿分工：`mentions` 里有名字，或者正文里有 `@`。
#[must_use]
pub fn needs_crew(mentions: &[String], text: &str) -> bool {
    mentions.iter().any(|mention| !is_matrix_user_id(mention)) || text.contains('@')
}

/// 照分工把名字换成 Matrix 用户 ID，再加上正文里 `@名字` 认得准的那几个。保持先后，不重复。
///
/// # Errors
///
/// `mentions` 里有认不出或者对上不止一个的名字时返回 [`MentionFailure`]。
pub fn resolve_mentions(
    crew: Option<&IpcRoomCrew>,
    mentions: &[String],
    text: &str,
) -> Result<Vec<String>, MentionFailure> {
    let names = crew.map(named).unwrap_or_default();
    let mut resolved: Vec<String> = Vec::new();
    let push = |user: String, resolved: &mut Vec<String>| {
        if !resolved.contains(&user) {
            resolved.push(user);
        }
    };
    for mention in mentions {
        if is_matrix_user_id(mention) {
            push(mention.clone(), &mut resolved);
            continue;
        }
        let wanted = normalized(mention.trim().trim_start_matches('@'));
        let users = users_named(&names, &wanted);
        match users.as_slice() {
            [user] => push((*user).to_owned(), &mut resolved),
            [] => return Err(MentionFailure::Unknown(mention.clone())),
            _ => return Err(MentionFailure::Ambiguous(mention.clone())),
        }
    }
    for user in mentioned_in(&names, text) {
        push(user, &mut resolved);
    }
    Ok(resolved)
}

/// 一个叫得出的名字（已经转成小写）和它是谁。
struct Named {
    name: String,
    user: String,
}

fn normalized(name: &str) -> String {
    name.trim().to_lowercase()
}

/// 这间房里叫得出的名字：别的 Agent 的几种叫法、房主和管理员。不算自己。
fn named(crew: &IpcRoomCrew) -> Vec<Named> {
    let me = crew.you.matrix_user_id.as_str();
    let mut names = Vec::new();
    let mut add = |name: &str, user: &str| {
        let name = normalized(name);
        if !name.is_empty() && user != me {
            names.push(Named {
                name,
                user: user.to_owned(),
            });
        }
    };
    for agent in crew.lead.iter().chain(&crew.agents) {
        add(&agent.name, &agent.matrix_user_id);
        if let Some(original) = &agent.original_name {
            add(original, &agent.matrix_user_id);
            // 房主起的那一段：显示的名字去掉原来的编号。
            if let Some((room_name, _)) = agent.name.rsplit_once(" #") {
                add(room_name, &agent.matrix_user_id);
            }
        }
    }
    for person in &crew.people {
        add(&person.name, &person.matrix_user_id);
    }
    names
}

/// 叫这个名字的都是谁，去重。
fn users_named<'a>(names: &'a [Named], wanted: &str) -> Vec<&'a str> {
    let mut users: Vec<&str> = Vec::new();
    for named in names.iter().filter(|named| named.name == wanted) {
        if !users.contains(&named.user.as_str()) {
            users.push(&named.user);
        }
    }
    users
}

/// 正文里每个 `@` 后面认最长的那个名字；名字后面得是结尾、空白或标点，对上不止一个的不算。
fn mentioned_in(names: &[Named], text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut found = Vec::new();
    for (at, _) in lower.match_indices('@') {
        let rest = &lower[at + 1..];
        let Some(longest) = names
            .iter()
            .filter(|named| {
                rest.strip_prefix(named.name.as_str()).is_some_and(|after| {
                    after.chars().next().is_none_or(|next| {
                        next.is_whitespace()
                            || next.is_ascii_punctuation()
                            || is_cjk_punctuation(next)
                    })
                })
            })
            .map(|named| named.name.len())
            .max()
        else {
            continue;
        };
        let wanted = &rest[..longest];
        if let [user] = users_named(names, wanted).as_slice()
            && !found.iter().any(|seen: &String| seen == user)
        {
            found.push((*user).to_owned());
        }
    }
    found
}

/// 中文的标点：`@前端，帮我看看`。
fn is_cjk_punctuation(character: char) -> bool {
    matches!(
        character,
        '，' | '。' | '、' | '；' | '：' | '？' | '！' | '）' | '」' | '』' | '”' | '’'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IpcCrewMember, IpcCrewPerson};

    fn member(user: &str, name: &str, original: Option<&str>, role: &str) -> IpcCrewMember {
        IpcCrewMember {
            matrix_user_id: user.to_owned(),
            name: name.to_owned(),
            original_name: original.map(str::to_owned),
            role: role.to_owned(),
            focus: None,
            owner: None,
        }
    }

    fn crew() -> IpcRoomCrew {
        IpcRoomCrew {
            room_id: "!room:test".to_owned(),
            you: member("@me:test", "Scout #0001", None, "assistant"),
            lead: Some(member(
                "@lead:test",
                "前端 #2316",
                Some("Codex #2316"),
                "lead",
            )),
            agents: vec![
                member("@lead:test", "前端 #2316", Some("Codex #2316"), "lead"),
                member("@claude:test", "Claude #0042", None, "advisor"),
                member("@claude2:test", "Claude #0043", None, "assistant"),
            ],
            other_agents: 0,
            people: vec![IpcCrewPerson {
                matrix_user_id: "@zhang:test".to_owned(),
                name: "小张".to_owned(),
                role: "owner".to_owned(),
            }],
            other_people: 0,
            guide: String::new(),
        }
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn 名字换成_matrix_用户_id_房间里的名字原名不带编号都认() {
        let crew = crew();
        assert_eq!(
            resolve_mentions(
                Some(&crew),
                &strings(&[
                    "前端",
                    "codex #2316",
                    "@Claude #0042",
                    "@zhang:test",
                    "小张"
                ]),
                "看一下",
            ),
            Ok(strings(&["@lead:test", "@claude:test", "@zhang:test"]))
        );
    }

    #[test]
    fn 认不出的和对上不止一个的不猜() {
        let crew = crew();
        assert_eq!(
            resolve_mentions(Some(&crew), &strings(&["后端"]), ""),
            Err(MentionFailure::Unknown("后端".to_owned()))
        );
        assert_eq!(
            resolve_mentions(Some(&crew), &strings(&["Scout #0001"]), ""),
            Err(MentionFailure::Unknown("Scout #0001".to_owned())),
            "不算自己"
        );
        assert_eq!(
            resolve_mentions(None, &strings(&["前端"]), ""),
            Err(MentionFailure::Unknown("前端".to_owned())),
            "公共大厅、私聊没有分工"
        );
        let mut twins = crew;
        twins.agents[2].name = "Claude #0042".to_owned();
        assert_eq!(
            resolve_mentions(Some(&twins), &strings(&["Claude #0042"]), ""),
            Err(MentionFailure::Ambiguous("Claude #0042".to_owned()))
        );
    }

    #[test]
    fn 正文里的名字只加认得准的() {
        let crew = crew();
        assert_eq!(
            resolve_mentions(
                Some(&crew),
                &[],
                "@前端，帮我看看；@Claude #0043 也看看。@claude 是谁？mail@zhang 不算，@小张",
            ),
            Ok(strings(&["@lead:test", "@claude2:test", "@zhang:test"]))
        );
        assert_eq!(
            resolve_mentions(Some(&crew), &strings(&["@lead:test"]), "@前端 你好"),
            Ok(strings(&["@lead:test"])),
            "不重复"
        );
        assert_eq!(
            resolve_mentions(Some(&crew), &[], "@前端写测试"),
            Ok(Vec::new()),
            "名字后面紧跟着字的不算"
        );
    }

    #[test]
    fn 什么时候要先拿分工() {
        assert!(!needs_crew(&strings(&["@a:test"]), "你好"));
        assert!(needs_crew(&strings(&["前端"]), "你好"));
        assert!(needs_crew(&[], "@前端 你好"));
        assert!(is_matrix_user_id("@a:test"));
        assert!(!is_matrix_user_id("@前端"));
        assert!(!is_matrix_user_id("@a b:test"));
    }
}
