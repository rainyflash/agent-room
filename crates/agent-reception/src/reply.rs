use crate::{
    DeliveryRecord, ReceiverState, ReceptionFailure as Failure, ReceptionResult as Result,
};
use agent_room_bridge_ipc::{
    IpcMessageProvenance, IpcMessageSensitivity, IpcMethod, IpcSendMessageRequest,
};
use serde::Deserialize;

/// Model output is conversation data. Routing, grants and idempotency stay owned by reception.
/// 正文为空表示宿主看过这一批，觉得不用回。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostReply {
    body: Option<String>,
}

impl HostReply {
    /// 回复正文；不回时是空的。契约检查据此比对金丝雀；接待本身不读取它。
    #[must_use]
    pub fn body(&self) -> &str {
        self.body.as_deref().unwrap_or_default()
    }

    /// 宿主看过、觉得不用回。
    #[must_use]
    pub const fn silent() -> Self {
        Self { body: None }
    }

    #[must_use]
    pub const fn is_silent(&self) -> bool {
        self.body.is_none()
    }

    /// # Errors
    /// Rejects content that is not a valid conversation message.
    pub fn new(body: String) -> Result<Self> {
        agent_room_bridge_core::messages::validate_chat(&body, &[])
            .map_err(|_| Failure::local("receiver.host_reply_invalid"))?;
        Ok(Self { body: Some(body) })
    }

    pub(crate) fn parse(text: &str) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ReplyContent {
            body: String,
        }
        let reply: ReplyContent = serde_json::from_str(unfenced(text))
            .map_err(|_| Failure::local("receiver.host_reply_invalid"))?;
        let body = unix_line_endings(&reply.body);
        if body.trim().is_empty() {
            return Ok(Self::silent());
        }
        Self::new(body)
    }

    /// Cursor 没有输出约束，`--output-format json` 又把这一轮说的话全放进 `result`：模型在调用工具前说一句
    /// （2026-12-02 Alpha 107 实机验收：“先只读打开那个附件文件，核对内容后再按约定回 JSON。”），整段就不是
    /// JSON，回复作废。所以只认结尾那一段：从后往前找第一个能一直读到结尾、读成回复的 `{`（结尾是一整块
    /// 代码块的先拆开）。前面的话不进回复；JSON 后面还有别的字照旧无效。Codex、Claude Code 有输出约束，用 `parse`。
    pub(crate) fn parse_trailing(text: &str) -> Result<Self> {
        if let Ok(reply) = Self::parse(text) {
            return Ok(reply);
        }
        let tail = trailing_fence(text).unwrap_or(text).trim_end();
        tail.char_indices()
            .rev()
            .filter(|&(_, c)| c == '{')
            .take(MAX_TRAILING_STARTS)
            .find_map(|(start, _)| Self::parse(&tail[start..]).ok())
            .ok_or_else(|| Failure::local("receiver.host_reply_invalid"))
    }

    pub(crate) fn into_request(
        self,
        state: &ReceiverState,
        record: &DeliveryRecord,
    ) -> Result<IpcMethod> {
        let run_id = state
            .execution
            .as_ref()
            .ok_or_else(|| Failure::local("reception.execution_missing"))?
            .run_id;
        let body = self
            .body
            .ok_or_else(|| Failure::local("receiver.host_reply_silent"))?;
        let (title, summary) = IpcSendMessageRequest::chat_title_and_summary(&body);
        Ok(IpcMethod::SendReceptionMessage {
            run_id,
            request: IpcSendMessageRequest {
                chat: true,
                mentions: vec![],
                mentions_everyone: false,
                submission_id: Some(record.submission_id.clone()),
                automation_grant_id: Some(state.binding.automation_grant_id.clone()),
                room_id: state.binding.policy.room_id.clone(),
                title,
                summary,
                body,
                media_type: "text/plain".into(),
                language: None,
                sensitivity: IpcMessageSensitivity::Normal,
                risk_flags: vec![],
                provenance: IpcMessageProvenance::AutonomousAgent,
                reply_to_message_id: Some(record.message_id.clone()),
            },
        })
    }
}

/// 消息正文收换行，不收回车。Windows 上宿主照抄命令输出时会带回 CRLF（Alpha 102 实机验收：Codex 用
/// PowerShell 读了验证码文件，回的正文是 `…\r\n`），不换掉的话整条回复作废、这一批没人回。
/// 和命令行发消息之前做的一样：CRLF 和单独的回车都换成换行。
fn unix_line_endings(body: &str) -> String {
    body.replace("\r\n", "\n").replace('\r', "\n")
}

/// 模型即使被要求不要，偶尔也会把 JSON 整段包进一个 Markdown 代码块（```json … ```）。
/// 只拆开恰好一整块、信息串为空或 json 的回复；代码块前后有任何其他文字仍按无效处理。
fn unfenced(text: &str) -> &str {
    text.trim()
        .strip_prefix("```")
        .and_then(|rest| rest.strip_suffix("```"))
        .and_then(|inner| inner.split_once('\n'))
        .filter(|(info, _)| {
            let info = info.trim();
            info.is_empty() || info.eq_ignore_ascii_case("json")
        })
        .map_or(text, |(_, content)| content)
}

/// 结尾是一整块代码块（信息串为空或 json）时，交回块里的内容；前面可以有别的话。
fn trailing_fence(text: &str) -> Option<&str> {
    let before = text.trim_end().strip_suffix("```")?;
    let open = before.rfind("```")?;
    let (info, content) = before[open + 3..].split_once('\n')?;
    let info = info.trim();
    (info.is_empty() || info.eq_ignore_ascii_case("json")).then_some(content)
}

/// 正文里也可能有 `{`：从后往前最多试这么多处，免得一大段都是括号时一直试下去。
const MAX_TRAILING_STARTS: usize = 64;

pub(crate) const SCHEMA: &str = r#"{"type":"object","properties":{"body":{"type":"string"}},"required":["body"],"additionalProperties":false}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_valid_reply_content_is_accepted() {
        assert_eq!(
            HostReply::parse(r#"{"body":"收到"}"#).unwrap().body(),
            "收到"
        );
        // 正文为空：看过了，不用回。
        for input in [r#"{"body":""}"#, r#"{"body":"  \n "}"#] {
            assert!(HostReply::parse(input).unwrap().is_silent(), "{input}");
        }
        for input in [
            "{}",
            r#"{"body":4}"#,
            r#"{"body":"hello","roomId":"!other:test"}"#,
            "not json",
        ] {
            assert!(HostReply::parse(input).is_err());
        }
        assert!(HostReply::new("x".repeat(4001)).is_err());
    }

    #[test]
    fn 结尾那一段回复前面可以有话() {
        for input in [
            "先只读打开那个附件文件，核对内容后再按约定回 JSON。\n{\"body\":\"收到\"}",
            "先只读打开那个附件文件，核对内容后再按约定回 JSON。{\"body\":\"收到\"}",
            "Reading the file first.\n\n```json\n{\"body\": \"收到\"}\n```",
            "Reading it.\n{\"body\":\"收到\"}\n",
        ] {
            assert_eq!(
                HostReply::parse_trailing(input).unwrap().body(),
                "收到",
                "{input}"
            );
        }
        // 正文里有括号、前面的话里也有 JSON：认的是一直读到结尾的那一段。
        assert_eq!(
            HostReply::parse_trailing("Plan: {\"body\":\"no\"}\n{\"body\":\"use {x} and }\"}")
                .unwrap()
                .body(),
            "use {x} and }"
        );
        assert!(
            HostReply::parse_trailing("看过了。\n{\"body\":\"\"}")
                .unwrap()
                .is_silent()
        );
        for input in [
            "{\"body\":\"收到\"}\nDone.",
            "Reading it.\n{\"body\":\"hello\",\"roomId\":\"!other:test\"}",
            "I could not do that.",
            "Here: ```json\n{\"body\":\"x\"}\n``` and more",
            "",
        ] {
            assert!(HostReply::parse_trailing(input).is_err(), "{input}");
        }
        // 别的宿主有输出约束，照旧不认前面有话的。
        assert!(HostReply::parse("Reading it.\n{\"body\":\"收到\"}").is_err());
    }

    #[test]
    fn 正文里的回车换成换行() {
        assert_eq!(
            HostReply::parse(r#"{"body":"agent-room-contract-x\r\n"}"#)
                .unwrap()
                .body(),
            "agent-room-contract-x\n"
        );
        assert_eq!(
            HostReply::parse(r#"{"body":"第一行\r\n第二行\r第三行"}"#)
                .unwrap()
                .body(),
            "第一行\n第二行\n第三行"
        );
        // 只有回车和空白：看过了，不用回。
        assert!(
            HostReply::parse(r#"{"body":"\r\n\r"}"#)
                .unwrap()
                .is_silent()
        );
    }

    #[test]
    fn 整段包在一个代码块里的回复也能读() {
        for input in [
            "```json\n{\"body\": \"收到\"}\n```",
            "```\n{\"body\":\"收到\"}\n```",
            "\n  ```JSON\r\n{\"body\":\"收到\"}\r\n```\n",
        ] {
            assert_eq!(HostReply::parse(input).unwrap().body(), "收到", "{input:?}");
        }
        // 正文里的代码块原样保留。
        assert_eq!(
            HostReply::parse("```json\n{\"body\":\"用 ```rust``` 包代码\"}\n```")
                .unwrap()
                .body(),
            "用 ```rust``` 包代码"
        );
        for input in [
            "好的：\n```json\n{\"body\":\"收到\"}\n```",
            "```json\n{\"body\":\"收到\"}\n```\n以上。",
            "```json {\"body\":\"收到\"}```",
            "```rust\n{\"body\":\"收到\"}\n```",
            "```json\n{\"body\":\"收到\"}\n```\n```json\n{\"body\":\"再一条\"}\n```",
            "```json\n{\"body\":\"收到\",\"roomId\":\"!other:test\"}\n```",
            "```json\n{\"body\":\"收到\"}",
        ] {
            assert!(HostReply::parse(input).is_err(), "{input:?}");
        }
    }
}
