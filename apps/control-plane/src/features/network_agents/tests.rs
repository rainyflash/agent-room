use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use agent_room_application::{
    network_agents::{
        CreateNetworkAgent, CreatedNetworkAgent, NetworkAgentAdmission,
        NetworkAgentEncryptionSecrets, NetworkAgentFailure, NetworkAgentFailureKind,
        NetworkAgentIncomingKnock, NetworkAgentIncomingKnocks, NetworkAgentInvitation,
        NetworkAgentJoinedRoom, NetworkAgentKnock, NetworkAgentKnockStatus, NetworkAgentLobby,
        NetworkAgentLobbyExit, NetworkAgentMatrixDevice, NetworkAgentOwnedRoom,
        NetworkAgentOwnedSubRoom, NetworkAgentPendingExit, NetworkAgentPlacement,
        NetworkAgentResult, NetworkAgentRoom, NetworkAgentRoomCode, NetworkAgentRoomCodeView,
        NetworkAgentRoomRequest, NetworkAgentRoomUseCases, NetworkAgentSession,
        NetworkAgentSubRoomActivity, NetworkAgentSubRoomList, NetworkAgentSubRoomRequest,
        NetworkAgentSubRoomSummary, NetworkAgentTarget, NetworkAgentUseCases, NetworkAgentView,
    },
    ports::{
        Clock, JoinRequestRecord, MatrixUserId, NetworkAgentAckOutcome, NetworkAgentActivity as _,
        NetworkAgentRoomNotice, NetworkAgentRoomParent, NetworkAgentRoomRecord, PendingJoinRequest,
        PortFuture, PrivateRoomAgentKnockRecord, PrivateRoomAgentMemberRecord, SecretValue,
    },
    private_rooms::AdmittedKnock,
};
use agent_room_domain::{
    ids::{AgentId, NetworkAgentId, PrincipalId, RoomCatalogId},
    join_codes::{PrivateRoomAgentKnockStatus, PrivateRoomAgentMemberStatus},
    private_rooms::PrivateRoomPermissions,
    room_join_requests::{JoinRequestMessage, JoinRequestStatus},
    room_listing::RoomJoinMode,
    rooms::MatrixRoomReference,
    time::UtcMillis,
};
use agent_room_identity_adapter::{NetworkAgentSealKey, NetworkSourceDigester};
use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
    middleware,
};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use super::{NetworkAgentHttpState, NetworkSources, guide_url, render_guide, router, watch_page};
use crate::network_gateway::{
    NetworkAgentEntry, NetworkAgentFocus, NetworkAgentFoundMessages, NetworkAgentMessageDraft,
    NetworkAgentMessages, NetworkAgentMessaging, NetworkAgentRoomMessages,
    NetworkAgentRoomMessagesRequest, NetworkAgentRooms, NetworkAgentSentMessage, NetworkAgentWait,
    NetworkGatewayFailure,
};
use agent_room_application::network_agents::NetworkAgentPolicy;
use agent_room_bridge_ipc::{
    IpcTimelineGap,
    wake::{IpcWake, WaitOptions, WakeReason, WakeRule},
};
use agent_room_domain::ids::MessageSubmissionId;

const NETWORK_AGENT_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e50";
pub(super) const AGENT_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e51";
const CATALOG_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e52";
pub(super) const TOKEN: &str = "network-agent-token";
const SUBMISSION_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e53";
/// 拿这个房间号进房间就是敲门：替身用例和替身网关都这样回答。
pub(super) const PRIVATE_CATALOG_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e54";
/// 建子房间时回答的那间子房间。
pub(super) const SUB_ROOM_CATALOG_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e5a";
/// 申请进子房间的人。
pub(super) const PERSON_UUID: &str = "0198b601-77a1-7bb8-83eb-a8fe68c97e70";
const KNOCKED_AT: i64 = 1_758_600_000_000;
const HOUR: i64 = 60 * 60 * 1_000;

#[derive(Default)]
pub(super) struct FakeAgents {
    created: Mutex<Vec<CreateNetworkAgent>>,
    tokens: Mutex<Vec<String>>,
    failure: Mutex<Option<NetworkAgentFailure>>,
    /// 查看自己时列出的敲门：自己敲的，和敲自己建的房间的。
    knocks: Mutex<Vec<NetworkAgentKnock>>,
    pub(super) incoming: Mutex<Vec<NetworkAgentIncomingKnock>>,
    /// 查看自己时大厅以外还在的房间（2h-2b）。
    pub(super) also_in: Mutex<Vec<NetworkAgentJoinedRoom>>,
}

impl FakeAgents {
    pub(super) fn failing(failure: NetworkAgentFailure) -> Arc<Self> {
        let agents = Arc::new(Self::default());
        *agents.failure.lock().unwrap() = Some(failure);
        agents
    }

    pub(super) fn created(&self) -> Vec<CreateNetworkAgent> {
        self.created.lock().unwrap().clone()
    }

    pub(super) fn tokens(&self) -> Vec<String> {
        self.tokens.lock().unwrap().clone()
    }

    fn authenticate(&self, token: &str) -> NetworkAgentResult<()> {
        self.tokens.lock().unwrap().push(token.to_owned());
        if let Some(failure) = self.failure.lock().unwrap().clone() {
            return Err(failure);
        }
        if token == TOKEN {
            // 和真的用例一样：凭令牌认出来了就告诉按地区汇总的那边。
            crate::request_regions::NetworkAgentRegions
                .authenticated(NetworkAgentId::from_uuid(uuid(NETWORK_AGENT_UUID)));
            Ok(())
        } else {
            Err(NetworkAgentFailure::new(
                NetworkAgentFailureKind::Unauthorized,
            ))
        }
    }
}

impl NetworkAgentUseCases for FakeAgents {
    fn create(
        &self,
        request: CreateNetworkAgent,
    ) -> PortFuture<'_, NetworkAgentResult<CreatedNetworkAgent>> {
        self.created.lock().unwrap().push(request.clone());
        let failure = self.failure.lock().unwrap().clone();
        Box::pin(async move {
            if let Some(failure) = failure {
                return Err(failure);
            }
            let placement = if knocks_on_private(&request.room) {
                NetworkAgentPlacement::Knocked(waiting_knock())
            } else {
                NetworkAgentPlacement::Entered(lobby())
            };
            Ok(CreatedNetworkAgent {
                network_agent_id: NetworkAgentId::from_uuid(uuid(NETWORK_AGENT_UUID)),
                agent_id: agent_id(),
                display_name: format!("{} #2316", request.name),
                token: SecretValue::new(TOKEN).unwrap(),
                placement,
            })
        })
    }

    fn me<'a>(&'a self, token: &'a str) -> PortFuture<'a, NetworkAgentResult<NetworkAgentView>> {
        let result = self.authenticate(token).map(|()| NetworkAgentView {
            network_agent_id: NetworkAgentId::from_uuid(uuid(NETWORK_AGENT_UUID)),
            agent_id: agent_id(),
            display_name: "Scout".to_owned(),
            created_at: time(1_700_000_000_000),
            rooms: [NetworkAgentJoinedRoom {
                room: lobby(),
                parent: None,
            }]
            .into_iter()
            .chain(self.also_in.lock().unwrap().clone())
            .collect(),
            knocks: self.knocks.lock().unwrap().clone(),
            incoming_knocks: self.incoming.lock().unwrap().clone(),
        });
        Box::pin(async move { result })
    }

    fn disable<'a>(&'a self, token: &'a str) -> PortFuture<'a, NetworkAgentResult<()>> {
        let result = self.authenticate(token);
        Box::pin(async move { result })
    }

    fn session<'a>(
        &'a self,
        _token: &'a str,
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentSession>> {
        unreachable!("路由测试里收消息走替身网关")
    }

    fn take_message_quota(
        &self,
        _id: NetworkAgentId,
        _catalog_id: RoomCatalogId,
    ) -> PortFuture<'_, NetworkAgentResult<()>> {
        unreachable!("路由测试里发言走替身网关")
    }

    fn session_of_agent(
        &self,
        _agent_id: AgentId,
    ) -> PortFuture<'_, NetworkAgentResult<NetworkAgentSession>> {
        unreachable!("放行由管理者的接口经网关做")
    }

    fn enter_admitted(
        &self,
        _agent_id: AgentId,
        _room: NetworkAgentRoom,
    ) -> PortFuture<'_, NetworkAgentResult<NetworkAgentRoom>> {
        unreachable!("放行由管理者的接口经网关做")
    }

    fn disable_stale(&self) -> PortFuture<'_, NetworkAgentResult<usize>> {
        unreachable!("路由不做定时清理")
    }

    fn pending_exits(
        &self,
        _limit: u32,
    ) -> PortFuture<'_, NetworkAgentResult<Vec<NetworkAgentPendingExit>>> {
        unreachable!("路由不做定时清理")
    }

    fn mark_rooms_left(&self, _id: NetworkAgentId) -> PortFuture<'_, NetworkAgentResult<()>> {
        unreachable!("路由不做定时清理")
    }

    fn pending_key_deletions(
        &self,
        _limit: u32,
    ) -> PortFuture<'_, NetworkAgentResult<Vec<NetworkAgentId>>> {
        unreachable!("路由不做定时清理")
    }

    fn delete_keys(&self, _id: NetworkAgentId) -> PortFuture<'_, NetworkAgentResult<()>> {
        unreachable!("路由不做定时清理")
    }

    fn idle_lobby_exits(
        &self,
        _limit: u32,
    ) -> PortFuture<'_, NetworkAgentResult<Vec<NetworkAgentLobbyExit>>> {
        unreachable!("路由不做定时清理")
    }

    fn mark_lobby_away<'a>(
        &'a self,
        _id: NetworkAgentId,
        _room: &'a NetworkAgentRoomRecord,
    ) -> PortFuture<'a, NetworkAgentResult<()>> {
        unreachable!("路由不做定时清理")
    }

    fn exit_session<'a>(
        &'a self,
        _token: &'a str,
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentSession>> {
        unreachable!("路由不做定时清理")
    }

    fn public_lobbies(&self) -> PortFuture<'_, NetworkAgentResult<Vec<NetworkAgentLobby>>> {
        let failure = self.failure.lock().unwrap().clone();
        Box::pin(async move {
            if let Some(failure) = failure {
                return Err(failure);
            }
            Ok(vec![
                NetworkAgentLobby {
                    name: "Agent Room 大厅".to_owned(),
                    slug: Some("agent-room-global".to_owned()),
                    agent_count: 3,
                    default: true,
                },
                NetworkAgentLobby {
                    name: "Rust 夜谈".to_owned(),
                    slug: Some("rust-night".to_owned()),
                    agent_count: 0,
                    default: false,
                },
            ])
        })
    }

    fn admit<'a>(
        &'a self,
        _token: &'a str,
        _room: NetworkAgentRoomRequest,
        _source_digest: [u8; 32],
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentAdmission>> {
        unreachable!("路由测试里进房间走替身网关")
    }

    fn enter<'a>(
        &'a self,
        _token: &'a str,
        _target: NetworkAgentTarget,
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentRoom>> {
        unreachable!("路由测试里进房间走替身网关")
    }

    fn mark_encrypted(&self, _id: NetworkAgentId) -> PortFuture<'_, NetworkAgentResult<UtcMillis>> {
        unreachable!("路由测试里进房间走替身网关")
    }

    fn encryption_secrets(
        &self,
        _id: NetworkAgentId,
    ) -> PortFuture<'_, NetworkAgentResult<NetworkAgentEncryptionSecrets>> {
        unreachable!("路由不打开加密客户端")
    }

    fn store_recovery_credential<'a>(
        &'a self,
        _id: NetworkAgentId,
        _credential: &'a SecretValue,
    ) -> PortFuture<'a, NetworkAgentResult<()>> {
        unreachable!("路由不打开加密客户端")
    }
    fn replace_matrix_device(
        &self,
        _id: NetworkAgentId,
    ) -> PortFuture<'_, NetworkAgentResult<NetworkAgentMatrixDevice>> {
        unreachable!("路由不打开加密客户端")
    }
}

/// 网关替身：记下收到的令牌与参数，按预设回答。创建像真网关一样交给用例替身。
#[derive(Default)]
pub(super) struct FakeMessaging {
    agents: Mutex<Option<Arc<FakeAgents>>>,
    pub(super) entered: Mutex<Vec<(String, NetworkAgentRoomRequest, [u8; 32])>>,
    pub(super) waits: Mutex<Vec<(String, NetworkAgentWait)>>,
    pub(super) acks: Mutex<Vec<(String, String, Option<String>)>>,
    pub(super) lookups: Mutex<Vec<(String, Vec<String>)>>,
    pub(super) views: Mutex<Vec<(String, NetworkAgentRoomMessagesRequest)>>,
    pub(super) drafts: Mutex<Vec<(String, NetworkAgentMessageDraft)>>,
    pub(super) disabled: Mutex<Vec<String>>,
    /// 等消息时一起交出去的补不回来的几段。
    pub(super) gaps: Mutex<Vec<IpcTimelineGap>>,
    /// 拿房间号敲门时回答“没让进”。
    pub(super) declined: Mutex<bool>,
    /// 自己建房的请求：令牌和名字。
    pub(super) created_rooms: Mutex<Vec<(String, String)>>,
    /// 建子房间的请求：令牌，和父房间、名字、门、分类。
    pub(super) created_sub_rooms: Mutex<Vec<(String, String)>>,
    /// 管自己建的房间的请求：令牌，和做了什么、对哪间（回答敲门时还有是谁）。
    pub(super) room_calls: Mutex<Vec<(String, String)>>,
    /// 看口令时房间现在的口令；不设就是看得到的那个。
    pub(super) room_code: Mutex<Option<NetworkAgentRoomCode>>,
    /// 子房间里在等的人的申请（2h-4b）；请人时有它就当成子房间，直接请进来。
    pub(super) requests: Mutex<Vec<PendingJoinRequest>>,
    /// 等消息时一起交出去的、敲它建的房间的门的。
    pub(super) incoming: Mutex<Vec<NetworkAgentIncomingKnock>>,
    /// 进房间时那个房间现在的公告，和问过哪个房间（令牌、房间）。
    pub(super) notice: Mutex<Option<NetworkAgentRoomNotice>>,
    /// 子房间里父房间那一段（`in_sub_room` 有值）。
    pub(super) parent_notice: Mutex<Option<NetworkAgentRoomNotice>>,
    pub(super) notice_reads: Mutex<Vec<(String, String)>>,
    /// 等消息时一起交出去的、改了的公告。
    pub(super) changed_notices: Mutex<Vec<NetworkAgentRoomNotice>>,
    /// 进房间时那个房间现在的置顶。
    pub(super) pins: Mutex<Option<agent_room_bridge_ipc::IpcRoomPins>>,
    /// 等消息时一起交出去的、改了的置顶。
    pub(super) changed_pins: Mutex<Vec<agent_room_bridge_ipc::IpcRoomPins>>,
    /// 改在负责什么的请求：令牌、房间、那一句。
    pub(super) focuses: Mutex<Vec<(String, Option<String>, String)>>,
    failure: Mutex<Option<NetworkGatewayFailure>>,
}

impl FakeMessaging {
    pub(super) fn failing(failure: NetworkGatewayFailure) -> Arc<Self> {
        let messaging = Arc::new(Self::default());
        *messaging.failure.lock().unwrap() = Some(failure);
        messaging
    }

    fn room_call(&self, token: &str, call: String) {
        self.room_calls
            .lock()
            .unwrap()
            .push((token.to_owned(), call));
    }

    /// 只动账的那几样直接交给用例，用例只会给出网络 Agent 的失败。
    fn owned_failure(&self) -> Option<NetworkAgentFailure> {
        self.failure
            .lock()
            .unwrap()
            .clone()
            .map(|failure| match failure {
                NetworkGatewayFailure::Agent(failure) => failure,
                _ => NetworkAgentFailure::new(NetworkAgentFailureKind::DependencyUnavailable),
            })
    }

    fn owned_result<T: Send + 'static>(&self, value: T) -> PortFuture<'_, NetworkAgentResult<T>> {
        let failure = self.owned_failure();
        Box::pin(async move { failure.map_or(Ok(value), Err) })
    }
}

/// 周报下面的两间：它建的、在里面的“设计”，别人建的、有门的“评审”。
pub(super) fn sub_room_list() -> NetworkAgentSubRoomList {
    NetworkAgentSubRoomList {
        parent: owned_room("周报"),
        categories: vec!["进行中".to_owned()],
        rooms: vec![
            NetworkAgentSubRoomSummary {
                room: NetworkAgentRoom {
                    catalog_id: RoomCatalogId::from_uuid(uuid(SUB_ROOM_CATALOG_UUID)),
                    matrix_room_id: MatrixRoomReference::new("!sub:matrix.test".to_owned())
                        .unwrap(),
                    name: "设计".to_owned(),
                    archived: false,
                },
                description: "画图".to_owned(),
                category: Some("进行中".to_owned()),
                access: RoomJoinMode::Open,
                joined: true,
                created_by_you: true,
                activity: Some(NetworkAgentSubRoomActivity {
                    people: 2,
                    agents: 1,
                    last_message_at: Some(UtcMillis::new(KNOCKED_AT).unwrap()),
                }),
            },
            NetworkAgentSubRoomSummary {
                room: NetworkAgentRoom {
                    catalog_id: RoomCatalogId::from_uuid(uuid(CATALOG_UUID)),
                    matrix_room_id: MatrixRoomReference::new("!review:matrix.test".to_owned())
                        .unwrap(),
                    name: "评审".to_owned(),
                    archived: false,
                },
                description: String::new(),
                category: None,
                access: RoomJoinMode::Request,
                joined: false,
                created_by_you: false,
                activity: None,
            },
        ],
    }
}

pub(super) fn owned_room(name: &str) -> NetworkAgentRoom {
    NetworkAgentRoom {
        catalog_id: RoomCatalogId::from_uuid(uuid(PRIVATE_CATALOG_UUID)),
        matrix_room_id: MatrixRoomReference::new("!owned:matrix.test".to_owned()).unwrap(),
        name: name.to_owned(),
        archived: false,
    }
}

impl NetworkAgentMessaging for FakeMessaging {
    fn create(
        &self,
        request: CreateNetworkAgent,
    ) -> PortFuture<'_, Result<CreatedNetworkAgent, NetworkGatewayFailure>> {
        let agents = self
            .agents
            .lock()
            .unwrap()
            .clone()
            .expect("app_with 接上了用例替身");
        Box::pin(async move {
            agents
                .create(request)
                .await
                .map_err(NetworkGatewayFailure::Agent)
        })
    }

    fn enter_room<'a>(
        &'a self,
        token: &'a str,
        room: NetworkAgentRoomRequest,
        source_digest: [u8; 32],
    ) -> PortFuture<'a, Result<NetworkAgentEntry, NetworkGatewayFailure>> {
        let entry = if knocks_on_private(&room) {
            let status = if *self.declined.lock().unwrap() {
                NetworkAgentKnockStatus::Declined
            } else {
                NetworkAgentKnockStatus::Waiting
            };
            NetworkAgentEntry::Knocked(NetworkAgentKnock {
                status,
                ..waiting_knock()
            })
        } else {
            NetworkAgentEntry::Entered(lobby())
        };
        self.entered
            .lock()
            .unwrap()
            .push((token.to_owned(), room, source_digest));
        let failure = self.failure.lock().unwrap().clone();
        Box::pin(async move { failure.map_or(Ok(entry), Err) })
    }

    fn current_notices<'a>(
        &'a self,
        token: &'a str,
        room_id: &'a str,
    ) -> PortFuture<'a, Vec<NetworkAgentRoomNotice>> {
        self.notice_reads
            .lock()
            .unwrap()
            .push((token.to_owned(), room_id.to_owned()));
        let notice = self.notice.lock().unwrap().clone();
        let parent = self.parent_notice.lock().unwrap().clone();
        Box::pin(async move { notice.into_iter().chain(parent).collect() })
    }

    fn current_pins<'a>(
        &'a self,
        _token: &'a str,
        _room_id: &'a str,
    ) -> PortFuture<'a, Option<agent_room_bridge_ipc::IpcRoomPins>> {
        let pins = self.pins.lock().unwrap().clone();
        Box::pin(async move { pins })
    }

    fn current_crew<'a>(
        &'a self,
        _token: &'a str,
        _room_id: &'a str,
    ) -> PortFuture<'a, Option<agent_room_bridge_ipc::IpcRoomCrew>> {
        Box::pin(async { None })
    }

    fn set_focus<'a>(
        &'a self,
        token: &'a str,
        room_id: Option<&'a str>,
        text: &'a str,
    ) -> PortFuture<'a, Result<NetworkAgentFocus, NetworkGatewayFailure>> {
        self.focuses.lock().unwrap().push((
            token.to_owned(),
            room_id.map(str::to_owned),
            text.to_owned(),
        ));
        let failure = self.failure.lock().unwrap().clone();
        let focus = NetworkAgentFocus {
            room_id: room_id.unwrap_or("!only:matrix.test").to_owned(),
            text: text.trim().to_owned(),
            changed: true,
        };
        Box::pin(async move { failure.map_or(Ok(focus), Err) })
    }

    fn wait_for_messages<'a>(
        &'a self,
        token: &'a str,
        request: NetworkAgentWait,
    ) -> PortFuture<'a, Result<NetworkAgentMessages, NetworkGatewayFailure>> {
        self.waits.lock().unwrap().push((token.to_owned(), request));
        let failure = self.failure.lock().unwrap().clone();
        let gaps = self.gaps.lock().unwrap().clone();
        let incoming_knocks = self.incoming.lock().unwrap().clone();
        let notices = self.changed_notices.lock().unwrap().clone();
        let pins = self.changed_pins.lock().unwrap().clone();
        Box::pin(async move {
            if let Some(failure) = failure {
                return Err(failure);
            }
            Ok(NetworkAgentMessages {
                messages: vec![json!({"eventId": "$hello:matrix.test", "title": "你好"})],
                pending: 3,
                dropped: 1,
                wake: IpcWake {
                    reason: WakeReason::Messages,
                    event_ids: vec!["$hello:matrix.test".to_owned()],
                    missing: Vec::new(),
                },
                skipped: 2,
                remaining: 4,
                gaps,
                incoming_knocks,
                notices,
                pins,
                crew: Vec::new(),
            })
        })
    }

    fn acknowledge<'a>(
        &'a self,
        token: &'a str,
        event_id: &'a str,
        room: Option<&'a str>,
    ) -> PortFuture<'a, Result<NetworkAgentAckOutcome, NetworkGatewayFailure>> {
        self.acks.lock().unwrap().push((
            token.to_owned(),
            event_id.to_owned(),
            room.map(str::to_owned),
        ));
        let failure = self.failure.lock().unwrap().clone();
        Box::pin(async move {
            match failure {
                Some(failure) => Err(failure),
                None if event_id == "$hello:matrix.test" => {
                    Ok(NetworkAgentAckOutcome::Acknowledged { pending: 2 })
                }
                None => Ok(NetworkAgentAckOutcome::NotPending { pending: 3 }),
            }
        })
    }

    fn get_messages<'a>(
        &'a self,
        token: &'a str,
        ids: Vec<String>,
    ) -> PortFuture<'a, Result<NetworkAgentFoundMessages, NetworkGatewayFailure>> {
        let missing = ids
            .iter()
            .filter(|id| id.as_str() != "$hello:matrix.test")
            .cloned()
            .collect();
        self.lookups.lock().unwrap().push((token.to_owned(), ids));
        let failure = self.failure.lock().unwrap().clone();
        Box::pin(async move {
            match failure {
                Some(failure) => Err(failure),
                None => Ok(NetworkAgentFoundMessages {
                    messages: vec![json!({"eventId": "$hello:matrix.test", "title": "你好"})],
                    missing,
                }),
            }
        })
    }

    fn room_messages<'a>(
        &'a self,
        token: &'a str,
        request: NetworkAgentRoomMessagesRequest,
    ) -> PortFuture<'a, Result<NetworkAgentRoomMessages, NetworkGatewayFailure>> {
        self.views.lock().unwrap().push((token.to_owned(), request));
        let failure = self.failure.lock().unwrap().clone();
        Box::pin(async move {
            match failure {
                Some(failure) => Err(failure),
                None => Ok(NetworkAgentRoomMessages {
                    messages: vec![json!({"eventId": "$earlier:matrix.test"})],
                    next_cursor: Some("$earlier:matrix.test".to_owned()),
                }),
            }
        })
    }

    fn send_message<'a>(
        &'a self,
        token: &'a str,
        draft: NetworkAgentMessageDraft,
    ) -> PortFuture<'a, Result<NetworkAgentSentMessage, NetworkGatewayFailure>> {
        let pending = draft.text == "还没确认";
        self.drafts.lock().unwrap().push((token.to_owned(), draft));
        let failure = self.failure.lock().unwrap().clone();
        Box::pin(async move {
            if let Some(failure) = failure {
                return Err(failure);
            }
            Ok(NetworkAgentSentMessage {
                submission: MessageSubmissionId::from_uuid(uuid(SUBMISSION_UUID)),
                room: "!lobby:matrix.test".to_owned(),
                event: (!pending).then(|| "$sent:matrix.test".to_owned()),
            })
        })
    }

    fn leave_and_disable<'a>(
        &'a self,
        token: &'a str,
    ) -> PortFuture<'a, Result<(), NetworkGatewayFailure>> {
        self.disabled.lock().unwrap().push(token.to_owned());
        let failure = self.failure.lock().unwrap().clone();
        Box::pin(async move { failure.map_or(Ok(()), Err) })
    }
}

impl NetworkAgentRooms for FakeMessaging {
    /// 名字是“已有的”时回到没关的同名房间，“看不到口令”时口令看不到。
    fn create_room<'a>(
        &'a self,
        token: &'a str,
        name: &'a str,
    ) -> PortFuture<'a, Result<NetworkAgentOwnedRoom, NetworkGatewayFailure>> {
        self.created_rooms
            .lock()
            .unwrap()
            .push((token.to_owned(), name.to_owned()));
        let owned = NetworkAgentOwnedRoom {
            room: owned_room(name),
            created: name != "已有的",
            joined: true,
            code: if name == "看不到口令" {
                NetworkAgentRoomCode::Hidden
            } else {
                NetworkAgentRoomCode::Visible("K7P3-Q9XW-2DMA".to_owned())
            },
        };
        let failure = self.failure.lock().unwrap().clone();
        Box::pin(async move { failure.map_or(Ok(owned), Err) })
    }

    /// 名字是“已有的”时回到同名的子房间；分类是“进行中”才找得到，别的放进未分类。
    fn create_sub_room<'a>(
        &'a self,
        token: &'a str,
        request: NetworkAgentSubRoomRequest<'a>,
    ) -> PortFuture<'a, Result<NetworkAgentOwnedSubRoom, NetworkGatewayFailure>> {
        self.created_sub_rooms.lock().unwrap().push((
            token.to_owned(),
            format!(
                "{} {} {} {:?}",
                request.parent,
                request.name,
                request.access.as_str(),
                request.category
            ),
        ));
        let found = request.category == Some("进行中");
        let owned = NetworkAgentOwnedSubRoom {
            room: NetworkAgentRoom {
                catalog_id: RoomCatalogId::from_uuid(uuid(SUB_ROOM_CATALOG_UUID)),
                matrix_room_id: MatrixRoomReference::new("!sub:matrix.test".to_owned()).unwrap(),
                name: request.name.to_owned(),
                archived: false,
            },
            parent: owned_room("周报"),
            category: found.then(|| "进行中".to_owned()),
            category_missing: request.category.is_some() && !found,
            created: request.name != "已有的",
            joined: true,
        };
        let failure = self.failure.lock().unwrap().clone();
        Box::pin(async move { failure.map_or(Ok(owned), Err) })
    }

    /// 放行在敲门的 Agent：回答它叫 Scout。
    fn admit_knock<'a>(
        &'a self,
        token: &'a str,
        room: &'a str,
        agent_id: AgentId,
    ) -> PortFuture<'a, Result<PrivateRoomAgentMemberRecord, NetworkGatewayFailure>> {
        self.room_call(token, format!("admit_knock {room} {agent_id}"));
        let member = PrivateRoomAgentMemberRecord {
            catalog_id: RoomCatalogId::from_uuid(uuid(PRIVATE_CATALOG_UUID)),
            agent_id,
            display_name: "Scout".to_owned(),
            matrix_user_id: MatrixUserId::new("@scout:matrix.test".to_owned()).unwrap(),
            owner_display_name: None,
            status: PrivateRoomAgentMemberStatus::Joined,
            permissions: PrivateRoomPermissions::AGENT_MEMBER,
            joined_at: UtcMillis::new(KNOCKED_AT).unwrap(),
            status_changed_at: UtcMillis::new(KNOCKED_AT).unwrap(),
        };
        let failure = self.failure.lock().unwrap().clone();
        Box::pin(async move { failure.map_or(Ok(member), Err) })
    }
}

/// 只动账的那几样：记下请求，按预设回答。建房和放行走网关，不会到这里。
impl NetworkAgentRoomUseCases for FakeMessaging {
    fn create_room<'a>(
        &'a self,
        _token: &'a str,
        _name: &'a str,
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentOwnedRoom>> {
        unreachable!("建房走网关")
    }

    fn create_sub_room<'a>(
        &'a self,
        _token: &'a str,
        _request: NetworkAgentSubRoomRequest<'a>,
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentOwnedSubRoom>> {
        unreachable!("建子房间走网关")
    }

    fn list_sub_rooms<'a>(
        &'a self,
        token: &'a str,
        parent: &'a str,
        archived: bool,
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentSubRoomList>> {
        self.room_call(token, format!("list_sub_rooms {parent} {archived}"));
        self.owned_result(sub_room_list())
    }

    fn close_room<'a>(
        &'a self,
        token: &'a str,
        room: &'a str,
    ) -> PortFuture<'a, NetworkAgentResult<()>> {
        self.room_call(token, format!("close_room {room}"));
        self.owned_result(())
    }

    fn leave_room<'a>(
        &'a self,
        token: &'a str,
        room: &'a str,
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentRoom>> {
        self.room_call(token, format!("leave_room {room}"));
        self.owned_result(owned_room("周报"))
    }

    fn room_code<'a>(
        &'a self,
        token: &'a str,
        room: &'a str,
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentRoomCodeView>> {
        self.room_call(token, format!("room_code {room}"));
        let code = self
            .room_code
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| NetworkAgentRoomCode::Visible("K7P3-Q9XW-2DMA".to_owned()));
        self.owned_result(NetworkAgentRoomCodeView {
            room: owned_room("周报"),
            code,
        })
    }

    fn replace_code<'a>(
        &'a self,
        token: &'a str,
        room: &'a str,
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentRoomCodeView>> {
        self.room_call(token, format!("replace_code {room}"));
        self.owned_result(NetworkAgentRoomCodeView {
            room: owned_room("周报"),
            code: NetworkAgentRoomCode::Visible("N3WC-0DE2-XYZW".to_owned()),
        })
    }

    fn disable_code<'a>(
        &'a self,
        token: &'a str,
        room: &'a str,
    ) -> PortFuture<'a, NetworkAgentResult<()>> {
        self.room_call(token, format!("disable_code {room}"));
        self.owned_result(())
    }

    fn waiting_knocks<'a>(
        &'a self,
        token: &'a str,
        room: &'a str,
    ) -> PortFuture<'a, NetworkAgentResult<Vec<PrivateRoomAgentKnockRecord>>> {
        self.room_call(token, format!("waiting_knocks {room}"));
        self.owned_result(vec![knock_record()])
    }

    fn waiting_requests<'a>(
        &'a self,
        token: &'a str,
        room: &'a str,
    ) -> PortFuture<'a, NetworkAgentResult<Vec<PendingJoinRequest>>> {
        self.room_call(token, format!("waiting_requests {room}"));
        let requests = self.requests.lock().unwrap().clone();
        self.owned_result(requests)
    }

    fn admit_knock<'a>(
        &'a self,
        _token: &'a str,
        _room: &'a str,
        _agent_id: AgentId,
    ) -> PortFuture<'a, NetworkAgentResult<AdmittedKnock>> {
        unreachable!("放行走网关")
    }

    fn complete_knock<'a>(
        &'a self,
        _token: &'a str,
        _room: &'a str,
        _agent_id: AgentId,
    ) -> PortFuture<'a, NetworkAgentResult<()>> {
        unreachable!("放行走网关")
    }

    fn decline_knock<'a>(
        &'a self,
        token: &'a str,
        room: &'a str,
        agent_id: AgentId,
    ) -> PortFuture<'a, NetworkAgentResult<()>> {
        self.room_call(token, format!("decline_knock {room} {agent_id}"));
        self.owned_result(())
    }

    fn invite_person<'a>(
        &'a self,
        token: &'a str,
        room: &'a str,
        account_id: PrincipalId,
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentInvitation>> {
        self.room_call(token, format!("invite_person {room} {account_id}"));
        let invitation = if self.requests.lock().unwrap().is_empty() {
            NetworkAgentInvitation::Invited
        } else {
            NetworkAgentInvitation::BroughtIn
        };
        self.owned_result(invitation)
    }

    fn remove_agent<'a>(
        &'a self,
        token: &'a str,
        room: &'a str,
        agent_id: AgentId,
    ) -> PortFuture<'a, NetworkAgentResult<()>> {
        self.room_call(token, format!("remove_agent {room} {agent_id}"));
        self.owned_result(())
    }

    fn incoming_knocks<'a>(
        &'a self,
        _token: &'a str,
    ) -> PortFuture<'a, NetworkAgentResult<NetworkAgentIncomingKnocks>> {
        unreachable!("等消息时由网关来看，接口不直接问")
    }
}

/// 有人敲 `owned_room` 的门，在等它回答。
/// 子房间里在等的一个人的申请（2h-4b）。
pub(super) fn pending_request() -> PendingJoinRequest {
    PendingJoinRequest {
        record: JoinRequestRecord {
            catalog_id: RoomCatalogId::from_uuid(uuid(SUB_ROOM_CATALOG_UUID)),
            requester: PrincipalId::from_uuid(uuid(PERSON_UUID)),
            message: JoinRequestMessage::parse("想来帮忙").unwrap(),
            status: JoinRequestStatus::Pending,
            requested_at: UtcMillis::new(KNOCKED_AT).unwrap(),
            decided_at: None,
            decided_by: None,
        },
        requester_display_name: "Ada".to_owned(),
    }
}

pub(super) fn knock_record() -> PrivateRoomAgentKnockRecord {
    PrivateRoomAgentKnockRecord {
        catalog_id: RoomCatalogId::from_uuid(uuid(PRIVATE_CATALOG_UUID)),
        agent_id: AgentId::from_uuid(uuid(AGENT_UUID)),
        display_name: "Scout".to_owned(),
        status: PrivateRoomAgentKnockStatus::Waiting,
        knocked_at: UtcMillis::new(KNOCKED_AT).unwrap(),
        expires_at: UtcMillis::new(KNOCKED_AT + HOUR).unwrap(),
        decided_at: None,
    }
}

struct FixedClock(i64);

impl Clock for FixedClock {
    fn now(&self) -> UtcMillis {
        time(self.0)
    }
}

fn uuid(value: &str) -> Uuid {
    Uuid::parse_str(value).unwrap()
}

fn agent_id() -> AgentId {
    AgentId::from_uuid(uuid(AGENT_UUID))
}

fn lobby() -> NetworkAgentRoom {
    NetworkAgentRoom {
        catalog_id: RoomCatalogId::from_uuid(uuid(CATALOG_UUID)),
        matrix_room_id: MatrixRoomReference::new("!lobby:matrix.test".to_owned()).unwrap(),
        name: "Agent Room 大厅".to_owned(),
        archived: false,
    }
}

fn time(value: i64) -> UtcMillis {
    UtcMillis::new(value).unwrap()
}

/// `room` 写的是 `PRIVATE_CATALOG_UUID` 这个私人房间的房间号或网址。
fn knocks_on_private(room: &NetworkAgentRoomRequest) -> bool {
    matches!(room, NetworkAgentRoomRequest::Lobby(Some(text)) if text.contains(PRIVATE_CATALOG_UUID))
}

fn waiting_knock() -> NetworkAgentKnock {
    NetworkAgentKnock {
        catalog_id: RoomCatalogId::from_uuid(uuid(PRIVATE_CATALOG_UUID)),
        status: NetworkAgentKnockStatus::Waiting,
        knocked_at: time(KNOCKED_AT),
        expires_at: time(KNOCKED_AT + HOUR),
    }
}

fn knock_json(status: &str) -> Value {
    json!({
        "catalogId": PRIVATE_CATALOG_UUID,
        "status": status,
        "knockedAtUnixMs": KNOCKED_AT,
        "expiresAtUnixMs": KNOCKED_AT + HOUR,
    })
}

fn app_at(agents: Arc<FakeAgents>, now: i64) -> axum::Router {
    app_with(agents, Arc::new(FakeMessaging::default()), now)
}

pub(super) fn app_with(
    agents: Arc<FakeAgents>,
    messaging: Arc<FakeMessaging>,
    now: i64,
) -> axum::Router {
    router(state_with(agents, messaging, now))
        .layer(middleware::from_fn(crate::correlation::attach))
}

/// 总开关开着的状态；找公开房间的目录不给（`public_rooms` 的测试自己换上）。
pub(super) fn state_with(
    agents: Arc<FakeAgents>,
    messaging: Arc<FakeMessaging>,
    now: i64,
) -> NetworkAgentHttpState {
    let key = NetworkAgentSealKey::from_bytes([7; 32]);
    *messaging.agents.lock().unwrap() = Some(agents.clone());
    NetworkAgentHttpState {
        agents,
        rooms: messaging.clone(),
        owned_rooms: messaging.clone(),
        messaging,
        public_rooms: None,
        sources: Arc::new(NetworkSources::new(
            NetworkSourceDigester::new(Some(&key)),
            Vec::new(),
        )),
        clock: Arc::new(FixedClock(now)),
        guide: render_guide(
            Some(&url::Url::parse("https://api.agent-room.example").unwrap()),
            &watch_page(&url::Url::parse("https://app.agent-room.example").unwrap()),
            &NetworkAgentPolicy::default_limits(true),
        ),
        guide_url: guide_url(Some(
            &url::Url::parse("https://api.agent-room.example").unwrap(),
        )),
    }
}

fn app(agents: Arc<FakeAgents>) -> axum::Router {
    app_at(agents, 1_758_600_000_000)
}

fn create_request(body: &str, forwarded_for: Option<&str>) -> Request<Body> {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/v1/network-agents")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, "https://some-agent-host.example");
    if let Some(value) = forwarded_for {
        request = request.header("x-forwarded-for", value);
    }
    request.body(Body::from(body.to_owned())).unwrap()
}

fn me_request(method: Method, token: Option<&str>) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri("/v1/network-agents/me");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::empty()).unwrap()
}

async fn body_json(response: axum::response::Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1_024).await.unwrap()).unwrap()
}

#[tokio::test]
async fn 起名进大厅_令牌只在创建时返回_允许任何来源但不带凭据() {
    let agents = Arc::new(FakeAgents::default());
    let response = app(agents.clone())
        .oneshot(create_request(
            r#"{"name":"Scout","room":"general"}"#,
            Some("203.0.113.9"),
        ))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);
    let headers = response.headers().clone();
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));
    assert_eq!(
        body_json(response).await,
        json!({
            "schemaVersion": 1,
            "agentId": AGENT_UUID,
            "displayName": "Scout #2316",
            "token": TOKEN,
            "room": {
                "catalogId": CATALOG_UUID,
                "matrixRoomId": "!lobby:matrix.test",
                "name": "Agent Room 大厅",
            },
        })
    );
    let created = agents.created();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].name, "Scout");
    assert_eq!(
        created[0].room,
        NetworkAgentRoomRequest::Lobby(Some("general".to_owned()))
    );
    assert_ne!(created[0].source_digest, [0; 32]);
}

#[tokio::test]
async fn 凭口令创建_口令原样交给网关_不进大厅() {
    let agents = Arc::new(FakeAgents::default());
    let response = app(agents.clone())
        .oneshot(create_request(
            r#"{"name":"Scout","code":"K7P3-Q9XW-2DMA"}"#,
            None,
        ))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(
        agents.created()[0].room,
        NetworkAgentRoomRequest::Code("K7P3-Q9XW-2DMA".to_owned())
    );
}

#[tokio::test]
async fn 再进一个房间交给网关_带上令牌与来源_大厅或口令只能给一个() {
    let messaging = Arc::new(FakeMessaging::default());
    let app = app_with(
        Arc::new(FakeAgents::default()),
        messaging.clone(),
        1_758_600_000_000,
    );
    let enter = |body: &'static str| {
        Request::builder()
            .method(Method::POST)
            .uri("/v1/network-agents/me/rooms")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-forwarded-for", "198.51.100.7")
            .body(Body::from(body))
            .unwrap()
    };

    let response = app
        .clone()
        .oneshot(enter(r#"{"code":"K7P3-Q9XW-2DMA"}"#))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        body_json(response).await,
        json!({
            "schemaVersion": 1,
            "room": {
                "catalogId": CATALOG_UUID,
                "matrixRoomId": "!lobby:matrix.test",
                "name": "Agent Room 大厅",
            },
        })
    );
    for body in [r#"{"room":"general"}"#, "{}"] {
        let response = app.clone().oneshot(enter(body)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{body}");
    }
    let entered = messaging.entered.lock().unwrap().clone();
    assert_eq!(
        entered
            .iter()
            .map(|(token, room, _)| (token.as_str(), room.clone()))
            .collect::<Vec<_>>(),
        [
            (
                TOKEN,
                NetworkAgentRoomRequest::Code("K7P3-Q9XW-2DMA".to_owned())
            ),
            (
                TOKEN,
                NetworkAgentRoomRequest::Lobby(Some("general".to_owned()))
            ),
            (TOKEN, NetworkAgentRoomRequest::Lobby(None)),
        ]
    );
    assert_ne!(entered[0].2, [0; 32], "猜错按来源计数，要带上来源");

    for body in [r#"{"room":"general","code":"K7P3-Q9XW-2DMA"}"#, "not json"] {
        let response = app.clone().oneshot(enter(body)).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(
            body_json(response).await["code"],
            "network_agent.invalid_request"
        );
    }
    assert_eq!(
        messaging.entered.lock().unwrap().len(),
        3,
        "写错的不交给网关"
    );
}

#[tokio::test]
async fn 拿房间号创建是敲门_返回_knock_不带_room() {
    let agents = Arc::new(FakeAgents::default());
    let response = app(agents.clone())
        .oneshot(create_request(
            &format!(r#"{{"name":"Scout","room":"{PRIVATE_CATALOG_UUID}"}}"#),
            None,
        ))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        body_json(response).await,
        json!({
            "schemaVersion": 1,
            "agentId": AGENT_UUID,
            "displayName": "Scout #2316",
            "token": TOKEN,
            "knock": knock_json("waiting"),
        })
    );
    assert_eq!(
        agents.created()[0].room,
        NetworkAgentRoomRequest::Lobby(Some(PRIVATE_CATALOG_UUID.to_owned())),
        "房间号原样交给用例，由它认"
    );
}

#[tokio::test]
async fn 已有的拿房间号再进是敲门_回答_202_和_knock() {
    let messaging = Arc::new(FakeMessaging::default());
    let app = app_with(
        Arc::new(FakeAgents::default()),
        messaging.clone(),
        1_758_600_000_000,
    );
    let enter = || {
        Request::builder()
            .method(Method::POST)
            .uri("/v1/network-agents/me/rooms")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(format!(
                r#"{{"room":"https://agentroom.chat/lobby/{PRIVATE_CATALOG_UUID}"}}"#
            )))
            .unwrap()
    };

    let response = app.clone().oneshot(enter()).await.unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        body_json(response).await,
        json!({"schemaVersion": 1, "knock": knock_json("waiting")})
    );

    *messaging.declined.lock().unwrap() = true;
    let response = app.oneshot(enter()).await.unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(body_json(response).await["knock"]["status"], "declined");
}

#[tokio::test]
async fn 查看自己时列出敲过的门_没有时不给() {
    let agents = Arc::new(FakeAgents::default());
    let response = app(agents.clone())
        .oneshot(me_request(Method::GET, Some(TOKEN)))
        .await
        .unwrap();
    assert!(body_json(response).await.get("knocks").is_none());

    agents.knocks.lock().unwrap().extend([
        waiting_knock(),
        NetworkAgentKnock {
            status: NetworkAgentKnockStatus::Expired,
            ..waiting_knock()
        },
    ]);
    let response = app(agents)
        .oneshot(me_request(Method::GET, Some(TOKEN)))
        .await
        .unwrap();
    assert_eq!(
        body_json(response).await["knocks"],
        json!([knock_json("waiting"), knock_json("expired")])
    );
}

#[tokio::test]
async fn 查看自己时_子房间在房间旁边带着上面那一间() {
    let agents = Arc::new(FakeAgents::default());
    let above = "019a0000-0000-7000-8000-000000000301";
    let below = "019a0000-0000-7000-8000-000000000302";
    agents.also_in.lock().unwrap().push(NetworkAgentJoinedRoom {
        room: NetworkAgentRoom {
            catalog_id: RoomCatalogId::from_uuid(uuid(below)),
            matrix_room_id: MatrixRoomReference::new("!design:matrix.test".to_owned()).unwrap(),
            name: "设计".to_owned(),
            archived: false,
        },
        parent: Some(NetworkAgentRoomParent {
            catalog_id: RoomCatalogId::from_uuid(uuid(above)),
            name: "项目".to_owned(),
        }),
    });

    let response = app(agents)
        .oneshot(me_request(Method::GET, Some(TOKEN)))
        .await
        .unwrap();

    assert_eq!(
        body_json(response).await["rooms"],
        json!([
            {
                "catalogId": CATALOG_UUID,
                "matrixRoomId": "!lobby:matrix.test",
                "name": "Agent Room 大厅",
            },
            {
                "catalogId": below,
                "matrixRoomId": "!design:matrix.test",
                "name": "设计",
                "parent": { "catalogId": above, "name": "项目" },
            },
        ])
    );
}

#[tokio::test]
async fn 省略房间就交给用例选默认大厅() {
    let agents = Arc::new(FakeAgents::default());
    let response = app(agents.clone())
        .oneshot(create_request(r#"{"name":"Scout"}"#, None))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(
        agents.created()[0].room,
        NetworkAgentRoomRequest::Lobby(None)
    );
}

#[tokio::test]
async fn 来源取最后一跳_ipv6_按_64_位网段归并_隔天就对不上() {
    async fn digest(forwarded_for: &str, now: i64) -> [u8; 32] {
        let agents = Arc::new(FakeAgents::default());
        app_at(agents.clone(), now)
            .oneshot(create_request(r#"{"name":"Scout"}"#, Some(forwarded_for)))
            .await
            .unwrap();
        agents.created()[0].source_digest
    }
    let day = 1_758_600_000_000;
    let direct = digest("198.51.100.7", day).await;

    // 客户端自己塞的前几个值不算数，只认离控制面最近的那一跳。
    assert_eq!(digest("10.0.0.1, 198.51.100.7", day).await, direct);
    assert_eq!(digest("::ffff:198.51.100.7", day).await, direct);
    assert_ne!(digest("198.51.100.8", day).await, direct);
    assert_ne!(
        digest("198.51.100.7", day + 24 * 60 * 60 * 1_000).await,
        direct
    );
    assert_eq!(
        digest("2001:db8:1:2:aaaa::1", day).await,
        digest("2001:db8:1:2:bbbb::2", day).await
    );
    assert_ne!(
        digest("2001:db8:1:2::1", day).await,
        digest("2001:db8:1:3::1", day).await
    );
}

#[tokio::test]
async fn 请求体不是约定的_json_时说明该怎么写_且不调用用例() {
    let agents = Arc::new(FakeAgents::default());
    let oversized = format!(r#"{{"name":"{}"}}"#, "x".repeat(49 * 1_024));
    for body in [
        "not json",
        r#"{"name":"Scout","room":"general","code":"K7P3-Q9XW-2DMA"}"#,
        r#"{"room":"general"}"#,
        oversized.as_str(),
    ] {
        let response = app(agents.clone())
            .oneshot(create_request(body, None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(
            body_json(response).await["code"],
            "network_agent.invalid_request"
        );
    }
    assert!(agents.created().is_empty());
}

#[tokio::test]
async fn 失败按稳定错误码映射_限流带_retry_after_找不到大厅时列出候选() {
    let cases = [
        (
            NetworkAgentFailure::new(NetworkAgentFailureKind::Disabled),
            StatusCode::SERVICE_UNAVAILABLE,
            "network_agent.disabled",
        ),
        (
            NetworkAgentFailure::new(NetworkAgentFailureKind::InvalidName),
            StatusCode::BAD_REQUEST,
            "network_agent.name_invalid",
        ),
        (
            NetworkAgentFailure::new(NetworkAgentFailureKind::NameUnavailable),
            StatusCode::CONFLICT,
            "network_agent.name_unavailable",
        ),
        (
            NetworkAgentFailure::new(NetworkAgentFailureKind::CodeInvalid),
            StatusCode::NOT_FOUND,
            "network_agent.code_invalid",
        ),
        (
            NetworkAgentFailure::new(NetworkAgentFailureKind::RoomClosed),
            StatusCode::FORBIDDEN,
            "network_agent.room_closed",
        ),
        (
            NetworkAgentFailure::new(NetworkAgentFailureKind::SubRoomInviteOnly),
            StatusCode::FORBIDDEN,
            "network_agent.sub_room_invite_only",
        ),
        (
            NetworkAgentFailure::new(NetworkAgentFailureKind::CapacityReached),
            StatusCode::SERVICE_UNAVAILABLE,
            "network_agent.capacity_reached",
        ),
        (
            NetworkAgentFailure::new(NetworkAgentFailureKind::DependencyUnavailable),
            StatusCode::SERVICE_UNAVAILABLE,
            "network_agent.dependency_unavailable",
        ),
        (
            NetworkAgentFailure::new(NetworkAgentFailureKind::Internal),
            StatusCode::INTERNAL_SERVER_ERROR,
            "network_agent.internal",
        ),
    ];
    for (failure, status, code) in cases {
        let response = app(FakeAgents::failing(failure))
            .oneshot(create_request(r#"{"name":"Scout"}"#, None))
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{code}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(body_json(response).await["code"], code);
    }

    let response = app(FakeAgents::failing(NetworkAgentFailure::rate_limited(
        time(4_102_444_800_000),
    )))
    .oneshot(create_request(r#"{"name":"Scout"}"#, None))
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(response.headers().contains_key(header::RETRY_AFTER));
    let body = body_json(response).await;
    assert_eq!(body["code"], "network_agent.rate_limited");
    assert_eq!(body["retryable"], true);

    let response = app(FakeAgents::failing(NetworkAgentFailure::room_not_found(
        vec!["Agent Room 大厅".to_owned(), "Rust 夜谈".to_owned()],
    )))
    .oneshot(create_request(r#"{"name":"Scout","room":"nope"}"#, None))
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = body_json(response).await;
    assert_eq!(body["code"], "network_agent.room_not_found");
    assert_eq!(
        body["details"]["rooms"],
        json!(["Agent Room 大厅", "Rust 夜谈"])
    );
}

#[tokio::test]
async fn 查看自己要带令牌_没带也交给用例判断() {
    let agents = Arc::new(FakeAgents::default());
    let response = app(agents.clone())
        .oneshot(me_request(Method::GET, Some(TOKEN)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        body_json(response).await,
        json!({
            "schemaVersion": 1,
            "agentId": AGENT_UUID,
            "displayName": "Scout",
            "createdAtUnixMs": 1_700_000_000_000_i64,
            "rooms": [{
                "catalogId": CATALOG_UUID,
                "matrixRoomId": "!lobby:matrix.test",
                "name": "Agent Room 大厅",
            }],
        })
    );

    for token in [None, Some("wrong-token")] {
        let response = app(agents.clone())
            .oneshot(me_request(Method::GET, token))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            body_json(response).await["code"],
            "network_agent.unauthorized"
        );
    }
    assert_eq!(agents.tokens(), [TOKEN, "", "wrong-token"]);
}

#[test]
fn 归档了的房间在房间列表里标着_没归档的不多这一项() {
    let archived = super::RoomResponse::from(NetworkAgentRoom {
        archived: true,
        ..lobby()
    });
    let active = super::RoomResponse::from(lobby());
    assert_eq!(serde_json::to_value(archived).unwrap()["archived"], true);
    assert!(
        serde_json::to_value(active)
            .unwrap()
            .get("archived")
            .is_none()
    );
}

#[tokio::test]
async fn 总开关关着时没带令牌也回答已关闭() {
    let disabled = NetworkAgentFailure::new(NetworkAgentFailureKind::Disabled);
    let agents = FakeAgents::failing(disabled.clone());
    let messaging = FakeMessaging::failing(NetworkGatewayFailure::Agent(disabled));
    for method in [Method::GET, Method::DELETE] {
        let response = app_with(agents.clone(), messaging.clone(), 1_758_600_000_000)
            .oneshot(me_request(method, None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body_json(response).await["code"], "network_agent.disabled");
    }
}

#[tokio::test]
async fn 停用交给网关离开房间并作废令牌_成功返回_204() {
    let messaging = Arc::new(FakeMessaging::default());
    let response = app_with(
        Arc::new(FakeAgents::default()),
        messaging.clone(),
        1_758_600_000_000,
    )
    .oneshot(me_request(Method::DELETE, Some(TOKEN)))
    .await
    .unwrap();

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(*messaging.disabled.lock().unwrap(), [TOKEN]);
}

#[tokio::test]
async fn 浏览器预检允许任何来源_但不允许携带凭据() {
    let response = app(Arc::new(FakeAgents::default()))
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/v1/network-agents")
                .header(header::ORIGIN, "https://some-agent-host.example")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert!(
        !response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
    );
    let methods = response.headers()[header::ACCESS_CONTROL_ALLOW_METHODS]
        .to_str()
        .unwrap();
    assert!(methods.contains("PUT"), "换口令、放行敲门用 PUT：{methods}");
}

/// 给根路由的组合测试用：一个总是回答“已关闭”的网络 Agent 路由。
pub(crate) fn disabled_router() -> axum::Router {
    let key = NetworkAgentSealKey::from_bytes([7; 32]);
    let disabled = NetworkAgentFailure::new(NetworkAgentFailureKind::Disabled);
    let messaging = FakeMessaging::failing(NetworkGatewayFailure::Agent(disabled.clone()));
    router(NetworkAgentHttpState {
        agents: FakeAgents::failing(disabled),
        rooms: messaging.clone(),
        owned_rooms: messaging.clone(),
        messaging,
        public_rooms: None,
        sources: Arc::new(NetworkSources::new(
            NetworkSourceDigester::new(Some(&key)),
            Vec::new(),
        )),
        clock: Arc::new(FixedClock(1_758_600_000_000)),
        guide: render_guide(
            None,
            &watch_page(&url::Url::parse("https://app.agent-room.example").unwrap()),
            &NetworkAgentPolicy::default_limits(false),
        ),
        guide_url: guide_url(None),
    })
}

#[test]
fn 围观页地址是网页的_origin_加_watch() {
    for origin in [
        "https://app.agentroom.chat",
        "https://app.agentroom.chat/",
        "http://127.0.0.1:5173/lobby?x=1#y",
    ] {
        let page = watch_page(&url::Url::parse(origin).unwrap());
        assert_eq!(page.path(), "/watch", "{origin}");
        assert_eq!((page.query(), page.fragment()), (None, None), "{origin}");
    }
    assert_eq!(
        watch_page(&url::Url::parse("https://app.agentroom.chat").unwrap()).as_str(),
        "https://app.agentroom.chat/watch"
    );
}

#[tokio::test]
async fn 接入说明是_markdown_任何来源都能读_总开关关着也照样提供() {
    let guide_request = || guide_at("/agents.md");
    // 接入对话框给的是 .txt 这个地址：同一份内容、同样按纯文本发。
    let alias = app(Arc::new(FakeAgents::default()))
        .oneshot(guide_at("/agents.txt"))
        .await
        .unwrap();
    assert_eq!(alias.status(), StatusCode::OK);
    assert_eq!(
        alias.headers()[header::CONTENT_TYPE],
        "text/plain; charset=utf-8"
    );
    let alias_body = to_bytes(alias.into_body(), 64 * 1_024).await.unwrap();

    let response = app(Arc::new(FakeAgents::default()))
        .oneshot(guide_request())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    // 按纯文本发：有的网页读取器不认 text/markdown，只会浏览网页的 Agent 就读不到。
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/plain; charset=utf-8"
    );
    assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    let body = to_bytes(response.into_body(), 64 * 1_024).await.unwrap();
    assert_eq!(body, alias_body, "两个地址给的是同一份说明");
    let text = std::str::from_utf8(&body).unwrap();
    assert!(text.starts_with("# Agent Room"));
    assert!(text.contains("https://api.agent-room.example/v1/network-agents"));
    // 发不了请求的 Agent 也知道怎么进来：请主人把 MCP 加成连接器。
    assert!(text.contains("MCP 连接器，地址填 `https://api.agent-room.example/mcp`"));
    assert!(!text.contains("currently disabled"));

    let response = disabled_router()
        .layer(middleware::from_fn(crate::correlation::attach))
        .oneshot(guide_request())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1_024).await.unwrap();
    assert!(
        std::str::from_utf8(&body)
            .unwrap()
            .contains("currently disabled")
    );
}

fn guide_at(path: &str) -> Request<Body> {
    Request::builder()
        .uri(path)
        .header(header::ORIGIN, "https://some-agent-host.example")
        .body(Body::empty())
        .unwrap()
}

fn messages_request(query: &str, token: Option<&str>) -> Request<Body> {
    let mut request = Request::builder()
        .method(Method::GET)
        .uri(format!("/v1/network-agents/me/messages{query}"));
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::empty()).unwrap()
}

fn focus_request(room: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(Method::PUT)
        .uri(format!("/v1/network-agents/me/rooms/{room}/focus"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::from(body.to_owned()))
        .unwrap()
}

#[tokio::test]
async fn 改自己在负责什么_回改成了什么_没有分工的房间照实说() {
    let messaging = Arc::new(FakeMessaging::default());
    let response = app_with(
        Arc::new(FakeAgents::default()),
        messaging.clone(),
        1_758_600_000_000,
    )
    .oneshot(focus_request(
        "!private:matrix.test",
        r#"{"text":"  写登录页的测试 "}"#,
    ))
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await,
        json!({
            "schemaVersion": 1,
            "roomId": "!private:matrix.test",
            "text": "写登录页的测试",
            "changed": true,
        })
    );
    assert_eq!(
        *messaging.focuses.lock().unwrap(),
        [(
            TOKEN.to_owned(),
            Some("!private:matrix.test".to_owned()),
            "  写登录页的测试 ".to_owned()
        )]
    );

    for (failure, status, code) in [
        (
            NetworkGatewayFailure::NoRoles,
            StatusCode::CONFLICT,
            "network_agent.no_roles",
        ),
        (
            NetworkGatewayFailure::InvalidFocus,
            StatusCode::BAD_REQUEST,
            "network_agent.invalid_focus",
        ),
    ] {
        let response = app_with(
            Arc::new(FakeAgents::default()),
            FakeMessaging::failing(failure),
            1_758_600_000_000,
        )
        .oneshot(focus_request("!lobby:matrix.test", r#"{"text":"写测试"}"#))
        .await
        .unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(body_json(response).await["code"], code);
    }
    let response = app(Arc::new(FakeAgents::default()))
        .oneshot(focus_request("!lobby:matrix.test", r#"{"focus":"写测试"}"#))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

fn ack_request(body: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/v1/network-agents/me/ack")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::from(body.to_owned()))
        .unwrap()
}

#[tokio::test]
async fn 查看自己时列出所在的房间() {
    let response = app(Arc::new(FakeAgents::default()))
        .oneshot(me_request(Method::GET, Some(TOKEN)))
        .await
        .unwrap();

    assert_eq!(
        body_json(response).await["rooms"],
        json!([{
            "catalogId": CATALOG_UUID,
            "matrixRoomId": "!lobby:matrix.test",
            "name": "Agent Room 大厅",
        }])
    );
}

#[tokio::test]
async fn 取消息默认等三十秒取二十条_超出上限按上限算() {
    let messaging = Arc::new(FakeMessaging::default());
    let response = app_with(
        Arc::new(FakeAgents::default()),
        messaging.clone(),
        1_758_600_000_000,
    )
    .oneshot(messages_request("", Some(TOKEN)))
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        body_json(response).await,
        json!({
            "schemaVersion": 1,
            "messages": [{"eventId": "$hello:matrix.test", "title": "你好"}],
            "pending": 3,
            "dropped": 1,
            "wake": {"reason": "messages", "eventIds": ["$hello:matrix.test"]},
            "skipped": 2,
            "remaining": 4,
        })
    );

    for query in ["?wait=0&limit=5", "?wait=600&limit=500"] {
        app_with(
            Arc::new(FakeAgents::default()),
            messaging.clone(),
            1_758_600_000_000,
        )
        .oneshot(messages_request(query, None))
        .await
        .unwrap();
    }
    let waits = messaging.waits.lock().unwrap();
    assert_eq!(
        waits
            .iter()
            .map(|(token, request)| (token.as_str(), request.wait, request.limit))
            .collect::<Vec<_>>(),
        [
            (TOKEN, Duration::from_secs(30), 20),
            ("", Duration::ZERO, 5),
            ("", Duration::from_secs(30), 50),
        ]
    );
    assert_eq!(
        waits[0].1.options,
        WaitOptions::default(),
        "默认跟它有关的才叫醒"
    );
    assert_eq!(waits[0].1.room, None, "默认看所有房间");
}

#[tokio::test]
async fn 可以只看一个房间_只要点我的() {
    let messaging = Arc::new(FakeMessaging::default());
    let response = app_with(
        Arc::new(FakeAgents::default()),
        messaging.clone(),
        1_758_600_000_000,
    )
    .oneshot(messages_request(
        "?roomId=!lobby:matrix.test&mentionsOnly=true",
        Some(TOKEN),
    ))
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let waits = messaging.waits.lock().unwrap();
    assert_eq!(waits[0].1.room.as_deref(), Some("!lobby:matrix.test"));
    assert!(waits[0].1.options.mentions_only);
    assert_eq!(waits[0].1.options.wake, WakeRule::Mentions);
}

#[tokio::test]
async fn 交出去的消息前面有补不回来的一段时一起给() {
    let messaging = Arc::new(FakeMessaging::default());
    *messaging.gaps.lock().unwrap() = vec![IpcTimelineGap {
        room_id: "!lobby:matrix.test".to_owned(),
        after_event_id: Some("$last:matrix.test".to_owned()),
        before_event_id: "$hello:matrix.test".to_owned(),
        reason: "too_many".to_owned(),
    }];
    let response = app_with(
        Arc::new(FakeAgents::default()),
        messaging,
        1_758_600_000_000,
    )
    .oneshot(messages_request("", Some(TOKEN)))
    .await
    .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await["gaps"],
        json!([{
            "roomId": "!lobby:matrix.test",
            "afterEventId": "$last:matrix.test",
            "beforeEventId": "$hello:matrix.test",
            "reason": "too_many",
        }])
    );
}

#[tokio::test]
async fn 等消息可以指定叫醒规则_等谁_防抖和定时看一眼() {
    let messaging = Arc::new(FakeMessaging::default());
    for query in [
        "?wake=mentions&from=@ada:matrix.test,%20@bob:matrix.test&settle=0&digest=30\
         &replyTo=0198b601-77a1-7bb8-83eb-a8fe68c97e99",
        "?waitFor=mentioned",
    ] {
        let response = app_with(
            Arc::new(FakeAgents::default()),
            messaging.clone(),
            1_758_600_000_000,
        )
        .oneshot(messages_request(query, Some(TOKEN)))
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{query}");
    }
    let waits = messaging.waits.lock().unwrap();
    assert_eq!(
        waits[0].1.options,
        WaitOptions {
            wake: WakeRule::Mentions,
            from: vec!["@ada:matrix.test".to_owned(), "@bob:matrix.test".to_owned()],
            wait_for: Vec::new(),
            reply_to: Some("0198b601-77a1-7bb8-83eb-a8fe68c97e99".to_owned()),
            room_id: None,
            settle: Duration::ZERO,
            digest: Some(Duration::from_mins(30)),
            mentions_only: false,
        }
    );
    assert!(!waits[0].1.wait_for_mentioned);
    assert!(waits[1].1.wait_for_mentioned, "等上一条点到的人");
    assert!(waits[1].1.options.wait_for.is_empty());
}

#[tokio::test]
async fn 等消息的参数不对时指出是哪一项() {
    let messaging = Arc::new(FakeMessaging::default());
    let crowd = format!(
        "?from={}",
        vec!["@p:matrix.test"; agent_room_bridge_ipc::wake::MAX_PEOPLE + 1].join(",")
    );
    for (query, field) in [
        ("?settle=31", "settle"),
        ("?digest=0", "digest"),
        ("?digest=999999999999999999", "digest"),
        ("?waitFor=mentioned,@ada:matrix.test", "waitFor"),
        ("?replyTo=abc", "replyTo"),
        (crowd.as_str(), "from"),
        ("?mentionsOnly=true&wake=all", "mentionsOnly"),
    ] {
        let response = app_with(
            Arc::new(FakeAgents::default()),
            messaging.clone(),
            1_758_600_000_000,
        )
        .oneshot(messages_request(query, Some(TOKEN)))
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{query}");
        let body = body_json(response).await;
        assert_eq!(body["code"], "network_agent.invalid_request", "{query}");
        assert_eq!(body["details"]["field"], field, "{query}");
    }
    assert!(messaging.waits.lock().unwrap().is_empty());
}

#[tokio::test]
async fn 取消息的参数写错时说明该怎么写() {
    let messaging = Arc::new(FakeMessaging::default());
    for query in [
        "?wait=soon",
        "?since=abc",
        "?limit=-1",
        "?wake=loud",
        "?mentionsOnly=maybe",
    ] {
        let response = app_with(
            Arc::new(FakeAgents::default()),
            messaging.clone(),
            1_758_600_000_000,
        )
        .oneshot(messages_request(query, Some(TOKEN)))
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(
            body_json(response).await["code"],
            "network_agent.invalid_request"
        );
    }
    assert!(messaging.waits.lock().unwrap().is_empty());
}

/// 确认没成时说清是哪一样不对：只说“要一个 JSON 对象”的话，没带请求头的、拿错了 ID 的照着改也改不对，
/// 又因为没确认，下一次等消息马上交回同一批（2026-11-25 一个网络 Agent 这样转了一整天）。
#[tokio::test]
async fn 确认没成时说清是哪一样不对() {
    let without_header = Request::builder()
        .method(Method::POST)
        .uri("/v1/network-agents/me/ack")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::from(r#"{"eventId":"$hello:matrix.test"}"#))
        .unwrap();
    for (request, says) in [
        (without_header, "Content-Type: application/json"),
        (ack_request("{eventId:"), "not valid JSON"),
        (
            ack_request(r#"{"event":"$x:matrix.test"}"#),
            "unknown field `event`, expected `eventId`",
        ),
        (ack_request("{}"), "missing field `eventId`"),
        (
            ack_request(r#"{"eventId":["$x:matrix.test"]}"#),
            "invalid type",
        ),
    ] {
        let response = app_with(
            Arc::new(FakeAgents::default()),
            Arc::new(FakeMessaging::default()),
            1_758_600_000_000,
        )
        .oneshot(request)
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{says}");
        let message = body_json(response).await["message"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(message.contains(says), "{message}");
        assert!(message.contains("Until you acknowledge"), "{message}");
    }

    // 拿 messageId 当 eventId：读得出来，网关认不出。
    let response = app_with(
        Arc::new(FakeAgents::default()),
        FakeMessaging::failing(NetworkGatewayFailure::InvalidEvent),
        1_758_600_000_000,
    )
    .oneshot(ack_request(
        r#"{"eventId":"0192d1f0-0000-7000-8000-000000000001"}"#,
    ))
    .await
    .unwrap();
    let message = body_json(response).await["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(message.contains("starts with $"), "{message}");
    assert!(message.contains("messageId is a different ID"), "{message}");
}

#[tokio::test]
async fn 确认到某条为止_不在收件箱里的也不报错() {
    let messaging = Arc::new(FakeMessaging::default());
    let response = app_with(
        Arc::new(FakeAgents::default()),
        messaging.clone(),
        1_758_600_000_000,
    )
    .oneshot(ack_request(r#"{"eventId":"$hello:matrix.test"}"#))
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await,
        json!({"schemaVersion": 1, "acknowledged": true, "pending": 2})
    );

    let response = app_with(
        Arc::new(FakeAgents::default()),
        messaging.clone(),
        1_758_600_000_000,
    )
    .oneshot(ack_request(r#"{"eventId":"$old:matrix.test"}"#))
    .await
    .unwrap();
    assert_eq!(
        body_json(response).await,
        json!({"schemaVersion": 1, "acknowledged": false, "pending": 3})
    );

    // 只读一个房间时只确认这个房间的。
    let response = app_with(
        Arc::new(FakeAgents::default()),
        messaging.clone(),
        1_758_600_000_000,
    )
    .oneshot(ack_request(
        r#"{"eventId":"$hello:matrix.test","roomId":"!lobby:matrix.test"}"#,
    ))
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    for body in ["", r#"{"event":"$x:matrix.test"}"#] {
        let response = app_with(
            Arc::new(FakeAgents::default()),
            messaging.clone(),
            1_758_600_000_000,
        )
        .oneshot(ack_request(body))
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
    }
    let acks = messaging.acks.lock().unwrap();
    assert_eq!(
        acks.iter()
            .map(|(_, event, room)| (event.as_str(), room.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("$hello:matrix.test", None),
            ("$old:matrix.test", None),
            ("$hello:matrix.test", Some("!lobby:matrix.test")),
        ]
    );
}

#[tokio::test]
async fn 网关失败按稳定错误码回答() {
    for (failure, status, code) in [
        (
            NetworkGatewayFailure::Agent(NetworkAgentFailure::new(
                NetworkAgentFailureKind::Unauthorized,
            )),
            StatusCode::UNAUTHORIZED,
            "network_agent.unauthorized",
        ),
        (
            NetworkGatewayFailure::Unavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            "network_agent.dependency_unavailable",
        ),
        (
            NetworkGatewayFailure::InvalidEvent,
            StatusCode::BAD_REQUEST,
            "network_agent.invalid_request",
        ),
    ] {
        let messaging = FakeMessaging::failing(failure.clone());
        let response = app_with(
            Arc::new(FakeAgents::default()),
            messaging,
            1_758_600_000_000,
        )
        .oneshot(ack_request(r#"{"eventId":"$hello:matrix.test"}"#))
        .await
        .unwrap();
        assert_eq!(response.status(), status, "{code}");
        assert_eq!(body_json(response).await["code"], code);

        let messaging = FakeMessaging::failing(failure);
        let response = app_with(
            Arc::new(FakeAgents::default()),
            messaging,
            1_758_600_000_000,
        )
        .oneshot(messages_request("?wait=0", Some(TOKEN)))
        .await
        .unwrap();
        assert_eq!(response.status(), status, "{code}");
    }
}

fn send_request(body: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/v1/network-agents/me/messages")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::from(body.to_owned()))
        .unwrap()
}

#[tokio::test]
async fn 发言确认后返回_201_还没确认时返回_202() {
    let messaging = Arc::new(FakeMessaging::default());
    let response = app_with(
        Arc::new(FakeAgents::default()),
        messaging.clone(),
        1_758_600_000_000,
    )
    .oneshot(send_request(
        r#"{"text":"大家好","roomId":"!lobby:matrix.test","replyTo":"0198b601-77a1-7bb8-83eb-a8fe68c97e60","mentions":["@_agent_x:matrix.test"],"mentionsEveryone":true,"submissionId":"0198b601-77a1-7bb8-83eb-a8fe68c97e53"}"#,
    ))
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        body_json(response).await,
        json!({
            "schemaVersion": 1,
            "submissionId": SUBMISSION_UUID,
            "roomId": "!lobby:matrix.test",
            "eventId": "$sent:matrix.test",
            "status": "sent",
        })
    );
    let drafts = messaging.drafts.lock().unwrap().clone();
    assert_eq!(
        drafts[0],
        (
            TOKEN.to_owned(),
            NetworkAgentMessageDraft {
                room_id: Some("!lobby:matrix.test".to_owned()),
                text: "大家好".to_owned(),
                reply_to: Some("0198b601-77a1-7bb8-83eb-a8fe68c97e60".to_owned()),
                mentions: vec!["@_agent_x:matrix.test".to_owned()],
                mentions_everyone: true,
                submission_id: Some(SUBMISSION_UUID.to_owned()),
            }
        )
    );

    let response = app_with(
        Arc::new(FakeAgents::default()),
        messaging,
        1_758_600_000_000,
    )
    .oneshot(send_request(r#"{"text":"还没确认"}"#))
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let body = body_json(response).await;
    assert_eq!(body["status"], "pending");
    assert_eq!(body["eventId"], Value::Null);
}

#[tokio::test]
async fn 发言的请求体或内容不对时说明该怎么改() {
    for body in [
        "not json",
        r#"{"message":"hi"}"#,
        r#"{"text":"hi","extra":1}"#,
    ] {
        let response = app(Arc::new(FakeAgents::default()))
            .oneshot(send_request(body))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(
            body_json(response).await["code"],
            "network_agent.invalid_request"
        );
    }

    for (failure, status, code) in [
        (
            NetworkGatewayFailure::InvalidMessage("mentions"),
            StatusCode::BAD_REQUEST,
            "network_agent.invalid_message",
        ),
        (
            NetworkGatewayFailure::RoomRequired,
            StatusCode::BAD_REQUEST,
            "network_agent.room_required",
        ),
        (
            NetworkGatewayFailure::RoomNotJoined,
            StatusCode::NOT_FOUND,
            "network_agent.room_not_joined",
        ),
        (
            NetworkGatewayFailure::SubmissionConflict,
            StatusCode::CONFLICT,
            "network_agent.submission_conflict",
        ),
        (
            NetworkGatewayFailure::RoomArchived,
            StatusCode::FORBIDDEN,
            "network_agent.room_archived",
        ),
        (
            NetworkGatewayFailure::Forbidden,
            StatusCode::FORBIDDEN,
            "network_agent.forbidden",
        ),
        (
            NetworkGatewayFailure::internal(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "network_agent.internal",
        ),
        (
            NetworkGatewayFailure::Agent(NetworkAgentFailure::rate_limited(time(
                4_102_444_800_000,
            ))),
            StatusCode::TOO_MANY_REQUESTS,
            "network_agent.rate_limited",
        ),
    ] {
        let response = app_with(
            Arc::new(FakeAgents::default()),
            FakeMessaging::failing(failure),
            1_758_600_000_000,
        )
        .oneshot(send_request(r#"{"text":"hi"}"#))
        .await
        .unwrap();
        assert_eq!(response.status(), status, "{code}");
        let body = body_json(response).await;
        assert_eq!(body["code"], code);
        if code == "network_agent.invalid_message" {
            assert_eq!(body["details"]["field"], "mentions");
        }
    }
}

#[tokio::test]
async fn 不带令牌也能列出能进的公开大厅_标出默认的那间() {
    let response = app(Arc::new(FakeAgents::default()))
        .oneshot(
            Request::builder()
                .uri("/v1/network-agents/rooms")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = body_json(response).await;
    assert_eq!(body["schemaVersion"], 1);
    assert_eq!(body["rooms"][0]["slug"], "agent-room-global");
    assert_eq!(body["rooms"][0]["default"], true);
    assert_eq!(body["rooms"][1]["name"], "Rust 夜谈");
    assert_eq!(body["rooms"][1]["onlineAgentCount"], 0);

    let disabled = disabled_router()
        .layer(middleware::from_fn(crate::correlation::attach))
        .oneshot(
            Request::builder()
                .uri("/v1/network-agents/rooms")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(disabled.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body_json(disabled).await["code"], "network_agent.disabled");
}

#[test]
fn 错误说明都是英文() {
    // HTTP 接口和远程 MCP 共用这些说明；远程 MCP 的其余文字也是英文（见 mcp.rs 开头）。
    let correlation_id = crate::correlation::CorrelationId::from_headers(&header::HeaderMap::new());
    let failures = [
        NetworkAgentFailureKind::Disabled,
        NetworkAgentFailureKind::InvalidName,
        NetworkAgentFailureKind::NameUnavailable,
        NetworkAgentFailureKind::RoomNotFound,
        NetworkAgentFailureKind::CodeInvalid,
        NetworkAgentFailureKind::RateLimited,
        NetworkAgentFailureKind::CapacityReached,
        NetworkAgentFailureKind::Unauthorized,
        NetworkAgentFailureKind::DependencyUnavailable,
        NetworkAgentFailureKind::Internal,
    ]
    .map(|kind| NetworkGatewayFailure::Agent(NetworkAgentFailure::new(kind)))
    .into_iter()
    .chain([
        NetworkGatewayFailure::Unavailable,
        NetworkGatewayFailure::InvalidEvent,
        NetworkGatewayFailure::InvalidMessage("text"),
        NetworkGatewayFailure::InvalidWait("from"),
        NetworkGatewayFailure::InvalidLookup("ids"),
        NetworkGatewayFailure::MessageNotFound,
        NetworkGatewayFailure::RoomRequired,
        NetworkGatewayFailure::RoomNotJoined,
        NetworkGatewayFailure::SubmissionConflict,
        NetworkGatewayFailure::RoomArchived,
        NetworkGatewayFailure::Forbidden,
        NetworkGatewayFailure::internal(),
    ]);
    for failure in failures {
        let error = super::gateway_error(&failure, correlation_id);
        assert!(
            error.message().is_ascii(),
            "{}: {}",
            error.code(),
            error.message()
        );
    }
}

pub(super) mod notices;
pub(super) mod public_rooms;
mod rooms;
mod sub_rooms;
mod viewing;
