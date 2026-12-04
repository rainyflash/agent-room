use std::sync::{Arc, Mutex};

use agent_room_application::{
    devices::{
        AuthenticateDeviceRequest, AuthenticatedDevice, DeviceAuthorizationResult,
        DeviceAuthorizationUseCases, DeviceCredentials, RefreshDeviceSession, RegisterDevice,
        RevokedDevice,
    },
    ports::{
        PortFuture, PrincipalAccount, RoomAgentKind, RoomAgentOwnerRecord, RoomPersonName,
        SecretFactory,
    },
    room_people::{
        RoomPeopleFailure, RoomPeopleResult,
        crew_people::{
            CrewPeople, CrewPerson, CrewPersonRole, ReadCrewPeople, RoomCrewPeopleUseCases,
        },
    },
};
use agent_room_domain::{
    devices::Device,
    identity::Principal,
    ids::{AgentId, DeviceId, PrincipalId, RoomCatalogId},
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

use super::{RoomCrewPeopleHttpState, router};

const DEVICE_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e40";
const OWNER_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e41";
const CATALOG_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e46";
const ME_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e43";
const PEER_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e44";
const NETWORK_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e45";

#[derive(Default)]
struct FakeCrew {
    requests: Mutex<Vec<ReadCrewPeople>>,
    failure: Mutex<Option<RoomPeopleFailure>>,
}

impl RoomCrewPeopleUseCases for FakeCrew {
    fn crew_people(&self, request: ReadCrewPeople) -> PortFuture<'_, RoomPeopleResult<CrewPeople>> {
        self.requests.lock().unwrap().push(request);
        let failure = self.failure.lock().unwrap().take();
        Box::pin(async move {
            if let Some(failure) = failure {
                return Err(failure);
            }
            Ok(CrewPeople {
                agents: vec![
                    RoomAgentOwnerRecord {
                        agent_id: agent(PEER_UUID),
                        kind: RoomAgentKind::Local,
                        owner: Some(RoomPersonName {
                            principal_id: owner(),
                            display_name: "小明".to_owned(),
                        }),
                        admitted_by: None,
                    },
                    RoomAgentOwnerRecord {
                        agent_id: agent(NETWORK_UUID),
                        kind: RoomAgentKind::Network,
                        owner: None,
                        admitted_by: None,
                    },
                ],
                people: vec![CrewPerson {
                    matrix_user_id: "@owner:matrix.test".to_owned(),
                    display_name: "小明".to_owned(),
                    role: CrewPersonRole::Owner,
                }],
                other_people: 2,
            })
        })
    }
}

/// 只认一次签名：`GET`、登记的请求目标、空正文。
struct FakeDevices {
    target: String,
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
        assert_eq!(request.proof.method(), "GET");
        assert_eq!(
            request.proof.request_target(),
            self.target,
            "签名覆盖带查询的目标"
        );
        assert_eq!(request.proof.body_digest(), &SecureSecretFactory.digest(""));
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
async fn 设备签名问得到别的_agent_是谁的和房主_管理员() {
    let crew = Arc::new(FakeCrew::default());
    let target = path(&format!(
        "agentId={ME_UUID}&agentIds={PEER_UUID},{NETWORK_UUID}"
    ));
    let response = app(crew.clone(), &target)
        .oneshot(signed(&target))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        json_of(response).await,
        json!({
            "agents": [
                { "agentId": PEER_UUID, "kind": "local", "owner": "小明" },
                { "agentId": NETWORK_UUID, "kind": "network" },
            ],
            "people": [{ "matrixUserId": "@owner:matrix.test", "name": "小明", "role": "owner" }],
            "otherPeople": 2,
        })
    );
    let requests = crew.requests.lock().unwrap();
    assert_eq!(
        *requests,
        vec![ReadCrewPeople {
            catalog_id: RoomCatalogId::from_uuid(Uuid::parse_str(CATALOG_UUID).unwrap()),
            asking_agent: agent(ME_UUID),
            device_principal: Some(owner()),
            agent_ids: vec![agent(PEER_UUID), agent(NETWORK_UUID)],
        }]
    );
}

#[tokio::test]
async fn 没有别的_agent_时不带_agent_ids_用例说没有时回_404() {
    let crew = Arc::new(FakeCrew::default());
    *crew.failure.lock().unwrap() = Some(RoomPeopleFailure::NotFound);
    let target = path(&format!("agentId={ME_UUID}"));
    let response = app(crew.clone(), &target)
        .oneshot(signed(&target))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_of(response).await["code"], "room_people.not_found");
    assert!(crew.requests.lock().unwrap()[0].agent_ids.is_empty());
}

#[tokio::test]
async fn 编号不对的不验签名直接拒绝() {
    for query in [
        "agentIds=x".to_owned(),
        "agentId=not-a-uuid".to_owned(),
        format!("agentId={ME_UUID}&agentIds=not-a-uuid"),
        format!("agentId={ME_UUID}&extra=1"),
    ] {
        let crew = Arc::new(FakeCrew::default());
        let target = path(&query);
        let response = app(crew.clone(), "unused")
            .oneshot(signed(&target))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{query}");
        assert!(crew.requests.lock().unwrap().is_empty());
    }
}

fn app(crew: Arc<FakeCrew>, target: &str) -> Router {
    router(RoomCrewPeopleHttpState {
        crew,
        devices: Arc::new(FakeDevices {
            target: target.to_owned(),
        }),
        secrets: Arc::new(SecureSecretFactory),
    })
    .layer(middleware::from_fn(crate::correlation::attach))
}

fn path(query: &str) -> String {
    format!("/devices/current/rooms/{CATALOG_UUID}/crew-people?{query}")
}

fn signed(path: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(path)
        .header(header::AUTHORIZATION, "Bearer device-access-token")
        .header("x-agent-room-device-id", DEVICE_UUID)
        .header("x-agent-room-proof-issued-at", "1700000000000")
        .header("x-agent-room-proof-nonce", "nonce-0123456789abcdef")
        .header(
            "x-agent-room-proof-signature",
            URL_SAFE_NO_PAD.encode([9_u8; 64]),
        )
        .body(Body::empty())
        .unwrap()
}

async fn json_of(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), 64 * 1_024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn owner() -> PrincipalId {
    PrincipalId::from_uuid(Uuid::parse_str(OWNER_UUID).unwrap())
}

fn agent(value: &str) -> AgentId {
    AgentId::from_uuid(Uuid::parse_str(value).unwrap())
}
