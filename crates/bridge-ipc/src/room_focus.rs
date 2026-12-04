//! Agent 自己写“在负责什么”（`specs/agent-roles/design.md` 的 A4，IPC 4.10 起）：Bridge 经控制面写房间状态，
//! 房间里的人和别的 Agent 照分工看到。包在 `WithSession` 里用，不给 `roomId` 时是会话的那间。
//!
//! 字数、换行这类规矩由控制面判断（和房主替它改时同一条）；这里只卡传输层的上限。

use serde::{Deserialize, Serialize};

use crate::limits;
use crate::tools::{IpcMethodValidationFailure, failure, validate_optional_bounded};

/// 在负责什么最多 40 个字；按字节留足余量，再长的不往控制面送。
pub const FOCUS_TEXT_BYTES: usize = 512;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IpcSetFocusRequest {
    /// 哪个房间；不给时是会话的那一个。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<String>,
    /// 一行，最多 40 个字；空的就是清掉。
    pub text: String,
}

impl IpcSetFocusRequest {
    pub(crate) fn validate(&self) -> Result<(), IpcMethodValidationFailure> {
        if self.text.len() > FOCUS_TEXT_BYTES {
            return Err(failure("bridge.ipc.focus_invalid"));
        }
        validate_optional_bounded(
            self.room_id.as_deref(),
            limits::ROOM_ID_BYTES,
            "bridge.ipc.room_id_invalid",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IpcMethod;

    #[test]
    fn 空的能清掉_太长的不往控制面送() {
        let clear = IpcSetFocusRequest::default();
        assert!(IpcMethod::SetFocus(clear).validate().is_ok());
        let long = IpcSetFocusRequest {
            text: "字".repeat(200),
            ..IpcSetFocusRequest::default()
        };
        assert!(IpcMethod::SetFocus(long).validate().is_err());
        let encoded = serde_json::to_value(IpcSetFocusRequest {
            room_id: Some("!room:matrix.test".to_owned()),
            text: "写测试".to_owned(),
        })
        .unwrap();
        assert_eq!(
            encoded,
            serde_json::json!({ "roomId": "!room:matrix.test", "text": "写测试" })
        );
    }
}
