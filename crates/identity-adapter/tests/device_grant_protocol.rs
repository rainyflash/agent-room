use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use agent_room_application::ports::{
    OidcDeviceAssertionVerifier, OidcDeviceAuthorizationPrompt, OidcDeviceAuthorizationPromptSink,
    OidcDeviceGrantGateway, OidcDevicePromptFailure, OidcFailureKind,
};
use agent_room_identity_adapter::{DiscoveredOidcDeviceGrant, OidcDeviceGrantConfig};
use axum::{
    Json, Router,
    body::Bytes,
    extract::State,
    http::{StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{TimeDelta, Utc};
use openidconnect::{
    AccessToken, Audience, EmptyAdditionalClaims, EmptyExtraTokenFields, EndUserUsername,
    IssuerUrl, JsonWebKeyId, LanguageTag, PrivateSigningKey, StandardClaims, SubjectIdentifier,
    core::{
        CoreIdToken, CoreIdTokenClaims, CoreIdTokenFields, CoreJsonWebKeySet,
        CoreJwsSigningAlgorithm, CoreRsaPrivateSigningKey, CoreTokenResponse, CoreTokenType,
    },
};
use rsa::{
    Generate as _, PrivateKey,
    pkcs1::{EncodeRsaPrivateKey, LineEnding},
};
use serde_json::json;
use tokio::{
    net::{TcpListener, TcpSocket},
    sync::Mutex,
    task::JoinHandle,
};

const CLIENT_ID: &str = "agent-room-bridge-test";
const DEVICE_CODE: &str = "一次性设备授权码-测试专用";
const USER_CODE: &str = "ABCD-EFGH";
const TEST_KEY_ID: &str = "agent-room-device-grant-test-key";

#[derive(Debug, Clone, Copy)]
enum 断言变体 {
    有效,
    错误受众,
    复用旧登录,
    省略登录时间,
    已过期,
}

#[derive(Debug, Clone, Copy)]
enum 轮询结局 {
    批准,
    提供方错误(&'static str),
    无人批准,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum 故障端点 {
    发现,
    设备码,
    轮询,
}

/// 身份服务前的网关：上游没起来时对某个端点先回若干次错误状态和网关自己的 HTML。
#[derive(Clone)]
struct 网关故障 {
    endpoint: 故障端点,
    status: StatusCode,
    remaining: Arc<AtomicUsize>,
}

impl 网关故障 {
    fn 拦截(&self, endpoint: 故障端点) -> Option<Response> {
        if self.endpoint != endpoint {
            return None;
        }
        self.remaining
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            })
            .ok()?;
        Some(
            (
                self.status,
                [(CONTENT_TYPE, "text/html")],
                "<html><body><h1>upstream unavailable</h1></body></html>",
            )
                .into_response(),
        )
    }
}

#[derive(Clone)]
struct 提供者状态 {
    issuer: String,
    assertion_variant: 断言变体,
    poll_outcome: 轮询结局,
    poll_count: Arc<Mutex<usize>>,
    signing_key_pem: Arc<str>,
    gateway_fault: Option<网关故障>,
    announces_foreign_issuer: bool,
}

struct 假设备授权提供者 {
    issuer: String,
    poll_count: Arc<Mutex<usize>>,
    task: JoinHandle<()>,
}

impl 假设备授权提供者 {
    async fn 启动(assertion_variant: 断言变体) -> Self {
        Self::启动场景(assertion_variant, 轮询结局::批准).await
    }

    async fn 启动场景(assertion_variant: 断言变体, poll_outcome: 轮询结局) -> Self {
        Self::启动完整场景(assertion_variant, poll_outcome, None, false).await
    }

    async fn 启动网关故障(endpoint: 故障端点, status: StatusCode, times: usize) -> Self {
        let fault = 网关故障 {
            endpoint,
            status,
            remaining: Arc::new(AtomicUsize::new(times)),
        };
        Self::启动完整场景(断言变体::有效, 轮询结局::批准, Some(fault), false).await
    }

    async fn 启动完整场景(
        assertion_variant: 断言变体,
        poll_outcome: 轮询结局,
        gateway_fault: Option<网关故障>,
        announces_foreign_issuer: bool,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("应能绑定本地测试端口");
        let issuer = format!("http://{}", listener.local_addr().expect("测试地址可读"));
        let poll_count = Arc::new(Mutex::new(0));
        let state = 提供者状态 {
            issuer: issuer.clone(),
            assertion_variant,
            poll_outcome,
            poll_count: poll_count.clone(),
            signing_key_pem: Arc::from(生成测试签名密钥()),
            gateway_fault,
            announces_foreign_issuer,
        };
        let router = Router::new()
            .route("/.well-known/openid-configuration", get(发现文档))
            .route("/jwks", get(公钥集))
            .route("/device", post(创建设备码))
            .route("/token", post(轮询令牌))
            .with_state(state);
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .await
                .expect("假 OIDC 提供者不应异常退出");
        });
        Self {
            issuer,
            poll_count,
            task,
        }
    }

    fn 网关(&self) -> DiscoveredOidcDeviceGrant {
        设备授权网关(&self.issuer)
    }
}

fn 设备授权网关(issuer: &str) -> DiscoveredOidcDeviceGrant {
    DiscoveredOidcDeviceGrant::new(OidcDeviceGrantConfig {
        issuer_url: issuer.to_owned(),
        client_id: CLIENT_ID.to_owned(),
        request_timeout: Duration::from_secs(2),
        maximum_polling_duration: Duration::from_secs(10),
    })
    .expect("测试网关配置有效")
}

impl 提供者状态 {
    fn 网关拦截(&self, endpoint: 故障端点) -> Option<Response> {
        self.gateway_fault
            .as_ref()
            .and_then(|fault| fault.拦截(endpoint))
    }
}

impl Drop for 假设备授权提供者 {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
struct 记录提示(std::sync::Mutex<Option<OidcDeviceAuthorizationPrompt>>);

impl OidcDeviceAuthorizationPromptSink for 记录提示 {
    fn present(
        &self,
        prompt: &OidcDeviceAuthorizationPrompt,
    ) -> Result<(), OidcDevicePromptFailure> {
        *self.0.lock().expect("提示锁未中毒") = Some(prompt.clone());
        Ok(())
    }
}

struct 无法展示提示;

impl OidcDeviceAuthorizationPromptSink for 无法展示提示 {
    fn present(
        &self,
        _prompt: &OidcDeviceAuthorizationPrompt,
    ) -> Result<(), OidcDevicePromptFailure> {
        Err(OidcDevicePromptFailure)
    }
}

async fn 发现文档(State(state): State<提供者状态>) -> Response {
    if let Some(response) = state.网关拦截(故障端点::发现) {
        return response;
    }
    let issuer = if state.announces_foreign_issuer {
        "https://another-identity.example/realms/agent-room".to_owned()
    } else {
        state.issuer.clone()
    };
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{}/authorize", state.issuer),
        "device_authorization_endpoint": format!("{}/device", state.issuer),
        "token_endpoint": format!("{}/token", state.issuer),
        "jwks_uri": format!("{}/jwks", state.issuer),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "grant_types_supported": ["urn:ietf:params:oauth:grant-type:device_code"],
        "scopes_supported": ["openid", "profile"]
    }))
    .into_response()
}

async fn 公钥集(State(state): State<提供者状态>) -> Json<CoreJsonWebKeySet> {
    let signing_key = 测试签名密钥(&state.signing_key_pem);
    Json(CoreJsonWebKeySet::new(vec![
        signing_key.as_verification_key(),
    ]))
}

async fn 创建设备码(State(state): State<提供者状态>, body: Bytes) -> Response {
    if let Some(response) = state.网关拦截(故障端点::设备码) {
        return response;
    }
    let form = 表单(&body);
    let scopes = form.get("scope").map(String::as_str).unwrap_or_default();
    if form.get("client_id").map(String::as_str) != Some(CLIENT_ID)
        || !scopes
            .split_ascii_whitespace()
            .any(|scope| scope == "openid")
    {
        return oauth_错误("invalid_request", "缺少公开客户端或 openid scope");
    }
    // 无人批准时让客户端轮询期限在一次轮询间隔后耗尽，避免测试等待完整有效期。
    let expires_in = if matches!(state.poll_outcome, 轮询结局::无人批准) {
        1
    } else {
        60
    };
    Json(json!({
        "device_code": DEVICE_CODE,
        "user_code": USER_CODE,
        "verification_uri": "https://login.agent-room.test/device",
        "verification_uri_complete": format!("https://login.agent-room.test/device?user_code={USER_CODE}"),
        "expires_in": expires_in,
        "interval": 1
    }))
    .into_response()
}

async fn 轮询令牌(State(state): State<提供者状态>, body: Bytes) -> Response {
    if let Some(response) = state.网关拦截(故障端点::轮询) {
        return response;
    }
    let form = 表单(&body);
    if form.get("client_id").map(String::as_str) != Some(CLIENT_ID)
        || form.get("device_code").map(String::as_str) != Some(DEVICE_CODE)
        || form.get("grant_type").map(String::as_str)
            != Some("urn:ietf:params:oauth:grant-type:device_code")
    {
        return oauth_错误("invalid_grant", "设备码无效");
    }
    let mut poll_count = state.poll_count.lock().await;
    *poll_count += 1;
    if *poll_count == 1 || matches!(state.poll_outcome, 轮询结局::无人批准) {
        return oauth_错误("authorization_pending", "用户尚未完成授权");
    }
    if let 轮询结局::提供方错误(code) = state.poll_outcome {
        return oauth_错误(code, "设备授权未完成");
    }
    Json(创建令牌响应(&state)).into_response()
}

fn oauth_错误(code: &str, description: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": code, "error_description": description })),
    )
        .into_response()
}

fn 表单(body: &[u8]) -> HashMap<String, String> {
    url::form_urlencoded::parse(body).into_owned().collect()
}

fn 创建令牌响应(state: &提供者状态) -> CoreTokenResponse {
    let now = Utc::now();
    let audience = match state.assertion_variant {
        断言变体::错误受众 => "another-device-client",
        _ => CLIENT_ID,
    };
    let authenticated_at = match state.assertion_variant {
        断言变体::复用旧登录 => Some(now - TimeDelta::days(1)),
        断言变体::省略登录时间 => None,
        _ => Some(now),
    };
    let expires_at = if matches!(state.assertion_variant, 断言变体::已过期) {
        now - TimeDelta::minutes(1)
    } else {
        now + TimeDelta::minutes(5)
    };
    let claims = CoreIdTokenClaims::new(
        IssuerUrl::new(state.issuer.clone()).expect("测试 issuer 有效"),
        vec![Audience::new(audience.to_owned())],
        expires_at,
        now,
        StandardClaims::new(SubjectIdentifier::new("device-subject-42".to_owned())),
        EmptyAdditionalClaims {},
    )
    .set_auth_time(authenticated_at)
    .set_preferred_username(Some(EndUserUsername::new("设备测试用户".to_owned())))
    .set_locale(Some(LanguageTag::new("zh-CN".to_owned())));
    let id_token = CoreIdToken::new(
        claims,
        &测试签名密钥(&state.signing_key_pem),
        CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
        None,
        None,
    )
    .expect("测试 ID Token 可签名");

    CoreTokenResponse::new(
        AccessToken::new("只在假提供者内部使用的访问令牌".to_owned()),
        CoreTokenType::Bearer,
        CoreIdTokenFields::new(Some(id_token), EmptyExtraTokenFields {}),
    )
}

/// 每个假提供者用同一把临时密钥：只在本测试进程里生成、签名，调试构建下生成一次就要几秒。
fn 生成测试签名密钥() -> String {
    static PEM: OnceLock<String> = OnceLock::new();
    PEM.get_or_init(|| {
        PrivateKey::generate()
            .to_pkcs1_pem(LineEnding::LF)
            .expect("测试 RSA 密钥可编码")
            .to_string()
    })
    .clone()
}

fn 测试签名密钥(pem: &str) -> CoreRsaPrivateSigningKey {
    CoreRsaPrivateSigningKey::from_pem(pem, Some(JsonWebKeyId::new(TEST_KEY_ID.to_owned())))
        .expect("测试 RSA 私钥有效")
}

#[tokio::test]
async fn 设备授权遵守轮询间隔并返回可验证的一次性身份断言() {
    let provider = 假设备授权提供者::启动(断言变体::有效).await;
    let gateway = provider.网关();
    let prompt_sink = 记录提示::default();

    let assertion = gateway
        .authorize(&prompt_sink)
        .await
        .expect("设备授权应在用户确认后成功");
    let prompt = prompt_sink
        .0
        .lock()
        .expect("提示锁未中毒")
        .clone()
        .expect("授权提示必须展示");
    let verified = gateway
        .verify_assertion(&assertion)
        .await
        .expect("公开客户端 ID Token 应通过签名与声明校验");
    let identity = verified.identity();

    assert_eq!(prompt.user_code.expose(), USER_CODE);
    assert_eq!(
        prompt.verification_uri_complete.as_deref(),
        Some("https://login.agent-room.test/device?user_code=ABCD-EFGH")
    );
    assert_eq!(identity.subject(), "device-subject-42");
    assert_eq!(identity.display_name(), Some("设备测试用户"));
    assert_eq!(identity.locale(), Some("zh-CN"));
    assert!(identity.authenticated_at().is_some());
    assert!(verified.issued_at().value() <= Utc::now().timestamp_millis());
}

#[tokio::test]
async fn 设备断言保留新签发时间并区分旧登录或可选登录时间() {
    for variant in [断言变体::复用旧登录, 断言变体::省略登录时间] {
        let provider = 假设备授权提供者::启动(variant).await;
        let gateway = provider.网关();
        let before = Utc::now().timestamp_millis() - 1_000;
        let assertion = gateway
            .authorize(&记录提示::default())
            .await
            .expect("授权成功");
        let verified = gateway
            .verify_assertion(&assertion)
            .await
            .expect("断言可验证");

        assert!(verified.issued_at().value() >= before);
        match variant {
            断言变体::复用旧登录 => assert!(
                verified
                    .identity()
                    .authenticated_at()
                    .expect("保留实际登录时间")
                    .value()
                    < verified.issued_at().value() - 23 * 60 * 60 * 1_000
            ),
            断言变体::省略登录时间 => {
                assert_eq!(verified.identity().authenticated_at(), None);
            }
            _ => unreachable!("只验证已有会话和省略登录时间"),
        }
    }
}

#[tokio::test]
async fn 过期设备断言仍被拒绝() {
    let provider = 假设备授权提供者::启动(断言变体::已过期).await;
    let gateway = provider.网关();
    let assertion = gateway
        .authorize(&记录提示::default())
        .await
        .expect("提供者签发测试断言");
    let failure = gateway
        .verify_assertion(&assertion)
        .await
        .expect_err("过期断言必须失败");
    assert_eq!(failure.kind(), OidcFailureKind::InvalidIdentityToken);
}

#[tokio::test]
async fn 设备断言的受众不是_bridge_客户端时必须拒绝() {
    let provider = 假设备授权提供者::启动(断言变体::错误受众).await;
    let gateway = provider.网关();
    let assertion = gateway
        .authorize(&记录提示::default())
        .await
        .expect("假提供者仍会签发断言");

    let failure = gateway
        .verify_assertion(&assertion)
        .await
        .expect_err("错误受众必须失败");

    assert_eq!(failure.kind(), OidcFailureKind::InvalidIdentityToken);
}

#[tokio::test]
async fn 提供方报告设备码过期时不得误报为拒绝授权() {
    for (code, expected) in [
        ("expired_token", OidcFailureKind::AuthorizationExpired),
        ("access_denied", OidcFailureKind::ProviderRejected),
    ] {
        let provider =
            假设备授权提供者::启动场景(断言变体::有效, 轮询结局::提供方错误(code)).await;
        let gateway = provider.网关();
        let prompt_sink = 记录提示::default();

        let failure = gateway
            .authorize(&prompt_sink)
            .await
            .expect_err("未获批准的设备授权必须失败");

        assert_eq!(failure.kind(), expected, "{code}");
        assert!(
            prompt_sink.0.lock().expect("提示锁未中毒").is_some(),
            "{code}"
        );
    }
}

#[tokio::test]
async fn 无人批准直到轮询期限耗尽时报告设备码过期() {
    let provider = 假设备授权提供者::启动场景(断言变体::有效, 轮询结局::无人批准).await;
    let gateway = provider.网关();

    let failure = gateway
        .authorize(&记录提示::default())
        .await
        .expect_err("设备码到期后必须停止轮询");

    assert_eq!(failure.kind(), OidcFailureKind::AuthorizationExpired);
}

#[tokio::test]
async fn 验证码无法展示时报告本地故障且不开始轮询() {
    let provider = 假设备授权提供者::启动(断言变体::有效).await;
    let gateway = provider.网关();

    let failure = gateway
        .authorize(&无法展示提示)
        .await
        .expect_err("无法展示验证码时必须失败");

    assert_eq!(failure.kind(), OidcFailureKind::PromptUnavailable);
    assert_eq!(*provider.poll_count.lock().await, 0);
}

#[tokio::test]
async fn 身份服务连不上时报告暂不可用且没有展示验证码() {
    // 占着端口但不听。别改回“绑定再放掉”：放掉的端口会被并行的别的用例拿去起服务。
    let closed = TcpSocket::new_v4().expect("应能建出 TCP 套接字");
    closed
        .bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .expect("应能占住本地测试端口");
    let issuer = format!("http://{}", closed.local_addr().expect("测试地址可读"));
    let prompt_sink = 记录提示::default();

    let failure = 设备授权网关(&issuer)
        .authorize(&prompt_sink)
        .await
        .expect_err("连不上身份服务时授权必须失败");

    assert_eq!(failure.kind(), OidcFailureKind::DependencyUnavailable);
    assert!(prompt_sink.0.lock().expect("提示锁未中毒").is_none());
}

#[tokio::test]
async fn 网关回报上游不可用时归为身份服务暂不可用而非配置错误() {
    for endpoint in [故障端点::发现, 故障端点::设备码] {
        for status in [
            StatusCode::BAD_GATEWAY,
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::GATEWAY_TIMEOUT,
        ] {
            let provider = 假设备授权提供者::启动网关故障(endpoint, status, 1).await;
            let prompt_sink = 记录提示::default();

            let failure = provider
                .网关()
                .authorize(&prompt_sink)
                .await
                .expect_err("网关不可用时授权必须失败");

            assert_eq!(
                failure.kind(),
                OidcFailureKind::DependencyUnavailable,
                "{endpoint:?} {status}"
            );
            assert!(
                prompt_sink.0.lock().expect("提示锁未中毒").is_none(),
                "{endpoint:?} {status}"
            );
        }
    }
}

#[tokio::test]
async fn 发现端点的其他错误状态仍按配置错误处理() {
    let provider =
        假设备授权提供者::启动网关故障(故障端点::发现, StatusCode::NOT_FOUND, 1).await;

    let failure = provider
        .网关()
        .authorize(&记录提示::default())
        .await
        .expect_err("发现端点 404 时授权必须失败");

    assert_eq!(failure.kind(), OidcFailureKind::InvalidConfiguration);
}

#[tokio::test]
async fn 发现文档的_issuer_与配置不一致时仍拒绝() {
    let provider =
        假设备授权提供者::启动完整场景(断言变体::有效, 轮询结局::批准, None, true).await;

    let failure = provider
        .网关()
        .authorize(&记录提示::default())
        .await
        .expect_err("issuer 错配必须失败");

    assert_eq!(failure.kind(), OidcFailureKind::InvalidConfiguration);
}

#[tokio::test]
async fn 身份服务恢复后同一网关实例重新发现并完成授权() {
    let provider =
        假设备授权提供者::启动网关故障(故障端点::发现, StatusCode::BAD_GATEWAY, 1).await;
    let gateway = provider.网关();

    let first = gateway
        .authorize(&记录提示::default())
        .await
        .expect_err("网关不可用时第一次授权必须失败");
    let prompt_sink = 记录提示::default();
    let assertion = gateway
        .authorize(&prompt_sink)
        .await
        .expect("失败的发现不得被缓存，恢复后应能完成授权");

    assert_eq!(first.kind(), OidcFailureKind::DependencyUnavailable);
    assert!(prompt_sink.0.lock().expect("提示锁未中毒").is_some());
    gateway
        .verify_assertion(&assertion)
        .await
        .expect("恢复后签发的断言仍须通过完整校验");
}

#[tokio::test]
async fn 轮询期间网关短暂不可用时继续等待用户批准() {
    let provider =
        假设备授权提供者::启动网关故障(故障端点::轮询, StatusCode::BAD_GATEWAY, 1).await;
    let gateway = provider.网关();

    let assertion = gateway
        .authorize(&记录提示::default())
        .await
        .expect("轮询遇到网关错误后应按退避继续，而不是放弃用户正在批准的设备码");

    gateway
        .verify_assertion(&assertion)
        .await
        .expect("断言仍须通过完整校验");
    assert_eq!(*provider.poll_count.lock().await, 2);
}
