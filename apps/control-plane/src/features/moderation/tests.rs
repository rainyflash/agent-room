use std::sync::{Arc, Mutex};

use agent_room_application::{
    authentication::{
        AuthenticatedPrincipal, AuthenticationRequirement, AuthenticationResult,
        AuthenticationUseCases, BeginLogin, CompleteLogin, LoginCompletion, LoginRedirect,
    },
    moderation::{
        ApplyModerationAction, CloseModerationCase, InspectModerationCapabilities,
        ListModerationAudit, ListMyModerationCases, ListPublicModerationCases, ListRoomModeration,
        ListRoomModerationCases, ModerationCapabilities, ModerationFailure, ModerationFailureKind,
        ModerationResult, ModerationUseCases, ReverseModerationAction, SubmitModerationReport,
    },
    ports::{PortFuture, PublicModerationCase, SecretValue},
};
use agent_room_domain::{
    ids::{AuditEventId, ModerationActionId, ModerationCaseId, PrincipalId, RoomCatalogId},
    moderation::{
        ModerationAction, ModerationActionKind, ModerationAuditEvent, ModerationAuditOutcome,
        ModerationCase, ModerationCaseOutcome, ModerationEvidence, ModerationReason,
        ModerationTarget, ModerationTargetKind,
    },
    rooms::RoomCatalogKind,
    time::UtcMillis,
};
use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
    middleware,
};
use axum_extra::extract::cookie::Cookie;
use serde_json::{Value, json};
use tower::ServiceExt;
use url::Url;
use uuid::Uuid;

use super::{ModerationHttpState, router};

const PRINCIPAL_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e42";
const CATALOG_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e46";
const CASE_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e47";
const ACTION_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e48";
const AUDIT_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e49";
const FRONTEND_ORIGIN: &str = "https://app.agent-room.test";

#[derive(Default)]
struct FakeModeration {
    capabilities: Mutex<Option<InspectModerationCapabilities>>,
    report: Mutex<Option<SubmitModerationReport>>,
    room_cases: Mutex<Option<ListRoomModerationCases>>,
    action: Mutex<Option<ApplyModerationAction>>,
    reversal: Mutex<Option<ReverseModerationAction>>,
    audit: Mutex<Option<ListModerationAudit>>,
    closing: Mutex<Option<CloseModerationCase>>,
    /// 设上时落动作、撤回都回答它。
    refusal: Mutex<Option<ModerationFailure>>,
}

impl ModerationUseCases for FakeModeration {
    fn inspect_capabilities(
        &self,
        request: InspectModerationCapabilities,
    ) -> PortFuture<'_, ModerationResult<ModerationCapabilities>> {
        *self.capabilities.lock().expect("治理能力请求锁可用") = Some(request);
        Box::pin(async {
            Ok(ModerationCapabilities {
                can_moderate_room: false,
                can_read_audit: false,
            })
        })
    }

    fn submit_report(
        &self,
        request: SubmitModerationReport,
    ) -> PortFuture<'_, ModerationResult<ModerationCase>> {
        *self.report.lock().expect("举报请求锁可用") = Some(request);
        Box::pin(async { Ok(case()) })
    }

    fn list_my_cases(
        &self,
        _request: ListMyModerationCases,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationCase>>> {
        Box::pin(async { Ok(vec![case()]) })
    }

    fn list_room_cases(
        &self,
        request: ListRoomModerationCases,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationCase>>> {
        *self.room_cases.lock().expect("房间案件请求锁可用") = Some(request);
        Box::pin(async { Ok(vec![case()]) })
    }

    fn list_public_cases(
        &self,
        _request: ListPublicModerationCases,
    ) -> PortFuture<'_, ModerationResult<Option<Vec<PublicModerationCase>>>> {
        // 设了拒绝时当作不是平台治理的人。
        let reviewer = self.refusal.lock().expect("拒绝锁可用").is_none();
        Box::pin(async move {
            Ok(reviewer.then(|| {
                vec![PublicModerationCase {
                    case: case(),
                    room_catalog_id: catalog_id(),
                    room_kind: RoomCatalogKind::PrivateRoom,
                    room_name: "Rust 求助台".to_owned(),
                    parent_room_catalog_id: None,
                }]
            }))
        })
    }

    fn close_case(
        &self,
        request: CloseModerationCase,
    ) -> PortFuture<'_, ModerationResult<ModerationCase>> {
        let outcome = request.outcome;
        *self.closing.lock().expect("结案请求锁可用") = Some(request);
        Box::pin(async move {
            let mut closed = case();
            closed
                .close(outcome, time(1_700_000_100_000))
                .expect("能结");
            Ok(closed)
        })
    }

    fn apply_action(
        &self,
        request: ApplyModerationAction,
    ) -> PortFuture<'_, ModerationResult<ModerationAction>> {
        *self.action.lock().expect("动作请求锁可用") = Some(request);
        let refusal = *self.refusal.lock().expect("拒绝锁可用");
        Box::pin(async move { refusal.map_or_else(|| Ok(applied_action()), Err) })
    }

    fn reverse_action(
        &self,
        request: ReverseModerationAction,
    ) -> PortFuture<'_, ModerationResult<ModerationAction>> {
        *self.reversal.lock().expect("撤销请求锁可用") = Some(request);
        let refusal = *self.refusal.lock().expect("拒绝锁可用");
        Box::pin(async move { refusal.map_or_else(|| Ok(reversed_action()), Err) })
    }

    fn list_room_actions(
        &self,
        _request: ListRoomModeration,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationAction>>> {
        Box::pin(async { Ok(vec![applied_action()]) })
    }

    fn list_audit(
        &self,
        request: ListModerationAudit,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationAuditEvent>>> {
        *self.audit.lock().expect("审计请求锁可用") = Some(request);
        Box::pin(async { Ok(vec![audit_event()]) })
    }
}

#[tokio::test]
async fn 治理能力投影对普通成员返回显式否定而不制造权限错误() {
    let moderation = Arc::new(FakeModeration::default());
    let authentication = Arc::new(FakeAuthentication::default());
    let response = test_router(moderation.clone(), authentication.clone())
        .oneshot(session_request(
            Method::GET,
            &format!("/rooms/{CATALOG_UUID}/moderation/capabilities"),
            &json!({}),
            false,
            None,
        ))
        .await
        .expect("治理能力路由可调用");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = response_json(response).await;
    assert_eq!(body["canModerateRoom"], false);
    assert_eq!(body["canReadAudit"], false);
    assert_eq!(
        moderation
            .capabilities
            .lock()
            .expect("治理能力请求锁可用")
            .as_ref()
            .expect("治理能力用例已调用")
            .room_catalog_id,
        catalog_id()
    );
    assert_eq!(
        authentication
            .requirements
            .lock()
            .expect("认证要求锁可用")
            .as_slice(),
        &[AuthenticationRequirement::ActiveSession]
    );
}

#[derive(Default)]
struct FakeAuthentication {
    requirements: Mutex<Vec<AuthenticationRequirement>>,
}

impl AuthenticationUseCases for FakeAuthentication {
    fn begin_login(
        &self,
        _request: BeginLogin,
    ) -> PortFuture<'_, AuthenticationResult<LoginRedirect>> {
        Box::pin(async { unreachable!("治理路由不会开始登录") })
    }

    fn complete_login<'a>(
        &'a self,
        _request: CompleteLogin<'a>,
    ) -> PortFuture<'a, AuthenticationResult<LoginCompletion>> {
        Box::pin(async { unreachable!("治理路由不会完成登录") })
    }

    fn authenticate<'a>(
        &'a self,
        session_secret: &'a SecretValue,
        requirement: AuthenticationRequirement,
    ) -> PortFuture<'a, AuthenticationResult<AuthenticatedPrincipal>> {
        assert_eq!(session_secret.expose(), "session-secret");
        self.requirements
            .lock()
            .expect("认证要求锁可用")
            .push(requirement);
        Box::pin(async { Ok(actor()) })
    }

    fn logout<'a>(
        &'a self,
        _session_secret: &'a SecretValue,
    ) -> PortFuture<'a, AuthenticationResult<()>> {
        Box::pin(async { unreachable!("治理路由不会注销") })
    }

    fn suspend_principal(
        &self,
        _principal_id: PrincipalId,
    ) -> PortFuture<'_, AuthenticationResult<()>> {
        Box::pin(async { unreachable!("治理路由不会暂停主体") })
    }
}

#[tokio::test]
async fn 公共空间的举报带上房间_不是平台治理的人回空队列() {
    let moderation = Arc::new(FakeModeration::default());
    let authentication = Arc::new(FakeAuthentication::default());
    let app = test_router(moderation.clone(), authentication);
    let response = app
        .clone()
        .oneshot(session_request(
            Method::GET,
            "/moderation/public-cases",
            &json!({}),
            false,
            None,
        ))
        .await
        .expect("队列路由可调用");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = response_json(response).await;
    assert_eq!(body["reviewer"], true);
    assert_eq!(body["cases"][0]["caseId"], CASE_UUID);
    assert_eq!(body["cases"][0]["state"], "open");
    assert_eq!(body["cases"][0]["room"]["catalogId"], CATALOG_UUID);
    assert_eq!(body["cases"][0]["room"]["kind"], "private_room");
    assert_eq!(body["cases"][0]["room"]["name"], "Rust 求助台");
    assert_eq!(body["cases"][0]["room"]["parentCatalogId"], Value::Null);

    *moderation.refusal.lock().expect("拒绝锁可用") = Some(ModerationFailure::new(
        "moderation.list_public_cases",
        ModerationFailureKind::Forbidden,
    ));
    let ordinary = app
        .oneshot(session_request(
            Method::GET,
            "/moderation/public-cases",
            &json!({}),
            false,
            None,
        ))
        .await
        .expect("队列路由可调用");
    assert_eq!(ordinary.status(), StatusCode::OK);
    assert_eq!(
        response_json(ordinary).await,
        json!({"reviewer": false, "cases": []})
    );
}

#[tokio::test]
async fn 结一条举报要同源_只认_resolved_和_dismissed() {
    let moderation = Arc::new(FakeModeration::default());
    let authentication = Arc::new(FakeAuthentication::default());
    let app = test_router(moderation.clone(), authentication);
    let uri = format!("/moderation/cases/{CASE_UUID}/close");

    let cross_site = app
        .clone()
        .oneshot(session_request(
            Method::POST,
            &uri,
            &json!({"outcome": "resolved"}),
            false,
            None,
        ))
        .await
        .expect("结案路由可调用");
    assert_eq!(cross_site.status(), StatusCode::FORBIDDEN);
    assert!(moderation.closing.lock().expect("结案请求锁可用").is_none());

    let unknown = app
        .clone()
        .oneshot(session_request(
            Method::POST,
            &uri,
            &json!({"outcome": "open"}),
            true,
            None,
        ))
        .await
        .expect("结案路由可调用");
    assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);

    let response = app
        .oneshot(session_request(
            Method::POST,
            &uri,
            &json!({"outcome": "dismissed"}),
            true,
            None,
        ))
        .await
        .expect("结案路由可调用");
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["state"], "dismissed");
    let request = moderation
        .closing
        .lock()
        .expect("结案请求锁可用")
        .clone()
        .expect("结案用例已调用");
    assert_eq!(request.case_id, case_id());
    assert_eq!(request.outcome, ModerationCaseOutcome::Dismissed);
}

#[tokio::test]
async fn 举报只映射显式证据并使用幂等案件标识() {
    let moderation = Arc::new(FakeModeration::default());
    let authentication = Arc::new(FakeAuthentication::default());
    let response = test_router(moderation.clone(), authentication.clone())
        .oneshot(session_request(
            Method::POST,
            "/moderation/cases",
            &report_body(),
            true,
            Some(CASE_UUID),
        ))
        .await
        .expect("举报路由可调用");

    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let request = moderation
        .report
        .lock()
        .expect("举报请求锁可用")
        .clone()
        .expect("举报用例已调用");
    assert_eq!(request.case_id, case_id());
    assert_eq!(
        request.evidence.matrix_event_id(),
        Some("$event:matrix.test")
    );
    assert_eq!(request.evidence.reporter_submitted_excerpt(), None);
    assert!(request.evidence.end_to_end_encrypted());
    assert_eq!(
        authentication
            .requirements
            .lock()
            .expect("认证要求锁可用")
            .as_slice(),
        &[AuthenticationRequirement::ActiveSession]
    );
}

#[tokio::test]
async fn 治理动作和撤销都要求同源近期认证与显式影响确认() {
    let moderation = Arc::new(FakeModeration::default());
    let authentication = Arc::new(FakeAuthentication::default());
    let app = test_router(moderation.clone(), authentication.clone());
    let applied = app
        .clone()
        .oneshot(session_request(
            Method::POST,
            &format!("/rooms/{CATALOG_UUID}/moderation/actions"),
            &action_body(),
            true,
            Some(ACTION_UUID),
        ))
        .await
        .expect("动作路由可调用");
    let reversed = app
        .oneshot(session_request(
            Method::DELETE,
            &format!("/moderation/actions/{ACTION_UUID}"),
            &json!({ "impactAcknowledged": true }),
            true,
            None,
        ))
        .await
        .expect("撤销路由可调用");

    assert_eq!(applied.status(), StatusCode::CREATED);
    assert_eq!(reversed.status(), StatusCode::OK);
    let action = moderation
        .action
        .lock()
        .expect("动作请求锁可用")
        .clone()
        .expect("动作已调用");
    assert_eq!(action.action_id, action_id());
    assert_eq!(action.room_catalog_id, catalog_id());
    assert!(action.impact_acknowledged);
    assert!(
        moderation
            .reversal
            .lock()
            .expect("撤销请求锁可用")
            .as_ref()
            .expect("撤销已调用")
            .impact_acknowledged
    );
    assert_eq!(
        authentication
            .requirements
            .lock()
            .expect("认证要求锁可用")
            .as_slice(),
        &[
            AuthenticationRequirement::RecentAuthentication,
            AuthenticationRequirement::RecentAuthentication,
        ]
    );
}

#[tokio::test]
async fn 对象是管理员时回的是只有房主能做_和成员一节同一个码() {
    let moderation = Arc::new(FakeModeration::default());
    *moderation.refusal.lock().expect("拒绝锁可用") = Some(ModerationFailure::new(
        "test",
        ModerationFailureKind::OwnerOnly,
    ));
    let app = test_router(moderation, Arc::new(FakeAuthentication::default()));
    let applied = app
        .clone()
        .oneshot(session_request(
            Method::POST,
            &format!("/rooms/{CATALOG_UUID}/moderation/actions"),
            &action_body(),
            true,
            Some(ACTION_UUID),
        ))
        .await
        .expect("动作路由可调用");
    let reversed = app
        .oneshot(session_request(
            Method::DELETE,
            &format!("/moderation/actions/{ACTION_UUID}"),
            &json!({ "impactAcknowledged": true }),
            true,
            None,
        ))
        .await
        .expect("撤销路由可调用");

    for response in [applied, reversed] {
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            response_json(response).await["code"],
            "private_room.owner_only"
        );
    }
}

#[tokio::test]
async fn 房间案件队列使用路径房间并要求有效会话() {
    let moderation = Arc::new(FakeModeration::default());
    let authentication = Arc::new(FakeAuthentication::default());
    let response = test_router(moderation.clone(), authentication.clone())
        .oneshot(session_request(
            Method::GET,
            &format!("/rooms/{CATALOG_UUID}/moderation/cases"),
            &json!({}),
            false,
            None,
        ))
        .await
        .expect("房间案件路由可调用");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = response_json(response).await;
    assert_eq!(body["cases"][0]["caseId"], CASE_UUID);
    assert_eq!(
        moderation
            .room_cases
            .lock()
            .expect("房间案件请求锁可用")
            .as_ref()
            .expect("房间案件用例已调用")
            .room_catalog_id,
        catalog_id()
    );
    assert_eq!(
        authentication
            .requirements
            .lock()
            .expect("认证要求锁可用")
            .as_slice(),
        &[AuthenticationRequirement::ActiveSession]
    );
}

#[tokio::test]
async fn 审计响应只含白名单字段且不能泄漏案件正文() {
    let moderation = Arc::new(FakeModeration::default());
    let response = test_router(moderation.clone(), Arc::new(FakeAuthentication::default()))
        .oneshot(session_request(
            Method::GET,
            &format!("/moderation/audit?roomCatalogId={CATALOG_UUID}&limit=20"),
            &json!({}),
            false,
            None,
        ))
        .await
        .expect("审计路由可调用");

    assert_eq!(response.status(), StatusCode::OK);
    let payload = response_json(response).await;
    assert_eq!(payload["events"][0]["action"], "moderation.action.applied");
    assert!(payload.to_string().find("description").is_none());
    assert!(payload.to_string().find("body").is_none());
    let request = moderation
        .audit
        .lock()
        .expect("审计请求锁可用")
        .clone()
        .expect("审计已调用");
    assert_eq!(request.room_catalog_id, Some(catalog_id()));
    assert_eq!(request.limit, 20);
}

#[tokio::test]
async fn 错误来源和缺失幂等键在业务调用前失败关闭() {
    let moderation = Arc::new(FakeModeration::default());
    let mut request = session_request(
        Method::POST,
        "/moderation/cases",
        &report_body(),
        true,
        None,
    );
    request.headers_mut().insert(
        header::ORIGIN,
        header::HeaderValue::from_static("https://evil.test"),
    );
    let response = test_router(moderation.clone(), Arc::new(FakeAuthentication::default()))
        .oneshot(request)
        .await
        .expect("拒绝响应可生成");

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(moderation.report.lock().expect("举报请求锁可用").is_none());
}

fn test_router(
    moderation: Arc<FakeModeration>,
    authentication: Arc<FakeAuthentication>,
) -> axum::Router {
    router(ModerationHttpState::new(
        moderation,
        authentication,
        &Url::parse(FRONTEND_ORIGIN).expect("前端地址有效"),
        &crate::config::DesktopOrigins::for_tests(),
    ))
    .layer(middleware::from_fn(crate::correlation::attach))
}

fn session_request(
    method: Method,
    uri: &str,
    body: &Value,
    include_origin: bool,
    idempotency_key: Option<&str>,
) -> Request<Body> {
    let session = Cookie::new("__Host-agent-room-session", "session-secret");
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, session.to_string());
    if include_origin {
        request = request.header(header::ORIGIN, FRONTEND_ORIGIN);
    }
    if let Some(idempotency_key) = idempotency_key {
        request = request.header("idempotency-key", idempotency_key);
    }
    request
        .body(Body::from(body.to_string()))
        .expect("会话 HTTP 请求有效")
}

fn report_body() -> Value {
    json!({
        "targetKind": "event",
        "targetReference": "$event:matrix.test",
        "reason": "harassment",
        "description": "只描述必要事实",
        "evidence": {
            "roomCatalogId": CATALOG_UUID,
            "matrixEventId": "$event:matrix.test",
            "endToEndEncrypted": true
        }
    })
}

fn action_body() -> Value {
    json!({
        "caseId": CASE_UUID,
        "kind": "hide",
        "targetKind": "event",
        "targetReference": "$event:matrix.test",
        "reason": "harassment",
        "impactAcknowledged": true
    })
}

async fn response_json(response: axum::response::Response) -> Value {
    let body = to_bytes(response.into_body(), 64 * 1_024)
        .await
        .expect("响应正文可读取");
    serde_json::from_slice(&body).expect("响应正文是 JSON")
}

fn case() -> ModerationCase {
    ModerationCase::open(
        case_id(),
        principal_id(),
        ModerationTarget::new(ModerationTargetKind::Event, "$event:matrix.test")
            .expect("案件目标有效"),
        ModerationReason::Harassment,
        "只描述必要事实",
        ModerationEvidence::new(
            Some(catalog_id()),
            Some("$event:matrix.test".to_owned()),
            None,
            true,
        )
        .expect("证据有效"),
        time(1_700_000_000_000),
    )
    .expect("案件有效")
}

fn pending_action() -> ModerationAction {
    ModerationAction::reserve(
        action_id(),
        Some(case_id()),
        principal_id(),
        catalog_id(),
        ModerationActionKind::Hide,
        ModerationTarget::new(ModerationTargetKind::Event, "$event:matrix.test")
            .expect("动作目标有效"),
        ModerationReason::Harassment,
        time(1_700_000_000_000),
        None,
    )
    .expect("动作有效")
}

fn applied_action() -> ModerationAction {
    let mut action = pending_action();
    action.mark_applied().expect("动作可应用");
    action
}

fn reversed_action() -> ModerationAction {
    let mut action = applied_action();
    action.reverse(time(1_700_000_001_000)).expect("动作可撤销");
    action
}

fn audit_event() -> ModerationAuditEvent {
    ModerationAuditEvent::new(
        audit_id(),
        time(1_700_000_000_000),
        principal_id(),
        "moderation.action.applied",
        ModerationTarget::new(ModerationTargetKind::Event, "$event:matrix.test")
            .expect("审计目标有效"),
        ModerationAuditOutcome::Allowed,
        Some(ModerationReason::Harassment),
        audit_id(),
        Some(catalog_id()),
    )
    .expect("审计有效")
}

fn actor() -> AuthenticatedPrincipal {
    AuthenticatedPrincipal {
        principal_id: principal_id(),
        matrix_user_id: "@user:matrix.agent-room.test".to_owned(),
        display_name: "Agent Room User".to_owned(),
        locale: "zh-CN".to_owned(),
        authenticated_at: time(1_700_000_000_000),
        expires_at: time(1_700_000_900_000),
        recently_authenticated: true,
    }
}

fn principal_id() -> PrincipalId {
    PrincipalId::from_uuid(uuid(PRINCIPAL_UUID))
}

fn catalog_id() -> RoomCatalogId {
    RoomCatalogId::from_uuid(uuid(CATALOG_UUID))
}

fn case_id() -> ModerationCaseId {
    ModerationCaseId::from_uuid(uuid(CASE_UUID))
}

fn action_id() -> ModerationActionId {
    ModerationActionId::from_uuid(uuid(ACTION_UUID))
}

fn audit_id() -> AuditEventId {
    AuditEventId::from_uuid(uuid(AUDIT_UUID))
}

fn uuid(value: &str) -> Uuid {
    Uuid::parse_str(value).expect("测试 UUID 有效")
}

fn time(value: i64) -> UtcMillis {
    UtcMillis::new(value).expect("测试时间有效")
}
