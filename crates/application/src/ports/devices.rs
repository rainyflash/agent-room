use std::fmt;

use agent_room_domain::{
    devices::{Device, DevicePublicSigningKey, DeviceTokenFamily},
    ids::{
        AgentInstanceId, DeviceAccessTokenId, DeviceId, DeviceRefreshAttemptId,
        DeviceRefreshTokenId, PrincipalId,
    },
    time::{SlidingLifetime, UtcMillis},
};

use crate::persistence::RepositoryResult;

use super::{
    PortFuture, PrincipalAccount, PrincipalRegistration, SecretDigest, SecretGenerationFailure,
    SecretValue,
};

const ED25519_SIGNATURE_LENGTH: usize = 64;
pub const DEVICE_REFRESH_REPLAY_SALT_LENGTH: usize = 32;

#[derive(Clone, PartialEq, Eq)]
pub struct DeviceSignature([u8; ED25519_SIGNATURE_LENGTH]);

impl DeviceSignature {
    /// 从 Ed25519 签名字节创建不透明签名。
    ///
    /// # Errors
    ///
    /// 长度不是 64 字节时返回校验错误。
    pub fn new(bytes: Vec<u8>) -> Result<Self, DeviceProofValueError> {
        let bytes = <[u8; ED25519_SIGNATURE_LENGTH]>::try_from(bytes)
            .map_err(|_| DeviceProofValueError::InvalidSignature)?;
        Ok(Self(bytes))
    }

    pub const fn as_bytes(&self) -> &[u8; ED25519_SIGNATURE_LENGTH] {
        &self.0
    }
}

impl fmt::Debug for DeviceSignature {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[已脱敏]")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceProofValueError {
    InvalidSignature,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSessionRegistration {
    pub authorization_token_digest: SecretDigest,
    pub authorization_receipt_expires_at: UtcMillis,
    pub family: DeviceTokenFamily,
    pub access_token_id: DeviceAccessTokenId,
    pub access_token_digest: SecretDigest,
    pub access_token_expires_at: UtcMillis,
    pub refresh_token_id: DeviceRefreshTokenId,
    pub refresh_token_digest: SecretDigest,
    pub issued_at: UtcMillis,
}

/// 派生同一刷新尝试令牌对所用的服务端随机盐。
///
/// 盐本身不足以还原令牌，还需要只在请求里出现、从不落库的旧刷新令牌明文。
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceRefreshReplaySalt([u8; DEVICE_REFRESH_REPLAY_SALT_LENGTH]);

impl DeviceRefreshReplaySalt {
    pub const fn from_array(value: [u8; DEVICE_REFRESH_REPLAY_SALT_LENGTH]) -> Self {
        Self(value)
    }

    pub const fn as_bytes(&self) -> &[u8; DEVICE_REFRESH_REPLAY_SALT_LENGTH] {
        &self.0
    }
}

impl fmt::Debug for DeviceRefreshReplaySalt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[已脱敏]")
    }
}

/// 客户端生成的刷新尝试号，以及服务端为这次轮换抽取的派生盐。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRefreshReplay {
    pub attempt_id: DeviceRefreshAttemptId,
    pub salt: DeviceRefreshReplaySalt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceTokenReplacement {
    pub access_token_id: DeviceAccessTokenId,
    pub access_token_digest: SecretDigest,
    pub access_token_expires_at: UtcMillis,
    pub refresh_token_id: DeviceRefreshTokenId,
    pub refresh_token_digest: SecretDigest,
    pub issued_at: UtcMillis,
    /// 换一次令牌就算这台设备用了一次：仓储在同一个事务里按它把令牌组的到期时间往后续
    /// （`DeviceTokenFamily::renew`），新刷新令牌也用续过的时间。
    pub refresh_lifetime: SlidingLifetime,
    /// 旧客户端不带尝试号，轮换后无法重放；新客户端带尝试号，同一尝试可安全重试。
    pub replay: Option<DeviceRefreshReplay>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedDeviceTokens {
    pub access_token: SecretValue,
    pub refresh_token: SecretValue,
}

/// 按「旧刷新令牌 + 尝试号 + 服务端盐」派生一次轮换的新令牌对。
///
/// 服务端只保存盐和新令牌摘要。同一尝试重试时重新派生即可得到同一对令牌，
/// 不需要保存令牌明文，也不需要新的服务端长期密钥。
pub trait DeviceRefreshTokenDerivation: Send + Sync {
    /// # Errors
    ///
    /// 操作系统安全随机源不可用时返回错误。
    fn replay_salt(&self) -> Result<DeviceRefreshReplaySalt, SecretGenerationFailure>;

    /// # Errors
    ///
    /// 派生结果无法构成合法敏感值时返回错误。
    fn derive(
        &self,
        refresh_token: &SecretValue,
        replay: &DeviceRefreshReplay,
    ) -> Result<DerivedDeviceTokens, SecretGenerationFailure>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredDeviceSession {
    pub account: PrincipalAccount,
    pub device: Device,
    pub family: DeviceTokenFamily,
    pub access_token_expires_at: UtcMillis,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRefreshContext {
    pub account: PrincipalAccount,
    pub device: Device,
    pub family: DeviceTokenFamily,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceRefreshOutcome {
    Rotated {
        session: Box<StoredDeviceSession>,
        refresh_token_expires_at: UtcMillis,
    },
    /// 同一刷新尝试已经轮换过，且它签发的令牌仍是当前令牌；调用方用原盐重新派生同一对令牌。
    Replayed {
        session: Box<StoredDeviceSession>,
        refresh_token_expires_at: UtcMillis,
        salt: DeviceRefreshReplaySalt,
        access_token_digest: SecretDigest,
        refresh_token_digest: SecretDigest,
    },
    ReuseDetected {
        device_id: DeviceId,
        principal_id: PrincipalId,
        /// 读不出来时为空；读不出来也照样判重用、撤销整组令牌。
        evidence: Option<RefreshReuseEvidence>,
    },
    Rejected,
}

/// 判成刷新令牌重用的那一刻，交来的令牌和它那一组是什么样子，只给日志用，不带任何 ID。
/// 用来分清是客户端丢了尝试号、读到了旧令牌，还是真的被别人拿去用了（agent-room-ops#180）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefreshReuseEvidence {
    /// 交来的令牌比这一组里最新的那个早几代：1 是刚被换掉的那个，越大越旧。
    pub generations_behind: i64,
    pub attempt: RefreshReuseAttempt,
    /// 交来的尝试号是多久以前生成的（照 `UUIDv7` 里的时间）。没带尝试号时为空；
    /// 很小说明是刚起的一次，很大说明是存着的一次没做完的尝试。客户端的钟快了会是负数。
    pub attempt_age_millis: Option<i64>,
    /// 交来的令牌多久以前已经被换掉。
    pub consumed_age_millis: i64,
    /// 尝试号要是对得上，服务器能不能原样重放当初那一次：它换出来的下一代没用过、没撤销、没过期，
    /// 访问令牌没撤销，派生盐也还留着。为真时客户端只差尝试号。
    pub replayable: bool,
}

/// 交来的尝试号和当初换掉这个令牌的那一次比。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshReuseAttempt {
    /// 请求没带尝试号（不带幂等键的旧版 Bridge）。
    Missing,
    /// 当初那一次没记尝试号（那时的客户端没带）。
    Unrecorded,
    /// 和当初是同一个尝试号：重放的条件不满足才判成重用。
    Same,
    /// 和当初不是同一个尝试号：客户端拿着已经换掉的令牌另起了一次。
    Different,
}

impl RefreshReuseAttempt {
    pub fn compare(
        requested: Option<DeviceRefreshAttemptId>,
        recorded: Option<DeviceRefreshAttemptId>,
    ) -> Self {
        match (requested, recorded) {
            (None, _) => Self::Missing,
            (Some(_), None) => Self::Unrecorded,
            (Some(requested), Some(recorded)) if requested == recorded => Self::Same,
            (Some(_), Some(_)) => Self::Different,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unrecorded => "unrecorded",
            Self::Same => "same",
            Self::Different => "different",
        }
    }
}

/// 尝试号（`UUIDv7`）生成到 `now` 过了多久；不是 v7、时间读不出来时为空。
pub fn refresh_attempt_age_millis(
    attempt_id: DeviceRefreshAttemptId,
    now: UtcMillis,
) -> Option<i64> {
    let (seconds, nanoseconds) = attempt_id.as_uuid().get_timestamp()?.to_unix();
    let generated = seconds
        .checked_mul(1_000)?
        .checked_add(u64::from(nanoseconds) / 1_000_000)?;
    now.value().checked_sub(i64::try_from(generated).ok()?)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAgentMatrixDeviceRevocation {
    pub instance_id: AgentInstanceId,
    pub matrix_user_id: String,
    pub matrix_device_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceRevocationOutcome {
    Revoked(Vec<PendingAgentMatrixDeviceRevocation>),
    AlreadyRevoked(Vec<PendingAgentMatrixDeviceRevocation>),
    NotFound,
}

pub trait DeviceRegistrationTransaction: Send + Sync {
    fn register<'a>(
        &'a self,
        principal: &'a PrincipalRegistration,
        device: &'a Device,
        session: &'a DeviceSessionRegistration,
    ) -> PortFuture<'a, RepositoryResult<StoredDeviceSession>>;
}

/// 桌面端登录着要的一次性电脑授权（`specs/desktop-sign-in/design.md`），库里只存摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerGrantRecord {
    pub grant_digest: SecretDigest,
    pub principal_id: PrincipalId,
    /// 那份桌面登录真正认证的时刻（输密码或批准设备码的那次），注册出来的令牌组一年上限从它算。
    pub authenticated_at: UtcMillis,
    pub created_at: UtcMillis,
    pub expires_at: UtcMillis,
}

pub trait ComputerGrantStore: Send + Sync {
    /// 存下一份新授权，顺手删掉已经过期的。
    fn insert_grant<'a>(
        &'a self,
        grant: &'a ComputerGrantRecord,
    ) -> PortFuture<'a, RepositoryResult<()>>;

    /// 找到 `now` 还没过期、也没用过的授权。
    fn find_grant<'a>(
        &'a self,
        grant_digest: &'a SecretDigest,
        now: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<Option<ComputerGrantRecord>>>;

    /// 用掉这份授权、注册这台电脑，在同一个事务里：删掉授权，锁住账户，记下设备和新的一组令牌。
    ///
    /// 授权已经被用掉或过期回 `NotFound`；账户停用、删除了，或者这把公钥已经是别人的设备，回 `Forbidden`。
    fn register_with_grant<'a>(
        &'a self,
        grant: &'a ComputerGrantRecord,
        device: &'a Device,
        session: &'a DeviceSessionRegistration,
    ) -> PortFuture<'a, RepositoryResult<StoredDeviceSession>>;
}

pub trait DeviceSessionStore: Send + Sync {
    fn find_active_access<'a>(
        &'a self,
        access_token_digest: &'a SecretDigest,
        now: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<Option<StoredDeviceSession>>>;

    fn find_refresh_context<'a>(
        &'a self,
        refresh_token_digest: &'a SecretDigest,
    ) -> PortFuture<'a, RepositoryResult<Option<DeviceRefreshContext>>>;

    /// 发现刷新令牌被重复使用时，按 `replacement.issued_at` 记下这组令牌失守。
    fn rotate_refresh<'a>(
        &'a self,
        refresh_token_digest: &'a SecretDigest,
        replacement: &'a DeviceTokenReplacement,
    ) -> PortFuture<'a, RepositoryResult<DeviceRefreshOutcome>>;
}

pub trait DeviceProofNonceStore: Send + Sync {
    fn consume<'a>(
        &'a self,
        device_id: DeviceId,
        nonce_digest: &'a SecretDigest,
        consumed_at: UtcMillis,
        expires_at: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<bool>>;
}

pub trait DeviceProofVerifier: Send + Sync {
    fn verify(
        &self,
        public_key: &DevicePublicSigningKey,
        signed_message: &[u8],
        signature: &DeviceSignature,
    ) -> bool;
}

pub trait DeviceRepository: Send + Sync {
    fn list_for_principal(
        &self,
        principal_id: PrincipalId,
    ) -> PortFuture<'_, RepositoryResult<Vec<Device>>>;
}

pub trait DeviceRevocationTransaction: Send + Sync {
    fn revoke(
        &self,
        principal_id: PrincipalId,
        device_id: DeviceId,
        revoked_at: UtcMillis,
    ) -> PortFuture<'_, RepositoryResult<DeviceRevocationOutcome>>;
}

#[cfg(test)]
mod tests {
    use agent_room_domain::{ids::DeviceRefreshAttemptId, time::UtcMillis};
    use uuid::{Timestamp, Uuid};

    use super::{RefreshReuseAttempt, refresh_attempt_age_millis};

    fn attempt_at(millis: u64) -> DeviceRefreshAttemptId {
        let nanoseconds = u32::try_from(millis % 1_000).expect("不到一千毫秒") * 1_000_000;
        let timestamp = Timestamp::from_unix_time(millis / 1_000, nanoseconds, 0, 0);
        DeviceRefreshAttemptId::from_uuid(Uuid::new_v7(timestamp))
    }

    #[test]
    fn 尝试号的年龄照_uuidv7_里的时间算() {
        let now = UtcMillis::new(1_765_584_800_415).expect("合法时间");
        assert_eq!(
            refresh_attempt_age_millis(attempt_at(1_765_584_799_522), now),
            Some(893)
        );
        // 客户端的钟快了，尝试号比服务器的现在还晚。
        assert_eq!(
            refresh_attempt_age_millis(attempt_at(1_765_584_801_000), now),
            Some(-585)
        );
        let not_v7 = DeviceRefreshAttemptId::from_uuid(Uuid::nil());
        assert_eq!(refresh_attempt_age_millis(not_v7, now), None);
    }

    #[test]
    fn 交来的尝试号和当初那一次比() {
        let first = attempt_at(1_000);
        let second = attempt_at(2_000);
        assert_eq!(
            RefreshReuseAttempt::compare(None, Some(first)),
            RefreshReuseAttempt::Missing
        );
        assert_eq!(
            RefreshReuseAttempt::compare(Some(first), None),
            RefreshReuseAttempt::Unrecorded
        );
        assert_eq!(
            RefreshReuseAttempt::compare(Some(first), Some(first)),
            RefreshReuseAttempt::Same
        );
        assert_eq!(
            RefreshReuseAttempt::compare(Some(second), Some(first)),
            RefreshReuseAttempt::Different
        );
        assert_eq!(RefreshReuseAttempt::Different.as_str(), "different");
    }
}
