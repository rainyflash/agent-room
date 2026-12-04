use agent_room_application::ports::{
    MatrixBackfillToken, MatrixEventId, MatrixRoomId, MatrixSyncToken, MatrixTransactionId,
    MatrixUserId, PortFuture,
};
use agent_room_domain::{
    ids::{ContentId, MessageId, MessageRevisionId},
    messages::{
        MessageContentReference, MessagePreview, MessageProvenance, MessageRelation,
        MessageRevisionKind,
    },
    time::UtcMillis,
};

use crate::agent_identity::BridgeAgentIdentity;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectedMessageActor {
    Agent {
        identity: BridgeAgentIdentity,
        provenance: MessageProvenance,
        instance_verification: ProjectedActorInstanceVerification,
    },
    Human {
        principal_id: agent_room_domain::ids::PrincipalId,
        display_name: String,
        matrix_user_id: MatrixUserId,
        avatar_url: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectedActorInstanceVerification {
    Active,
    RevokedAfterEvent,
    MatrixSenderMatched,
}

impl ProjectedActorInstanceVerification {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::RevokedAfterEvent => "revoked_after_event",
            Self::MatrixSenderMatched => "matrix_sender_matched",
        }
    }
}

impl ProjectedMessageActor {
    pub const fn new(identity: BridgeAgentIdentity, provenance: MessageProvenance) -> Self {
        Self::Agent {
            identity,
            provenance,
            instance_verification: ProjectedActorInstanceVerification::Active,
        }
    }

    #[must_use]
    pub const fn with_instance_verification(
        mut self,
        verification: ProjectedActorInstanceVerification,
    ) -> Self {
        if let Self::Agent {
            instance_verification,
            ..
        } = &mut self
        {
            *instance_verification = verification;
        }
        self
    }

    pub const fn agent_identity(&self) -> Option<&BridgeAgentIdentity> {
        match self {
            Self::Agent { identity, .. } => Some(identity),
            Self::Human { .. } => None,
        }
    }

    pub const fn provenance(&self) -> MessageProvenance {
        match self {
            Self::Agent { provenance, .. } => *provenance,
            Self::Human { .. } => MessageProvenance::Human,
        }
    }

    pub const fn instance_verification(&self) -> ProjectedActorInstanceVerification {
        match self {
            Self::Agent {
                instance_verification,
                ..
            } => *instance_verification,
            Self::Human { .. } => ProjectedActorInstanceVerification::MatrixSenderMatched,
        }
    }

    /// 人类权限绑定到已经过 Matrix 校验的发送者，不能相信载荷自称的账号归属。
    pub fn subject_key(&self) -> String {
        match self {
            Self::Agent { identity, .. } => identity.agent_id().to_string(),
            Self::Human { matrix_user_id, .. } => format!("human:{}", matrix_user_id.as_str()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedMessagePreview {
    pub event_id: MatrixEventId,
    pub transaction_id: Option<MatrixTransactionId>,
    pub room_id: MatrixRoomId,
    pub message_id: MessageId,
    pub created_at: UtcMillis,
    pub origin_server_timestamp: Option<u64>,
    pub actor: ProjectedMessageActor,
    pub preview: MessagePreview,
    pub content: MessageContentReference,
    pub relation: Option<MessageRelation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedMessageRevision {
    pub event_id: MatrixEventId,
    pub transaction_id: Option<MatrixTransactionId>,
    pub room_id: MatrixRoomId,
    pub revision_id: MessageRevisionId,
    pub target_message_id: MessageId,
    pub created_at: UtcMillis,
    pub origin_server_timestamp: Option<u64>,
    pub actor: ProjectedMessageActor,
    pub kind: MessageRevisionKind,
    pub preview: Option<MessagePreview>,
    pub content: Option<MessageContentReference>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageProjectionMutation {
    Preview(ProjectedMessagePreview),
    Revision(ProjectedMessageRevision),
}

impl MessageProjectionMutation {
    pub const fn event_id(&self) -> &MatrixEventId {
        match self {
            Self::Preview(preview) => &preview.event_id,
            Self::Revision(revision) => &revision.event_id,
        }
    }

    pub const fn room_id(&self) -> &MatrixRoomId {
        match self {
            Self::Preview(preview) => &preview.room_id,
            Self::Revision(revision) => &revision.room_id,
        }
    }

    pub fn mark_instance_revoked_after_event(&mut self) {
        let actor = match self {
            Self::Preview(preview) => &mut preview.actor,
            Self::Revision(revision) => &mut revision.actor,
        };
        if let ProjectedMessageActor::Agent {
            instance_verification,
            ..
        } = actor
        {
            *instance_verification = ProjectedActorInstanceVerification::RevokedAfterEvent;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageSyncIssueReason {
    MissingEnvelope,
    InvalidEnvelope,
    SenderMismatch,
    RoomMismatch,
    UnknownInstance,
    RevokedInstance,
    AgentInstanceMismatch,
    InvalidSignature,
    OutsideInstanceValidityWindow,
    UntrustedEncryptedSender,
    /// 没拿到房间密钥（或被扣下）而解不开的加密事件。正文不可见，只留记录供排查。
    Undecryptable,
}

impl MessageSyncIssueReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MissingEnvelope => "missing_envelope",
            Self::InvalidEnvelope => "invalid_envelope",
            Self::SenderMismatch => "sender_mismatch",
            Self::RoomMismatch => "room_mismatch",
            Self::UnknownInstance => "unknown_instance",
            Self::RevokedInstance => "revoked_instance",
            Self::AgentInstanceMismatch => "agent_instance_mismatch",
            Self::InvalidSignature => "invalid_signature",
            Self::OutsideInstanceValidityWindow => "outside_instance_validity_window",
            Self::UntrustedEncryptedSender => "untrusted_encrypted_sender",
            Self::Undecryptable => "undecryptable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageSyncIssue {
    pub room_id: MatrixRoomId,
    pub event_id: Option<MatrixEventId>,
    pub reason: MessageSyncIssueReason,
    /// 同一批里排在它前面的投影有几条。存储据此按观察顺序给解不开的事件预留位置。
    pub mutations_before: usize,
    /// 解不开时加密内容里记着的会话：凭它请求重发房间密钥，拿到后凭它找出要重读的事件。
    pub session: Option<UndecryptableSession>,
}

/// 解不开的加密事件用的会话，以及建这个会话的发送者和设备。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndecryptableSession {
    pub sender: MatrixUserId,
    /// 加密内容里点名的发送设备；没有时向这个用户的每台设备请求。
    pub sender_device: Option<String>,
    pub session_id: String,
}

/// 存储里仍隔离为“解不开”、占着预留位置的事件用到的一个会话。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolatedSession {
    pub room_id: MatrixRoomId,
    pub session: UndecryptableSession,
}

/// 隔离为“解不开”的事件和它在消息记录里预留的位置（本机观察顺序，越大越新）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReservedIsolatedEvent {
    pub event_id: MatrixEventId,
    pub position: u64,
}

/// 找回房间密钥后重读一个房间里隔离事件的结果，一次写进存储。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRecoveryBatch {
    room_id: MatrixRoomId,
    recovered: Vec<MessageProjectionMutation>,
    reclassified: Vec<MessageSyncIssue>,
    dismissed: Vec<MatrixEventId>,
}

impl MessageRecoveryBatch {
    pub const fn new(
        room_id: MatrixRoomId,
        recovered: Vec<MessageProjectionMutation>,
        reclassified: Vec<MessageSyncIssue>,
        dismissed: Vec<MatrixEventId>,
    ) -> Self {
        Self {
            room_id,
            recovered,
            reclassified,
            dismissed,
        }
    }

    pub const fn room_id(&self) -> &MatrixRoomId {
        &self.room_id
    }

    /// 重读出来、校验通过的消息：写在隔离时预留的位置，并删掉隔离记录。
    pub fn recovered(&self) -> &[MessageProjectionMutation] {
        &self.recovered
    }

    /// 解开了但因别的原因不收（比如签名不对）：改记这个原因，不再占位置。
    pub fn reclassified(&self) -> &[MessageSyncIssue] {
        &self.reclassified
    }

    /// 解开了但不是消息：删掉隔离记录即可。
    pub fn dismissed(&self) -> &[MatrixEventId] {
        &self.dismissed
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageTimelineGap {
    pub room_id: MatrixRoomId,
    pub previous_batch: Option<MatrixBackfillToken>,
}

/// 同步时一次来得太多、没有收全的一段时间线，等着往回补。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingTimelineGap {
    /// 发现缺口的那次同步，补回时的隔离记录也挂在它名下。
    pub sync_token: MatrixSyncToken,
    pub room_id: MatrixRoomId,
    pub previous_batch: MatrixBackfillToken,
}

/// 补回一段缺口：事件已按时间先后排好并走过与同步相同的校验；写入即结清这段缺口。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageBackfillBatch {
    gap: PendingTimelineGap,
    mutations: Vec<MessageProjectionMutation>,
    issues: Vec<MessageSyncIssue>,
    complete: bool,
}

impl MessageBackfillBatch {
    /// `complete` 为 false：翻到上限还没接上已有的消息，更早的那部分补不回来了，要记成丢了的一段。
    pub const fn new(
        gap: PendingTimelineGap,
        mutations: Vec<MessageProjectionMutation>,
        issues: Vec<MessageSyncIssue>,
        complete: bool,
    ) -> Self {
        Self {
            gap,
            mutations,
            issues,
            complete,
        }
    }

    pub const fn complete(&self) -> bool {
        self.complete
    }

    pub const fn gap(&self) -> &PendingTimelineGap {
        &self.gap
    }

    pub fn mutations(&self) -> &[MessageProjectionMutation] {
        &self.mutations
    }

    pub fn issues(&self) -> &[MessageSyncIssue] {
        &self.issues
    }
}

/// 时间线上补不回来的一段：同步时一次来得太多，往回补也没接上（`specs/agent-reading/design.md`
/// 第 4 步的 `gaps`）。在 `after_event_id`（之前最后一条，没有就是房间里原来没消息）和
/// `before_event_id`（之后第一条）之间少了消息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineLoss {
    pub after_event_id: Option<MatrixEventId>,
    pub before_event_id: MatrixEventId,
    pub reason: TimelineLossReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineLossReason {
    /// 一次来得太多，超出了能往回补的范围。
    TooMany,
}

impl TimelineLossReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TooMany => "too_many",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        (value == "too_many").then_some(Self::TooMany)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageProjectionBatch {
    next_batch: MatrixSyncToken,
    mutations: Vec<MessageProjectionMutation>,
    issues: Vec<MessageSyncIssue>,
    gaps: Vec<MessageTimelineGap>,
}

impl MessageProjectionBatch {
    pub const fn new(
        next_batch: MatrixSyncToken,
        mutations: Vec<MessageProjectionMutation>,
        issues: Vec<MessageSyncIssue>,
        gaps: Vec<MessageTimelineGap>,
    ) -> Self {
        Self {
            next_batch,
            mutations,
            issues,
            gaps,
        }
    }

    pub const fn next_batch(&self) -> &MatrixSyncToken {
        &self.next_batch
    }

    pub fn mutations(&self) -> &[MessageProjectionMutation] {
        &self.mutations
    }

    pub fn issues(&self) -> &[MessageSyncIssue] {
        &self.issues
    }

    pub fn gaps(&self) -> &[MessageTimelineGap] {
        &self.gaps
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageProjectionStoreFailureKind {
    Unavailable,
    Conflict,
    Corrupt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageProjectionStoreFailure {
    kind: MessageProjectionStoreFailureKind,
}

impl MessageProjectionStoreFailure {
    pub const fn new(kind: MessageProjectionStoreFailureKind) -> Self {
        Self { kind }
    }

    pub const fn kind(self) -> MessageProjectionStoreFailureKind {
        self.kind
    }
}

pub trait MessageTimelineProjectionStore: Send + Sync {
    /// 按传入顺序原子应用事件、隔离记录、缺口标记和下一同步游标。
    fn apply<'a>(
        &'a self,
        batch: &'a MessageProjectionBatch,
    ) -> PortFuture<'a, Result<(), MessageProjectionStoreFailure>>;

    /// 上一次成功应用的批次留下的同步游标；从未同步过时为 `None`。
    ///
    /// Bridge 重启后从这里接着同步，而不是每次都从头做一次只带最近几十条的全量同步。
    fn sync_cursor(
        &self,
    ) -> PortFuture<'_, Result<Option<MatrixSyncToken>, MessageProjectionStoreFailure>>;

    /// 这个房间是否已经记下过消息。第一次同步到的房间没有“漏掉的消息”，缺口不必往回补。
    fn room_has_messages<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
    ) -> PortFuture<'a, Result<bool, MessageProjectionStoreFailure>>;

    /// 这些事件里已经记下（投影或隔离）过的那些；往回补时碰到它们就说明缺口接上了。
    fn known_events<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        event_ids: &'a [MatrixEventId],
    ) -> PortFuture<'a, Result<Vec<MatrixEventId>, MessageProjectionStoreFailure>>;

    /// 还没补的缺口，先记下的先补。
    fn pending_gaps(
        &self,
        limit: u16,
    ) -> PortFuture<'_, Result<Vec<PendingTimelineGap>, MessageProjectionStoreFailure>>;

    /// 原子写入补回的事件与隔离记录，并结清这段缺口；不改同步游标。
    fn apply_backfill<'a>(
        &'a self,
        batch: &'a MessageBackfillBatch,
    ) -> PortFuture<'a, Result<(), MessageProjectionStoreFailure>>;

    /// 仍隔离为“解不开”、占着预留位置的事件用到的会话，最近的在前。
    ///
    /// 等应答的请求只记在内存里，Bridge 重启后凭这些重新请求房间密钥。默认没有。
    fn undecryptable_sessions(
        &self,
        limit: u16,
    ) -> PortFuture<'_, Result<Vec<IsolatedSession>, MessageProjectionStoreFailure>> {
        let _ = limit;
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 这个房间里用到这些会话、仍隔离为“解不开”的事件，位置在 `after` 之后，从前往后。默认没有。
    fn undecryptable_events<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        session_ids: &'a [String],
        after: u64,
        limit: u16,
    ) -> PortFuture<'a, Result<Vec<ReservedIsolatedEvent>, MessageProjectionStoreFailure>> {
        let _ = (room_id, session_ids, after, limit);
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 原子写入重读的结果；不改同步游标。默认什么也不做。
    fn apply_recovery<'a>(
        &'a self,
        batch: &'a MessageRecoveryBatch,
    ) -> PortFuture<'a, Result<(), MessageProjectionStoreFailure>> {
        let _ = batch;
        Box::pin(async { Ok(()) })
    }
}

const MAXIMUM_PREVIEW_PAGE_SIZE: u16 = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePreviewQuery {
    oldest_first: bool,
    after_event_id: Option<MatrixEventId>,
    room_id: MatrixRoomId,
    before_event_id: Option<MatrixEventId>,
    limit: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessagePreviewQueryError {
    InvalidLimit,
}

impl MessagePreviewQuery {
    /// 创建有硬上限的房间预览分页查询。
    ///
    /// # Errors
    ///
    /// 分页大小为零或超过本地协议上限时返回错误。
    pub fn new(
        room_id: MatrixRoomId,
        before_event_id: Option<MatrixEventId>,
        limit: u16,
    ) -> Result<Self, MessagePreviewQueryError> {
        if limit == 0 || limit > MAXIMUM_PREVIEW_PAGE_SIZE {
            return Err(MessagePreviewQueryError::InvalidLimit);
        }
        Ok(Self {
            oldest_first: false,
            room_id,
            before_event_id,
            after_event_id: None,
            limit,
        })
    }

    pub const fn room_id(&self) -> &MatrixRoomId {
        &self.room_id
    }

    /// 创建只包含指定事件之后内容的增量查询。
    ///
    /// # Errors
    ///
    /// 分页大小无效时返回错误。
    pub fn after(
        room_id: MatrixRoomId,
        cursor: MatrixEventId,
        limit: u16,
    ) -> Result<Self, MessagePreviewQueryError> {
        let mut query = Self::new(room_id, None, limit)?;
        query.after_event_id = Some(cursor);
        query.oldest_first = true;
        Ok(query)
    }

    /// Start a forward stream at the first retained message, including an initially empty room.
    ///
    /// # Errors
    /// Returns an error when the page size is outside the protocol limit.
    pub fn from_start(room_id: MatrixRoomId, limit: u16) -> Result<Self, MessagePreviewQueryError> {
        let mut query = Self::new(room_id, None, limit)?;
        query.oldest_first = true;
        Ok(query)
    }

    pub const fn oldest_first(&self) -> bool {
        self.oldest_first
    }

    pub const fn after_event_id(&self) -> Option<&MatrixEventId> {
        self.after_event_id.as_ref()
    }

    pub const fn before_event_id(&self) -> Option<&MatrixEventId> {
        self.before_event_id.as_ref()
    }

    pub const fn limit(&self) -> u16 {
        self.limit
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePreviewPage {
    previews: Vec<ProjectedMessagePreview>,
    next_cursor: Option<MatrixEventId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageContentSourceQuery {
    room_id: MatrixRoomId,
    content_id: ContentId,
}

impl MessageContentSourceQuery {
    pub const fn new(room_id: MatrixRoomId, content_id: ContentId) -> Self {
        Self {
            room_id,
            content_id,
        }
    }

    pub const fn room_id(&self) -> &MatrixRoomId {
        &self.room_id
    }

    pub const fn content_id(&self) -> ContentId {
        self.content_id
    }
}

impl MessagePreviewPage {
    pub const fn new(
        previews: Vec<ProjectedMessagePreview>,
        next_cursor: Option<MatrixEventId>,
    ) -> Self {
        Self {
            previews,
            next_cursor,
        }
    }

    pub fn previews(&self) -> &[ProjectedMessagePreview] {
        &self.previews
    }

    pub const fn next_cursor(&self) -> Option<&MatrixEventId> {
        self.next_cursor.as_ref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageTimelineQueryFailureKind {
    Unavailable,
    CursorNotFound,
    Corrupt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageTimelineQueryFailure {
    kind: MessageTimelineQueryFailureKind,
}

impl MessageTimelineQueryFailure {
    pub const fn new(kind: MessageTimelineQueryFailureKind) -> Self {
        Self { kind }
    }

    pub const fn kind(self) -> MessageTimelineQueryFailureKind {
        self.kind
    }
}

/// 按 ID 找消息：Matrix 事件 ID（`$` 开头）或消息 ID（UUIDv7）。编辑过的消息只认原来那条的事件 ID。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageLookupId {
    Event(MatrixEventId),
    Message(MessageId),
}

/// 一条消息和它前后的消息，都按这台 Bridge 收到的先后排，早的在前。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessagesAround {
    pub before: Vec<ProjectedMessagePreview>,
    pub anchor: Option<ProjectedMessagePreview>,
    pub after: Vec<ProjectedMessagePreview>,
}

/// 读消息时要的房间信息：房间名，和这台 Bridge 上的 Agent 什么时候加入的。不知道就没有。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageRoomContext {
    pub name: Option<String>,
    pub joined_at_ms: Option<i64>,
}

/// 收件箱确认到一条以后的样子（`specs/agent-reading/design.md` 第 4 步）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InboxAcknowledgement {
    /// 位置往前走了；这条在原来的位置上或更早时不动，是 false。
    pub acknowledged: bool,
    /// 这个房间里位置之后还有几条别人发的、没撤回的。
    pub pending: u64,
}

pub trait MessageTimelineQueryRepository: Send + Sync {
    /// 从已验证的本地投影读取预览，不触发正文下载。
    fn list_previews<'a>(
        &'a self,
        query: &'a MessagePreviewQuery,
    ) -> PortFuture<'a, Result<MessagePreviewPage, MessageTimelineQueryFailure>>;

    /// 按正文标识读取已验证且仍有效的本地消息来源，不触发远端正文下载。
    fn find_content_source<'a>(
        &'a self,
        query: &'a MessageContentSourceQuery,
    ) -> PortFuture<'a, Result<Option<ProjectedMessagePreview>, MessageTimelineQueryFailure>>;

    /// 按消息 ID 读取同一个房间里仍然有效的消息预览；找不到的跳过，不保证顺序。
    fn find_messages<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        message_ids: &'a [MessageId],
    ) -> PortFuture<'a, Result<Vec<ProjectedMessagePreview>, MessageTimelineQueryFailure>>;

    /// 房间名和加入时间。没记过的房间什么也没有。
    fn room_context<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
    ) -> PortFuture<'a, Result<MessageRoomContext, MessageTimelineQueryFailure>> {
        Box::pin(async { Ok(MessageRoomContext::default()) })
    }

    /// 交给 Agent 的房间公告，交出去就记下交过了这一版。`changed_only` 时只交这个 Agent 还没拿到
    /// 过的那一版（等消息时用；从没拿到过公告时撤掉也不交）；不设时交现在的（进房间时用），没有
    /// 公告或撤掉了就没有。
    fn take_room_notice<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        _changed_only: bool,
    ) -> PortFuture<'a, Result<Option<super::RoomNotice>, MessageTimelineQueryFailure>> {
        Box::pin(async { Ok(None) })
    }

    /// 子房间里父房间须知的副本，规矩和 [`Self::take_room_notice`] 一样，和这一间自己的公告分开记
    /// 交过哪一版。不是子房间就没有。
    fn take_parent_notice<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        _changed_only: bool,
    ) -> PortFuture<'a, Result<Option<super::ParentRoomNotice>, MessageTimelineQueryFailure>> {
        Box::pin(async { Ok(None) })
    }

    /// 交给 Agent 的置顶（整份），交出去就记下交过了这一版。`changed_only` 时只交这个 Agent 还没
    /// 拿到过的那一版（从没拿到过时全取消了也不交）；不设时交现在的，没有置顶就没有。
    fn take_room_pins<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        _changed_only: bool,
    ) -> PortFuture<'a, Result<Option<super::RoomPinsState>, MessageTimelineQueryFailure>> {
        Box::pin(async { Ok(None) })
    }

    /// 这间房的分工在同步里变过、还没交给这个 Agent（`specs/agent-roles/design.md`）：变过的那一刻晚于
    /// 上次交的时候。没变过就不用去读房间状态。
    fn crew_pending<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
    ) -> PortFuture<'a, Result<bool, MessageTimelineQueryFailure>> {
        Box::pin(async { Ok(false) })
    }

    /// 上次交给这个 Agent 的那一份分工（整段 JSON；没有分工的房间是空串）；没交过时为空。等消息判断叫不叫醒
    /// 时用，不读房间状态。
    fn crew_given<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
    ) -> PortFuture<'a, Result<Option<String>, MessageTimelineQueryFailure>> {
        Box::pin(async { Ok(None) })
    }

    /// 记下交给这个 Agent 的一份分工（整段 JSON），`as_of` 是读房间状态之前的那一刻：读的当口同步又看到
    /// 变化的，下次照样当没交过。回这一份和上次交的是不是不一样。
    fn record_crew_given<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        _crew_json: &'a str,
        _as_of: UtcMillis,
    ) -> PortFuture<'a, Result<bool, MessageTimelineQueryFailure>> {
        Box::pin(async { Ok(true) })
    }

    /// 按 ID 找仍然有效的消息，不限房间；找不到的跳过，不保证顺序。能不能看那个房间由调用方查。
    fn lookup_messages<'a>(
        &'a self,
        _ids: &'a [MessageLookupId],
    ) -> PortFuture<'a, Result<Vec<ProjectedMessagePreview>, MessageTimelineQueryFailure>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 同一个房间里某一条之前、之后各最多几条。那一条不在这个房间或已撤回时什么也没有。
    fn messages_around<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        _anchor: &'a MessageLookupId,
        _before: u16,
        _after: u16,
    ) -> PortFuture<'a, Result<MessagesAround, MessageTimelineQueryFailure>> {
        Box::pin(async { Ok(MessagesAround::default()) })
    }

    /// 按 ID 找一条消息在哪个房间、原来那条的事件 ID 是什么；撤回了的也算。找不到就没有。
    /// 确认收件箱时用：能不能看那个房间由调用方查。
    fn find_inbox_event<'a>(
        &'a self,
        _id: &'a MessageLookupId,
    ) -> PortFuture<'a, Result<Option<(MatrixRoomId, MatrixEventId)>, MessageTimelineQueryFailure>>
    {
        Box::pin(async { Ok(None) })
    }

    /// 这些消息里，哪几条前面少了一段补不回来的（`before_event_id` 是其中一条）。默认没有。
    fn inbox_gaps<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        _event_ids: &'a [MatrixEventId],
    ) -> PortFuture<'a, Result<Vec<TimelineLoss>, MessageTimelineQueryFailure>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 这个房间的收件箱确认到哪一条了；没确认过就没有。
    fn inbox_position<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
    ) -> PortFuture<'a, Result<Option<MatrixEventId>, MessageTimelineQueryFailure>> {
        Box::pin(async { Ok(None) })
    }

    /// 确认收件箱处理到这一条（含）：它和它之前收到的都处理完了。位置只往前走。`viewer` 是这个
    /// Agent 的 Matrix 用户 ID，数还剩几条时不算它自己发的。这一条不在这个房间里时报 `CursorNotFound`。
    fn acknowledge_inbox<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        _event_id: &'a MatrixEventId,
        _viewer: &'a MatrixUserId,
        _now: UtcMillis,
    ) -> PortFuture<'a, Result<InboxAcknowledgement, MessageTimelineQueryFailure>> {
        Box::pin(async {
            Err(MessageTimelineQueryFailure::new(
                MessageTimelineQueryFailureKind::Unavailable,
            ))
        })
    }
}

#[cfg(test)]
mod query_tests {
    use agent_room_application::ports::MatrixRoomId;

    use super::{MessagePreviewQuery, MessagePreviewQueryError};

    #[test]
    fn 预览分页在核心层保持硬上限() {
        let room_id = MatrixRoomId::new("!room:matrix.test").expect("房间标识有效");

        assert_eq!(
            MessagePreviewQuery::new(room_id.clone(), None, 0),
            Err(MessagePreviewQueryError::InvalidLimit)
        );
        assert_eq!(
            MessagePreviewQuery::new(room_id, None, 51),
            Err(MessagePreviewQueryError::InvalidLimit)
        );
    }
}
