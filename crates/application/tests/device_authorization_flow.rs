use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicUsize, Ordering},
    },
};

use agent_room_application::{
    devices::{
        AuthenticateDeviceRequest, DeviceAuthorizationDependencies, DeviceAuthorizationFailure,
        DeviceAuthorizationFailureKind, DeviceAuthorizationPolicy, DeviceAuthorizationService,
        DeviceAuthorizationUseCases, DeviceCredentials, DeviceMatrixCleanup, DeviceRequestProof,
        DeviceRequestProofPayload, RefreshDeviceSession, RegisterDevice,
        VerifiedDeviceAuthorization,
    },
    persistence::{RepositoryError, RepositoryErrorKind, RepositoryResult},
    ports::{
        AgentInstanceMatrixCleanupStore, Clock, DerivedDeviceTokens, DeviceProofNonceStore,
        DeviceProofVerifier, DeviceRefreshContext, DeviceRefreshOutcome, DeviceRefreshReplay,
        DeviceRefreshReplaySalt, DeviceRefreshTokenDerivation, DeviceRegistrationTransaction,
        DeviceRepository, DeviceRevocationOutcome, DeviceRevocationTransaction,
        DeviceSessionRegistration, DeviceSessionStore, DeviceSignature, DeviceTokenReplacement,
        IdentifierFactory, MatrixAgentDeviceSessionRevoker, MatrixAgentDeviceSessionTarget,
        MatrixFailure, MatrixFailureKind, MatrixOperation, MatrixResult,
        PendingAgentMatrixDeviceRevocation, PortFuture, PrincipalAccount, PrincipalRegistration,
        ProfileImportConsent, RefreshReuseAttempt, RefreshReuseEvidence, SecretDigest,
        SecretFactory, SecretGenerationFailure, SecretValue, StoredDeviceSession,
        VerifiedOidcDeviceAssertion, VerifiedOidcIdentity, refresh_attempt_age_millis,
    },
};
use agent_room_domain::{
    devices::{Device, DevicePlatform, DevicePublicSigningKey, DeviceTrustState},
    ids::{
        AdapterBindingId, AgentCardSnapshotId, AgentId, AgentInstanceId, AutomationGrantId,
        ContentId, DeviceAccessTokenId, DeviceId, DeviceRefreshAttemptId, DeviceRefreshTokenId,
        DeviceTokenFamilyId, HandoffId, LoginAttemptId, PrincipalId, RoomCatalogId, RoomInstanceId,
        RoomReservationId, WebSessionId,
    },
    time::{DurationMillis, SlidingLifetime, UtcMillis},
};
use uuid::Uuid;

#[path = "device_authorization_flow/computer_grants.rs"]
mod computer_grants;

const NOW: i64 = 1_700_000_000_000;
const DAY: i64 = 24 * 60 * 60 * 1_000;

#[derive(Default)]
struct MemoryDeviceStore {
    state: Mutex<MemoryState>,
}

#[derive(Default)]
struct MemoryState {
    session: Option<StoredDeviceSession>,
    access_token_digest: Option<SecretDigest>,
    refresh_tokens: HashMap<SecretDigest, MemoryRefreshToken>,
    pending_matrix_devices: Vec<PendingAgentMatrixDeviceRevocation>,
    grants: HashMap<SecretDigest, agent_room_application::ports::ComputerGrantRecord>,
}

#[derive(Default)]
struct MemoryRefreshToken {
    consumed: bool,
    /// 这一组里的第几代，和数据库的 `sequence` 一样从 0 起。
    sequence: i64,
    rotation: Option<MemoryRotation>,
}

/// 与数据库实现相同：只记录带尝试号的轮换，以便同一尝试重试时重放。
struct MemoryRotation {
    replay: DeviceRefreshReplay,
    successor: SecretDigest,
    access_token_digest: SecretDigest,
    access_token_expires_at: UtcMillis,
}

impl DeviceRegistrationTransaction for MemoryDeviceStore {
    fn register<'a>(
        &'a self,
        principal: &'a PrincipalRegistration,
        device: &'a Device,
        session: &'a DeviceSessionRegistration,
    ) -> PortFuture<'a, RepositoryResult<StoredDeviceSession>> {
        Box::pin(async move {
            let stored = StoredDeviceSession {
                account: PrincipalAccount {
                    principal: principal.principal.clone(),
                    matrix_user_id: principal.matrix_user_id.clone(),
                    display_name: principal.display_name.clone(),
                    avatar_content_id: principal.avatar_content_id,
                    locale: principal.locale.clone(),
                },
                device: device.clone(),
                family: session.family.clone(),
                access_token_expires_at: session.access_token_expires_at,
            };
            let mut state = self.state.lock().expect("测试设备仓储锁不得中毒");
            state.access_token_digest = Some(session.access_token_digest);
            state
                .refresh_tokens
                .insert(session.refresh_token_digest, MemoryRefreshToken::default());
            state.session = Some(stored.clone());
            Ok(stored)
        })
    }
}

impl DeviceSessionStore for MemoryDeviceStore {
    fn find_active_access<'a>(
        &'a self,
        access_token_digest: &'a SecretDigest,
        now: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<Option<StoredDeviceSession>>> {
        Box::pin(async move {
            let state = self.state.lock().expect("测试设备仓储锁不得中毒");
            let active = state.access_token_digest.as_ref() == Some(access_token_digest)
                && state.session.as_ref().is_some_and(|session| {
                    session.device.accepts_authenticated_requests()
                        && session.family.allows_rotation(now)
                        && now < session.access_token_expires_at
                });
            Ok(active.then(|| state.session.clone()).flatten())
        })
    }

    fn find_refresh_context<'a>(
        &'a self,
        refresh_token_digest: &'a SecretDigest,
    ) -> PortFuture<'a, RepositoryResult<Option<DeviceRefreshContext>>> {
        Box::pin(async move {
            let state = self.state.lock().expect("测试设备仓储锁不得中毒");
            if !state.refresh_tokens.contains_key(refresh_token_digest) {
                return Ok(None);
            }
            Ok(state.session.as_ref().map(|session| DeviceRefreshContext {
                account: session.account.clone(),
                device: session.device.clone(),
                family: session.family.clone(),
            }))
        })
    }

    fn rotate_refresh<'a>(
        &'a self,
        refresh_token_digest: &'a SecretDigest,
        replacement: &'a DeviceTokenReplacement,
    ) -> PortFuture<'a, RepositoryResult<DeviceRefreshOutcome>> {
        Box::pin(async move {
            let mut state = self.state.lock().expect("测试设备仓储锁不得中毒");
            let Some(token) = state.refresh_tokens.get(refresh_token_digest) else {
                return Ok(DeviceRefreshOutcome::Rejected);
            };
            if token.consumed {
                if let Some(outcome) = replay_same_attempt(&state, token, replacement) {
                    return Ok(outcome);
                }
                let evidence = reuse_evidence(&state, token, replacement);
                let session = state.session.as_mut().ok_or_else(|| {
                    RepositoryError::new("device.refresh", RepositoryErrorKind::CorruptData)
                })?;
                session.device.revoke(replacement.issued_at).map_err(|_| {
                    RepositoryError::new("device.refresh", RepositoryErrorKind::CorruptData)
                })?;
                session
                    .family
                    .mark_compromised(replacement.issued_at)
                    .map_err(|_| {
                        RepositoryError::new("device.refresh", RepositoryErrorKind::CorruptData)
                    })?;
                return Ok(DeviceRefreshOutcome::ReuseDetected {
                    device_id: session.device.id(),
                    principal_id: session.account.principal.id(),
                    evidence: Some(evidence),
                });
            }

            let sequence = token.sequence;
            state.refresh_tokens.insert(
                *refresh_token_digest,
                MemoryRefreshToken {
                    consumed: true,
                    sequence,
                    rotation: replacement.replay.clone().map(|replay| MemoryRotation {
                        replay,
                        successor: replacement.refresh_token_digest,
                        access_token_digest: replacement.access_token_digest,
                        access_token_expires_at: replacement.access_token_expires_at,
                    }),
                },
            );
            state.refresh_tokens.insert(
                replacement.refresh_token_digest,
                MemoryRefreshToken {
                    sequence: sequence + 1,
                    ..MemoryRefreshToken::default()
                },
            );
            state.access_token_digest = Some(replacement.access_token_digest);
            let session = state.session.as_mut().ok_or_else(|| {
                RepositoryError::new("device.refresh", RepositoryErrorKind::CorruptData)
            })?;
            session
                .family
                .renew(replacement.refresh_lifetime, replacement.issued_at)
                .map_err(|_| {
                    RepositoryError::new("device.refresh", RepositoryErrorKind::CorruptData)
                })?;
            session.access_token_expires_at = replacement.access_token_expires_at;
            Ok(DeviceRefreshOutcome::Rotated {
                refresh_token_expires_at: session.family.expires_at(),
                session: Box::new(session.clone()),
            })
        })
    }
}

/// 已消费的令牌只有在同一尝试号、且它签发的新刷新令牌尚未再轮换时才可重放。
fn replay_same_attempt(
    state: &MemoryState,
    token: &MemoryRefreshToken,
    replacement: &DeviceTokenReplacement,
) -> Option<DeviceRefreshOutcome> {
    let rotation = token.rotation.as_ref()?;
    let requested = replacement.replay.as_ref()?;
    let successor_current = state
        .refresh_tokens
        .get(&rotation.successor)
        .is_some_and(|successor| !successor.consumed);
    if requested.attempt_id != rotation.replay.attempt_id || !successor_current {
        return None;
    }
    let mut session = state.session.clone()?;
    session.access_token_expires_at = rotation.access_token_expires_at;
    Some(DeviceRefreshOutcome::Replayed {
        refresh_token_expires_at: session.family.expires_at(),
        session: Box::new(session),
        salt: rotation.replay.salt.clone(),
        access_token_digest: rotation.access_token_digest,
        refresh_token_digest: rotation.successor,
    })
}

/// 和数据库实现一样，在撤销以前记下交来的令牌和它那一组的样子；内存里不记换掉的时间。
fn reuse_evidence(
    state: &MemoryState,
    token: &MemoryRefreshToken,
    replacement: &DeviceTokenReplacement,
) -> RefreshReuseEvidence {
    let latest = state
        .refresh_tokens
        .values()
        .map(|candidate| candidate.sequence)
        .max()
        .unwrap_or(token.sequence);
    let requested = replacement.replay.as_ref().map(|replay| replay.attempt_id);
    let rotation = token.rotation.as_ref();
    RefreshReuseEvidence {
        generations_behind: latest - token.sequence,
        attempt: RefreshReuseAttempt::compare(
            requested,
            rotation.map(|rotation| rotation.replay.attempt_id),
        ),
        attempt_age_millis: requested
            .and_then(|attempt_id| refresh_attempt_age_millis(attempt_id, replacement.issued_at)),
        consumed_age_millis: 0,
        replayable: rotation.is_some_and(|rotation| {
            state
                .refresh_tokens
                .get(&rotation.successor)
                .is_some_and(|successor| !successor.consumed)
        }),
    }
}

impl DeviceRepository for MemoryDeviceStore {
    fn list_for_principal(
        &self,
        principal_id: PrincipalId,
    ) -> PortFuture<'_, RepositoryResult<Vec<Device>>> {
        Box::pin(async move {
            let state = self.state.lock().expect("测试设备仓储锁不得中毒");
            Ok(state
                .session
                .as_ref()
                .filter(|session| session.account.principal.id() == principal_id)
                .map(|session| vec![session.device.clone()])
                .unwrap_or_default())
        })
    }
}

impl DeviceRevocationTransaction for MemoryDeviceStore {
    fn revoke(
        &self,
        principal_id: PrincipalId,
        device_id: DeviceId,
        revoked_at: UtcMillis,
    ) -> PortFuture<'_, RepositoryResult<DeviceRevocationOutcome>> {
        Box::pin(async move {
            let mut state = self.state.lock().expect("测试设备仓储锁不得中毒");
            let pending = state.pending_matrix_devices.clone();
            let Some(session) = state.session.as_mut() else {
                return Ok(DeviceRevocationOutcome::NotFound);
            };
            if session.account.principal.id() != principal_id || session.device.id() != device_id {
                return Ok(DeviceRevocationOutcome::NotFound);
            }
            if session.device.trust_state() == DeviceTrustState::Revoked {
                return Ok(DeviceRevocationOutcome::AlreadyRevoked(pending));
            }
            session.device.revoke(revoked_at).map_err(|_| {
                RepositoryError::new("device.revoke", RepositoryErrorKind::CorruptData)
            })?;
            session.family.revoke(revoked_at).map_err(|_| {
                RepositoryError::new("device.revoke", RepositoryErrorKind::CorruptData)
            })?;
            Ok(DeviceRevocationOutcome::Revoked(pending))
        })
    }
}

impl AgentInstanceMatrixCleanupStore for MemoryDeviceStore {
    fn mark_matrix_device_revoked(
        &self,
        instance_id: AgentInstanceId,
        _revoked_at: UtcMillis,
    ) -> PortFuture<'_, RepositoryResult<()>> {
        Box::pin(async move {
            self.state
                .lock()
                .expect("测试设备仓储锁不得中毒")
                .pending_matrix_devices
                .retain(|pending| pending.instance_id != instance_id);
            Ok(())
        })
    }
}

struct ToggleMatrixRevoker {
    available: AtomicBool,
    calls: AtomicUsize,
}

impl MatrixAgentDeviceSessionRevoker for ToggleMatrixRevoker {
    fn revoke_device_session<'a>(
        &'a self,
        _target: &'a MatrixAgentDeviceSessionTarget,
    ) -> PortFuture<'a, MatrixResult<()>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let available = self.available.load(Ordering::SeqCst);
        Box::pin(async move {
            if available {
                Ok(())
            } else {
                Err(MatrixFailure::new(
                    MatrixOperation::RevokeAgentDeviceSession,
                    MatrixFailureKind::DependencyUnavailable,
                ))
            }
        })
    }
}

#[derive(Default)]
struct MemoryNonces(Mutex<HashSet<(DeviceId, SecretDigest)>>);

impl DeviceProofNonceStore for MemoryNonces {
    fn consume<'a>(
        &'a self,
        device_id: DeviceId,
        nonce_digest: &'a SecretDigest,
        _consumed_at: UtcMillis,
        _expires_at: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<bool>> {
        Box::pin(async move {
            Ok(self
                .0
                .lock()
                .expect("测试 nonce 锁不得中毒")
                .insert((device_id, *nonce_digest)))
        })
    }
}

struct ToggleProofVerifier(AtomicBool);

impl DeviceProofVerifier for ToggleProofVerifier {
    fn verify(
        &self,
        _public_key: &DevicePublicSigningKey,
        _signed_message: &[u8],
        _signature: &DeviceSignature,
    ) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Default)]
struct SequentialSecrets(AtomicUsize);

impl SecretFactory for SequentialSecrets {
    fn generate(&self) -> Result<SecretValue, SecretGenerationFailure> {
        let sequence = self.0.fetch_add(1, Ordering::SeqCst);
        SecretValue::new(format!("device-secret-{sequence:08}"))
            .map_err(|_| SecretGenerationFailure::EntropyUnavailable)
    }

    fn digest(&self, value: &str) -> SecretDigest {
        let mut digest = [0_u8; 32];
        for (index, byte) in value.bytes().enumerate() {
            let slot = index % digest.len();
            digest[slot] = digest[slot]
                .wrapping_mul(31)
                .wrapping_add(byte)
                .wrapping_add(u8::try_from(index % 251).expect("索引可转换"));
        }
        SecretDigest::from_array(digest)
    }
}

/// 可读的确定性派生：同一旧令牌、尝试号和盐总得到同一对令牌。
#[derive(Default)]
struct TestRefreshTokens(AtomicU8);

impl DeviceRefreshTokenDerivation for TestRefreshTokens {
    fn replay_salt(&self) -> Result<DeviceRefreshReplaySalt, SecretGenerationFailure> {
        let sequence = self.0.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        Ok(DeviceRefreshReplaySalt::from_array([sequence; 32]))
    }

    fn derive(
        &self,
        refresh_token: &SecretValue,
        replay: &DeviceRefreshReplay,
    ) -> Result<DerivedDeviceTokens, SecretGenerationFailure> {
        let seed = format!(
            "{}:{}:{}",
            refresh_token.expose(),
            replay.attempt_id,
            replay.salt.as_bytes()[0]
        );
        let token = |purpose: &str| {
            SecretValue::new(format!("{purpose}:{seed}"))
                .map_err(|_| SecretGenerationFailure::EntropyUnavailable)
        };
        Ok(DerivedDeviceTokens {
            access_token: token("access")?,
            refresh_token: token("refresh")?,
        })
    }
}

struct StaticClock;

impl Clock for StaticClock {
    fn now(&self) -> UtcMillis {
        time(NOW)
    }
}

/// 测试里手动往前拨的时钟，用来走过几十天、几百天。
struct SteppingClock(AtomicI64);

impl SteppingClock {
    fn set(&self, value: i64) {
        self.0.store(value, Ordering::SeqCst);
    }
}

impl Clock for SteppingClock {
    fn now(&self) -> UtcMillis {
        time(self.0.load(Ordering::SeqCst))
    }
}

struct TestIdentifiers;

impl IdentifierFactory for TestIdentifiers {
    fn principal_id(&self) -> PrincipalId {
        PrincipalId::from_uuid(Uuid::now_v7())
    }

    fn login_attempt_id(&self) -> LoginAttemptId {
        LoginAttemptId::from_uuid(Uuid::now_v7())
    }

    fn web_session_id(&self) -> WebSessionId {
        WebSessionId::from_uuid(Uuid::now_v7())
    }

    fn device_id(&self) -> DeviceId {
        DeviceId::from_uuid(Uuid::now_v7())
    }

    fn device_token_family_id(&self) -> DeviceTokenFamilyId {
        DeviceTokenFamilyId::from_uuid(Uuid::now_v7())
    }

    fn device_access_token_id(&self) -> DeviceAccessTokenId {
        DeviceAccessTokenId::from_uuid(Uuid::now_v7())
    }

    fn device_refresh_token_id(&self) -> DeviceRefreshTokenId {
        DeviceRefreshTokenId::from_uuid(Uuid::now_v7())
    }

    fn agent_id(&self) -> AgentId {
        AgentId::from_uuid(Uuid::now_v7())
    }

    fn agent_card_snapshot_id(&self) -> AgentCardSnapshotId {
        AgentCardSnapshotId::from_uuid(Uuid::now_v7())
    }

    fn adapter_binding_id(&self) -> AdapterBindingId {
        AdapterBindingId::from_uuid(Uuid::now_v7())
    }

    fn agent_instance_id(&self) -> AgentInstanceId {
        AgentInstanceId::from_uuid(Uuid::now_v7())
    }

    fn room_catalog_id(&self) -> RoomCatalogId {
        RoomCatalogId::from_uuid(Uuid::now_v7())
    }

    fn room_instance_id(&self) -> RoomInstanceId {
        RoomInstanceId::from_uuid(Uuid::now_v7())
    }

    fn room_reservation_id(&self) -> RoomReservationId {
        RoomReservationId::from_uuid(Uuid::now_v7())
    }

    fn content_id(&self) -> ContentId {
        ContentId::from_uuid(Uuid::now_v7())
    }

    fn handoff_id(&self) -> HandoffId {
        HandoffId::from_uuid(Uuid::now_v7())
    }

    fn automation_grant_id(&self) -> AutomationGrantId {
        AutomationGrantId::from_uuid(Uuid::now_v7())
    }
}

#[tokio::test]
async fn 设备请求证明只能消费一次() {
    let (service, _, secrets, _, _) = service(true);
    let credentials = service
        .register_device(registration(&secrets))
        .await
        .expect("设备注册成功");
    let proof = proof(
        credentials.device.device_id,
        "GET",
        "/v1/devices",
        "nonce-0000000001",
    );

    service
        .authenticate_device(AuthenticateDeviceRequest {
            access_token: &credentials.access_token,
            proof: &proof,
        })
        .await
        .expect("首次证明有效");
    let replay = service
        .authenticate_device(AuthenticateDeviceRequest {
            access_token: &credentials.access_token,
            proof: &proof,
        })
        .await
        .expect_err("重复证明必须失败");

    assert_eq!(replay.kind(), DeviceAuthorizationFailureKind::ProofReplay);
}

#[tokio::test]
async fn 撤销设备后宿主_agent_创建请求不能通过设备认证() {
    let (service, _, secrets, _, _) = service(true);
    let credentials = service
        .register_device(registration(&secrets))
        .await
        .expect("设备注册成功");
    service
        .revoke_device(
            credentials.device.account.principal.id(),
            credentials.device.device_id,
        )
        .await
        .expect("设备可撤销");
    let proof = DeviceRequestProof::new(
        DeviceRequestProofPayload::new(
            credentials.device.device_id,
            time(NOW),
            SecretValue::new("host-agent-nonce-0123456789").expect("nonce 有效"),
            "PUT".to_owned(),
            format!("/devices/current/host-agents/{}", Uuid::now_v7()),
            secrets.digest(r#"{"displayName":"Agent A"}"#),
        )
        .expect("宿主 Agent 请求证明载荷有效"),
        DeviceSignature::new(vec![5; 64]).expect("签名长度有效"),
    );
    let failure = service
        .authenticate_device(AuthenticateDeviceRequest {
            access_token: &credentials.access_token,
            proof: &proof,
        })
        .await
        .expect_err("撤销设备不能获得创建宿主 Agent 所需的认证身份");
    assert_eq!(failure.kind(), DeviceAuthorizationFailureKind::InvalidToken);
}

#[tokio::test]
async fn 旧刷新令牌重用会原子撤销设备和整个_token_族() {
    let (service, store, secrets, _, _) = service(true);
    let credentials = service
        .register_device(registration(&secrets))
        .await
        .expect("设备注册成功");
    let proof = proof(
        credentials.device.device_id,
        "POST",
        "/v1/device-sessions/refresh",
        "nonce-0000000002",
    );

    service
        .refresh_device_session(RefreshDeviceSession {
            refresh_token: &credentials.refresh_token,
            proof: &proof,
            attempt_id: None,
        })
        .await
        .expect("首次轮换成功");
    let reuse = service
        .refresh_device_session(RefreshDeviceSession {
            refresh_token: &credentials.refresh_token,
            proof: &proof,
            attempt_id: None,
        })
        .await
        .expect_err("旧刷新令牌不能再次使用");

    assert_eq!(
        reuse.kind(),
        DeviceAuthorizationFailureKind::RefreshTokenReuse
    );
    assert_reuse(reuse, 1, RefreshReuseAttempt::Missing, false);
    assert!(
        reuse
            .reuse()
            .is_some_and(|evidence| evidence.attempt_age_millis.is_none())
    );
    assert_device_compromised(&store);
}

#[tokio::test]
async fn 同一刷新尝试重试时返回同一对新令牌且不触发重用检测() {
    let (service, store, secrets, _, _) = service(true);
    let credentials = service
        .register_device(registration(&secrets))
        .await
        .expect("设备注册成功");
    let attempt = attempt_id();

    let first = refresh(
        &service,
        credentials.device.device_id,
        &credentials.refresh_token,
        Some(attempt),
    )
    .await
    .expect("首次轮换成功");
    let retried = refresh(
        &service,
        credentials.device.device_id,
        &credentials.refresh_token,
        Some(attempt),
    )
    .await
    .expect("结果未知后重试同一尝试应得到同一结果");

    assert_eq!(retried, first);
    assert_ne!(first.refresh_token, credentials.refresh_token);
    assert_eq!(first.device.device_id, credentials.device.device_id);
    {
        let state = store.state.lock().expect("测试设备仓储锁不得中毒");
        let session = state.session.as_ref().expect("会话存在");
        assert_eq!(session.device.trust_state(), DeviceTrustState::Verified);
        assert!(session.family.allows_rotation(time(NOW)));
    }
    let next = refresh(
        &service,
        credentials.device.device_id,
        &first.refresh_token,
        Some(attempt_id()),
    )
    .await
    .expect("重放得到的刷新令牌仍是当前令牌，可以继续轮换");
    assert_ne!(next.refresh_token, first.refresh_token);
}

#[tokio::test]
async fn 换一个尝试号使用已轮换的刷新令牌仍按重用撤销设备() {
    let (service, store, secrets, _, _) = service(true);
    let credentials = service
        .register_device(registration(&secrets))
        .await
        .expect("设备注册成功");
    refresh(
        &service,
        credentials.device.device_id,
        &credentials.refresh_token,
        Some(attempt_id()),
    )
    .await
    .expect("首次轮换成功");

    let reuse = refresh(
        &service,
        credentials.device.device_id,
        &credentials.refresh_token,
        Some(attempt_id()),
    )
    .await
    .expect_err("不同尝试号不是同一次刷新的重试");

    assert_eq!(
        reuse.kind(),
        DeviceAuthorizationFailureKind::RefreshTokenReuse
    );
    // 尝试号对得上就能重放：日志里要看得出客户端只差尝试号（agent-room-ops#180）。
    assert_reuse(reuse, 1, RefreshReuseAttempt::Different, true);
    assert_device_compromised(&store);
}

#[tokio::test]
async fn 新令牌已被下一次轮换消费后重放旧尝试按重用处理() {
    let (service, store, secrets, _, _) = service(true);
    let credentials = service
        .register_device(registration(&secrets))
        .await
        .expect("设备注册成功");
    let attempt = attempt_id();
    let first = refresh(
        &service,
        credentials.device.device_id,
        &credentials.refresh_token,
        Some(attempt),
    )
    .await
    .expect("首次轮换成功");
    refresh(
        &service,
        credentials.device.device_id,
        &first.refresh_token,
        Some(attempt_id()),
    )
    .await
    .expect("客户端已拿到新令牌并继续轮换");

    let reuse = refresh(
        &service,
        credentials.device.device_id,
        &credentials.refresh_token,
        Some(attempt),
    )
    .await
    .expect_err("客户端早已前进，旧尝试不应再被重放");

    assert_eq!(
        reuse.kind(),
        DeviceAuthorizationFailureKind::RefreshTokenReuse
    );
    assert_reuse(reuse, 2, RefreshReuseAttempt::Same, false);
    assert_device_compromised(&store);
}

#[tokio::test]
async fn 旧客户端的轮换不能被带尝试号的请求重放() {
    let (service, store, secrets, _, _) = service(true);
    let credentials = service
        .register_device(registration(&secrets))
        .await
        .expect("设备注册成功");
    refresh(
        &service,
        credentials.device.device_id,
        &credentials.refresh_token,
        None,
    )
    .await
    .expect("旧客户端的轮换成功");

    let reuse = refresh(
        &service,
        credentials.device.device_id,
        &credentials.refresh_token,
        Some(attempt_id()),
    )
    .await
    .expect_err("没有尝试号的轮换无法证明是同一次刷新");

    assert_eq!(
        reuse.kind(),
        DeviceAuthorizationFailureKind::RefreshTokenReuse
    );
    assert_reuse(reuse, 1, RefreshReuseAttempt::Unrecorded, false);
    assert_device_compromised(&store);
}

/// `InvalidProof` 有四处来源，日志里要分得出是哪一处（agent-room-ops#115）：前两种是那台电脑的钟，
/// 签名对不上才可能是钥匙换了。
#[tokio::test]
async fn 刷新的证明没通过时记下是哪一处() {
    let (service, _, secrets, verifier, _) = service(true);
    let credentials = service
        .register_device(registration(&secrets))
        .await
        .expect("设备注册成功");
    let device_id = credentials.device.device_id;
    let token = &credentials.refresh_token;
    let step = |failure: DeviceAuthorizationFailure| (failure.kind(), failure.step());

    for (issued_at, expected) in [
        (NOW + 30_001, "issued_in_future"),
        (NOW - 90_001, "too_old"),
    ] {
        let failure = refresh_at(&service, device_id, token, None, time(issued_at))
            .await
            .expect_err("签发时间超出范围的证明不认");
        assert_eq!(
            step(failure),
            (DeviceAuthorizationFailureKind::InvalidProof, Some(expected))
        );
    }

    let other = DeviceId::from_uuid(Uuid::now_v7());
    let failure = refresh(&service, other, token, None)
        .await
        .expect_err("别的设备号的证明不认");
    assert_eq!(
        step(failure),
        (DeviceAuthorizationFailureKind::InvalidProof, Some("device"))
    );

    verifier.0.store(false, Ordering::SeqCst);
    let failure = refresh(&service, device_id, token, None)
        .await
        .expect_err("签名对不上的证明不认");
    assert_eq!(
        step(failure),
        (
            DeviceAuthorizationFailureKind::InvalidProof,
            Some("signature")
        )
    );
}

async fn refresh(
    service: &DeviceAuthorizationService,
    device_id: DeviceId,
    refresh_token: &SecretValue,
    attempt_id: Option<DeviceRefreshAttemptId>,
) -> Result<DeviceCredentials, DeviceAuthorizationFailure> {
    refresh_at(service, device_id, refresh_token, attempt_id, time(NOW)).await
}

async fn refresh_at(
    service: &DeviceAuthorizationService,
    device_id: DeviceId,
    refresh_token: &SecretValue,
    attempt_id: Option<DeviceRefreshAttemptId>,
    issued_at: UtcMillis,
) -> Result<DeviceCredentials, DeviceAuthorizationFailure> {
    let proof = proof_at(
        device_id,
        "POST",
        "/auth/devices/refresh",
        "nonce-0000000003",
        issued_at,
    );
    service
        .refresh_device_session(RefreshDeviceSession {
            refresh_token,
            proof: &proof,
            attempt_id,
        })
        .await
}

fn attempt_id() -> DeviceRefreshAttemptId {
    DeviceRefreshAttemptId::from_uuid(Uuid::now_v7())
}

fn assert_reuse(
    failure: DeviceAuthorizationFailure,
    generations_behind: i64,
    attempt: RefreshReuseAttempt,
    replayable: bool,
) {
    let evidence = failure.reuse().expect("判成重用时带着那一组令牌的样子");
    assert_eq!(
        (
            evidence.generations_behind,
            evidence.attempt,
            evidence.replayable
        ),
        (generations_behind, attempt, replayable)
    );
}

fn assert_device_compromised(store: &MemoryDeviceStore) {
    let state = store.state.lock().expect("测试设备仓储锁不得中毒");
    let session = state.session.as_ref().expect("会话仍保留审计状态");
    assert_eq!(session.device.trust_state(), DeviceTrustState::Revoked);
    assert!(!session.family.allows_rotation(time(NOW)));
}

#[tokio::test]
async fn 一直在用的设备授权每换一次令牌就续三十天但最长一年() {
    let clock = Arc::new(SteppingClock(AtomicI64::new(NOW)));
    let (service, store, secrets, _, _) = service_with_clock(true, clock.clone());
    let credentials = service
        .register_device(registration(&secrets))
        .await
        .expect("设备注册成功");
    assert_eq!(credentials.refresh_token_expires_at, time(NOW + 30 * DAY));

    let device_id = credentials.device.device_id;
    let mut refresh_token = credentials.refresh_token;
    for day in (20..=360).step_by(20) {
        clock.set(NOW + day * DAY);
        let renewed = refresh_at(
            &service,
            device_id,
            &refresh_token,
            Some(attempt_id()),
            time(NOW + day * DAY),
        )
        .await
        .expect("一直在用就一直能续");
        assert_eq!(
            renewed.refresh_token_expires_at,
            time(NOW + (day + 30).min(365) * DAY),
            "第 {day} 天换令牌后的到期时间"
        );
        refresh_token = renewed.refresh_token;
    }
    {
        let state = store.state.lock().expect("测试设备仓储锁不得中毒");
        let family = &state.session.as_ref().expect("会话存在").family;
        assert_eq!(family.expires_at(), time(NOW + 365 * DAY));
    }

    clock.set(NOW + 365 * DAY);
    let capped = refresh_at(
        &service,
        device_id,
        &refresh_token,
        Some(attempt_id()),
        time(NOW + 365 * DAY),
    )
    .await
    .expect_err("从批准设备码起满一年，不管用得多勤都要重新批准");
    assert_eq!(capped.kind(), DeviceAuthorizationFailureKind::InvalidToken);
}

#[tokio::test]
async fn 连续三十天没换过令牌的设备授权过期() {
    let clock = Arc::new(SteppingClock(AtomicI64::new(NOW)));
    let (service, _, secrets, _, _) = service_with_clock(true, clock.clone());
    let credentials = service
        .register_device(registration(&secrets))
        .await
        .expect("设备注册成功");

    clock.set(NOW + 30 * DAY);
    let expired = refresh_at(
        &service,
        credentials.device.device_id,
        &credentials.refresh_token,
        Some(attempt_id()),
        time(NOW + 30 * DAY),
    )
    .await
    .expect_err("连续三十天没用就过期");
    assert_eq!(expired.kind(), DeviceAuthorizationFailureKind::InvalidToken);
}

#[tokio::test]
async fn 新设备授权不要求浏览器重新登录() {
    for authenticated_at in [Some(time(NOW - 24 * 60 * 60 * 1_000)), None] {
        let (service, store, secrets, _, _) = service(true);
        service
            .register_device(registration_with_times(
                &secrets,
                time(NOW),
                authenticated_at,
            ))
            .await
            .expect("刚批准的新设备授权不能因浏览器登录较早或没有 auth_time 而被拒绝");
        assert!(store.state.lock().expect("仓储锁可用").session.is_some());
    }
}

#[tokio::test]
async fn 过旧或未来签发的设备断言不会写入设备() {
    for issued_at in [NOW - 630_001, NOW + 30_001] {
        let (service, store, secrets, _, _) = service(true);
        let failure = service
            .register_device(registration_with_times(
                &secrets,
                time(issued_at),
                Some(time(NOW)),
            ))
            .await
            .expect_err("刚登录不能使过旧或未来签发的断言变得有效");
        assert_eq!(
            failure.kind(),
            DeviceAuthorizationFailureKind::InvalidAuthorization
        );
        assert!(store.state.lock().expect("仓储锁可用").session.is_none());
    }
}

#[tokio::test]
async fn 设备断言签发时间遵守既定时钟偏差边界() {
    for issued_at in [NOW - 630_000, NOW + 30_000] {
        let (service, _, secrets, _, _) = service(true);
        service
            .register_device(registration_with_times(&secrets, time(issued_at), None))
            .await
            .expect("边界内的签发时间有效");
    }
}

#[tokio::test]
async fn 公钥持有证明失败时不会写入设备() {
    let (service, store, secrets, _, _) = service(false);
    let failure = service
        .register_device(registration(&secrets))
        .await
        .expect_err("无效签名必须失败");

    assert_eq!(failure.kind(), DeviceAuthorizationFailureKind::InvalidProof);
    assert_eq!(failure.step(), Some("signature"));
    assert!(
        store
            .state
            .lock()
            .expect("测试设备仓储锁不得中毒")
            .session
            .is_none()
    );
}

#[tokio::test]
async fn 设备撤销先关闭本地边界并在重复请求时收敛_matrix_清理() {
    let (service, store, secrets, _, matrix) = service(true);
    let credentials = service
        .register_device(registration(&secrets))
        .await
        .expect("设备注册成功");
    let instance_id = AgentInstanceId::from_uuid(Uuid::now_v7());
    store
        .state
        .lock()
        .expect("测试设备仓储锁不得中毒")
        .pending_matrix_devices
        .push(PendingAgentMatrixDeviceRevocation {
            instance_id,
            matrix_user_id: "@_agent_0198b60177a17bb883eba8fe68c97e42:matrix.example.test"
                .to_owned(),
            matrix_device_id: "AR_0198b60177a17bb883eba8fe68c97e43".to_owned(),
        });
    matrix.available.store(false, Ordering::SeqCst);

    let first = service
        .revoke_device(
            credentials.device.account.principal.id(),
            credentials.device.device_id,
        )
        .await
        .expect("本地撤销不得被远端故障回滚");
    assert_eq!(
        first.matrix_cleanup,
        DeviceMatrixCleanup::Pending {
            agent_instance_count: 1
        }
    );
    assert_eq!(
        store
            .state
            .lock()
            .expect("测试设备仓储锁不得中毒")
            .session
            .as_ref()
            .expect("审计状态保留")
            .device
            .trust_state(),
        DeviceTrustState::Revoked
    );

    matrix.available.store(true, Ordering::SeqCst);
    let repeated = service
        .revoke_device(
            credentials.device.account.principal.id(),
            credentials.device.device_id,
        )
        .await
        .expect("重复撤销应继续远端清理");
    assert_eq!(repeated.matrix_cleanup, DeviceMatrixCleanup::Complete);
    assert_eq!(matrix.calls.load(Ordering::SeqCst), 2);
    assert!(
        store
            .state
            .lock()
            .expect("测试设备仓储锁不得中毒")
            .pending_matrix_devices
            .is_empty()
    );
}

type TestService = (
    DeviceAuthorizationService,
    Arc<MemoryDeviceStore>,
    Arc<SequentialSecrets>,
    Arc<ToggleProofVerifier>,
    Arc<ToggleMatrixRevoker>,
);

fn service(valid_proof: bool) -> TestService {
    service_with_clock(valid_proof, Arc::new(StaticClock))
}

fn service_with_clock(valid_proof: bool, clock: Arc<dyn Clock>) -> TestService {
    let store = Arc::new(MemoryDeviceStore::default());
    let secrets = Arc::new(SequentialSecrets::default());
    let proof_verifier = Arc::new(ToggleProofVerifier(AtomicBool::new(valid_proof)));
    let matrix = Arc::new(ToggleMatrixRevoker {
        available: AtomicBool::new(true),
        calls: AtomicUsize::new(0),
    });
    let service = DeviceAuthorizationService::new(
        DeviceAuthorizationDependencies {
            registrations: store.clone(),
            sessions: store.clone(),
            proof_nonces: Arc::new(MemoryNonces::default()),
            proof_verifier: proof_verifier.clone(),
            devices: store.clone(),
            revocations: store.clone(),
            matrix_cleanup: store.clone(),
            matrix: matrix.clone(),
            secrets: secrets.clone(),
            refresh_tokens: Arc::new(TestRefreshTokens::default()),
            identifiers: Arc::new(TestIdentifiers),
            clock,
        },
        DeviceAuthorizationPolicy::new(
            duration(5 * 60 * 1_000),
            SlidingLifetime::new(
                duration(30 * 24 * 60 * 60 * 1_000),
                duration(365 * 24 * 60 * 60 * 1_000),
            )
            .expect("寿命有效"),
            duration(60_000),
            duration(30_000),
            duration(10 * 60 * 1_000),
            "matrix.example.test",
        )
        .expect("设备策略有效"),
    );
    (service, store, secrets, proof_verifier, matrix)
}

fn registration(secrets: &SequentialSecrets) -> RegisterDevice {
    registration_with_times(secrets, time(NOW), Some(time(NOW)))
}

fn registration_with_times(
    secrets: &SequentialSecrets,
    issued_at: UtcMillis,
    authenticated_at: Option<UtcMillis>,
) -> RegisterDevice {
    let identity = VerifiedOidcIdentity::new(
        "https://issuer.example",
        "stable-subject",
        None,
        None,
        authenticated_at,
    )
    .expect("身份有效");
    RegisterDevice {
        authorization: VerifiedDeviceAuthorization::new(
            VerifiedOidcDeviceAssertion::new(identity, issued_at),
            secrets.digest("short-lived-oidc-token"),
        ),
        label: "开发工作站".to_owned(),
        platform: DevicePlatform::Windows,
        public_signing_key: DevicePublicSigningKey::new(vec![3; 32]).expect("公钥有效"),
        possession_signature: DeviceSignature::new(vec![4; 64]).expect("签名长度有效"),
        profile_import: ProfileImportConsent::default(),
    }
}

fn proof(device_id: DeviceId, method: &str, target: &str, nonce: &str) -> DeviceRequestProof {
    proof_at(device_id, method, target, nonce, time(NOW))
}

fn proof_at(
    device_id: DeviceId,
    method: &str,
    target: &str,
    nonce: &str,
    issued_at: UtcMillis,
) -> DeviceRequestProof {
    let payload = DeviceRequestProofPayload::new(
        device_id,
        issued_at,
        SecretValue::new(nonce).expect("nonce 有效"),
        method.to_owned(),
        target.to_owned(),
        SecretDigest::from_array([0; 32]),
    )
    .expect("证明载荷有效");
    DeviceRequestProof::new(
        payload,
        DeviceSignature::new(vec![5; 64]).expect("签名长度有效"),
    )
}

fn duration(value: u64) -> DurationMillis {
    DurationMillis::new(value).expect("测试时长有效")
}

fn time(value: i64) -> UtcMillis {
    UtcMillis::new(value).expect("测试时间有效")
}
