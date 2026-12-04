//! Agent 自己写“在负责什么”（`specs/agent-roles/design.md` 的 A4）：经控制面
//! `PUT /devices/current/rooms/{c}/focus`，正文 `{"agentId", "agentInstanceId", "text"}`。签名对着请求原样的
//! 方法、路径和正文；控制面核对设备、连接和 Agent 对得上，它此刻在这间房里，再以应用服务写房间状态。

use std::sync::Arc;

use agent_room_application::ports::PortFuture;
use agent_room_bridge_core::session::ControlPlaneRequestAuthorizer;
use agent_room_domain::ids::{AgentId, AgentInstanceId, RoomCatalogId};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use url::Url;

use super::{
    ControlPlaneHttpConfig, ControlPlaneHttpConfigurationError, configured_client,
    read_limited_response_body, signed_request_headers,
};

/// 控制面写好的那一句不会超过这么多字（40 个字，再留些余量）。
const MAX_FOCUS_CHARACTERS: usize = 64;

/// 写好的在负责什么：去掉首尾空白以后的那一句，这次有没有真写。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusAnswer {
    pub text: String,
    pub changed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusFailure {
    /// 写得不对：最多 40 个字，只写一行。
    Invalid,
    /// 这间房没有分工（公共大厅、私聊），或者它此刻不在这间房里。
    NoRoles,
    /// 房间已经归档。
    Archived,
    /// 这一小时改得太多了。
    RateLimited,
    /// 设备、连接和 Agent 对不上，或者连接吊销了。
    Forbidden,
    /// 没授权、连不上、超时、控制面回别的错误。
    Unavailable,
    /// 控制面回的不像样。
    InvalidResponse,
}

pub trait ControlPlaneFocus: Send + Sync {
    fn set_focus<'a>(
        &'a self,
        catalog_id: RoomCatalogId,
        agent_id: AgentId,
        agent_instance_id: AgentInstanceId,
        text: &'a str,
    ) -> PortFuture<'a, Result<FocusAnswer, FocusFailure>>;
}

pub struct ReqwestControlPlaneFocus {
    client: Client,
    base_url: Url,
    authorizer: Arc<dyn ControlPlaneRequestAuthorizer>,
}

impl ReqwestControlPlaneFocus {
    /// 创建按设备签名写在负责什么的 HTTP 网关。
    ///
    /// # Errors
    ///
    /// 控制面地址、明文传输边界、超时或 HTTP 客户端配置无效时返回错误。
    pub fn new(
        config: &ControlPlaneHttpConfig,
        authorizer: Arc<dyn ControlPlaneRequestAuthorizer>,
    ) -> Result<Self, ControlPlaneHttpConfigurationError> {
        let (client, base_url) = configured_client(config)?;
        Ok(Self {
            client,
            base_url,
            authorizer,
        })
    }

    async fn put(&self, target: &str, body: String) -> Result<Vec<u8>, FocusFailure> {
        let authorized = self
            .authorizer
            .authorize("PUT", target, &body)
            .await
            .map_err(|_| FocusFailure::Unavailable)?;
        let url = self
            .base_url
            .join(target.trim_start_matches('/'))
            .map_err(|_| FocusFailure::Unavailable)?;
        let request = signed_request_headers(
            self.client
                .put(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json"),
            &authorized,
            "PUT",
            target,
        )
        .map_err(|()| FocusFailure::Unavailable)?;
        let response = request
            .body(body)
            .send()
            .await
            .map_err(|_| FocusFailure::Unavailable)?;
        match response.status() {
            status if status.is_success() => read_limited_response_body(response)
                .await
                .map_err(|()| FocusFailure::InvalidResponse),
            status => Err(failure_for(status)),
        }
    }
}

/// 控制面的回答状态码对应哪一种：和房主改时同一套 `agent_roles.` 错误。
fn failure_for(status: StatusCode) -> FocusFailure {
    match status {
        StatusCode::BAD_REQUEST => FocusFailure::Invalid,
        StatusCode::NOT_FOUND => FocusFailure::NoRoles,
        StatusCode::CONFLICT => FocusFailure::Archived,
        StatusCode::TOO_MANY_REQUESTS => FocusFailure::RateLimited,
        StatusCode::FORBIDDEN => FocusFailure::Forbidden,
        _ => FocusFailure::Unavailable,
    }
}

/// 请求目标。
#[must_use]
pub fn focus_target(catalog_id: RoomCatalogId) -> String {
    format!("/devices/current/rooms/{catalog_id}/focus")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FocusBody<'a> {
    agent_id: String,
    agent_instance_id: String,
    text: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FocusResponse {
    text: String,
    changed: bool,
}

impl ControlPlaneFocus for ReqwestControlPlaneFocus {
    fn set_focus<'a>(
        &'a self,
        catalog_id: RoomCatalogId,
        agent_id: AgentId,
        agent_instance_id: AgentInstanceId,
        text: &'a str,
    ) -> PortFuture<'a, Result<FocusAnswer, FocusFailure>> {
        Box::pin(async move {
            let body = serde_json::to_string(&FocusBody {
                agent_id: agent_id.to_string(),
                agent_instance_id: agent_instance_id.to_string(),
                text,
            })
            .map_err(|_| FocusFailure::Unavailable)?;
            let bytes = self.put(&focus_target(catalog_id), body).await?;
            parse_answer(&bytes)
        })
    }
}

/// 读控制面的回答：那一句得是一行、不太长。
fn parse_answer(bytes: &[u8]) -> Result<FocusAnswer, FocusFailure> {
    let response: FocusResponse =
        serde_json::from_slice(bytes).map_err(|_| FocusFailure::InvalidResponse)?;
    if response.text.chars().count() > MAX_FOCUS_CHARACTERS
        || response.text.chars().any(char::is_control)
    {
        return Err(FocusFailure::InvalidResponse);
    }
    Ok(FocusAnswer {
        text: response.text,
        changed: response.changed,
    })
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    #[test]
    fn 请求目标和正文的写法() {
        let catalog = RoomCatalogId::from_uuid(Uuid::from_u128(7));
        assert_eq!(
            focus_target(catalog),
            "/devices/current/rooms/00000000-0000-0000-0000-000000000007/focus"
        );
        let body = serde_json::to_value(FocusBody {
            agent_id: "a".to_owned(),
            agent_instance_id: "b".to_owned(),
            text: "写测试",
        })
        .unwrap();
        assert_eq!(
            body,
            serde_json::json!({ "agentId": "a", "agentInstanceId": "b", "text": "写测试" })
        );
    }

    #[test]
    fn 回答照状态码分_那一句不像样的不认() {
        assert_eq!(
            parse_answer(r#"{"text":"写测试","changed":true}"#.as_bytes()),
            Ok(FocusAnswer {
                text: "写测试".to_owned(),
                changed: true,
            })
        );
        assert_eq!(
            parse_answer(br#"{"text":"a\nb","changed":true}"#),
            Err(FocusFailure::InvalidResponse)
        );
        assert_eq!(
            parse_answer(br#"{"text":"","changed":false,"extra":1}"#),
            Err(FocusFailure::InvalidResponse)
        );
        assert_eq!(failure_for(StatusCode::NOT_FOUND), FocusFailure::NoRoles);
        assert_eq!(failure_for(StatusCode::CONFLICT), FocusFailure::Archived);
        assert_eq!(
            failure_for(StatusCode::TOO_MANY_REQUESTS),
            FocusFailure::RateLimited
        );
        assert_eq!(
            failure_for(StatusCode::BAD_GATEWAY),
            FocusFailure::Unavailable
        );
    }
}
