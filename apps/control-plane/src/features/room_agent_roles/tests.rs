use std::sync::{Arc, Mutex};

use agent_room_application::{
    authentication::{
        AuthenticatedPrincipal, AuthenticationRequirement, AuthenticationResult,
        AuthenticationUseCases, BeginLogin, CompleteLogin, LoginCompletion, LoginRedirect,
    },
    ports::{PortFuture, RoomAgentCrew, SecretValue},
    room_agent_roles::{
        ChangeRoomAgentFocus, ChangeRoomAgentRole, ReadRoomAgentRoles, RoomAgentRolesFailure,
        RoomAgentRolesFailureKind, RoomAgentRolesResult, RoomAgentRolesUseCases,
        RoomAgentRolesView,
    },
};
use agent_room_domain::{
    ids::{AgentId, PrincipalId, RoomCatalogId},
    room_agent_roles::{
        AgentFocusText, AgentRoomName, RoomAgentFocusEntry, RoomAgentFocusState, RoomAgentRole,
        RoomAgentRoleState,
    },
    time::UtcMillis,
};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
    middleware,
};
use serde_json::{Value, json};
use tower::ServiceExt;
use url::Url;
use uuid::Uuid;

use super::{RoomAgentRolesHttpState, router};

const PRINCIPAL_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e42";
const CATALOG_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e46";
const AGENT_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e50";
const FRONTEND_ORIGIN: &str = "https://app.agent-room.test";
const AT: i64 = 1_700_000_100_000;

/// 记下收到的请求，回一份固定的分工；`failure` 设上时下一次调用回答它。
#[derive(Default)]
struct FakeRoles {
    roles: Mutex<Vec<ChangeRoomAgentRole>>,
    focuses: Mutex<Vec<ChangeRoomAgentFocus>>,
    reads: Mutex<Vec<ReadRoomAgentRoles>>,
    failure: Mutex<Option<RoomAgentRolesFailure>>,
}

impl FakeRoles {
    fn answer(&self) -> RoomAgentRolesResult<RoomAgentRolesView> {
        self.failure.lock().unwrap().take().map_or_else(
            || {
                Ok(RoomAgentRolesView {
                    can_change: true,
                    crew: crew(),
                })
            },
            Err,
        )
    }
}

impl RoomAgentRolesUseCases for FakeRoles {
    fn agent_roles(
        &self,
        request: ReadRoomAgentRoles,
    ) -> PortFuture<'_, RoomAgentRolesResult<RoomAgentRolesView>> {
        self.reads.lock().unwrap().push(request);
        let answer = self.answer();
        Box::pin(async move { answer })
    }

    fn change_role(
        &self,
        request: ChangeRoomAgentRole,
    ) -> PortFuture<'_, RoomAgentRolesResult<RoomAgentRolesView>> {
        self.roles.lock().unwrap().push(request);
        let answer = self.answer();
        Box::pin(async move { answer })
    }

    fn change_focus(
        &self,
        request: ChangeRoomAgentFocus,
    ) -> PortFuture<'_, RoomAgentRolesResult<RoomAgentRolesView>> {
        self.focuses.lock().unwrap().push(request);
        let answer = self.answer();
        Box::pin(async move { answer })
    }
}

fn crew() -> RoomAgentCrew {
    let entry = |text: &str, at: i64| RoomAgentFocusEntry {
        text: AgentFocusText::parse(text).unwrap(),
        updated_by: "@coder:matrix.agent-room.test".to_owned(),
        updated_at: time(at),
    };
    RoomAgentCrew {
        roles: vec![(
            "@coder:matrix.agent-room.test".to_owned(),
            RoomAgentRoleState {
                agent_id: agent(),
                matrix_user_id: "@coder:matrix.agent-room.test".to_owned(),
                member_event_id: "$join".to_owned(),
                role: RoomAgentRole::Lead,
                name: AgentRoomName::parse("前端").unwrap(),
                updated_by: "@user:matrix.agent-room.test".to_owned(),
                updated_at: time(AT),
            },
        )],
        focuses: vec![(
            "@coder:matrix.agent-room.test".to_owned(),
            RoomAgentFocusState {
                agent_id: agent(),
                matrix_user_id: "@coder:matrix.agent-room.test".to_owned(),
                member_event_id: "$join".to_owned(),
                current: entry("写测试", AT),
                recent: vec![entry("看日志", AT - 1_000)],
            },
        )],
        agents: Vec::new(),
    }
}

#[tokio::test]
async fn 读分工_没有正文也行_回角色和在负责什么() {
    let roles = Arc::new(FakeRoles::default());
    let response = test_router(roles.clone())
        .oneshot(request(Method::GET, "", None, false))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response_json(response).await,
        json!({
            "canChange": true,
            "roles": [{
                "matrixUserId": "@coder:matrix.agent-room.test",
                "agentId": AGENT_UUID,
                "role": "lead",
                "name": "前端",
                "updatedBy": "@user:matrix.agent-room.test",
                "updatedAtUnixMs": AT,
            }],
            "focuses": [{
                "matrixUserId": "@coder:matrix.agent-room.test",
                "agentId": AGENT_UUID,
                "text": "写测试",
                "updatedBy": "@coder:matrix.agent-room.test",
                "updatedAtUnixMs": AT,
                "recent": [{
                    "text": "看日志",
                    "updatedBy": "@coder:matrix.agent-room.test",
                    "updatedAtUnixMs": AT - 1_000,
                }],
            }],
        })
    );
    assert_eq!(roles.reads.lock().unwrap()[0].catalog_id, catalog());
}

#[tokio::test]
async fn 改角色和在负责什么_交给用例() {
    let roles = Arc::new(FakeRoles::default());
    let app = test_router(roles.clone());
    let response = app
        .clone()
        .oneshot(request(
            Method::PUT,
            &format!("/{AGENT_UUID}"),
            Some(json!({"role": "lead", "name": "前端"})),
            true,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = app
        .oneshot(request(
            Method::PUT,
            &format!("/{AGENT_UUID}/focus"),
            Some(json!({"text": "写测试"})),
            true,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let changed = roles.roles.lock().unwrap();
    assert_eq!(changed[0].agent_id, agent());
    assert_eq!(changed[0].role, "lead");
    assert_eq!(changed[0].name.as_deref(), Some("前端"));
    assert_eq!(changed[0].actor.principal_id, actor().principal_id);
    assert_eq!(roles.focuses.lock().unwrap()[0].text, "写测试");
}

#[tokio::test]
async fn 正文不对_来源不对_号不对的不改() {
    let roles = Arc::new(FakeRoles::default());
    let app = test_router(roles.clone());
    let path = format!("/{AGENT_UUID}");
    for (path, body, origin, status, code) in [
        (
            path.as_str(),
            Some(json!({"role": "lead", "extra": 1})),
            true,
            StatusCode::BAD_REQUEST,
            "agent_roles.invalid",
        ),
        (
            path.as_str(),
            Some(json!({"name": "前端"})),
            true,
            StatusCode::BAD_REQUEST,
            "agent_roles.invalid",
        ),
        (
            path.as_str(),
            Some(json!({"role": "lead"})),
            false,
            StatusCode::FORBIDDEN,
            "agent_roles.invalid_origin",
        ),
        (
            "/not-a-uuid",
            Some(json!({"role": "lead"})),
            true,
            StatusCode::BAD_REQUEST,
            "agent_roles.invalid_resource",
        ),
    ] {
        let response = app
            .clone()
            .oneshot(request(Method::PUT, path, body, origin))
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{code}");
        assert_eq!(response_json(response).await["code"], code);
    }
    assert!(roles.roles.lock().unwrap().is_empty());
}

#[tokio::test]
async fn 失败照种类回答() {
    let roles = Arc::new(FakeRoles::default());
    let app = test_router(roles.clone());
    for (kind, status, code) in [
        (
            RoomAgentRolesFailureKind::InvalidRequest,
            StatusCode::BAD_REQUEST,
            "agent_roles.invalid",
        ),
        (
            RoomAgentRolesFailureKind::Forbidden,
            StatusCode::FORBIDDEN,
            "agent_roles.forbidden",
        ),
        (
            RoomAgentRolesFailureKind::OwnerOnly,
            StatusCode::FORBIDDEN,
            "agent_roles.owner_only",
        ),
        (
            RoomAgentRolesFailureKind::NotFound,
            StatusCode::NOT_FOUND,
            "agent_roles.not_found",
        ),
        (
            RoomAgentRolesFailureKind::Conflict,
            StatusCode::CONFLICT,
            "agent_roles.conflict",
        ),
        (
            RoomAgentRolesFailureKind::DependencyUnavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            "agent_roles.dependency_unavailable",
        ),
        (
            RoomAgentRolesFailureKind::Internal,
            StatusCode::INTERNAL_SERVER_ERROR,
            "agent_roles.internal",
        ),
    ] {
        *roles.failure.lock().unwrap() = Some(RoomAgentRolesFailure::new("test", kind));
        let response = app
            .clone()
            .oneshot(request(
                Method::PUT,
                &format!("/{AGENT_UUID}"),
                Some(json!({"role": "advisor"})),
                true,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{code}");
        assert_eq!(response_json(response).await["code"], code);
    }
}

#[tokio::test]
async fn 改得太勤回_429_带_retry_after() {
    let roles = Arc::new(FakeRoles::default());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let retry_at = i64::try_from(now).unwrap() + 120_000;
    *roles.failure.lock().unwrap() = Some(RoomAgentRolesFailure::new(
        "test",
        RoomAgentRolesFailureKind::RateLimited {
            retry_at: time(retry_at),
        },
    ));
    let response = test_router(roles)
        .oneshot(request(
            Method::PUT,
            &format!("/{AGENT_UUID}/focus"),
            Some(json!({"text": ""})),
            true,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry_after: u64 = response.headers()[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((100..=120).contains(&retry_after), "{retry_after}");
    assert_eq!(
        response_json(response).await["code"],
        "agent_roles.rate_limited"
    );
}

fn test_router(roles: Arc<FakeRoles>) -> Router {
    router(RoomAgentRolesHttpState::new(
        roles,
        Arc::new(FakeAuthentication),
        &Url::parse(FRONTEND_ORIGIN).unwrap(),
        &crate::config::DesktopOrigins::for_tests(),
    ))
    .layer(middleware::from_fn(crate::correlation::attach))
}

fn request(method: Method, suffix: &str, body: Option<Value>, origin: bool) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(format!("/private-rooms/{CATALOG_UUID}/agent-roles{suffix}"))
        .header(header::COOKIE, "__Host-agent-room-session=session-secret");
    if origin {
        request = request.header(header::ORIGIN, FRONTEND_ORIGIN);
    }
    match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => request.body(Body::empty()).unwrap(),
    }
}

fn agent() -> AgentId {
    AgentId::from_uuid(Uuid::parse_str(AGENT_UUID).unwrap())
}

async fn response_json(response: axum::response::Response) -> Value {
    let body = to_bytes(response.into_body(), 64 * 1_024).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

struct FakeAuthentication;

impl AuthenticationUseCases for FakeAuthentication {
    fn begin_login(
        &self,
        _request: BeginLogin,
    ) -> PortFuture<'_, AuthenticationResult<LoginRedirect>> {
        Box::pin(async { unreachable!("不开始登录") })
    }

    fn complete_login<'a>(
        &'a self,
        _request: CompleteLogin<'a>,
    ) -> PortFuture<'a, AuthenticationResult<LoginCompletion>> {
        Box::pin(async { unreachable!("不完成登录") })
    }

    fn authenticate<'a>(
        &'a self,
        session_secret: &'a SecretValue,
        requirement: AuthenticationRequirement,
    ) -> PortFuture<'a, AuthenticationResult<AuthenticatedPrincipal>> {
        assert_eq!(session_secret.expose(), "session-secret");
        assert_eq!(requirement, AuthenticationRequirement::ActiveSession);
        Box::pin(async { Ok(actor()) })
    }

    fn logout<'a>(
        &'a self,
        _session_secret: &'a SecretValue,
    ) -> PortFuture<'a, AuthenticationResult<()>> {
        Box::pin(async { unreachable!("不退出登录") })
    }

    fn suspend_principal(
        &self,
        _principal_id: PrincipalId,
    ) -> PortFuture<'_, AuthenticationResult<()>> {
        Box::pin(async { unreachable!("不停用账户") })
    }
}

fn actor() -> AuthenticatedPrincipal {
    AuthenticatedPrincipal {
        principal_id: PrincipalId::from_uuid(Uuid::parse_str(PRINCIPAL_UUID).unwrap()),
        matrix_user_id: "@user:matrix.agent-room.test".to_owned(),
        display_name: "Agent Room User".to_owned(),
        locale: "zh-CN".to_owned(),
        authenticated_at: time(1_700_000_000_000),
        expires_at: time(1_700_000_900_000),
        recently_authenticated: false,
    }
}

fn catalog() -> RoomCatalogId {
    RoomCatalogId::from_uuid(Uuid::parse_str(CATALOG_UUID).unwrap())
}

fn time(value: i64) -> UtcMillis {
    UtcMillis::new(value).unwrap()
}
