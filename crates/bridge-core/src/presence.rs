use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use agent_room_application::ports::{
    Clock, DeviceSignature, MatrixEventId, MatrixEventType, MatrixFailure, MatrixGateway,
    MatrixResult, MatrixRoomId, MatrixRoomStatePosition, MatrixRoomSyncKind, MatrixSyncBatch,
    MatrixTimelineEvent, MatrixUserId, MatrixUserPresence, PortFuture,
};
use agent_room_domain::{
    agent_lifecycle::{
        AgentLifecycle, AgentLiveness, AgentPresenceEvidence, AgentRosterPolicy,
        MatrixPresenceObservation,
    },
    agent_status::{AgentTaskSummary, AgentWorkStatus},
    ids::{AgentId, AgentInstanceId},
    time::{DurationMillis, UtcMillis},
};
use agent_room_protocol_conformance::generated::{
    AgentLiveness as WireLiveness, AgentStatusEvent, AgentStatusVisibility as WireStatusVisibility,
    AgentWorkStatus as WireWorkStatus, Provenance,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::DateTime;
use futures_util::{StreamExt as _, stream};
use serde_json::Value;
use uuid::{Uuid, Version};

use crate::{
    agent_identity::BridgeAgentIdentity,
    agent_verification::{
        AgentEventAuthenticationDecision, AgentEventAuthenticationFailure,
        AgentEventAuthenticationFailureKind, AgentEventAuthenticator,
    },
    presence_tracker::MatrixPresenceUpdate,
};

pub const AGENT_STATUS_EVENT_TYPE: &str = "io.github.rainyflash.agentroom.agent.status.v1";
pub use agent_room_application::agent_roster::AGENT_ROSTER_POLICY_EVENT_TYPE;
const ROOM_MEMBER_EVENT_TYPE: &str = "m.room.member";
/// 在场名单要的房间状态：成员、名片、名单规则。会话开始时同步被当成重复丢掉，就从本机存储读这几种。
pub const PRESENCE_STATE_EVENT_TYPES: [&str; 3] = [
    ROOM_MEMBER_EVENT_TYPE,
    AGENT_STATUS_EVENT_TYPE,
    AGENT_ROSTER_POLICY_EVENT_TYPE,
];
const MAXIMUM_PRESENCE_TARGETS: usize = 50;
const MAXIMUM_STATUS_EVENTS_PER_ROOM: usize = 20_000;
/// 同时最多问几个人的在线状态。
const PRESENCE_FETCH_CONCURRENCY: usize = 4;
/// 一轮最多问几个人；问完再看还有没有没拿到的。
const PRESENCE_FETCH_BATCH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceLeasePolicyError {
    InvalidClockSkew,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresenceLeasePolicy {
    maximum_lease: DurationMillis,
    allowed_clock_skew: DurationMillis,
}

impl PresenceLeasePolicy {
    /// 创建接收端租约上限，禁止发送者用超长状态永久伪装在线。
    ///
    /// # Errors
    ///
    /// 容许偏差不小于最大租期时返回错误。
    pub fn new(
        maximum_lease: DurationMillis,
        allowed_clock_skew: DurationMillis,
    ) -> Result<Self, PresenceLeasePolicyError> {
        if allowed_clock_skew >= maximum_lease {
            return Err(PresenceLeasePolicyError::InvalidClockSkew);
        }
        Ok(Self {
            maximum_lease,
            allowed_clock_skew,
        })
    }

    pub const fn maximum_lease(self) -> DurationMillis {
        self.maximum_lease
    }

    pub const fn allowed_clock_skew(self) -> DurationMillis {
        self.allowed_clock_skew
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedAgentPresence {
    event_id: MatrixEventId,
    room_id: MatrixRoomId,
    identity: BridgeAgentIdentity,
    status: AgentWorkStatus,
    observed_at: UtcMillis,
    lease_expires_at: UtcMillis,
    origin_server_timestamp: u64,
    published_at: UtcMillis,
    last_polled_at: Option<UtcMillis>,
    listening_until: Option<UtcMillis>,
    reception_known: bool,
    card: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedAgentPresenceFields {
    pub event_id: MatrixEventId,
    pub room_id: MatrixRoomId,
    pub identity: BridgeAgentIdentity,
    pub status: AgentWorkStatus,
    pub observed_at: UtcMillis,
    pub lease_expires_at: UtcMillis,
    pub origin_server_timestamp: u64,
    pub published_at: UtcMillis,
    pub last_polled_at: Option<UtcMillis>,
    pub listening_until: Option<UtcMillis>,
    pub reception_known: bool,
    /// 名片（`liveness: "presence"`）：在不在线、在不在等消息看 Matrix 的在线状态。
    pub card: bool,
}

impl ProjectedAgentPresence {
    /// 从已经完成协议校验与实例验签的字段恢复本机临时投影。
    pub fn from_verified_fields(fields: ProjectedAgentPresenceFields) -> Self {
        Self {
            event_id: fields.event_id,
            room_id: fields.room_id,
            identity: fields.identity,
            status: fields.status,
            observed_at: fields.observed_at,
            lease_expires_at: fields.lease_expires_at,
            origin_server_timestamp: fields.origin_server_timestamp,
            published_at: fields.published_at,
            last_polled_at: fields.last_polled_at,
            listening_until: fields.listening_until,
            reception_known: fields.reception_known,
            card: fields.card,
        }
    }

    pub const fn event_id(&self) -> &MatrixEventId {
        &self.event_id
    }

    pub const fn room_id(&self) -> &MatrixRoomId {
        &self.room_id
    }

    pub const fn identity(&self) -> &BridgeAgentIdentity {
        &self.identity
    }

    pub const fn status(&self) -> AgentWorkStatus {
        self.status
    }

    pub const fn observed_at(&self) -> UtcMillis {
        self.observed_at
    }

    pub const fn lease_expires_at(&self) -> UtcMillis {
        self.lease_expires_at
    }

    pub const fn origin_server_timestamp(&self) -> u64 {
        self.origin_server_timestamp
    }

    pub const fn published_at(&self) -> UtcMillis {
        self.published_at
    }
    pub const fn last_polled_at(&self) -> Option<UtcMillis> {
        self.last_polled_at
    }
    pub const fn listening_until(&self) -> Option<UtcMillis> {
        self.listening_until
    }
    /// 名片：只说是谁，在不在线看 Matrix 的在线状态。
    pub const fn is_card(&self) -> bool {
        self.card
    }
    /// 判断在不在线用的证据。名片还没拿到在线状态时按离线算。
    pub fn evidence(&self) -> AgentPresenceEvidence {
        self.evidence_with(None)
    }
    /// 带上这个 Agent 的 Matrix 在线状态；不是名片的照租约判断，用不到它。
    pub fn evidence_with(
        &self,
        presence: Option<MatrixPresenceObservation>,
    ) -> AgentPresenceEvidence {
        AgentPresenceEvidence {
            reported_status: self.status,
            lease_expires_at: self.lease_expires_at.value(),
            last_active_at: self.published_at.value(),
            last_polled_at: self.last_polled_at.map(UtcMillis::value),
            listening_until: self.listening_until.map(UtcMillis::value),
            reception_known: self.reception_known,
            liveness: if self.card {
                AgentLiveness::Presence(presence)
            } else {
                AgentLiveness::Lease
            },
        }
    }

    #[must_use]
    fn revoked(mut self) -> Self {
        self.status = AgentWorkStatus::Offline;
        self.lease_expires_at = self.observed_at;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceObservation {
    presence: ProjectedAgentPresence,
    status: AgentWorkStatus,
    observed_at: UtcMillis,
    pub lifecycle: AgentLifecycle,
    pub last_active_at: i64,
    pub last_polled_at: Option<i64>,
    pub listening_until: Option<i64>,
    pub archive_after_days: u16,
}

impl PresenceObservation {
    pub fn new(
        presence: ProjectedAgentPresence,
        status: AgentWorkStatus,
        observed_at: UtcMillis,
    ) -> Self {
        let evidence = presence.evidence();
        Self {
            presence,
            status,
            observed_at,
            lifecycle: evidence.lifecycle(
                observed_at.value(),
                AgentRosterPolicy::default().archive_after_days(),
            ),
            last_active_at: evidence.last_active_at,
            last_polled_at: evidence.last_polled_at,
            listening_until: evidence.listening_until,
            archive_after_days: AgentRosterPolicy::default().archive_after_days(),
        }
    }

    pub const fn presence(&self) -> &ProjectedAgentPresence {
        &self.presence
    }

    pub const fn status(&self) -> AgentWorkStatus {
        self.status
    }

    pub const fn observed_at(&self) -> UtcMillis {
        self.observed_at
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceMembershipChange {
    matrix_user_id: MatrixUserId,
    joined: bool,
}

impl PresenceMembershipChange {
    pub const fn new(matrix_user_id: MatrixUserId, joined: bool) -> Self {
        Self {
            matrix_user_id,
            joined,
        }
    }

    pub const fn matrix_user_id(&self) -> &MatrixUserId {
        &self.matrix_user_id
    }

    pub const fn joined(&self) -> bool {
        self.joined
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceRoomProjectionMode {
    Delta,
    Replace,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceRoomProjection {
    room_id: MatrixRoomId,
    mode: PresenceRoomProjectionMode,
    memberships: Vec<PresenceMembershipChange>,
    presences: Vec<ProjectedAgentPresence>,
    policy: Option<AgentRosterPolicy>,
}

impl PresenceRoomProjection {
    pub const fn new(
        room_id: MatrixRoomId,
        mode: PresenceRoomProjectionMode,
        memberships: Vec<PresenceMembershipChange>,
        presences: Vec<ProjectedAgentPresence>,
    ) -> Self {
        Self {
            room_id,
            mode,
            memberships,
            presences,
            policy: None,
        }
    }

    pub const fn room_id(&self) -> &MatrixRoomId {
        &self.room_id
    }

    pub const fn mode(&self) -> PresenceRoomProjectionMode {
        self.mode
    }

    pub fn memberships(&self) -> &[PresenceMembershipChange] {
        &self.memberships
    }

    pub fn presences(&self) -> &[ProjectedAgentPresence] {
        &self.presences
    }

    #[must_use]
    pub const fn with_policy(mut self, policy: Option<AgentRosterPolicy>) -> Self {
        self.policy = policy;
        self
    }
    pub const fn policy(&self) -> Option<AgentRosterPolicy> {
        self.policy
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceProjectionBatch {
    rooms: Vec<PresenceRoomProjection>,
    presence: Option<MatrixPresenceUpdate>,
}

impl PresenceProjectionBatch {
    pub const fn new(rooms: Vec<PresenceRoomProjection>) -> Self {
        Self {
            rooms,
            presence: None,
        }
    }

    /// 这次同步带回的 Matrix 在线状态。
    #[must_use]
    pub fn with_presence(mut self, presence: MatrixPresenceUpdate) -> Self {
        self.presence = Some(presence);
        self
    }

    pub fn rooms(&self) -> &[PresenceRoomProjection] {
        &self.rooms
    }

    pub const fn presence(&self) -> Option<&MatrixPresenceUpdate> {
        self.presence.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceQuery {
    room_id: MatrixRoomId,
    agent_ids: BTreeSet<AgentId>,
    observed_at: UtcMillis,
}

impl PresenceQuery {
    /// 创建有界状态查询；空 Agent 集合表示查询当前房间全部实例。
    ///
    /// # Errors
    ///
    /// 显式目标超过协议上限时返回错误。
    pub fn new(
        room_id: MatrixRoomId,
        agent_ids: impl IntoIterator<Item = AgentId>,
        observed_at: UtcMillis,
    ) -> Result<Self, PresenceQueryError> {
        let agent_ids = agent_ids.into_iter().collect::<BTreeSet<_>>();
        if agent_ids.len() > MAXIMUM_PRESENCE_TARGETS {
            return Err(PresenceQueryError::TooManyTargets);
        }
        Ok(Self {
            room_id,
            agent_ids,
            observed_at,
        })
    }

    pub const fn room_id(&self) -> &MatrixRoomId {
        &self.room_id
    }

    pub const fn agent_ids(&self) -> &BTreeSet<AgentId> {
        &self.agent_ids
    }

    pub const fn observed_at(&self) -> UtcMillis {
        self.observed_at
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceQueryError {
    TooManyTargets,
    InvalidPageSize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceProjectionFailureKind {
    Unavailable,
    Corrupt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresenceProjectionFailure {
    kind: PresenceProjectionFailureKind,
}

impl PresenceProjectionFailure {
    pub const fn new(kind: PresenceProjectionFailureKind) -> Self {
        Self { kind }
    }

    pub const fn kind(self) -> PresenceProjectionFailureKind {
        self.kind
    }
}

pub trait PresenceProjectionRepository: Send + Sync {
    fn apply<'a>(
        &'a self,
        batch: &'a PresenceProjectionBatch,
    ) -> PortFuture<'a, Result<(), PresenceProjectionFailure>>;

    fn list<'a>(
        &'a self,
        query: &'a PresenceQuery,
    ) -> PortFuture<'a, Result<Vec<PresenceObservation>, PresenceProjectionFailure>>;

    /// 写名片、还在房间里、却还没拿到在线状态的人，最多 `limit` 个：同步里没带，要另外去问。
    /// 问失败的过一会儿才再给。默认没有。
    fn presence_wanted(
        &self,
        now: UtcMillis,
        limit: usize,
    ) -> PortFuture<'_, Result<Vec<MatrixUserId>, PresenceProjectionFailure>> {
        let _ = (now, limit);
        Box::pin(std::future::ready(Ok(Vec::new())))
    }

    /// 记下问到的在线状态，`None` 是没问到。默认不记。
    fn record_fetched_presence<'a>(
        &'a self,
        user_id: &'a MatrixUserId,
        presence: Option<&'a MatrixUserPresence>,
        fetched_at: UtcMillis,
    ) -> PortFuture<'a, Result<(), PresenceProjectionFailure>> {
        let _ = (user_id, presence, fetched_at);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// 问一个人的 Matrix 在线状态。任何 [`MatrixGateway`] 都能问。
pub trait MatrixPresenceReader: Send + Sync {
    fn read_presence<'a>(
        &'a self,
        user_id: &'a MatrixUserId,
    ) -> PortFuture<'a, MatrixResult<MatrixUserPresence>>;
}

impl<T: MatrixGateway + ?Sized> MatrixPresenceReader for T {
    fn read_presence<'a>(
        &'a self,
        user_id: &'a MatrixUserId,
    ) -> PortFuture<'a, MatrixResult<MatrixUserPresence>> {
        self.user_presence(user_id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceSyncIssueReason {
    MissingEnvelope,
    InvalidEnvelope,
    SenderMismatch,
    InvalidMembership,
    InvalidRosterPolicy,
    TooManyStatusEvents,
    InvalidLease,
    FutureEvent,
    UnknownInstance,
    RevokedInstance,
    AgentInstanceMismatch,
    InvalidSignature,
    OutsideInstanceValidityWindow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceSyncIssue {
    pub room_id: MatrixRoomId,
    pub event_id: Option<MatrixEventId>,
    pub reason: PresenceSyncIssueReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceSyncOutcome {
    accepted_statuses: usize,
    membership_changes: usize,
    issues: Vec<PresenceSyncIssue>,
}

impl PresenceSyncOutcome {
    pub const fn accepted_statuses(&self) -> usize {
        self.accepted_statuses
    }

    pub const fn membership_changes(&self) -> usize {
        self.membership_changes
    }

    pub fn issues(&self) -> &[PresenceSyncIssue] {
        &self.issues
    }
}

/// 开会话那一次全量同步之后在场名单是怎么来的（[`PresenceSyncService::process_session_start`]）。
#[derive(Debug)]
pub enum PresenceSessionStart {
    /// 照同步带回的房间建的（或者这个 Agent 不在任何房间里）。
    Synced(PresenceSyncOutcome),
    /// 同步被当成重复丢掉了，照本机存储里这几间房的状态重建的。
    RebuiltFromStore {
        outcome: PresenceSyncOutcome,
        rooms: usize,
    },
    /// 同步被当成重复丢掉了，本机存储也读不了：名单等房间里下一次有变化再补。
    StoreUnreadable {
        outcome: PresenceSyncOutcome,
        failure: MatrixFailure,
    },
}

impl PresenceSessionStart {
    pub const fn outcome(&self) -> &PresenceSyncOutcome {
        match self {
            Self::Synced(outcome)
            | Self::RebuiltFromStore { outcome, .. }
            | Self::StoreUnreadable { outcome, .. } => outcome,
        }
    }

    pub fn into_outcome(self) -> PresenceSyncOutcome {
        match self {
            Self::Synced(outcome)
            | Self::RebuiltFromStore { outcome, .. }
            | Self::StoreUnreadable { outcome, .. } => outcome,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceSyncFailureKind {
    Authentication,
    Projection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresenceSyncFailure {
    kind: PresenceSyncFailureKind,
    authentication: Option<AgentEventAuthenticationFailure>,
    projection: Option<PresenceProjectionFailure>,
}

impl PresenceSyncFailure {
    const fn authentication(failure: AgentEventAuthenticationFailure) -> Self {
        Self {
            kind: PresenceSyncFailureKind::Authentication,
            authentication: Some(failure),
            projection: None,
        }
    }

    const fn projection(failure: PresenceProjectionFailure) -> Self {
        Self {
            kind: PresenceSyncFailureKind::Projection,
            authentication: None,
            projection: Some(failure),
        }
    }

    pub const fn kind(self) -> PresenceSyncFailureKind {
        self.kind
    }

    pub const fn authentication_failure(self) -> Option<AgentEventAuthenticationFailure> {
        self.authentication
    }

    pub const fn projection_failure(self) -> Option<PresenceProjectionFailure> {
        self.projection
    }
}

pub struct PresenceSyncDependencies {
    pub authenticator: Arc<dyn AgentEventAuthenticator>,
    pub projections: Arc<dyn PresenceProjectionRepository>,
    pub clock: Arc<dyn Clock>,
}

pub struct PresenceSyncService {
    authenticator: Arc<dyn AgentEventAuthenticator>,
    projections: Arc<dyn PresenceProjectionRepository>,
    clock: Arc<dyn Clock>,
    policy: PresenceLeasePolicy,
}

impl PresenceSyncService {
    pub fn new(dependencies: PresenceSyncDependencies, policy: PresenceLeasePolicy) -> Self {
        Self {
            authenticator: dependencies.authenticator,
            projections: dependencies.projections,
            clock: dependencies.clock,
            policy,
        }
    }

    /// 从 Matrix 当前状态构建经实例签名验证的本机 Presence 投影。
    ///
    /// 单个畸形或不可信事件只被隔离；验签依赖或投影不可用时整个批次失败。
    ///
    /// # Errors
    ///
    /// 实例验签服务或本机投影不可用时返回阶段化错误。
    pub async fn process(
        &self,
        sync: &MatrixSyncBatch,
        full_state: bool,
    ) -> Result<PresenceSyncOutcome, PresenceSyncFailure> {
        let observed_at = self.clock.now();
        let mut room_updates = Vec::with_capacity(sync.rooms().len());
        let mut issues = Vec::new();
        let mut accepted_statuses = 0;
        let mut membership_changes = 0;

        for room in sync.rooms() {
            if room.kind() != MatrixRoomSyncKind::Joined {
                room_updates.push(PresenceRoomProjection::new(
                    room.room_id().clone(),
                    PresenceRoomProjectionMode::Remove,
                    Vec::new(),
                    Vec::new(),
                ));
                continue;
            }

            let events = presence_state_events(room);
            let mut memberships = Vec::new();
            let mut presences = Vec::new();
            let mut status_events = 0;
            let mut roster_policy = None;
            for event in events {
                if event.event_type().as_str() == AGENT_ROSTER_POLICY_EVENT_TYPE {
                    // Matrix enforces the state-event ACL; only the control plane writes this policy.
                    match parse_roster_policy(event) {
                        Some(policy) => roster_policy = Some(policy),
                        None => issues.push(issue(
                            room.room_id(),
                            event,
                            PresenceSyncIssueReason::InvalidRosterPolicy,
                        )),
                    }
                    continue;
                }
                if event.event_type().as_str() == ROOM_MEMBER_EVENT_TYPE {
                    match parse_membership(event) {
                        Ok(change) => memberships.push(change),
                        Err(reason) => issues.push(issue(room.room_id(), event, reason)),
                    }
                    continue;
                }
                if event.event_type().as_str() != AGENT_STATUS_EVENT_TYPE {
                    continue;
                }
                status_events += 1;
                if status_events > MAXIMUM_STATUS_EVENTS_PER_ROOM {
                    issues.push(issue(
                        room.room_id(),
                        event,
                        PresenceSyncIssueReason::TooManyStatusEvents,
                    ));
                    continue;
                }
                let pending = match parse_status(room.room_id(), event, observed_at, self.policy) {
                    Ok(pending) => pending,
                    Err(reason) => {
                        issues.push(issue(room.room_id(), event, reason));
                        continue;
                    }
                };
                let decision = self.authenticate(&pending).await?;
                match decision {
                    AgentEventAuthenticationDecision::Trusted => {
                        presences.push(pending.presence);
                        accepted_statuses += 1;
                    }
                    AgentEventAuthenticationDecision::TrustedHistoricalRevoked => {
                        presences.push(pending.presence.revoked());
                        accepted_statuses += 1;
                    }
                    _ => issues.push(issue(room.room_id(), event, authentication_issue(decision))),
                }
            }
            membership_changes += memberships.len();
            room_updates.push(
                PresenceRoomProjection::new(
                    room.room_id().clone(),
                    if full_state {
                        PresenceRoomProjectionMode::Replace
                    } else {
                        PresenceRoomProjectionMode::Delta
                    },
                    memberships,
                    presences,
                )
                .with_policy(roster_policy),
            );
        }

        let batch = PresenceProjectionBatch::new(room_updates).with_presence(
            MatrixPresenceUpdate::new(observed_at, full_state, sync.presence().to_vec()),
        );
        self.projections
            .apply(&batch)
            .await
            .map_err(PresenceSyncFailure::projection)?;
        Ok(PresenceSyncOutcome {
            accepted_statuses,
            membership_changes,
            issues,
        })
    }

    /// 开一段在线会话时那一次全量同步（`full_state`）。
    ///
    /// 房间里自上次同步以来没有新东西时，服务器回的同步位置和本机记着的一样，matrix-sdk 把整个
    /// 回答当成重复丢掉（`Got the same sync response twice`），交回来的这一批一间房也没有，在场
    /// 名单就从空开始、一直是空的（Alpha 112 的发布验收：Bridge 重启、接收端交回以后都是空的）。
    /// 这时改从本机存储读每个已加入房间的成员、名片和名单规则，照全量同步重建；存储读不了就照旧，
    /// 等房间里下一次有变化。
    ///
    /// # Errors
    ///
    /// 和 [`Self::process`] 一样：实例验签服务或本机投影不可用时返回阶段化错误。
    pub async fn process_session_start(
        &self,
        sync: &MatrixSyncBatch,
        matrix: &dyn MatrixGateway,
    ) -> Result<PresenceSessionStart, PresenceSyncFailure> {
        let outcome = self.process(sync, true).await?;
        if !sync.rooms().is_empty() {
            return Ok(PresenceSessionStart::Synced(outcome));
        }
        let types = PRESENCE_STATE_EVENT_TYPES
            .iter()
            .filter_map(|event_type| MatrixEventType::new(*event_type).ok())
            .collect::<Vec<_>>();
        match matrix.stored_room_state(&types).await {
            Ok(rooms) if !rooms.is_empty() => {
                let stored = MatrixSyncBatch::new(sync.next_batch().clone(), rooms);
                let rooms = stored.rooms().len();
                Ok(PresenceSessionStart::RebuiltFromStore {
                    outcome: self.process(&stored, true).await?,
                    rooms,
                })
            }
            Ok(_) => Ok(PresenceSessionStart::Synced(outcome)),
            Err(failure) => Ok(PresenceSessionStart::StoreUnreadable { outcome, failure }),
        }
    }

    /// 问同步里没带的、写名片的 Agent 的在线状态，同时最多问几个，问到没有要问的为止。
    /// 问失败的记下来，过一会儿再问，这一轮不再问它。返回问了几个人。
    ///
    /// # Errors
    ///
    /// 本机投影不可用时返回错误。
    pub async fn fetch_missing_presence<M: MatrixPresenceReader + ?Sized>(
        &self,
        matrix: &M,
    ) -> Result<usize, PresenceProjectionFailure> {
        let mut asked = 0;
        loop {
            let wanted = self
                .projections
                .presence_wanted(self.clock.now(), PRESENCE_FETCH_BATCH)
                .await?;
            if wanted.is_empty() {
                return Ok(asked);
            }
            asked += wanted.len();
            let mut answers = stream::iter(wanted)
                .map(|user_id| async move {
                    let answer = matrix.read_presence(&user_id).await;
                    (user_id, answer)
                })
                .buffer_unordered(PRESENCE_FETCH_CONCURRENCY);
            while let Some((user_id, answer)) = answers.next().await {
                self.projections
                    .record_fetched_presence(&user_id, answer.as_ref().ok(), self.clock.now())
                    .await?;
            }
        }
    }

    async fn authenticate(
        &self,
        pending: &PendingPresence,
    ) -> Result<AgentEventAuthenticationDecision, PresenceSyncFailure> {
        self.authenticator
            .authenticate(
                pending.presence.identity.agent_id(),
                pending.presence.identity.agent_instance_id(),
                pending.origin_server_timestamp,
                &pending.canonical_event,
                &pending.signature,
            )
            .await
            .map_err(PresenceSyncFailure::authentication)
    }
}

struct PendingPresence {
    presence: ProjectedAgentPresence,
    origin_server_timestamp: UtcMillis,
    canonical_event: Vec<u8>,
    signature: DeviceSignature,
}

fn presence_state_events(
    room: &agent_room_application::ports::MatrixRoomSync,
) -> Vec<&MatrixTimelineEvent> {
    match room.state_position() {
        MatrixRoomStatePosition::BeforeTimeline => room
            .state()
            .iter()
            .chain(room.timeline())
            .filter(|event| event.state_key().is_some())
            .collect(),
        MatrixRoomStatePosition::AfterTimeline => room
            .state()
            .iter()
            .filter(|event| event.state_key().is_some())
            .collect(),
    }
}

fn parse_membership(
    event: &MatrixTimelineEvent,
) -> Result<PresenceMembershipChange, PresenceSyncIssueReason> {
    let state_key = event
        .state_key()
        .ok_or(PresenceSyncIssueReason::MissingEnvelope)?;
    let matrix_user_id = MatrixUserId::new(state_key.to_owned())
        .map_err(|_| PresenceSyncIssueReason::InvalidMembership)?;
    let membership = event
        .content()
        .get("membership")
        .and_then(Value::as_str)
        .ok_or(PresenceSyncIssueReason::InvalidMembership)?;
    if !matches!(membership, "ban" | "invite" | "join" | "knock" | "leave") {
        return Err(PresenceSyncIssueReason::InvalidMembership);
    }
    Ok(PresenceMembershipChange::new(
        matrix_user_id,
        membership == "join",
    ))
}

fn parse_status(
    room_id: &MatrixRoomId,
    event: &MatrixTimelineEvent,
    observed_at: UtcMillis,
    policy: PresenceLeasePolicy,
) -> Result<PendingPresence, PresenceSyncIssueReason> {
    let event_id = event
        .event_id()
        .cloned()
        .ok_or(PresenceSyncIssueReason::MissingEnvelope)?;
    let sender = event
        .sender()
        .ok_or(PresenceSyncIssueReason::MissingEnvelope)?;
    let state_key = event
        .state_key()
        .ok_or(PresenceSyncIssueReason::MissingEnvelope)?;
    let origin_server_timestamp = event
        .origin_server_timestamp()
        .and_then(|value| i64::try_from(value).ok())
        .and_then(|value| UtcMillis::new(value).ok())
        .ok_or(PresenceSyncIssueReason::MissingEnvelope)?;
    validate_property_limits(event.content())?;
    let (canonical_event, signature) = canonical_and_signature(event.content())?;
    let wire = serde_json::from_value::<AgentStatusEvent>(event.content().clone())
        .map_err(|_| PresenceSyncIssueReason::InvalidEnvelope)?;
    validate_wire_status(&wire)?;
    if wire.schema_version != "1.0" || wire.event_type != AGENT_STATUS_EVENT_TYPE {
        return Err(PresenceSyncIssueReason::InvalidEnvelope);
    }
    let agent_id = AgentId::from_uuid(parse_v7(&wire.actor.agent.agent_id)?);
    let instance_id = AgentInstanceId::from_uuid(parse_v7(&wire.actor.instance_id)?);
    parse_v7(&wire.id)?;
    parse_v7(&wire.correlation_id)?;
    if state_key != wire.actor.instance_id || sender.as_str() != wire.actor.agent.matrix_user_id {
        return Err(PresenceSyncIssueReason::SenderMismatch);
    }
    if wire.actor.provenance != Provenance::AutonomousAgent {
        return Err(PresenceSyncIssueReason::InvalidEnvelope);
    }
    let mut identity = BridgeAgentIdentity::new(
        agent_id,
        wire.actor.agent.display_name,
        wire.actor.agent.matrix_user_id,
        instance_id,
    )
    .map_err(|_| PresenceSyncIssueReason::InvalidEnvelope)?;
    if let Some(avatar_url) = wire.actor.agent.avatar_url {
        identity = identity
            .with_avatar_url(avatar_url)
            .map_err(|_| PresenceSyncIssueReason::InvalidEnvelope)?;
    }
    let created_at = parse_time(&wire.created_at)?;
    let last_polled_at = wire
        .extensions
        .get("lastPolledAt")
        .map(|value| {
            value
                .as_str()
                .ok_or(PresenceSyncIssueReason::InvalidEnvelope)
                .and_then(parse_time)
        })
        .transpose()?
        .filter(|polled| *polled <= created_at);
    // 旧版写的一方只有 `listeningUntil`（最多 15 秒）；新版另带 `waitingUntil`（最多 3 分钟），
    // 取两者中较晚的作为等待截止。
    let listening_until = wait_deadline(
        &wire.extensions,
        "listeningUntil",
        created_at,
        agent_room_domain::agent_lifecycle::RECEPTION_FRESHNESS_MS,
    )?;
    let waiting_until = wait_deadline(
        &wire.extensions,
        "waitingUntil",
        created_at,
        agent_room_domain::agent_lifecycle::WAITING_LEASE_MS,
    )?;
    let reception_known = wire.extensions.contains_key("listeningUntil")
        || wire.extensions.contains_key("waitingUntil");
    let card = wire.liveness == Some(WireLiveness::Presence);
    let listening_until = listening_until.max(waiting_until);
    let claimed_expiry = parse_time(&wire.lease_expires_at)?;
    let effective_expiry = evaluate_lease(created_at, claimed_expiry, observed_at, policy)?;
    let status = wire_status(&wire.status);
    Ok(PendingPresence {
        presence: ProjectedAgentPresence::from_verified_fields(ProjectedAgentPresenceFields {
            event_id,
            room_id: room_id.clone(),
            identity,
            status,
            observed_at,
            lease_expires_at: effective_expiry,
            origin_server_timestamp: event.origin_server_timestamp().expect("已检查服务端时间戳"),
            published_at: created_at,
            last_polled_at,
            listening_until,
            reception_known,
            card,
        }),
        origin_server_timestamp,
        canonical_event,
        signature,
    })
}

/// 读一个等待截止字段：缺省或 `null` 表示没在等待；晚于发布时间超过 `limit_ms` 的整条事件作废。
fn wait_deadline(
    extensions: &BTreeMap<String, Value>,
    field: &str,
    created_at: UtcMillis,
    limit_ms: i64,
) -> Result<Option<UtcMillis>, PresenceSyncIssueReason> {
    let deadline = extensions
        .get(field)
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_str()
                .ok_or(PresenceSyncIssueReason::InvalidEnvelope)
                .and_then(parse_time)
        })
        .transpose()?;
    if deadline.is_some_and(|until| until.value() > created_at.value().saturating_add(limit_ms)) {
        return Err(PresenceSyncIssueReason::InvalidEnvelope);
    }
    Ok(deadline)
}

fn parse_roster_policy(event: &MatrixTimelineEvent) -> Option<AgentRosterPolicy> {
    if event.state_key() != Some("") || event.content().get("schemaVersion")?.as_u64()? != 1 {
        return None;
    }
    AgentRosterPolicy::new(u16::try_from(event.content().get("archiveAfterDays")?.as_u64()?).ok()?)
}

fn validate_wire_status(wire: &AgentStatusEvent) -> Result<(), PresenceSyncIssueReason> {
    if wire.extensions.len() > 11
        || wire.actor.extensions.len() > 9
        || wire.actor.agent.extensions.len() > 12
    {
        return Err(PresenceSyncIssueReason::InvalidEnvelope);
    }
    let has_details =
        wire.task_summary.is_some() || wire.started_at.is_some() || wire.progress.is_some();
    if wire.visibility == WireStatusVisibility::Coarse && has_details {
        return Err(PresenceSyncIssueReason::InvalidEnvelope);
    }
    if let Some(summary) = wire.task_summary.as_ref() {
        AgentTaskSummary::new(summary.clone())
            .map_err(|_| PresenceSyncIssueReason::InvalidEnvelope)?;
    }
    if let Some(started_at) = wire.started_at.as_deref() {
        parse_time(started_at)?;
    }
    if wire
        .progress
        .is_some_and(|progress| !progress.is_finite() || !(0.0..=1.0).contains(&progress))
    {
        return Err(PresenceSyncIssueReason::InvalidEnvelope);
    }
    Ok(())
}

fn evaluate_lease(
    created_at: UtcMillis,
    claimed_expiry: UtcMillis,
    observed_at: UtcMillis,
    policy: PresenceLeasePolicy,
) -> Result<UtcMillis, PresenceSyncIssueReason> {
    let maximum_lease = i64::try_from(policy.maximum_lease().value())
        .map_err(|_| PresenceSyncIssueReason::InvalidLease)?;
    let lifetime = claimed_expiry.value().saturating_sub(created_at.value());
    if lifetime <= 0 || lifetime > maximum_lease {
        return Err(PresenceSyncIssueReason::InvalidLease);
    }
    let latest_created_at = observed_at
        .checked_add(policy.allowed_clock_skew())
        .map_err(|_| PresenceSyncIssueReason::InvalidLease)?;
    if created_at > latest_created_at {
        return Err(PresenceSyncIssueReason::FutureEvent);
    }
    let sender_deadline = claimed_expiry
        .checked_add(policy.allowed_clock_skew())
        .map_err(|_| PresenceSyncIssueReason::InvalidLease)?;
    let local_deadline = observed_at
        .checked_add(policy.maximum_lease())
        .and_then(|value| value.checked_add(policy.allowed_clock_skew()))
        .map_err(|_| PresenceSyncIssueReason::InvalidLease)?;
    Ok(sender_deadline.min(local_deadline))
}

fn canonical_and_signature(
    content: &Value,
) -> Result<(Vec<u8>, DeviceSignature), PresenceSyncIssueReason> {
    let signature = content
        .get("signature")
        .and_then(Value::as_str)
        .ok_or(PresenceSyncIssueReason::InvalidEnvelope)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(signature)
        .map_err(|_| PresenceSyncIssueReason::InvalidEnvelope)?;
    let signature =
        DeviceSignature::new(bytes).map_err(|_| PresenceSyncIssueReason::InvalidEnvelope)?;
    let mut unsigned = content.clone();
    unsigned
        .as_object_mut()
        .ok_or(PresenceSyncIssueReason::InvalidEnvelope)?
        .remove("signature")
        .ok_or(PresenceSyncIssueReason::InvalidEnvelope)?;
    let canonical =
        serde_jcs::to_vec(&unsigned).map_err(|_| PresenceSyncIssueReason::InvalidEnvelope)?;
    Ok((canonical, signature))
}

fn validate_property_limits(content: &Value) -> Result<(), PresenceSyncIssueReason> {
    let object = content
        .as_object()
        .ok_or(PresenceSyncIssueReason::InvalidEnvelope)?;
    if object.len() > 24 {
        return Err(PresenceSyncIssueReason::InvalidEnvelope);
    }
    Ok(())
}

fn parse_v7(value: &str) -> Result<Uuid, PresenceSyncIssueReason> {
    let value = Uuid::parse_str(value).map_err(|_| PresenceSyncIssueReason::InvalidEnvelope)?;
    if value.get_version() != Some(Version::SortRand) {
        return Err(PresenceSyncIssueReason::InvalidEnvelope);
    }
    Ok(value)
}

fn parse_time(value: &str) -> Result<UtcMillis, PresenceSyncIssueReason> {
    let parsed = DateTime::parse_from_rfc3339(value)
        .map_err(|_| PresenceSyncIssueReason::InvalidEnvelope)?;
    UtcMillis::new(parsed.timestamp_millis()).map_err(|_| PresenceSyncIssueReason::InvalidEnvelope)
}

const fn wire_status(status: &WireWorkStatus) -> AgentWorkStatus {
    match status {
        WireWorkStatus::Offline => AgentWorkStatus::Offline,
        WireWorkStatus::Idle => AgentWorkStatus::Idle,
        WireWorkStatus::Working => AgentWorkStatus::Working,
        WireWorkStatus::WaitingInput => AgentWorkStatus::WaitingInput,
        WireWorkStatus::Blocked => AgentWorkStatus::Blocked,
        WireWorkStatus::Completed => AgentWorkStatus::Completed,
    }
}

const fn authentication_issue(
    decision: AgentEventAuthenticationDecision,
) -> PresenceSyncIssueReason {
    match decision {
        AgentEventAuthenticationDecision::UnknownInstance => {
            PresenceSyncIssueReason::UnknownInstance
        }
        AgentEventAuthenticationDecision::RevokedInstance => {
            PresenceSyncIssueReason::RevokedInstance
        }
        AgentEventAuthenticationDecision::AgentInstanceMismatch => {
            PresenceSyncIssueReason::AgentInstanceMismatch
        }
        AgentEventAuthenticationDecision::InvalidSignature => {
            PresenceSyncIssueReason::InvalidSignature
        }
        AgentEventAuthenticationDecision::OutsideInstanceValidityWindow => {
            PresenceSyncIssueReason::OutsideInstanceValidityWindow
        }
        AgentEventAuthenticationDecision::Trusted
        | AgentEventAuthenticationDecision::TrustedHistoricalRevoked => {
            PresenceSyncIssueReason::InvalidEnvelope
        }
    }
}

fn issue(
    room_id: &MatrixRoomId,
    event: &MatrixTimelineEvent,
    reason: PresenceSyncIssueReason,
) -> PresenceSyncIssue {
    PresenceSyncIssue {
        room_id: room_id.clone(),
        event_id: event.event_id().cloned(),
        reason,
    }
}

pub const fn reconnectable_presence_authentication(
    failure: AgentEventAuthenticationFailure,
) -> bool {
    matches!(
        failure.kind(),
        AgentEventAuthenticationFailureKind::Unavailable
    )
}
