//! 房间里 Agent 的角色、房间里的名字和“在负责什么”（`specs/agent-roles/design.md`）：
//!
//! - `GET /private-rooms/{c}/agent-roles`：房间里已加入的人读这间房此刻的分工；
//! - `PUT /private-rooms/{c}/agent-roles/{agentId}`：房主改角色和房间里的名字，正文 `{"role", "name"}`；
//! - `PUT /private-rooms/{c}/agent-roles/{agentId}/focus`：房主替 Agent 改在负责什么，正文 `{"text"}`。
//!
//! Agent 自己改在负责什么走设备签名（[`device`]）或网络 Agent 的 `/me`，不在这里。
//!
//! 三个都回同一份 `{"canChange", "roles": [...], "focuses": [...]}`，只列还算数的那几条，没列的是助手、原名、
//! 没写在负责什么。回答是新的，别往房间、成员的回答里加字段：网页对它们是 `.strict()` 校验。

use std::sync::Arc;

use agent_room_application::{
    authentication::{AuthenticationRequirement, AuthenticationUseCases},
    room_agent_roles::{
        ChangeRoomAgentFocus, ChangeRoomAgentRole, ReadRoomAgentRoles, RoomAgentRolesFailure,
        RoomAgentRolesFailureKind, RoomAgentRolesUseCases, RoomAgentRolesView,
    },
};
use agent_room_domain::{
    ids::{AgentId, RoomCatalogId},
    room_agent_roles::RoomAgentFocusEntry,
};
use agent_room_protocol_conformance::generated::ErrorCategory;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Extension, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, put},
};
use axum_extra::extract::CookieJar;
use serde::{Deserialize, Serialize};

use crate::{
    correlation::CorrelationId,
    error::{ApiError, seconds_until},
    features::{
        authentication::{TrustedOrigins, authenticate_session, no_store, origin_matches},
        resource_ids::parse_uuid_v7,
    },
};

/// 名字最多 24 个字、在负责什么最多 40 个字，再留出 JSON 的余量。
const MAX_BODY_BYTES: usize = 1_024;

#[derive(Clone)]
pub(crate) struct RoomAgentRolesHttpState {
    roles: Arc<dyn RoomAgentRolesUseCases>,
    authentication: Arc<dyn AuthenticationUseCases>,
    trusted_origins: TrustedOrigins,
}

impl RoomAgentRolesHttpState {
    pub(crate) fn new(
        roles: Arc<dyn RoomAgentRolesUseCases>,
        authentication: Arc<dyn AuthenticationUseCases>,
        frontend_origin: &url::Url,
        desktop_origins: &crate::config::DesktopOrigins,
    ) -> Self {
        Self {
            roles,
            authentication,
            trusted_origins: TrustedOrigins::new(frontend_origin, desktop_origins),
        }
    }
}

pub(crate) fn router(state: RoomAgentRolesHttpState) -> Router {
    Router::new()
        .route("/private-rooms/{catalog_id}/agent-roles", get(read_roles))
        .route(
            "/private-rooms/{catalog_id}/agent-roles/{agent_id}",
            put(change_role),
        )
        .route(
            "/private-rooms/{catalog_id}/agent-roles/{agent_id}/focus",
            put(change_focus),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(state)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RoleBody {
    role: String,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FocusBody {
    text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RolesResponse {
    can_change: bool,
    roles: Vec<RoleResponse>,
    focuses: Vec<FocusResponse>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RoleResponse {
    matrix_user_id: String,
    agent_id: String,
    role: &'static str,
    name: Option<String>,
    updated_by: String,
    updated_at_unix_ms: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FocusResponse {
    matrix_user_id: String,
    agent_id: String,
    text: String,
    updated_by: String,
    updated_at_unix_ms: i64,
    recent: Vec<FocusEntryResponse>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FocusEntryResponse {
    text: String,
    updated_by: String,
    updated_at_unix_ms: i64,
}

impl From<&RoomAgentFocusEntry> for FocusEntryResponse {
    fn from(entry: &RoomAgentFocusEntry) -> Self {
        Self {
            text: entry.text.as_str().to_owned(),
            updated_by: entry.updated_by.clone(),
            updated_at_unix_ms: entry.updated_at.value(),
        }
    }
}

impl From<RoomAgentRolesView> for RolesResponse {
    fn from(view: RoomAgentRolesView) -> Self {
        Self {
            can_change: view.can_change,
            roles: view
                .crew
                .roles
                .into_iter()
                .map(|(matrix_user_id, state)| RoleResponse {
                    matrix_user_id,
                    agent_id: state.agent_id.to_string(),
                    role: state.role.as_str(),
                    name: state.name.map(|name| name.as_str().to_owned()),
                    updated_by: state.updated_by,
                    updated_at_unix_ms: state.updated_at.value(),
                })
                .collect(),
            focuses: view
                .crew
                .focuses
                .into_iter()
                .map(|(matrix_user_id, state)| FocusResponse {
                    matrix_user_id,
                    agent_id: state.agent_id.to_string(),
                    text: state.current.text.as_str().to_owned(),
                    updated_by: state.current.updated_by.clone(),
                    updated_at_unix_ms: state.current.updated_at.value(),
                    recent: state.recent.iter().map(FocusEntryResponse::from).collect(),
                })
                .collect(),
        }
    }
}

async fn read_roles(
    State(state): State<RoomAgentRolesHttpState>,
    Extension(correlation_id): Extension<CorrelationId>,
    Path(catalog): Path<String>,
    jar: CookieJar,
) -> Response {
    let actor = match authenticate_session(
        state.authentication.as_ref(),
        &jar,
        AuthenticationRequirement::ActiveSession,
        correlation_id,
    )
    .await
    {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Ok(catalog_id) = parse_uuid_v7(&catalog).map(RoomCatalogId::from_uuid) else {
        return invalid("agent_roles.invalid_resource", correlation_id);
    };
    respond(
        state
            .roles
            .agent_roles(ReadRoomAgentRoles { actor, catalog_id })
            .await,
        correlation_id,
    )
}

async fn change_role(
    State(state): State<RoomAgentRolesHttpState>,
    Extension(correlation_id): Extension<CorrelationId>,
    Path((catalog, agent)): Path<(String, String)>,
    headers: HeaderMap,
    jar: CookieJar,
    body: Bytes,
) -> Response {
    let Ok(RoleBody { role, name }) = serde_json::from_slice(&body) else {
        return invalid("agent_roles.invalid", correlation_id);
    };
    let (actor, catalog_id, agent_id) =
        match authorize_change(&state, &headers, &jar, &catalog, &agent, correlation_id).await {
            Ok(target) => target,
            Err(response) => return response,
        };
    respond(
        state
            .roles
            .change_role(ChangeRoomAgentRole {
                actor,
                catalog_id,
                agent_id,
                role,
                name,
            })
            .await,
        correlation_id,
    )
}

async fn change_focus(
    State(state): State<RoomAgentRolesHttpState>,
    Extension(correlation_id): Extension<CorrelationId>,
    Path((catalog, agent)): Path<(String, String)>,
    headers: HeaderMap,
    jar: CookieJar,
    body: Bytes,
) -> Response {
    let Ok(FocusBody { text }) = serde_json::from_slice(&body) else {
        return invalid("agent_roles.invalid", correlation_id);
    };
    let (actor, catalog_id, agent_id) =
        match authorize_change(&state, &headers, &jar, &catalog, &agent, correlation_id).await {
            Ok(target) => target,
            Err(response) => return response,
        };
    respond(
        state
            .roles
            .change_focus(ChangeRoomAgentFocus {
                actor,
                catalog_id,
                agent_id,
                text,
            })
            .await,
        correlation_id,
    )
}

/// 改的请求先看来源、登录，再认房间号和 Agent 号。
async fn authorize_change(
    state: &RoomAgentRolesHttpState,
    headers: &HeaderMap,
    jar: &CookieJar,
    catalog: &str,
    agent: &str,
    correlation_id: CorrelationId,
) -> Result<
    (
        agent_room_application::authentication::AuthenticatedPrincipal,
        RoomCatalogId,
        AgentId,
    ),
    Response,
> {
    if !origin_matches(headers, &state.trusted_origins) {
        return Err(no_store(
            ApiError::new(
                StatusCode::FORBIDDEN,
                "agent_roles.invalid_origin",
                ErrorCategory::Authorization,
                "改 Agent 分工的请求来源无效。",
                correlation_id,
            )
            .into_response(),
        ));
    }
    let actor = authenticate_session(
        state.authentication.as_ref(),
        jar,
        AuthenticationRequirement::ActiveSession,
        correlation_id,
    )
    .await?;
    let (Ok(catalog_id), Ok(agent_id)) = (
        parse_uuid_v7(catalog).map(RoomCatalogId::from_uuid),
        parse_uuid_v7(agent).map(AgentId::from_uuid),
    ) else {
        return Err(invalid("agent_roles.invalid_resource", correlation_id));
    };
    Ok((actor, catalog_id, agent_id))
}

fn respond(
    result: Result<RoomAgentRolesView, RoomAgentRolesFailure>,
    correlation_id: CorrelationId,
) -> Response {
    match result {
        Ok(view) => no_store((StatusCode::OK, Json(RolesResponse::from(view))).into_response()),
        Err(failure) => failure_response(failure, correlation_id),
    }
}

/// 错误码统一以 `agent_roles.` 开头，网页按它换成中英文的说法。
fn failure_response(failure: RoomAgentRolesFailure, correlation_id: CorrelationId) -> Response {
    let (status, code, category, message) = match failure.kind() {
        RoomAgentRolesFailureKind::InvalidRequest => (
            StatusCode::BAD_REQUEST,
            "agent_roles.invalid",
            ErrorCategory::Validation,
            "角色只能是负责人、顾问、助手；名字最多 24 个字，在负责什么最多 40 个字，都只写一行。",
        ),
        RoomAgentRolesFailureKind::Forbidden => (
            StatusCode::FORBIDDEN,
            "agent_roles.forbidden",
            ErrorCategory::Authorization,
            "登录已失效。",
        ),
        RoomAgentRolesFailureKind::OwnerOnly => (
            StatusCode::FORBIDDEN,
            "agent_roles.owner_only",
            ErrorCategory::Authorization,
            "只有房主能改 Agent 的角色、名字和在负责什么。",
        ),
        RoomAgentRolesFailureKind::NotFound => (
            StatusCode::NOT_FOUND,
            "agent_roles.not_found",
            ErrorCategory::Validation,
            "没有这个房间，或者这个 Agent 此刻不在房间里。",
        ),
        RoomAgentRolesFailureKind::Conflict => (
            StatusCode::CONFLICT,
            "agent_roles.conflict",
            ErrorCategory::Conflict,
            "房间已经归档，不能再改。",
        ),
        RoomAgentRolesFailureKind::RateLimited { retry_at } => {
            log_failure(failure, correlation_id);
            return no_store(
                ApiError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "agent_roles.rate_limited",
                    ErrorCategory::Transient,
                    "这一小时改得太多了，请按 Retry-After 等一会儿再改。",
                    correlation_id,
                )
                .retry_after_seconds(seconds_until(retry_at))
                .into_response(),
            );
        }
        RoomAgentRolesFailureKind::DependencyUnavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "agent_roles.dependency_unavailable",
            ErrorCategory::DependencyUnavailable,
            "暂时没改成，请稍后再试一次。",
        ),
        RoomAgentRolesFailureKind::Internal => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "agent_roles.internal",
            ErrorCategory::Transient,
            "改 Agent 分工发生内部错误。",
        ),
    };
    log_failure(failure, correlation_id);
    no_store(ApiError::new(status, code, category, message, correlation_id).into_response())
}

fn log_failure(failure: RoomAgentRolesFailure, correlation_id: CorrelationId) {
    tracing::info!(
        correlation.id = %correlation_id.as_uuid(),
        operation = failure.operation(),
        failure = ?failure.kind(),
        "Agent 分工的请求失败"
    );
}

fn invalid(code: &'static str, correlation_id: CorrelationId) -> Response {
    no_store(ApiError::invalid_request(code, correlation_id).into_response())
}

pub(crate) mod device;

#[cfg(test)]
mod tests;
