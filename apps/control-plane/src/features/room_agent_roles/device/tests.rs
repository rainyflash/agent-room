use std::sync::{Arc, Mutex};

use agent_room_application::{
    devices::{
        AuthenticateDeviceRequest, AuthenticatedDevice, DeviceAuthorizationResult,
        DeviceAuthorizationUseCases, DeviceCredentials, RefreshDeviceSession, RegisterDevice,
        RevokedDevice,
    },
    ports::{PortFuture, PrincipalAccount, SecretFactory},
    room_agent_roles::{
        RoomAgentRolesFailure, RoomAgentRolesFailureKind, RoomAgentRolesResult,
        own_focus::{AgentOwnFocusUseCases, FocusAuthor, OwnFocus, SetOwnFocus},
    },
};
use agent_room_domain::{
    devices::Device,
    identity::Principal,
    ids::{AgentId, AgentInstanceId, DeviceId, PrincipalId, RoomCatalogId},
    time::UtcMillis,
};
use agent_room_identity_adapter::SecureSecretFactory;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
    middleware,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use super::{AgentOwnFocusHttpState, router};

const DEVICE_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e40";
const OWNER_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e41";
const AGENT_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e43";
const INSTANCE_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e44";
const CATALOG_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e46";

#[derive(Default)]
struct FakeFocus {
    requests: Mutex<Vec<SetOwnFocus>>,
    failure: Mutex<Option<RoomAgentRolesFailureKind>>,
}

impl AgentOwnFocusUseCases for FakeFocus {
    fn set_own_focus(
        &self,
        request: SetOwnFocus,
    ) -> PortFuture<'_, RoomAgentRolesResult<OwnFocus>> {
        let text = request.text.trim().to_owned();
        self.requests.lock().unwrap().push(request);
        let failure = *self.failure.lock().unwrap();
        Box::pin(async move {
            match failure {
                Some(kind) => Err(RoomAgentRolesFailure::new("test", kind)),
                None => Ok(OwnFocus {
                    text,
                    changed: false,
                }),
            }
        })
    }
}

/// 只认一次签名：`PUT`、这个路径、这份正文。
struct FakeDevices {
    body: String,
}

impl DeviceAuthorizationUseCases for FakeDevices {
    fn register_device(
        &self,
        _request: RegisterDevice,
    ) -> PortFuture<'_, DeviceAuthorizationResult<DeviceCredentials>> {
        Box::pin(async { unreachable!("不注册设备") })
    }

    fn authenticate_device<'a>(
        &'a self,
        request: AuthenticateDeviceRequest<'a>,
    ) -> PortFuture<'a, DeviceAuthorizationResult<AuthenticatedDevice>> {
        assert_eq!(request.access_token.expose(), "device-access-token");
        assert_eq!(request.proof.method(), "PUT");
        assert_eq!(request.proof.request_target(), path());
        assert_eq!(
            request.proof.body_digest(),
            &SecureSecretFactory.digest(&self.body),
            "签名覆盖正文"
        );
        Box::pin(async {
            Ok(AuthenticatedDevice {
                account: PrincipalAccount {
                    principal: Principal::new(owner()),
                    matrix_user_id: "@owner:matrix.test".to_owned(),
                    display_name: "小明".to_owned(),
                    avatar_content_id: None,
                    locale: "zh-CN".to_owned(),
                },
                device_id: DeviceId::from_uuid(Uuid::parse_str(DEVICE_UUID).unwrap()),
                access_token_expires_at: UtcMillis::new(1_700_000_900_000).unwrap(),
            })
        })
    }

    fn refresh_device_session<'a>(
        &'a self,
        _request: RefreshDeviceSession<'a>,
    ) -> PortFuture<'a, DeviceAuthorizationResult<DeviceCredentials>> {
        Box::pin(async { unreachable!("不刷新设备会话") })
    }

    fn list_devices(
        &self,
        _principal_id: PrincipalId,
    ) -> PortFuture<'_, DeviceAuthorizationResult<Vec<Device>>> {
        Box::pin(async { unreachable!("不列设备") })
    }

    fn revoke_device(
        &self,
        _principal_id: PrincipalId,
        _device_id: DeviceId,
    ) -> PortFuture<'_, DeviceAuthorizationResult<RevokedDevice>> {
        Box::pin(async { unreachable!("不撤销设备") })
    }
}

#[tokio::test]
async fn 设备签名改在负责什么_交给用例的是这台设备上的连接() {
    let focus = Arc::new(FakeFocus::default());
    let body = format!(
        r#"{{"agentId":"{AGENT_UUID}","agentInstanceId":"{INSTANCE_UUID}","text":" 写测试 "}}"#
    );
    let response = app(focus.clone(), &body)
        .oneshot(signed(&body))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        json_of(response).await,
        json!({ "text": "写测试", "changed": false })
    );
    let requests = focus.requests.lock().unwrap();
    let request = &requests[0];
    assert_eq!(
        request.agent_id,
        AgentId::from_uuid(Uuid::parse_str(AGENT_UUID).unwrap())
    );
    assert_eq!(
        request.catalog_id,
        RoomCatalogId::from_uuid(Uuid::parse_str(CATALOG_UUID).unwrap())
    );
    assert_eq!(request.text, " 写测试 ");
    let FocusAuthor::Device {
        device,
        agent_instance_id,
    } = &request.author
    else {
        panic!("本机 Agent 经设备签名改");
    };
    assert_eq!(device.account.principal.id(), owner());
    assert_eq!(
        *agent_instance_id,
        AgentInstanceId::from_uuid(Uuid::parse_str(INSTANCE_UUID).unwrap())
    );
}

#[tokio::test]
async fn 用例拒绝时照房主那边的错误码回答() {
    let body = format!(
        r#"{{"agentId":"{AGENT_UUID}","agentInstanceId":"{INSTANCE_UUID}","text":"写测试"}}"#
    );
    for (kind, status, code) in [
        (
            RoomAgentRolesFailureKind::NotFound,
            StatusCode::NOT_FOUND,
            "agent_roles.not_found",
        ),
        (
            RoomAgentRolesFailureKind::RateLimited {
                retry_at: UtcMillis::new(1_700_000_060_000).unwrap(),
            },
            StatusCode::TOO_MANY_REQUESTS,
            "agent_roles.rate_limited",
        ),
    ] {
        let focus = Arc::new(FakeFocus::default());
        *focus.failure.lock().unwrap() = Some(kind);
        let response = app(focus, &body).oneshot(signed(&body)).await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(json_of(response).await["code"], code);
    }
}

#[tokio::test]
async fn 正文不对的不验签名直接拒绝() {
    for body in [
        format!(r#"{{"agentId":"{AGENT_UUID}","text":"写测试"}}"#),
        format!(
            r#"{{"agentId":"not-a-uuid","agentInstanceId":"{INSTANCE_UUID}","text":"写测试"}}"#
        ),
        format!(
            r#"{{"agentId":"{AGENT_UUID}","agentInstanceId":"{INSTANCE_UUID}","text":"写测试","role":"lead"}}"#
        ),
    ] {
        let focus = Arc::new(FakeFocus::default());
        let response = app(focus.clone(), "unused")
            .oneshot(signed(&body))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
        assert!(focus.requests.lock().unwrap().is_empty());
    }
}

fn app(focus: Arc<FakeFocus>, body: &str) -> Router {
    router(AgentOwnFocusHttpState {
        focus,
        devices: Arc::new(FakeDevices {
            body: body.to_owned(),
        }),
        secrets: Arc::new(SecureSecretFactory),
    })
    .layer(middleware::from_fn(crate::correlation::attach))
}

fn path() -> String {
    format!("/devices/current/rooms/{CATALOG_UUID}/focus")
}

fn signed(body: &str) -> Request<Body> {
    Request::builder()
        .method("PUT")
        .uri(path())
        .header(header::AUTHORIZATION, "Bearer device-access-token")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-agent-room-device-id", DEVICE_UUID)
        .header("x-agent-room-proof-issued-at", "1700000000000")
        .header("x-agent-room-proof-nonce", "nonce-0123456789abcdef")
        .header(
            "x-agent-room-proof-signature",
            URL_SAFE_NO_PAD.encode([9_u8; 64]),
        )
        .body(Body::from(body.to_owned()))
        .unwrap()
}

async fn json_of(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), 64 * 1_024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn owner() -> PrincipalId {
    PrincipalId::from_uuid(Uuid::parse_str(OWNER_UUID).unwrap())
}
