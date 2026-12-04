//! 本机 Agent 自己改“在负责什么”（`specs/agent-roles/design.md` 的 A4）：Bridge 用设备签名发
//! `PUT /devices/current/rooms/{c}/focus`，正文 `{"agentId", "agentInstanceId", "text"}`，`text` 空的就是清掉。
//! 设备、连接和 Agent 得对得上，它得此刻在这间房里，由用例把关。
//!
//! 签名对着请求原样的方法、路径和正文。回答是新的，只有 Bridge 读：`{"text", "changed"}`，`changed` 为假是
//! 和眼前一样、没有再写。错误码和房主改时一样以 `agent_roles.` 开头。

use std::sync::Arc;

use agent_room_application::{
    devices::DeviceAuthorizationUseCases,
    ports::SecretFactory,
    room_agent_roles::own_focus::{AgentOwnFocusUseCases, FocusAuthor, SetOwnFocus},
};
use agent_room_domain::ids::{AgentId, AgentInstanceId, RoomCatalogId};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Extension, Path, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::put,
};
use serde::{Deserialize, Serialize};

use super::{MAX_BODY_BYTES, failure_response, invalid};
use crate::{
    correlation::CorrelationId,
    features::{
        authentication::no_store, devices::authenticate_signed_device_request,
        resource_ids::parse_uuid_v7,
    },
};

#[derive(Clone)]
pub(crate) struct AgentOwnFocusHttpState {
    pub(crate) focus: Arc<dyn AgentOwnFocusUseCases>,
    pub(crate) devices: Arc<dyn DeviceAuthorizationUseCases>,
    pub(crate) secrets: Arc<dyn SecretFactory>,
}

pub(crate) fn router(state: AgentOwnFocusHttpState) -> Router {
    Router::new()
        .route(
            "/devices/current/rooms/{catalog_id}/focus",
            put(set_own_focus),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(state)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OwnFocusBody {
    agent_id: String,
    agent_instance_id: String,
    text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OwnFocusResponse {
    text: String,
    changed: bool,
}

async fn set_own_focus(
    State(state): State<AgentOwnFocusHttpState>,
    Extension(correlation_id): Extension<CorrelationId>,
    Path(catalog): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let request_target = format!("/devices/current/rooms/{catalog}/focus");
    let Ok(catalog_id) = parse_uuid_v7(&catalog).map(RoomCatalogId::from_uuid) else {
        return invalid("agent_roles.invalid_resource", correlation_id);
    };
    let Ok(body_text) = std::str::from_utf8(&body) else {
        return invalid("agent_roles.invalid", correlation_id);
    };
    let Some((agent_id, agent_instance_id, text)) = serde_json::from_str::<OwnFocusBody>(body_text)
        .ok()
        .and_then(|body| {
            Some((
                AgentId::from_uuid(parse_uuid_v7(&body.agent_id).ok()?),
                AgentInstanceId::from_uuid(parse_uuid_v7(&body.agent_instance_id).ok()?),
                body.text,
            ))
        })
    else {
        return invalid("agent_roles.invalid", correlation_id);
    };
    let device = match authenticate_signed_device_request(
        state.devices.as_ref(),
        state.secrets.as_ref(),
        &headers,
        "PUT",
        &request_target,
        body_text,
        correlation_id,
    )
    .await
    {
        Ok(device) => device,
        Err(response) => return response,
    };
    match state
        .focus
        .set_own_focus(SetOwnFocus {
            author: FocusAuthor::Device {
                device,
                agent_instance_id,
            },
            agent_id,
            catalog_id,
            text,
        })
        .await
    {
        Ok(focus) => no_store(
            Json(OwnFocusResponse {
                text: focus.text,
                changed: focus.changed,
            })
            .into_response(),
        ),
        Err(failure) => failure_response(failure, correlation_id),
    }
}

#[cfg(test)]
mod tests;
