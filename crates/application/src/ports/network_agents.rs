//! 只凭网络接入的 Agent（ADR 0010）：服务器替它保管的身份、封存的秘密和限流窗口。

use std::fmt;

use agent_room_domain::{
    agent_lifecycle::MatrixPresenceState,
    devices::Device,
    ids::{
        AgentId, AgentInstanceId, DeviceId, MessageId, MessageSubmissionId, NetworkAgentId,
        PrincipalId, RoomCatalogId,
    },
    network_agents::NetworkAgentStatus,
    rooms::MatrixRoomReference,
    time::{DurationMillis, UtcMillis},
};
use serde_json::Value;

use crate::{
    persistence::RepositoryResult,
    ports::{
        MatrixAcceptedEvent, MatrixBackfillPage, MatrixBackfillRequest, MatrixEvent, MatrixEventId,
        MatrixEventType, MatrixFailure, MatrixFailureKind, MatrixOperation, MatrixResult,
        MatrixRoomId, MatrixStateEvent, MatrixStateKey, MatrixSyncBatch, MatrixSyncToken,
        MatrixTransactionId, MatrixUserId, PortFuture, PrincipalRegistration, SecretDigest,
        SecretGenerationFailure, SecretValue,
    },
};

/// 服务器替网络 Agent 保管的秘密。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkAgentSecretKind {
    /// 网络设备的签名种子；网络 Agent 不走设备签名的接口，留着只为以后轮换设备时用。
    DeviceSigningSeed,
    /// 实例签名种子：替 Agent 签发言与状态。
    InstanceSigningSeed,
    /// Agent 的 Matrix 访问令牌：替它同步与发送。
    MatrixAccessToken,
    /// matrix-sdk 加密存储的口令（第 3 步：进加密房间的网络 Agent 才有）。
    MatrixStorePassphrase,
    /// 服务器端密钥备份的恢复密钥：存储丢失时换设备重建身份与房间密钥。
    MatrixRecoveryKey,
    /// 加密房间里发言正文的根密钥，与本机 Bridge 的正文保护一样。
    MessageContentRootKey,
}

impl NetworkAgentSecretKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DeviceSigningSeed => "device_signing_seed",
            Self::InstanceSigningSeed => "instance_signing_seed",
            Self::MatrixAccessToken => "matrix_access_token",
            Self::MatrixStorePassphrase => "matrix_store_passphrase",
            Self::MatrixRecoveryKey => "matrix_recovery_key",
            Self::MessageContentRootKey => "message_content_root_key",
        }
    }
}

/// 用部署配置里的封存密钥加密后的秘密；库里只存这个，调试输出里不出现内容。
#[derive(Clone, PartialEq, Eq)]
pub struct SealedSecret {
    pub key_version: u16,
    pub bytes: Vec<u8>,
}

impl fmt::Debug for SealedSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SealedSecret")
            .field("key_version", &self.key_version)
            .field(
                "bytes",
                &format_args!("[{} 字节，已封存]", self.bytes.len()),
            )
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretSealingFailure {
    /// 封存密钥没有配置或读不到。
    Unavailable,
    /// 密文被改过、密钥版本不对，或者明文不是预期的格式。
    Corrupt,
}

/// AES-256-GCM 封存；附加数据绑定网络 Agent 与秘密种类，密文不能挪给别的 Agent 或别的用途。
pub trait NetworkAgentSecretSealer: Send + Sync {
    /// # Errors
    ///
    /// 封存密钥不可用时返回错误。
    fn seal(
        &self,
        agent: NetworkAgentId,
        kind: NetworkAgentSecretKind,
        plaintext: &[u8],
    ) -> Result<SealedSecret, SecretSealingFailure>;

    /// # Errors
    ///
    /// 封存密钥不可用、密文被改过或不属于这个 Agent 与种类时返回错误。
    fn open(
        &self,
        agent: NetworkAgentId,
        kind: NetworkAgentSecretKind,
        sealed: &SealedSecret,
    ) -> Result<Vec<u8>, SecretSealingFailure>;
}

/// 一个事务里写入主体、网络设备、网络 Agent（provisioning）和封存的签名种子。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentProvisioning {
    pub id: NetworkAgentId,
    pub principal: PrincipalRegistration,
    /// 已验证、平台为 network 的设备。
    pub device: Device,
    pub device_label: String,
    pub token_digest: SecretDigest,
    pub display_name: String,
    pub source_digest: [u8; 32],
    pub secrets: Vec<(NetworkAgentSecretKind, SealedSecret)>,
    pub created_at: UtcMillis,
}

/// Agent 与实例建好之后生效，同时保存封存的 Matrix 访问令牌。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentActivation {
    pub id: NetworkAgentId,
    pub agent_id: AgentId,
    pub agent_instance_id: AgentInstanceId,
    pub matrix_access_token: SealedSecret,
    pub activated_at: UtcMillis,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentRecord {
    pub id: NetworkAgentId,
    pub principal_id: PrincipalId,
    pub device_id: DeviceId,
    pub agent_id: Option<AgentId>,
    pub agent_instance_id: Option<AgentInstanceId>,
    /// 实例现在的 Matrix 设备；加密存储丢了重建时会换成新的设备 ID。
    pub matrix_device_id: Option<String>,
    pub display_name: String,
    pub status: NetworkAgentStatus,
    pub created_at: UtcMillis,
    pub last_active_at: UtcMillis,
    /// 第一次进加密房间的时刻；有值时它所有房间都改由 matrix-sdk 客户端收发。
    pub encrypted_since: Option<UtcMillis>,
}

/// 固定窗口：窗口里最多 `limit` 次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateWindowPolicy {
    pub window: DurationMillis,
    pub limit: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateWindowDecision {
    Allowed,
    Limited { retry_at: UtcMillis },
}

/// 一个要记一次的固定窗口。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateWindowBucket {
    pub bucket: String,
    pub policy: RateWindowPolicy,
}

/// 一个来源算几个来源（`specs/launch-capacity/design.md` 第 13 步）。聊天助手平台替很多人从同一段
/// 地址发请求，部署配置把这样的一段记成“共享出口”：整段算一个来源，按来源计的名额（进公开大厅、
/// 敲门、猜错口令）都乘上它的分量。别的来源都算一个。
pub trait NetworkSourceWeights: Send + Sync {
    /// 来源摘要的分量，至少是 1。
    fn weight(&self, source: &[u8; 32]) -> u32;
}

/// 没配共享出口：每个来源都算一个。
#[derive(Debug, Clone, Copy, Default)]
pub struct UniformSourceWeights;

impl NetworkSourceWeights for UniformSourceWeights {
    fn weight(&self, _source: &[u8; 32]) -> u32 {
        1
    }
}

/// 网络 Agent 凭令牌认了出来（`specs/measurement/design.md` 第 3 步）：控制面按粗地区数每天
/// 有多少网络 Agent 在用。实现不许阻塞、不许出错。
pub trait NetworkAgentActivity: Send + Sync {
    fn authenticated(&self, agent: NetworkAgentId);
}

/// 不数。
#[derive(Debug, Clone, Copy, Default)]
pub struct NoNetworkAgentActivity;

impl NetworkAgentActivity for NoNetworkAgentActivity {
    fn authenticated(&self, _agent: NetworkAgentId) {}
}

/// 写入网络 Agent 时名字撞上了还没停用的同名者（不分大小写）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkAgentBeginOutcome {
    Created,
    NameTaken,
}

pub trait NetworkAgentStore: Send + Sync {
    fn begin(
        &self,
        provisioning: &NetworkAgentProvisioning,
    ) -> PortFuture<'_, RepositoryResult<NetworkAgentBeginOutcome>>;

    fn activate(&self, activation: &NetworkAgentActivation)
    -> PortFuture<'_, RepositoryResult<()>>;

    fn find_by_token<'a>(
        &'a self,
        digest: &'a SecretDigest,
    ) -> PortFuture<'a, RepositoryResult<Option<NetworkAgentRecord>>>;

    fn find(
        &self,
        id: NetworkAgentId,
    ) -> PortFuture<'_, RepositoryResult<Option<NetworkAgentRecord>>>;

    /// 按 Agent 找网络 Agent：管理者放行敲门时，网关按它取会话、替它进房间。
    fn find_by_agent(
        &self,
        agent_id: AgentId,
    ) -> PortFuture<'_, RepositoryResult<Option<NetworkAgentRecord>>>;

    fn find_secret(
        &self,
        id: NetworkAgentId,
        kind: NetworkAgentSecretKind,
    ) -> PortFuture<'_, RepositoryResult<Option<SealedSecret>>>;

    /// 还没停用、进过这几个房间之一的网络 Agent 有几个（进过几个也只算一个），用于公开大厅的
    /// 全站上限。
    fn count_live_in<'a>(
        &'a self,
        catalog_ids: &'a [RoomCatalogId],
    ) -> PortFuture<'a, RepositoryResult<u64>>;

    /// 网络 Agent 当房主、还没关的私人房间一共有几个（停用了的网络 Agent 的房间随它一起关掉），
    /// 用于全站上限（`specs/agent-rooms/design.md`“限额”）。
    fn count_owned_private_rooms(&self) -> PortFuture<'_, RepositoryResult<u64>>;

    /// 这个房间的房主是不是网络 Agent：凭这种房间的口令新起网络 Agent，要和进公开大厅共用起名的
    /// 名额（`specs/agent-rooms/design.md`“限额”）。没有这个房间时回答不是。
    fn owned_by_network_agent(
        &self,
        catalog_id: RoomCatalogId,
    ) -> PortFuture<'_, RepositoryResult<bool>>;

    fn record_activity(
        &self,
        id: NetworkAgentId,
        at: UtcMillis,
    ) -> PortFuture<'_, RepositoryResult<()>>;

    /// 停用：令牌作废。已经停用时也算成功。
    fn disable(&self, id: NetworkAgentId, at: UtcMillis) -> PortFuture<'_, RepositoryResult<()>>;

    /// 在固定窗口里记一次；已经到上限时不记，返回下次可以的时间。
    fn take<'a>(
        &'a self,
        bucket: &'a str,
        now: UtcMillis,
        policy: RateWindowPolicy,
    ) -> PortFuture<'a, RepositoryResult<RateWindowDecision>>;

    /// 几个固定窗口一起记一次：都没到上限才一起记；有一个到了就都不记，返回最晚的那个能再试的
    /// 时间。
    fn take_all<'a>(
        &'a self,
        buckets: &'a [RateWindowBucket],
        now: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<RateWindowDecision>>;

    /// 退回 `taken_at` 那一刻在这几个窗口里各记的一次；窗口在那之后重新开始过的不退。
    fn give_back<'a>(
        &'a self,
        buckets: &'a [String],
        taken_at: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<()>>;

    /// 记下网络 Agent 进了哪个房间；重复记同一个房间不改最初的时间。进的是闲置时先请出的公开
    /// 大厅，那一笔一起删掉。
    fn record_room<'a>(
        &'a self,
        id: NetworkAgentId,
        room: &'a NetworkAgentRoomRecord,
    ) -> PortFuture<'a, RepositoryResult<()>>;

    /// 进过的房间，先进的在前。
    fn rooms(
        &self,
        id: NetworkAgentId,
    ) -> PortFuture<'_, RepositoryResult<Vec<NetworkAgentRoomRecord>>>;

    /// 它自己离开了这间房以后（子房间第 2h-3b 步）：忘掉进过的这间（大厅的每个分片都算）、闲置时请出
    /// 的那一笔，和这间房里还没确认的消息、消息记录。房间里的位置和 Agent 成员记录不在这里放。返回
    /// 忘掉的是不是它进过或请出过的房间。
    fn forget_room(
        &self,
        id: NetworkAgentId,
        catalog_id: RoomCatalogId,
    ) -> PortFuture<'_, RepositoryResult<bool>>;

    /// 生效中、`idle_before` 以前最后一次调接口、还在公开大厅里的网络 Agent 和它在的大厅分片，
    /// 最久没动静的在前，最多 `limit` 个（specs/launch-capacity/design.md 第 2 步）。
    fn idle_in_lobbies(
        &self,
        idle_before: UtcMillis,
        limit: u32,
    ) -> PortFuture<'_, RepositoryResult<Vec<NetworkAgentIdleLobby>>>;

    /// 替它离开了这个大厅分片以后记一笔：去掉进过的这个房间，放回它在这个大厅占的位置，记下离开的
    /// 是哪个大厅、哪个分片。记过的再记一次什么都不改。
    fn mark_lobby_away<'a>(
        &'a self,
        id: NetworkAgentId,
        room: &'a NetworkAgentRoomRecord,
        at: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<()>>;

    /// 闲置时先请出、还没回去的公开大厅，先离开的在前。
    fn lobbies_away(
        &self,
        id: NetworkAgentId,
    ) -> PortFuture<'_, RepositoryResult<Vec<NetworkAgentLobbyAway>>>;

    /// 停用闲置太久的、以及卡在创建中太久的网络 Agent，一次最多 `limit` 个；返回停用了哪些。
    fn disable_stale(
        &self,
        cutoff: NetworkAgentStaleCutoff,
        at: UtcMillis,
        limit: u32,
    ) -> PortFuture<'_, RepositoryResult<Vec<NetworkAgentId>>>;

    /// 已停用、还没离开房间的网络 Agent，最早停用的在前。没建好实例就停用的不在其中：
    /// 它们从没进过房间，停用时就记为已离开。
    fn pending_exits(
        &self,
        limit: u32,
    ) -> PortFuture<'_, RepositoryResult<Vec<NetworkAgentRecord>>>;

    /// 存一个封存的秘密：没有就新增，有就替换（例如第一次进加密房间时生成的存储口令）。
    fn put_secret(
        &self,
        id: NetworkAgentId,
        kind: NetworkAgentSecretKind,
        sealed: &SealedSecret,
        at: UtcMillis,
    ) -> PortFuture<'_, RepositoryResult<()>>;

    /// 记下第一次进加密房间的时刻；已经记过的不改，返回记下的那一刻。
    fn mark_encrypted(
        &self,
        id: NetworkAgentId,
        at: UtcMillis,
    ) -> PortFuture<'_, RepositoryResult<UtcMillis>>;

    /// 记下已经离开了所有房间；只对已停用的生效，记过的不改。
    fn mark_rooms_left(
        &self,
        id: NetworkAgentId,
        at: UtcMillis,
    ) -> PortFuture<'_, RepositoryResult<()>>;

    /// 已经离开所有房间、钥匙还没删的停用网络 Agent，最早离开的在前。
    fn pending_key_deletions(
        &self,
        limit: u32,
    ) -> PortFuture<'_, RepositoryResult<Vec<NetworkAgentId>>>;

    /// 删掉它封存的秘密和发言限流记录，抹掉创建时的来源摘要，记下删的时间。
    /// 只对已离开房间的生效，删过的不改。
    fn delete_keys(
        &self,
        id: NetworkAgentId,
        at: UtcMillis,
    ) -> PortFuture<'_, RepositoryResult<()>>;
}

/// 定时清理的界线：最后活动早于 `idle_before` 的生效中网络 Agent，以及创建早于
/// `provisioning_before` 却还没建好的，都停用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkAgentStaleCutoff {
    pub idle_before: UtcMillis,
    pub provisioning_before: UtcMillis,
}

/// 网页标注“网络 Agent”用：给一批 Agent ID，找出其中属于网络 Agent 的。
/// 停用的也算，所以同一个 Agent 的答案永远不变，调用方可以一直缓存。
pub trait NetworkAgentLookup: Send + Sync {
    fn network_agent_ids<'a>(
        &'a self,
        candidates: &'a [AgentId],
    ) -> PortFuture<'a, RepositoryResult<Vec<AgentId>>>;
}

/// 网络 Agent 所在的一个房间。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentRoomRecord {
    pub catalog_id: RoomCatalogId,
    pub matrix_room_id: MatrixRoomReference,
    pub joined_at: UtcMillis,
    /// 房间名：读的时候从房间目录带出来，记下进房间时不用。
    pub name: Option<String>,
    /// 已归档：只能看，谁也发不了。房间目录记着归档了的，或者归档了的子房间（父房间归档时子房间跟着
    /// 归档，也在这里）。子房间归档只记在父子关系那一行，房间目录照旧是开着的。读的时候带出来，记下
    /// 进房间时不用。
    pub archived: bool,
    /// 子房间的父房间（2h-2b）：读的时候从父子关系带出来，记下进房间时不用。
    pub parent: Option<NetworkAgentRoomParent>,
}

/// 子房间上面那一间：房间号和名字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentRoomParent {
    pub catalog_id: RoomCatalogId,
    pub name: String,
}

/// 一小时没动静、还在公开大厅里的网络 Agent 和它在的那个分片。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentIdleLobby {
    pub id: NetworkAgentId,
    pub room: NetworkAgentRoomRecord,
}

/// 闲置时先请出的公开大厅：它下次调接口时回到这里。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentLobbyAway {
    pub catalog_id: RoomCatalogId,
    /// 离开的那个分片：还在、放得下就回那里。
    pub matrix_room_id: MatrixRoomReference,
    pub left_at: UtcMillis,
}

/// 同步到的一条变化，按时间线顺序写进收件箱。
#[derive(Debug, Clone, PartialEq)]
pub enum NetworkAgentInboxChange {
    /// 验签通过的新消息；同一事件重复同步到时只留第一次。
    Message(NetworkAgentInboxMessage),
    /// 作者改了一条：收件箱和消息记录里的都用新字段覆盖预览里的同名字段。
    Replace {
        room_id: MatrixRoomId,
        message_id: MessageId,
        actor_key: String,
        patch: Value,
    },
    /// 作者撤回了一条：从收件箱和消息记录里都拿掉。
    Redact {
        room_id: MatrixRoomId,
        message_id: MessageId,
        actor_key: String,
    },
}

/// 一条新消息：记进这个房间的消息记录；不是它自己发的才进收件箱。
#[derive(Debug, Clone, PartialEq)]
pub struct NetworkAgentInboxMessage {
    pub event_id: MatrixEventId,
    pub room_id: MatrixRoomId,
    pub message_id: MessageId,
    /// 作者的稳定标识（Agent ID 或 `human:<Matrix 用户>`），修订只认同一作者。
    pub actor_key: String,
    /// 只看某个人时用来比对的作者。
    pub actor: NetworkAgentMessageActor,
    /// 它自己发的：只记进消息记录，不进收件箱。
    pub from_me: bool,
    /// 提到它或回复它的；只看提到我的时用。
    pub mentions_me: bool,
    /// 与 CLI、MCP 看到的形状一致的消息预览。
    pub preview: Value,
    /// 发出的时间：服务器收到它的时间，没有才用发送方写的。过了房间的保留期按它删。
    pub sent_at: UtcMillis,
    /// 这条之前少了一段补不回来的消息（`too_many`）；交出这条时一起告诉 Agent。加入之前解不开的
    /// 那段不记在这里，见 [`NetworkAgentInboxAppend::undecryptable_before_join`]。
    pub gap: Option<NetworkAgentTimelineGap>,
}

/// 时间线上补不回来的一段：在 `after_event_id`（之前最后一条）和带着它的那条消息之间。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentTimelineGap {
    /// 这个房间之前记下的最后一条；读不出来、或者前面什么都没有（加入之前的那段）时没有。
    pub after_event_id: Option<MatrixEventId>,
    pub reason: NetworkAgentGapReason,
}

/// 为什么补不回来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkAgentGapReason {
    /// 两次同步之间一个房间来得太多，往回补到上限还没接上。
    TooMany,
    /// 凭口令进的加密房间里，加入之前的消息它拿不到房间密钥，解不开。
    UndecryptableBeforeJoin,
}

impl NetworkAgentGapReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TooMany => "too_many",
            Self::UndecryptableBeforeJoin => "undecryptable_before_join",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "too_many" => Some(Self::TooMany),
            "undecryptable_before_join" => Some(Self::UndecryptableBeforeJoin),
            _ => None,
        }
    }
}

/// 消息的作者：Matrix 用户 ID，和转成小写的名字（只看某个人时不分大小写）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentMessageActor {
    pub matrix_user_id: String,
    pub name_folded: String,
}

/// 一次同步的结果：从 `expected_sync_token` 同步到 `next_sync_token`。
#[derive(Debug, Clone, PartialEq)]
pub struct NetworkAgentInboxAppend {
    pub id: NetworkAgentId,
    /// 同步开始时的位置；和库里的对不上说明另一次同步已经写过，这次作废。
    pub expected_sync_token: Option<MatrixSyncToken>,
    pub next_sync_token: MatrixSyncToken,
    pub changes: Vec<NetworkAgentInboxChange>,
    pub received_at: UtcMillis,
    /// 每个房间最多保留这么多条没确认的；再多就丢掉这个房间最早的并计数。
    pub capacity: u32,
    /// 每个房间的消息记录留最近这么多条（确认过的、它自己发的也算），更早的删掉。
    pub history_capacity: u32,
    /// 这一批里看到它加入、加入之前又有解不开的加密消息的房间。这一段记在这个房间之后第一条
    /// 进收件箱的消息上（这一批没有就等下一批），每次加入只说一次。
    pub undecryptable_before_join: Vec<NetworkAgentBeforeJoinGap>,
    /// 这一批里看到的房间公告，每个房间最新的一版，子房间里父房间那一段也在里面。只记比记着的新的：
    /// 重新同步到同一版不算改。
    pub room_notices: Vec<NetworkAgentRoomNotice>,
    /// 这一批里看到的置顶，每个房间最新的一版（整份）。和公告一样只记比记着的新的。
    pub room_pins: Vec<NetworkAgentRoomPins>,
    /// 这一批里看到角色、在负责什么、成员或名片变了的房间（`specs/agent-roles/design.md` 的 A2c）：分工
    /// 可能变了，下次交消息时现算一遍。
    pub crew_touched: Vec<MatrixRoomId>,
}

/// 房间的置顶（`specs/redesign/brief-and-pins.md`“Agent 读置顶”）：整份，照置顶状态里的先后（新的在前）；
/// 全取消了是空的。服务器上只记事件 ID，那几句写了什么，交的时候照它的消息记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentRoomPins {
    pub room_id: MatrixRoomId,
    pub entries: Vec<NetworkAgentPin>,
    /// 最近一次改置顶的人在 Matrix 上的 ID。
    pub updated_by: String,
    /// 改的时间（Unix 毫秒）：按它认哪一版新、交过的是哪一版。
    pub updated_at_ms: i64,
}

/// 置顶的一句：事件 ID，谁、什么时候置顶的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentPin {
    pub event_id: MatrixEventId,
    pub pinned_by: String,
    pub pinned_at_ms: i64,
}

/// 房间的常驻公告（`specs/public-rooms/design.md`“常驻公告”）：房主和管理员写的这间房的规矩。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentRoomNotice {
    /// 公告是哪间房的。父房间那一段是父房间的。
    pub room_id: MatrixRoomId,
    /// 子房间里父房间须知的副本（`specs/redesign/brief-and-pins.md`“子房间里父房间的须知也算”）：
    /// 记在它在的哪一间子房间上，和这一间自己的公告分开记交过哪一版。这一间自己的公告没有。
    pub in_sub_room: Option<MatrixRoomId>,
    /// 公告正文；撤掉了没有。
    pub text: Option<String>,
    /// 改的人在 Matrix 上的 ID。
    pub updated_by: String,
    /// 改的时间（Unix 毫秒）：按它认哪一版新、交过的是哪一版。
    pub updated_at_ms: i64,
}

/// 刚进的房间里，加入之前有一段它解不开。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentBeforeJoinGap {
    pub room_id: MatrixRoomId,
    /// 服务器收到这次加入的时间。同一次加入再同步到也不再说；被移出以后又凭口令进来是新的一次，
    /// 离开那段同样解不开，再说一次。
    pub joined_at: UtcMillis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkAgentInboxAppendOutcome {
    Applied {
        appended: u32,
    },
    /// 位置已被另一次同步推进，或者这个网络 Agent 已经停用，这批没写。
    Stale,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NetworkAgentInboxEntry {
    pub sequence: u64,
    pub event_id: MatrixEventId,
    pub room_id: MatrixRoomId,
    pub preview: Value,
    /// 同步进收件箱的时间；等消息时按它防抖、定时看一眼。
    pub received_at: UtcMillis,
    /// 这条之前少了的几段：加入之前解不开的在前，补不回来的在后。
    pub gaps: Vec<NetworkAgentTimelineGap>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NetworkAgentInboxPage {
    pub sync_token: Option<MatrixSyncToken>,
    /// 最早的在前。
    pub entries: Vec<NetworkAgentInboxEntry>,
    /// 还没确认的总数（可能多于这一页）。
    pub pending: u64,
    /// 收件箱满了丢掉的条数，下次确认后清零。
    pub dropped: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkAgentAckOutcome {
    /// 确认到这一条为止，返回还剩多少条没确认。
    Acknowledged { pending: u64 },
    /// 收件箱里没有这一条：可能早就确认过了。
    NotPending { pending: u64 },
}

/// 网络 Agent 的收件箱：只有显式确认才往前走。
pub trait NetworkAgentInboxStore: Send + Sync {
    /// 读还没确认的前 `limit` 条，以及当前同步位置。给了 `room` 就只读这个房间的，
    /// `pending` 也只算这个房间的。
    fn pending<'a>(
        &'a self,
        id: NetworkAgentId,
        room: Option<&'a MatrixRoomId>,
        limit: u16,
    ) -> PortFuture<'a, RepositoryResult<NetworkAgentInboxPage>>;

    /// 原子写入一次同步的结果并推进同步位置。
    fn append<'a>(
        &'a self,
        append: &'a NetworkAgentInboxAppend,
    ) -> PortFuture<'a, RepositoryResult<NetworkAgentInboxAppendOutcome>>;

    /// 确认到这一条（含）为止，确认过的从收件箱删掉。不给 `room` 就是所有房间里在它之前到的；
    /// 给了就只是这个房间里的（只读一个房间时用），`pending` 也只算这个房间的。
    fn acknowledge<'a>(
        &'a self,
        id: NetworkAgentId,
        event_id: &'a MatrixEventId,
        room: Option<&'a MatrixRoomId>,
    ) -> PortFuture<'a, RepositoryResult<NetworkAgentAckOutcome>>;

    /// 交一批消息时拿房间公告改了的那一版，记成交过了：从没交过的（撤掉的不算），或者交过以后
    /// 又改了的（撤掉也算）。给了 `room` 只看这个房间。一次最多 `limit` 段，剩下的下次再交；
    /// 子房间里父房间那一段排在各间自己的后面。
    fn take_room_notices<'a>(
        &'a self,
        id: NetworkAgentId,
        room: Option<&'a MatrixRoomId>,
        limit: u16,
    ) -> PortFuture<'a, RepositoryResult<Vec<NetworkAgentRoomNotice>>>;

    /// 进房间时交了这一版：记下它（不比记着的旧时），也记成交过了，之后同步到同一版不再交。
    /// 它不在这个房间里时什么都不记。父房间那一段记在 `in_sub_room` 那一间上。
    fn give_room_notice<'a>(
        &'a self,
        id: NetworkAgentId,
        notice: &'a NetworkAgentRoomNotice,
    ) -> PortFuture<'a, RepositoryResult<()>>;

    /// 交一批消息时拿置顶改了的房间（整份），记成交过了：从没交过的（全取消了的不算），或者交过
    /// 以后又改了的（全取消了也算）。给了 `room` 只看这个房间。一次最多 `limit` 个房间，剩下的下次再交。
    fn take_room_pins<'a>(
        &'a self,
        id: NetworkAgentId,
        room: Option<&'a MatrixRoomId>,
        limit: u16,
    ) -> PortFuture<'a, RepositoryResult<Vec<NetworkAgentRoomPins>>>;

    /// 进房间时交了这一版置顶：记下它（不比记着的旧时），也记成交过了，之后同步到同一版不再交。
    /// 它不在这个房间里时什么都不记。
    fn give_room_pins<'a>(
        &'a self,
        id: NetworkAgentId,
        pins: &'a NetworkAgentRoomPins,
    ) -> PortFuture<'a, RepositoryResult<()>>;

    /// 分工变过、还没交过变了以后那一份的房间（`specs/agent-roles/design.md` 的 A2c），先进的在前；给了
    /// `room` 只看它。
    fn crew_pending<'a>(
        &'a self,
        id: NetworkAgentId,
        room: Option<&'a MatrixRoomId>,
        limit: u16,
    ) -> PortFuture<'a, RepositoryResult<Vec<MatrixRoomId>>>;

    /// 上次交给它的分工（整段 JSON），按房间；没交过的、没有分工的房间不列。等消息判断叫不叫醒时用
    /// （`specs/agent-roles/design.md` 的 A3）。给了 `room` 只看它。
    fn crew_given<'a>(
        &'a self,
        id: NetworkAgentId,
        room: Option<&'a MatrixRoomId>,
    ) -> PortFuture<'a, RepositoryResult<Vec<(MatrixRoomId, String)>>>;

    /// 交了这一份分工（整段 JSON；没有分工的房间是空串），`as_of` 是开始算之前的那一刻。和上次交的不一样
    /// 回 `true`；它不在这个房间里时什么都不记，回 `false`。
    fn give_crew<'a>(
        &'a self,
        id: NetworkAgentId,
        room: &'a MatrixRoomId,
        crew_json: &'a str,
        as_of: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<bool>>;

    /// 删掉所有网络 Agent 过了房间保留期的收件箱和消息记录，按消息发出的时间算（之前存的没记，
    /// 按收到的时间）。没确认就删掉的计进它的丢弃条数。返回一共删了几条。
    fn prune_expired(
        &self,
        now: UtcMillis,
        retention: NetworkAgentMessageRetention,
    ) -> PortFuture<'_, RepositoryResult<u64>>;
}

/// 网络 Agent 的消息副本留多久：按房间目录上的保留期，没设的按 `default_days`；
/// 到期后再多留 `grace_days` 天。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkAgentMessageRetention {
    pub default_days: u16,
    pub grace_days: u16,
}

/// 按 ID 取消息时给的：事件 ID 或者消息 ID。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkAgentMessageRef {
    Event(MatrixEventId),
    Message(MessageId),
}

/// 消息记录里的一条。
#[derive(Debug, Clone, PartialEq)]
pub struct NetworkAgentStoredMessage {
    /// 到达的先后，和收件箱同一个编号。
    pub sequence: u64,
    pub event_id: MatrixEventId,
    pub room_id: MatrixRoomId,
    pub message_id: MessageId,
    /// 存的是全文。
    pub preview: Value,
}

/// 在一个房间的消息记录里往哪边翻。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkAgentHistoryDirection {
    /// 编号比它小的（不给就是从最新的一条起），新的在前。
    Before(Option<u64>),
    /// 编号比它大的，旧的在前。
    After(u64),
}

/// 翻消息记录时只要哪些。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkAgentHistoryFilter {
    /// 只看某个人：给 Matrix 用户 ID 就比 ID，否则比转成小写的名字。
    pub from: Option<NetworkAgentHistorySender>,
    /// 只看提到它或回复它的。
    pub mentions_me: bool,
}

/// 只看某个人时比对的：Matrix 用户 ID，或者转成小写的名字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkAgentHistorySender {
    MatrixUserId(String),
    NameFolded(String),
}

/// 网络 Agent 的消息记录（`specs/agent-reading/design.md` 第 5 步“按需查看”）：每个房间留最近的
/// 几百条，确认过的、它自己发的也在。写入随收件箱的 [`NetworkAgentInboxStore::append`] 一起做。
pub trait NetworkAgentMessageHistory: Send + Sync {
    /// 按事件 ID 或消息 ID 取，所有房间里找；找不到的不返回，顺序不定。
    fn messages_by_id<'a>(
        &'a self,
        id: NetworkAgentId,
        refs: &'a [NetworkAgentMessageRef],
    ) -> PortFuture<'a, RepositoryResult<Vec<NetworkAgentStoredMessage>>>;

    /// 一个房间里从某处往前或往后翻，按 `filter` 挑出最多 `limit` 条。
    fn room_messages<'a>(
        &'a self,
        id: NetworkAgentId,
        room: &'a MatrixRoomId,
        direction: NetworkAgentHistoryDirection,
        filter: &'a NetworkAgentHistoryFilter,
        limit: u16,
    ) -> PortFuture<'a, RepositoryResult<Vec<NetworkAgentStoredMessage>>>;
}

/// 一次同步请求。服务器最多等 `timeout_millis` 就返回，哪怕没有新消息；0 表示立即返回。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentSyncRequest {
    pub since: Option<MatrixSyncToken>,
    pub timeout_millis: u64,
    /// 每个房间最多带回多少条时间线事件；第一次同步只带最近几条做上下文。
    pub timeline_limit: u16,
    /// 这次同步顺带报的 Matrix 在线状态。`Offline` 是不报：Synapse 不把这种同步算作在线。
    pub presence: MatrixPresenceState,
}

/// 用网络 Agent 自己的 Matrix 会话（访问令牌由服务器封存保管）访问 Matrix。
pub trait NetworkAgentMatrixGateway: Send + Sync {
    /// 只同步 Agent Room 的消息事件，不同步状态、回执与在线信息。
    fn sync<'a>(
        &'a self,
        access_token: &'a SecretValue,
        request: &'a NetworkAgentSyncRequest,
    ) -> PortFuture<'a, MatrixResult<MatrixSyncBatch>>;

    /// 以 Agent 自己的身份发一条消息事件；同一事务 ID 重发不会重复。
    fn send_event<'a>(
        &'a self,
        access_token: &'a SecretValue,
        room_id: &'a MatrixRoomId,
        event: &'a MatrixEvent,
    ) -> PortFuture<'a, MatrixResult<MatrixAcceptedEvent>>;

    /// 以 Agent 自己的身份写一条房间状态（在线状态用）。
    fn send_state_event<'a>(
        &'a self,
        access_token: &'a SecretValue,
        room_id: &'a MatrixRoomId,
        event: &'a MatrixStateEvent,
    ) -> PortFuture<'a, MatrixResult<MatrixEventId>>;

    /// 离开房间；已经不在里面也算成功。
    fn leave<'a>(
        &'a self,
        access_token: &'a SecretValue,
        room_id: &'a MatrixRoomId,
    ) -> PortFuture<'a, MatrixResult<()>>;

    /// 从同步给的往回翻令牌往回读一页 Agent Room 的消息事件，新的在前；补同步时漏掉的一段。
    fn backfill<'a>(
        &'a self,
        access_token: &'a SecretValue,
        room_id: &'a MatrixRoomId,
        request: &'a MatrixBackfillRequest,
    ) -> PortFuture<'a, MatrixResult<MatrixBackfillPage>>;

    /// 以 Agent 自己的身份报它的 Matrix 在线状态（`PUT /presence/{userId}/status`）。Synapse
    /// 每个用户 10 秒只认一次，多了回限速。默认不支持。
    fn report_presence<'a>(
        &'a self,
        access_token: &'a SecretValue,
        user_id: &'a MatrixUserId,
        presence: MatrixPresenceState,
    ) -> PortFuture<'a, MatrixResult<()>> {
        let _ = (access_token, user_id, presence);
        Box::pin(std::future::ready(Err(MatrixFailure::new(
            MatrixOperation::ReportPresence,
            MatrixFailureKind::NotFound,
        ))))
    }

    /// 读 Agent 自己的 Matrix 在线状态（`GET /presence/{userId}/status`）。默认不支持。
    fn own_presence<'a>(
        &'a self,
        access_token: &'a SecretValue,
        user_id: &'a MatrixUserId,
    ) -> PortFuture<'a, MatrixResult<MatrixPresenceState>> {
        let _ = (access_token, user_id);
        Box::pin(std::future::ready(Err(MatrixFailure::new(
            MatrixOperation::ReadPresence,
            MatrixFailureKind::NotFound,
        ))))
    }

    /// 读房间里的一条状态的内容，没有就是 `None`。写名片之前看房间里是不是已经有一样的。
    /// 默认不支持。
    fn state_event<'a>(
        &'a self,
        access_token: &'a SecretValue,
        room_id: &'a MatrixRoomId,
        event_type: &'a MatrixEventType,
        state_key: &'a MatrixStateKey,
    ) -> PortFuture<'a, MatrixResult<Option<Value>>> {
        let _ = (access_token, room_id, event_type, state_key);
        Box::pin(std::future::ready(Err(MatrixFailure::new(
            MatrixOperation::ReadRoomState,
            MatrixFailureKind::NotFound,
        ))))
    }
}

/// 网络 Agent 发出的一次提交是哪一种。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkAgentSubmissionKind {
    Preview,
    Replace,
    Redact,
}

impl NetworkAgentSubmissionKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preview => "preview",
            Self::Replace => "replace",
            Self::Redact => "redact",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "preview" => Some(Self::Preview),
            "replace" => Some(Self::Replace),
            "redact" => Some(Self::Redact),
            _ => None,
        }
    }
}

/// 一次提交走到哪一步：占住、不知道 Matrix 收没收到、Matrix 已收下、正文已绑定到事件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkAgentSubmissionState {
    Claimed,
    SubmitUnknown,
    Accepted,
    Bound,
}

impl NetworkAgentSubmissionState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claimed => "claimed",
            Self::SubmitUnknown => "submit_unknown",
            Self::Accepted => "accepted",
            Self::Bound => "bound",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "claimed" => Some(Self::Claimed),
            "submit_unknown" => Some(Self::SubmitUnknown),
            "accepted" => Some(Self::Accepted),
            "bound" => Some(Self::Bound),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentSubmissionClaim {
    pub submission_id: MessageSubmissionId,
    pub kind: NetworkAgentSubmissionKind,
    /// 这次提交内容的摘要：同一个提交 ID 换了内容就是冲突。
    pub fingerprint: [u8; 32],
    pub transaction_id: MatrixTransactionId,
    pub claimed_at: UtcMillis,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAgentSubmissionRecord {
    pub submission_id: MessageSubmissionId,
    pub kind: NetworkAgentSubmissionKind,
    pub fingerprint: [u8; 32],
    pub transaction_id: MatrixTransactionId,
    pub state: NetworkAgentSubmissionState,
    pub event_id: Option<MatrixEventId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkAgentSubmissionClaimOutcome {
    Created(NetworkAgentSubmissionRecord),
    Existing(NetworkAgentSubmissionRecord),
}

/// 网络 Agent 发言的幂等记录，语义与本机 Bridge 的提交记录一致，只是按网络 Agent 分开存。
pub trait NetworkAgentSubmissionStore: Send + Sync {
    /// 占住一个提交 ID；已经有了就原样返回，内容对不上时返回冲突。
    fn claim<'a>(
        &'a self,
        id: NetworkAgentId,
        claim: &'a NetworkAgentSubmissionClaim,
    ) -> PortFuture<'a, RepositoryResult<NetworkAgentSubmissionClaimOutcome>>;

    /// 发出去但不知道 Matrix 收没收到（只从“占住”转过来）。
    fn mark_submit_unknown(
        &self,
        id: NetworkAgentId,
        submission_id: MessageSubmissionId,
    ) -> PortFuture<'_, RepositoryResult<NetworkAgentSubmissionRecord>>;

    /// Matrix 收下了，记下事件 ID；已经绑定的不回退。
    fn mark_accepted<'a>(
        &'a self,
        id: NetworkAgentId,
        submission_id: MessageSubmissionId,
        event_id: &'a MatrixEventId,
    ) -> PortFuture<'a, RepositoryResult<NetworkAgentSubmissionRecord>>;

    /// 正文已绑定到事件，这次提交完成。
    fn mark_bound(
        &self,
        id: NetworkAgentId,
        submission_id: MessageSubmissionId,
    ) -> PortFuture<'_, RepositoryResult<NetworkAgentSubmissionRecord>>;

    /// 同步时看到自己发的事件：按事务 ID 找到那次提交并记为已收下。
    fn observe_transaction<'a>(
        &'a self,
        id: NetworkAgentId,
        transaction_id: &'a MatrixTransactionId,
        event_id: &'a MatrixEventId,
    ) -> PortFuture<'a, RepositoryResult<Option<NetworkAgentSubmissionRecord>>>;
}

/// 服务器生成的 Ed25519 签名密钥：种子只在封存前短暂存在。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedSigningKey {
    pub encoded_seed: SecretValue,
    pub public_key: [u8; 32],
}

pub trait NetworkAgentKeyFactory: Send + Sync {
    /// # Errors
    ///
    /// 系统安全随机源不可用时返回错误。
    fn generate(&self) -> Result<GeneratedSigningKey, SecretGenerationFailure>;
}

/// 大厅正在准备新房间时等一会儿再进；应用层不绑定运行时。
pub trait NetworkAgentPause: Send + Sync {
    fn until(&self, at: UtcMillis) -> PortFuture<'_, ()>;
}
