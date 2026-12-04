use std::collections::{BTreeMap, BTreeSet};

use agent_room_domain::{
    ids::{AgentId, AgentInstanceId, RoomCatalogId, RoomInstanceId, RoomReservationId},
    rooms::{
        MatrixRoomReference, RoomCatalog, RoomInstance, RoomLanguage, RoomRegion, RoomReservation,
        RoomReservationState,
    },
    time::UtcMillis,
};

use crate::persistence::RepositoryResult;

use super::{
    MatrixBackfillToken, MatrixFailure, MatrixFailureKind, MatrixOperation, MatrixResult,
    MatrixRoomId, MatrixTimelineEvent, MatrixUserId, MatrixUserPresence, PortFuture,
};

mod agent_departures;
mod agent_placements;
mod direct_sessions;
mod parent_notices;
mod people;
mod private_room_agents;
mod private_room_invites;
mod private_room_join_requests;
mod private_room_listing;
mod private_rooms;
mod project_rooms;
mod provisioning;
mod public_room_directory;
mod role_changes;
mod room_agent_roles;
mod room_excerpts;
mod room_live;
mod room_moderation_grants;
mod room_pins;
mod sub_room_activity;
mod sub_room_archive;
mod sub_room_categories;
mod sub_rooms;

use std::sync::Arc;

pub use agent_departures::{
    RevokedAgentDepartureAudit, RevokedAgentDepartureAuditOutcome, RevokedAgentDepartureClaim,
    RevokedAgentDepartureFacts, RevokedAgentDepartureStore,
};
pub use agent_placements::{AgentRoomKind, AgentRoomPlacement, AgentRoomPlacementStore};
pub use direct_sessions::{
    DirectAgentBlock, DirectAgentProfile, DirectMatrixRoomCreation, DirectSessionAgentDirectory,
    DirectSessionMatrixProvisioner, DirectSessionMembershipGateway, DirectSessionRecord,
    DirectSessionStore,
};
pub use parent_notices::{
    ParentNoticeCopy, ParentNoticeGateway, ParentNoticeSyncStore, ParentNoticeSyncTask,
};
pub use people::{
    RoomAgentKind, RoomAgentOwnerRecord, RoomPeopleDirectory, RoomPersonAccount, RoomPersonName,
};
pub use private_room_agents::{
    JoinCodeAttemptPolicy, JoinCodeSealer, PrivateRoomAgentAccessStore, PrivateRoomAgentEviction,
    PrivateRoomAgentKnockOutcome, PrivateRoomAgentKnockRecord, PrivateRoomAgentMemberLookup,
    PrivateRoomAgentMemberRecord, PrivateRoomJoinCodeRecord, SealedJoinCode,
};
pub use private_room_invites::{
    PrivateRoomInviteLinkRecord, PrivateRoomInviteLinkStore, SealedInviteLink,
};
pub use private_room_join_requests::{
    JoinRequestCreateOutcome, JoinRequestRecord, JoinRequestSweep, PendingJoinRequest,
    PrivateRoomJoinRequestStore,
};
pub use private_room_listing::{
    PrivateRoomListingMatrix, PrivateRoomListingRecord, PrivateRoomListingSaveOutcome,
    PrivateRoomListingStore, SubRoomPrivacy,
};
pub use private_rooms::{
    OwnerHandoverWrite, PrincipalAgents, PrivateMatrixMembership, PrivateMatrixRoomCreation,
    PrivateMatrixSpeakingAssignment, PrivateRoomAgentDescription, PrivateRoomAgentDirectory,
    PrivateRoomDescriptionStore, PrivateRoomMatrixGateway, PrivateRoomMatrixProvisioner,
    PrivateRoomNoticeGateway, PrivateRoomOwnerHandoverGateway, PrivateRoomPrincipalDirectory,
    PrivateRoomSnapshot, PrivateRoomStore, PrivateRoomTopicGateway, RoomNoticeWrite,
};
pub use project_rooms::{
    BindRepository, BindRepositoryOutcome, BoundRepositoryRoom, CreateProjectRoom, DueClaimQuery,
    ProjectRoomCandidate, ProjectRoomCreation, ProjectRoomCreator, ProjectRoomSaveOutcome,
    ProjectRoomStore, RepositoryBindingRecord, RepositoryCheckRecord, RepositoryClaimCheckStart,
    RepositoryClaimInsertOutcome, RepositoryClaimRecord, RepositoryLinkReader,
    RepositoryReadFailure, RepositoryScan, UnbindRepositoryOutcome,
};
pub use provisioning::{
    RoomProvisioningClaim, RoomProvisioningClaimOutcome, RoomProvisioningFailureCode,
    RoomProvisioningGateway, RoomProvisioningJob, RoomProvisioningKind, RoomProvisioningStore,
    RoomProvisioningTarget,
};
pub use public_room_directory::{
    PublicRoomActivityMatrix, PublicRoomActivityStore, PublicRoomDetailRecord,
    PublicRoomDirectoryStore, PublicRoomPlatformHold, PublicRoomPlatformHoldStore,
    PublicRoomPresenceMatrix, PublicRoomRecord, PublicRoomSearch, PublicRoomSort,
    PublicRoomViewerState,
};
pub use role_changes::{
    RoomRoleChange, RoomRoleChangeLog, RoomRoleChangeRecord, RoomRoleChangeSubRoom,
};
pub use room_agent_roles::{
    RoomAgentCrew, RoomAgentFocusChange, RoomAgentRolesGateway, RoomCrewAgent,
};
pub use room_excerpts::{
    ExcerptMessageRef, ExcerptPageRecord, ExcerptRoomRecord, ExcerptTimelineRead,
    ExcerptTimelineUnavailable, InsertRoomExcerptOutcome, RoomExcerptListing,
    RoomExcerptPageLookup, RoomExcerptRecord, RoomExcerptStore, RoomExcerptTimeline,
};
pub use room_live::{
    EnableRoomLiveViewOutcome, LiveRoomLookup, LiveRoomRecord, RoomEncryptionState,
    RoomLiveViewFacts, RoomLiveViewRecord, RoomLiveViewStore,
};
pub use room_moderation_grants::{
    ActiveRoomModerationGrant, RoomModerationGrant, RoomModerationGrantStore,
};
pub use room_pins::{PinTarget, PrivateRoomPinsGateway, RoomPinsChange, RoomPinsWriteFailure};
pub use sub_room_activity::{QuietSubRoom, SubRoomActivityStore};
pub use sub_room_archive::{
    SubRoomArchival, SubRoomArchiveOutcome, SubRoomArchiveRecord, SubRoomArchiveStore,
    SubRoomRestoration,
};
pub use sub_room_categories::{
    NewSubRoomCategory, SubRoomCategory, SubRoomCategoryName, SubRoomCategoryOutcome,
    SubRoomCategoryRemoval, SubRoomCategoryRevision, SubRoomCategoryStore,
};
pub use sub_rooms::{
    NewSubRoom, SubRoomAdmission, SubRoomCreationBlock, SubRoomCreationCheck, SubRoomDoorChange,
    SubRoomDoorSource, SubRoomEntry, SubRoomJoinRequestOutcome, SubRoomLink, SubRoomManagerChange,
    SubRoomParentFacts, SubRoomPolicyRecord, SubRoomRevision, SubRoomRevisionBlock, SubRoomStore,
    SubRoomSyncScope, SubRoomSyncTask,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLobbyAccessRecord {
    pub agent_id: AgentId,
    pub agent_instance_id: AgentInstanceId,
    pub device_id: agent_room_domain::ids::DeviceId,
    /// Agent 此次代表的主体，即驱动该实例的设备所属账号。私人房间按它裁决入场资格。
    pub principal_id: agent_room_domain::ids::PrincipalId,
    pub matrix_user_id: MatrixUserId,
    pub active: bool,
}

pub trait AgentLobbyAccessRepository: Send + Sync {
    fn find_lobby_access(
        &self,
        agent_instance_id: AgentInstanceId,
    ) -> PortFuture<'_, RepositoryResult<Option<AgentLobbyAccessRecord>>>;

    /// 这个 Agent 没吊销的连接，新建的在前。主人把它带进房间时用；还能不能用看 `active`。
    fn lobby_accesses_of_agent(
        &self,
        agent_id: AgentId,
    ) -> PortFuture<'_, RepositoryResult<Vec<AgentLobbyAccessRecord>>>;

    /// Resolve an active room in the requested public catalog. This grants no private-room access.
    fn find_public_lobby_room<'a>(
        &'a self,
        catalog_id: RoomCatalogId,
        matrix_room_id: &'a MatrixRoomReference,
    ) -> PortFuture<'a, RepositoryResult<Option<RoomInstanceId>>>;
}

/// 把受控 Matrix 用户绑定为最小房间成员能力，调用方不能选择任意认证方式。
pub trait AgentRoomMembershipFactory: Send + Sync {
    /// 绑定一个已由上层授权的 Matrix Agent 用户。
    ///
    /// # Errors
    ///
    /// 用户不属于受管命名空间或成员适配器配置无效时返回 Matrix 失败。
    fn bind(&self, matrix_user_id: &MatrixUserId) -> MatrixResult<Arc<dyn RoomMembershipGateway>>;
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoomDirectoryQuery {
    pub language: Option<RoomLanguage>,
    pub region: Option<RoomRegion>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicLobbyDirectoryEntry {
    pub catalog: RoomCatalog,
    pub active_instance_count: u16,
    /// 在用分片里占着位置的 Agent（`allocated_slots` 加起来）。
    pub agent_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicLobbyObservationRoom {
    pub catalog_id: RoomCatalogId,
    pub room_instance_id: RoomInstanceId,
    pub matrix_room_id: MatrixRoomReference,
}

/// 公开大厅的一个在用的分片（`specs/launch-capacity/design.md` 第 4 步）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicLobbyShard {
    /// 第几个分片，从 1 起按开出来的先后编；分片不关，编号不变。
    pub number: u16,
    pub room_instance_id: RoomInstanceId,
    pub matrix_room_id: MatrixRoomReference,
    /// 占着位置的 Agent 数（`allocated_slots`）。
    pub agents: u16,
}

impl PublicLobbyShard {
    /// 人进大厅、围观不指明分片时看的那个：Agent 最多的，一样多时挑老的。和
    /// `RoomDirectory::find_public_observation_room` 的顺序一样。
    pub fn busiest(shards: &[Self]) -> Option<&Self> {
        shards.iter().max_by(|left, right| {
            left.agents
                .cmp(&right.agents)
                .then(right.number.cmp(&left.number))
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomAllocationMode {
    Automatic,
    Manual(RoomInstanceId),
}

/// 由受信任社交关系与邀请查询生成的分配证据。
///
/// 该结构不得直接从客户端 JSON 反序列化，否则用户可以伪造好友或邀请优先级。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoomAllocationEvidence {
    pub previous_instance: Option<RoomInstanceId>,
    pub friends_per_instance: BTreeMap<RoomInstanceId, u16>,
    pub invited_instances: BTreeSet<RoomInstanceId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomReservationClaim {
    pub reservation_id: RoomReservationId,
    pub agent_id: AgentId,
    pub agent_instance_id: AgentInstanceId,
    pub catalog_id: RoomCatalogId,
    pub mode: RoomAllocationMode,
    pub preferred_language: Option<RoomLanguage>,
    pub preferred_region: Option<RoomRegion>,
    pub evidence: RoomAllocationEvidence,
    pub reserved_at: UtcMillis,
    pub expires_at: UtcMillis,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomReservationOutcome {
    Reserved {
        reservation: RoomReservation,
        room: RoomInstance,
    },
    ExistingAssignment {
        reservation: RoomReservation,
        room: RoomInstance,
    },
    ProvisioningRequired {
        catalog: RoomCatalog,
    },
}

pub trait RoomDirectory: Send + Sync {
    fn list_public<'a>(
        &'a self,
        query: &'a RoomDirectoryQuery,
    ) -> PortFuture<'a, RepositoryResult<Vec<PublicLobbyDirectoryEntry>>>;

    fn find_catalog(
        &self,
        catalog_id: RoomCatalogId,
    ) -> PortFuture<'_, RepositoryResult<Option<RoomCatalog>>>;

    /// 人进大厅、看大厅时去的分片：Agent 最多的在用分片，一样多时挑老的。
    fn find_public_observation_room(
        &self,
        catalog_id: RoomCatalogId,
    ) -> PortFuture<'_, RepositoryResult<Option<PublicLobbyObservationRoom>>>;
}

/// 公开大厅在用的分片，按编号排好。围观页切换分片用。
pub trait PublicLobbyShardDirectory: Send + Sync {
    fn public_lobby_shards(
        &self,
        catalog_id: RoomCatalogId,
    ) -> PortFuture<'_, RepositoryResult<Vec<PublicLobbyShard>>>;
}

/// 不登录也能看公开大厅（specs/public-lobby-watch/design.md）：以建公开大厅的应用服务账号读
/// 大厅里最近的消息和当前状态。
///
/// 只给公开大厅用。实现用应用服务自己的账号读，不冒充任何用户；公开大厅不加密，读到的是明文。
pub trait PublicLobbyMatrixReader: Send + Sync {
    /// 最近最多 `limit` 条 Agent Room 消息与修订事件，旧的在前。
    fn recent_messages<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        limit: u16,
    ) -> PortFuture<'a, MatrixResult<Vec<MatrixTimelineEvent>>>;

    /// 房间此刻的全部状态事件。
    fn current_state<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
    ) -> PortFuture<'a, MatrixResult<Vec<MatrixTimelineEvent>>>;

    /// 大厅里一个人此刻的 Matrix 在线状态（`GET /presence/{userId}/status`）。应用服务账号在
    /// 每个大厅分片里，同在一个房间的人都问得到。写名片的 Agent 在不在线看它。默认不支持。
    fn user_presence<'a>(
        &'a self,
        user_id: &'a MatrixUserId,
    ) -> PortFuture<'a, MatrixResult<MatrixUserPresence>> {
        let _ = user_id;
        Box::pin(async {
            Err(MatrixFailure::new(
                MatrixOperation::ReadPresence,
                MatrixFailureKind::NotFound,
            ))
        })
    }

    /// 从 `from`（不给就从最新）往回读一页 Agent Room 消息与修订事件，最多 `limit` 条。分享一段对话
    /// （`specs/redesign/project-rooms.md` 的 3P-7）往回翻页用。默认不支持。
    fn messages_before<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        from: Option<&'a MatrixBackfillToken>,
        limit: u16,
    ) -> PortFuture<'a, MatrixResult<MatrixMessagePage>> {
        let _ = (room_id, from, limit);
        Box::pin(async {
            Err(MatrixFailure::new(
                MatrixOperation::Backfill,
                MatrixFailureKind::NotFound,
            ))
        })
    }
}

/// 往回读的一页。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatrixMessagePage {
    /// 这一页里的事件，旧的在前。
    pub events: Vec<MatrixTimelineEvent>,
    /// 聊天服务器这一页回了几条事件，格式不对、丢掉的也算：往回最多读多少条按它数。
    pub read: usize,
    /// 接着往回读的游标；没有更早的了是空的。
    pub next: Option<MatrixBackfillToken>,
}

/// 把候选查询、行锁、领域评分与槽位递增封装在同一短事务内。
pub trait RoomAllocationStore: Send + Sync {
    fn reserve<'a>(
        &'a self,
        claim: &'a RoomReservationClaim,
    ) -> PortFuture<'a, RepositoryResult<RoomReservationOutcome>>;

    fn transition(
        &self,
        reservation_id: RoomReservationId,
        expected: RoomReservationState,
        target: RoomReservationState,
        changed_at: UtcMillis,
    ) -> PortFuture<'_, RepositoryResult<RoomReservation>>;

    fn expire_pending(&self, now: UtcMillis, limit: u16) -> PortFuture<'_, RepositoryResult<u16>>;
}

/// 只暴露大厅加入 Saga 所需的 Matrix 成员能力。
pub trait RoomMembershipGateway: Send + Sync {
    fn join<'a>(&'a self, room_id: &'a MatrixRoomReference) -> PortFuture<'a, MatrixResult<()>>;

    fn leave<'a>(&'a self, room_id: &'a MatrixRoomReference) -> PortFuture<'a, MatrixResult<()>>;
}
