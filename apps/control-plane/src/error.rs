use std::collections::BTreeMap;

use agent_room_application::{
    account_encryption::AccountEncryptionFailure,
    account_lifecycle::{AccountLifecycleFailure, AccountLifecycleFailureKind},
    agent_cards::{AgentCardManagementFailure, AgentCardManagementFailureKind},
    agent_instance_management::{
        AgentInstanceManagementFailure, AgentInstanceManagementFailureKind,
    },
    agent_instance_verification::{
        AgentInstanceVerificationFailure, AgentInstanceVerificationFailureKind,
    },
    agent_lobbies::{AgentLobbyEntryFailure, AgentLobbyEntryFailureKind},
    agents::{AgentManagementFailure, AgentManagementFailureKind},
    authentication::{AuthenticationFailure, AuthenticationFailureKind},
    automation::{AutomationFailure, AutomationFailureKind},
    content::{
        BeginContentUploadFailure, BindContentEventFailure, CompleteContentUploadFailure,
        IssueContentReadTicketFailure, OpenContentFailure, RedactContentFailure,
    },
    desktop_matrix_sessions::DesktopMatrixSessionFailure,
    devices::{DeviceAuthorizationFailure, DeviceAuthorizationFailureKind},
    direct_sessions::{DirectSessionFailure, DirectSessionFailureKind},
    handoffs::{
        HandoffAccessFailure, HandoffAccessFailureKind, TargetedHandoffFailure,
        TargetedHandoffFailureKind,
    },
    moderation::{ModerationFailure, ModerationFailureKind},
    network_agents::{NetworkAgentFailure, NetworkAgentFailureKind},
    persistence::{RepositoryError, RepositoryErrorKind},
    ports::{
        ContentAuthorizationFailure, ContentAuthorizationFailureKind, ContentScanFailureKind,
        ContentTicketFailure, ContentTicketFailureKind, ObjectStoreFailureKind,
    },
    private_rooms::{
        AgentAccessFailure, AgentAccessFailureKind, PrivateRoomFailure, PrivateRoomFailureKind,
        SubRoomRefusal,
    },
    sign_out_elsewhere::SignOutElsewhereFailure,
};
use agent_room_domain::content::ContentLifecycleState;
use agent_room_protocol_conformance::generated::{ErrorCategory, ErrorEnvelope};
use axum::{
    Json,
    extract::Extension,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};

use crate::{correlation::CorrelationId, telemetry_metrics::CapacityRefusal};

pub(crate) struct ApiError {
    status: StatusCode,
    envelope: ErrorEnvelope,
}

impl ApiError {
    pub(crate) fn code(&self) -> &str {
        &self.envelope.code
    }

    pub(crate) fn correlation_id(&self) -> &str {
        &self.envelope.correlation_id
    }

    pub(crate) fn message(&self) -> &str {
        &self.envelope.message
    }

    /// 与 HTTP 响应体相同的错误信封，给不走 HTTP 状态码的调用方（远程 MCP）用。
    pub(crate) fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(&self.envelope).unwrap_or(serde_json::Value::Null)
    }

    pub(crate) fn new(
        status: StatusCode,
        code: &str,
        category: ErrorCategory,
        message: &str,
        correlation_id: CorrelationId,
    ) -> Self {
        Self {
            status,
            envelope: ErrorEnvelope {
                category,
                code: code.to_owned(),
                correlation_id: correlation_id.as_uuid().to_string(),
                details: BTreeMap::new(),
                message: message.to_owned(),
                retryable: false,
                retry_after_seconds: None,
                extensions: BTreeMap::new(),
            },
        }
    }

    pub(crate) fn invalid_request(code: &str, correlation_id: CorrelationId) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            code,
            ErrorCategory::Validation,
            "请求无法通过安全校验。",
            correlation_id,
        )
    }

    /// 上传正文时请求体没读完连接就断了（对方走了，或者中间的代理掐断了）。不是服务器的毛病，
    /// 只记一条 INFO、回 400：真正的存储失败照旧回 503、记 WARN，生产错误汇总靠它把两者分开。
    pub(crate) fn content_upload_interrupted(correlation_id: CorrelationId) -> Self {
        tracing::info!(
            correlation.id = %correlation_id.as_uuid(),
            "上传正文时连接中途断开，这次没有存下"
        );
        Self::new(
            StatusCode::BAD_REQUEST,
            "content.upload.interrupted",
            ErrorCategory::Validation,
            "上传途中连接断开，正文没有存下，请重新上传。",
            correlation_id,
        )
    }

    pub(crate) fn account(failure: AccountLifecycleFailure, correlation_id: CorrelationId) -> Self {
        let (status, code, category, message) = match failure.kind() {
            AccountLifecycleFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "account.invalid_request",
                ErrorCategory::Validation,
                "账户生命周期请求无效。",
            ),
            AccountLifecycleFailureKind::Forbidden => (
                StatusCode::FORBIDDEN,
                "account.forbidden",
                ErrorCategory::Authorization,
                "当前会话无权执行该账户操作。",
            ),
            AccountLifecycleFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "account.not_found",
                ErrorCategory::Validation,
                "账户导出或删除回执不存在。",
            ),
            AccountLifecycleFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "account.conflict",
                ErrorCategory::Conflict,
                "账户删除已开始；请使用首次返回的删除回执查询进度。",
            ),
            AccountLifecycleFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "account.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "账户生命周期依赖暂时不可用。",
            ),
            AccountLifecycleFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "account.internal",
                ErrorCategory::Transient,
                "账户生命周期服务发生内部错误。",
            ),
        };
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            operation = failure.operation(),
            failure = ?failure.kind(),
            "账户生命周期请求失败"
        );
        Self::new(status, code, category, message, correlation_id)
    }

    pub(crate) fn automation(failure: AutomationFailure, correlation_id: CorrelationId) -> Self {
        let (status, code, category, message) = match failure.kind() {
            AutomationFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "automation.invalid_request",
                ErrorCategory::Validation,
                "自动发言授权请求无效。",
            ),
            AutomationFailureKind::Forbidden => (
                StatusCode::FORBIDDEN,
                "automation.forbidden",
                ErrorCategory::Authorization,
                "当前主体无权执行该自动发言授权操作。",
            ),
            AutomationFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "automation.not_found",
                ErrorCategory::Validation,
                "自动发言授权不存在。",
            ),
            AutomationFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "automation.conflict",
                ErrorCategory::Conflict,
                "自动发言授权状态已经变化，请刷新后重试。",
            ),
            AutomationFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "automation.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "自动发言授权依赖暂时不可用，发送已拒绝。",
            ),
            AutomationFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "automation.internal",
                ErrorCategory::Transient,
                "自动发言授权服务发生内部错误。",
            ),
        };
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            operation = failure.operation(),
            failure = ?failure.kind(),
            step = failure.step(),
            "自动发言授权请求失败"
        );
        Self::new(status, code, category, message, correlation_id)
    }

    pub(crate) fn moderation(failure: ModerationFailure, correlation_id: CorrelationId) -> Self {
        let mapping = match failure.kind() {
            ModerationFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "moderation.invalid_request",
                ErrorCategory::Validation,
                "治理请求无效。",
            ),
            ModerationFailureKind::Forbidden => (
                StatusCode::FORBIDDEN,
                "moderation.forbidden",
                ErrorCategory::Authorization,
                "当前主体无权执行该治理操作。",
            ),
            // 和成员一节回的是同一个码：网页只认一种“只有房主能做”。
            ModerationFailureKind::OwnerOnly => (
                StatusCode::FORBIDDEN,
                "private_room.owner_only",
                ErrorCategory::Authorization,
                "只有房主能设、撤管理员，也只有房主能动管理员。",
            ),
            ModerationFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "moderation.not_found",
                ErrorCategory::Validation,
                "治理资源不存在。",
            ),
            ModerationFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "moderation.conflict",
                ErrorCategory::Conflict,
                "治理状态已经变化，请刷新后重试。",
            ),
            ModerationFailureKind::RateLimited => {
                let error = Self::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "moderation.rate_limited",
                    ErrorCategory::Transient,
                    "举报过于频繁，请稍后重试。",
                    correlation_id,
                )
                .retry_after_seconds(seconds_until(
                    failure.retry_at().expect("限速失败必须携带重试时间"),
                ));
                log_moderation_failure(failure, correlation_id);
                return error;
            }
            ModerationFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "moderation.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "治理依赖暂时不可用，动作未被伪装为成功。",
            ),
            ModerationFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "moderation.internal",
                ErrorCategory::Transient,
                "治理服务发生内部错误。",
            ),
        };
        log_moderation_failure(failure, correlation_id);
        from_mapping(mapping, correlation_id)
    }

    /// 在 `details` 里补一项，给调用方（多半是模型）指出是哪一项出了问题。
    pub(crate) fn with_detail(mut self, key: &str, value: serde_json::Value) -> Self {
        self.envelope.details.insert(key.to_owned(), value);
        self
    }

    pub(crate) fn retry_after_seconds(mut self, seconds: u64) -> Self {
        self.envelope.retryable = true;
        self.envelope.retry_after_seconds = Some(seconds);
        self
    }

    pub(crate) fn authentication(
        failure: AuthenticationFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let (status, code, category, message) = match failure.kind() {
            AuthenticationFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "authentication.invalid_request",
                ErrorCategory::Validation,
                "认证请求无效。",
            ),
            AuthenticationFailureKind::InvalidLoginState => (
                StatusCode::BAD_REQUEST,
                "authentication.invalid_login_state",
                ErrorCategory::Validation,
                "登录状态已失效，请重新开始登录。",
            ),
            AuthenticationFailureKind::ProviderRejected => (
                StatusCode::UNAUTHORIZED,
                "authentication.provider_rejected",
                ErrorCategory::Authentication,
                "身份提供方拒绝了登录。",
            ),
            AuthenticationFailureKind::InvalidIdentityToken => (
                StatusCode::UNAUTHORIZED,
                "authentication.invalid_identity_token",
                ErrorCategory::Authentication,
                "身份声明无法验证。",
            ),
            AuthenticationFailureKind::InvalidSession => (
                StatusCode::UNAUTHORIZED,
                "authentication.invalid_session",
                ErrorCategory::Authentication,
                "会话无效或已过期。",
            ),
            AuthenticationFailureKind::PrincipalSuspended => (
                StatusCode::FORBIDDEN,
                "authentication.principal_suspended",
                ErrorCategory::Authorization,
                "该主体已暂停。",
            ),
            AuthenticationFailureKind::ReauthenticationRequired => (
                StatusCode::UNAUTHORIZED,
                "authentication.reauthentication_required",
                ErrorCategory::Authentication,
                "该操作需要近期重新认证。",
            ),
            AuthenticationFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "authentication.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "认证依赖暂时不可用。",
            ),
            AuthenticationFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "authentication.conflict",
                ErrorCategory::Conflict,
                "认证状态发生冲突，请重试。",
            ),
            AuthenticationFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "authentication.internal",
                ErrorCategory::Transient,
                "认证服务发生内部错误。",
            ),
        };
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            operation = failure.operation(),
            failure = ?failure.kind(),
            "认证请求失败"
        );
        Self::new(status, code, category, message, correlation_id)
    }

    pub(crate) fn device(
        failure: DeviceAuthorizationFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let (status, code, category, message) = match failure.kind() {
            DeviceAuthorizationFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "device.invalid_request",
                ErrorCategory::Validation,
                "设备请求无效。",
            ),
            DeviceAuthorizationFailureKind::InvalidAuthorization => (
                StatusCode::UNAUTHORIZED,
                "device.invalid_authorization",
                ErrorCategory::Authentication,
                "设备授权无效或已过期。",
            ),
            DeviceAuthorizationFailureKind::InvalidToken => (
                StatusCode::UNAUTHORIZED,
                "device.invalid_token",
                ErrorCategory::Authentication,
                "设备凭据无效或已过期。",
            ),
            DeviceAuthorizationFailureKind::InvalidProof => (
                StatusCode::UNAUTHORIZED,
                "device.invalid_proof",
                ErrorCategory::Authentication,
                "设备持有证明无效。",
            ),
            DeviceAuthorizationFailureKind::ProofReplay => (
                StatusCode::UNAUTHORIZED,
                "device.proof_replay",
                ErrorCategory::Authentication,
                "设备请求证明已被使用。",
            ),
            DeviceAuthorizationFailureKind::RefreshTokenReuse => (
                StatusCode::UNAUTHORIZED,
                "device.refresh_token_reuse",
                ErrorCategory::Authentication,
                "检测到刷新凭据重用，设备会话已撤销。",
            ),
            DeviceAuthorizationFailureKind::PrincipalSuspended => (
                StatusCode::FORBIDDEN,
                "device.principal_suspended",
                ErrorCategory::Authorization,
                "该主体已暂停。",
            ),
            DeviceAuthorizationFailureKind::DeviceRevoked => (
                StatusCode::FORBIDDEN,
                "device.revoked",
                ErrorCategory::Authorization,
                "该设备已撤销。",
            ),
            DeviceAuthorizationFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "device.not_found",
                ErrorCategory::Validation,
                "设备不存在。",
            ),
            DeviceAuthorizationFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "device.conflict",
                ErrorCategory::Conflict,
                "设备状态发生冲突，请重新授权。",
            ),
            DeviceAuthorizationFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "device.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "设备认证依赖暂时不可用。",
            ),
            DeviceAuthorizationFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "device.internal",
                ErrorCategory::Transient,
                "设备认证服务发生内部错误。",
            ),
        };
        // 判成刷新令牌重用时多记几项那一组令牌的样子（agent-room-ops#180），不带 ID；
        // 错误汇总只拿 `failure`、`operation` 算指纹，这几项只进样例。
        let reuse = failure.reuse();
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            operation = failure.operation(),
            failure = ?failure.kind(),
            step = failure.step(),
            reuse.behind = reuse.map(|reuse| reuse.generations_behind),
            reuse.attempt = reuse.map(|reuse| reuse.attempt.as_str()),
            reuse.attempt_age_ms = reuse.and_then(|reuse| reuse.attempt_age_millis),
            reuse.consumed_age_ms = reuse.map(|reuse| reuse.consumed_age_millis),
            reuse.replayable = reuse.map(|reuse| reuse.replayable),
            "设备认证请求失败"
        );
        Self::new(status, code, category, message, correlation_id)
    }

    pub(crate) fn agent(failure: AgentManagementFailure, correlation_id: CorrelationId) -> Self {
        let (status, code, category, message) = match failure.kind() {
            AgentManagementFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "agent.invalid_request",
                ErrorCategory::Validation,
                "Agent 请求无效。",
            ),
            AgentManagementFailureKind::Forbidden => (
                StatusCode::FORBIDDEN,
                "agent.forbidden",
                ErrorCategory::Authorization,
                "无权操作该 Agent。",
            ),
            AgentManagementFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "agent.not_found",
                ErrorCategory::Validation,
                "Agent 不存在。",
            ),
            AgentManagementFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "agent.conflict",
                ErrorCategory::Conflict,
                "Agent 状态或幂等请求发生冲突。",
            ),
            AgentManagementFailureKind::DefaultAgent => (
                StatusCode::CONFLICT,
                "agent.default_agent",
                ErrorCategory::Conflict,
                "账户的默认 Agent 不能删除。",
            ),
            AgentManagementFailureKind::SharedOwnership => (
                StatusCode::CONFLICT,
                "agent.shared_ownership",
                ErrorCategory::Conflict,
                "这个 Agent 还有其他所有者，先移除他们再删除。",
            ),
            AgentManagementFailureKind::ActiveInstances => (
                StatusCode::CONFLICT,
                "agent.instances_active",
                ErrorCategory::Conflict,
                "先撤销这个 Agent 的所有连接，再删除它。",
            ),
            AgentManagementFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "agent.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "Agent 身份依赖暂时不可用。",
            ),
            AgentManagementFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "agent.internal",
                ErrorCategory::Transient,
                "Agent 服务发生内部错误。",
            ),
        };
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            operation = failure.operation(),
            failure = ?failure.kind(),
            step = failure.step(),
            "Agent 请求失败"
        );
        Self::new(status, code, category, message, correlation_id)
    }

    pub(crate) fn agent_instance_management(
        failure: AgentInstanceManagementFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let (status, code, category, message) = match failure.kind() {
            AgentInstanceManagementFailureKind::Forbidden => (
                StatusCode::FORBIDDEN,
                "agent_instance.forbidden",
                ErrorCategory::Authorization,
                "无权管理该 Agent 实例。",
            ),
            AgentInstanceManagementFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "agent_instance.not_found",
                ErrorCategory::Validation,
                "Agent 实例不存在。",
            ),
            AgentInstanceManagementFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "agent_instance.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "Agent 实例管理依赖暂时不可用。",
            ),
            AgentInstanceManagementFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "agent_instance.internal",
                ErrorCategory::Transient,
                "Agent 实例管理服务发生内部错误。",
            ),
        };
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            operation = failure.operation(),
            failure = ?failure.kind(),
            "Agent 实例管理请求失败"
        );
        Self::new(status, code, category, message, correlation_id)
    }

    /// 主人把 Agent 带进公共大厅时，大厅正在开新的分片，或者刚选好的分片满了：过一会儿再点。
    pub(crate) fn agent_room_busy(
        retry_at: agent_room_domain::time::UtcMillis,
        correlation_id: CorrelationId,
    ) -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "agent_room.busy",
            ErrorCategory::Transient,
            "房间正在准备，请稍后重试。",
            correlation_id,
        )
        .retry_after_seconds(seconds_until(retry_at))
    }

    pub(crate) fn agent_lobby(
        failure: &AgentLobbyEntryFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let (status, code, category, message) = match failure.kind() {
            AgentLobbyEntryFailureKind::Unauthorized => (
                StatusCode::FORBIDDEN,
                "lobby.unauthorized",
                ErrorCategory::Authorization,
                "当前设备无权让该 Agent 实例进入大厅。",
            ),
            // 仍回 403：已经装着的 Bridge 只看状态码，照旧报“进不了这个房间”。
            AgentLobbyEntryFailureKind::RoomRefused => (
                StatusCode::FORBIDDEN,
                "lobby.room_refused",
                ErrorCategory::Authorization,
                "这个私人房间不接这个 Agent：房间已归档，或者它代表的账号不在房间里、不能发言，它也没凭口令进来过。",
            ),
            // 有门的子房间：Agent 的主人得先申请，或者等管理员把他请进来（2f-1a）。
            AgentLobbyEntryFailureKind::OwnerNotInside => (
                StatusCode::FORBIDDEN,
                "sub_room.owner_not_inside",
                ErrorCategory::Authorization,
                "这间子房间有门，Agent 的主人还不在里面：要主人先申请，或者等管理员把他请进来。",
            ),
            // 有门的子房间：Agent 是凭口令或敲门进的父房间，要管得了这一间的人按名字放它进来（2f-2b-2）。
            AgentLobbyEntryFailureKind::AgentNotAdmitted => (
                StatusCode::FORBIDDEN,
                "sub_room.agent_not_admitted",
                ErrorCategory::Authorization,
                "这间子房间有门：这个 Agent 是凭口令或敲门进的父房间，要管得了这一间的人按名字放它进来。",
            ),
            AgentLobbyEntryFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "lobby.not_found",
                ErrorCategory::Validation,
                "Agent 实例或大厅不存在。",
            ),
            AgentLobbyEntryFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "lobby.conflict",
                ErrorCategory::Conflict,
                "大厅分配状态发生冲突，请重试。",
            ),
            AgentLobbyEntryFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "lobby.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "大厅依赖暂时不可用。",
            ),
            AgentLobbyEntryFailureKind::UnknownCommit => (
                StatusCode::SERVICE_UNAVAILABLE,
                "lobby.unknown_commit",
                ErrorCategory::UnknownCommit,
                "大厅操作提交状态未知，必须先对账。",
            ),
            AgentLobbyEntryFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "lobby.internal",
                ErrorCategory::Transient,
                "大厅服务发生内部错误。",
            ),
        };
        // 房间不接（比如归档以后 Agent 还在重连）是房间此刻的状态，不是毛病，只记 INFO；别的照旧
        // WARN，进生产错误汇总（agent-room-ops#74）。
        if matches!(
            failure.kind(),
            AgentLobbyEntryFailureKind::RoomRefused
                | AgentLobbyEntryFailureKind::OwnerNotInside
                | AgentLobbyEntryFailureKind::AgentNotAdmitted
        ) {
            tracing::info!(
                correlation.id = %correlation_id.as_uuid(),
                failure = ?failure,
                "私人房间不接这个 Agent"
            );
        } else {
            tracing::warn!(
                correlation.id = %correlation_id.as_uuid(),
                failure = ?failure,
                "Agent 大厅入口失败"
            );
        }
        Self::new(status, code, category, message, correlation_id)
    }

    pub(crate) fn private_room(failure: PrivateRoomFailure, correlation_id: CorrelationId) -> Self {
        let (status, code, category, message) = match failure.kind() {
            PrivateRoomFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "private_room.invalid_request",
                ErrorCategory::Validation,
                "私人房间请求无效。",
            ),
            PrivateRoomFailureKind::Forbidden => (
                StatusCode::FORBIDDEN,
                "private_room.forbidden",
                ErrorCategory::Authorization,
                "无权访问或治理该私人房间。",
            ),
            PrivateRoomFailureKind::OwnerOnly => (
                StatusCode::FORBIDDEN,
                "private_room.owner_only",
                ErrorCategory::Authorization,
                "只有房主能设、撤管理员，也只有房主能动管理员。",
            ),
            PrivateRoomFailureKind::ReauthenticationRequired => (
                StatusCode::UNAUTHORIZED,
                "authentication.reauthentication_required",
                ErrorCategory::Authentication,
                "该操作需要近期重新认证。",
            ),
            PrivateRoomFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "private_room.not_found",
                ErrorCategory::Validation,
                "私人房间或目标主体不存在。",
            ),
            PrivateRoomFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "private_room.conflict",
                ErrorCategory::Conflict,
                "私人房间状态已经变化，请刷新后重试。",
            ),
            PrivateRoomFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "private_room.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "私人房间依赖暂时不可用。",
            ),
            PrivateRoomFailureKind::UnknownCommit => (
                StatusCode::SERVICE_UNAVAILABLE,
                "private_room.unknown_commit",
                ErrorCategory::UnknownCommit,
                "私人房间操作提交状态未知，必须先对账。",
            ),
            PrivateRoomFailureKind::PublicRoomLimitReached => (
                StatusCode::CONFLICT,
                "private_room.public_limit_reached",
                ErrorCategory::Conflict,
                "不绑仓库的公开房间每个账户只能有一间，先把另一间改回私密。",
            ),
            PrivateRoomFailureKind::SubRoom(refusal) => sub_room_refusal(refusal),
            PrivateRoomFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "private_room.internal",
                ErrorCategory::Transient,
                "私人房间服务发生内部错误。",
            ),
        };
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            operation = failure.operation(),
            stage = ?failure.stage(),
            failure = ?failure.kind(),
            rejected = failure.rejected().unwrap_or("-"),
            "私人房间请求失败"
        );
        let error = Self::new(status, code, category, message, correlation_id);
        match failure.retry_at() {
            Some(retry_at) => error.retry_after_seconds(seconds_until(retry_at)),
            None => error,
        }
    }

    /// 私人房间的 Agent 口令：错误码统一以 `join_code.` 开头，Agent 会把它原样告诉用户。
    pub(crate) fn agent_access(failure: AgentAccessFailure, correlation_id: CorrelationId) -> Self {
        let (status, code, category, message) = match failure.kind() {
            AgentAccessFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "join_code.invalid",
                ErrorCategory::Validation,
                "口令格式不对：应为 12 个字母或数字，分组的连字符可有可无。",
            ),
            AgentAccessFailureKind::Forbidden => (
                StatusCode::FORBIDDEN,
                "join_code.forbidden",
                ErrorCategory::Authorization,
                "无权管理这个房间的 Agent 口令，或这个 Agent 已被移出、需要房主换一个新口令。",
            ),
            AgentAccessFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "join_code.not_found",
                ErrorCategory::Validation,
                "口令不对或已停用，或房间、Agent 不存在。",
            ),
            AgentAccessFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "join_code.conflict",
                ErrorCategory::Conflict,
                "房间已归档或状态已经变化。",
            ),
            AgentAccessFailureKind::RateLimited => {
                let error = Self::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "join_code.rate_limited",
                    ErrorCategory::Transient,
                    "口令猜错次数太多，请稍后再试。",
                    correlation_id,
                );
                log_agent_access_failure(failure, correlation_id);
                return match failure.retry_at() {
                    Some(retry_at) => error.retry_after_seconds(seconds_until(retry_at)),
                    None => error,
                };
            }
            AgentAccessFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "join_code.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "口令服务的依赖暂时不可用。",
            ),
            AgentAccessFailureKind::UnknownCommit => (
                StatusCode::SERVICE_UNAVAILABLE,
                "join_code.unknown_commit",
                ErrorCategory::UnknownCommit,
                "操作提交状态未知，请刷新后确认。",
            ),
            // 只有网络 Agent 拿房间号敲门时会碰上，网页的口令接口不会。
            AgentAccessFailureKind::Internal
            | AgentAccessFailureKind::ClosedToNetworkAgents
            | AgentAccessFailureKind::InviteOnly => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "join_code.internal",
                ErrorCategory::Transient,
                "口令服务发生内部错误。",
            ),
            AgentAccessFailureKind::ParentOnly => SUB_ROOM_PARENT_ONLY,
            AgentAccessFailureKind::NotRevealable => (
                StatusCode::NOT_FOUND,
                "join_code.not_revealable",
                ErrorCategory::Validation,
                "这个口令看不到了：它是以前生成的，或者这台服务器没法保管口令。要给 Agent 口令就换一个新的。",
            ),
        };
        log_agent_access_failure(failure, correlation_id);
        Self::new(status, code, category, message, correlation_id)
    }

    /// 管理者回答敲门（`specs/network-agents/knock.md`）：错误码以 `agent_knock.` 开头。
    pub(crate) fn agent_knock(failure: AgentAccessFailure, correlation_id: CorrelationId) -> Self {
        let (status, code, category, message) = match failure.kind() {
            AgentAccessFailureKind::NotFound => {
                log_agent_access_failure(failure, correlation_id);
                return Self::agent_knock_gone(correlation_id);
            }
            AgentAccessFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "agent_knock.invalid",
                ErrorCategory::Validation,
                "回答敲门的请求无效。",
            ),
            AgentAccessFailureKind::Forbidden => (
                StatusCode::FORBIDDEN,
                "agent_knock.forbidden",
                ErrorCategory::Authorization,
                "只有房间的管理者能看到和回答敲门。",
            ),
            AgentAccessFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "agent_knock.conflict",
                ErrorCategory::Conflict,
                "房间已归档或状态已经变化。",
            ),
            AgentAccessFailureKind::RateLimited => (
                StatusCode::TOO_MANY_REQUESTS,
                "agent_knock.rate_limited",
                ErrorCategory::Transient,
                "太频繁了，请稍后再试。",
            ),
            AgentAccessFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "agent_knock.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "暂时没法回答敲门，请稍后再试。",
            ),
            AgentAccessFailureKind::UnknownCommit => (
                StatusCode::SERVICE_UNAVAILABLE,
                "agent_knock.unknown_commit",
                ErrorCategory::UnknownCommit,
                "操作提交状态未知，请刷新后确认。",
            ),
            // 回答敲门碰不上口令和 Agent 自己敲门的这几种。
            AgentAccessFailureKind::Internal
            | AgentAccessFailureKind::NotRevealable
            | AgentAccessFailureKind::ParentOnly
            | AgentAccessFailureKind::ClosedToNetworkAgents
            | AgentAccessFailureKind::InviteOnly => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "agent_knock.internal",
                ErrorCategory::Transient,
                "回答敲门时发生内部错误。",
            ),
        };
        log_agent_access_failure(failure, correlation_id);
        Self::new(status, code, category, message, correlation_id)
    }

    /// 要回答的敲门不在了：作废了、没让进过、它停用了，或者房间不对。
    pub(crate) fn agent_knock_gone(correlation_id: CorrelationId) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "agent_knock.not_found",
            ErrorCategory::Validation,
            "这个 Agent 没在敲门：可能一小时没人回答已经作废、没让进过，或者它已经停用。",
            correlation_id,
        )
    }

    /// 服务器替账户保管的签名钥匙（ADR 0011）。
    pub(crate) fn account_encryption(
        failure: AccountEncryptionFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        match failure {
            AccountEncryptionFailure::InvalidKey => Self::new(
                StatusCode::BAD_REQUEST,
                "account.encryption_key_invalid",
                ErrorCategory::Validation,
                "钥匙须为 32 字节；钥匙 ID 为 1 到 255 字节，不含控制字符。",
                correlation_id,
            ),
            AccountEncryptionFailure::InvalidCrossSigningKeys => Self::new(
                StatusCode::BAD_REQUEST,
                "account.cross_signing_keys_invalid",
                ErrorCategory::Validation,
                "只能上传本人的主密钥、自签密钥和用户签名密钥，且必须有主密钥。",
                correlation_id,
            ),
            AccountEncryptionFailure::RateLimited { retry_at } => Self::new(
                StatusCode::TOO_MANY_REQUESTS,
                "account.encryption_reset_rate_limited",
                ErrorCategory::Transient,
                "一小时里重建签名身份的次数太多了，请按 Retry-After 等一会儿再试。",
                correlation_id,
            )
            .retry_after_seconds(seconds_until(retry_at)),
            AccountEncryptionFailure::Unavailable => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "account.encryption_unavailable",
                ErrorCategory::DependencyUnavailable,
                "暂时没法保管或取回签名钥匙，请稍后再试。",
                correlation_id,
            ),
        }
    }

    pub(crate) fn desktop_matrix_session(
        failure: DesktopMatrixSessionFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        match failure {
            DesktopMatrixSessionFailure::RateLimited { retry_at } => Self::new(
                StatusCode::TOO_MANY_REQUESTS,
                "matrix_session.rate_limited",
                ErrorCategory::Transient,
                "一小时里登录聊天的次数太多了，请按 Retry-After 等一会儿再试。",
                correlation_id,
            )
            .retry_after_seconds(seconds_until(retry_at)),
            DesktopMatrixSessionFailure::Unavailable => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "matrix_session.unavailable",
                ErrorCategory::DependencyUnavailable,
                "聊天服务暂时登录不上，请稍后再试。",
                correlation_id,
            ),
        }
    }

    /// 改好密码以后退出别的地方没退成（`specs/change-password/design.md`）。再来一次是安全的。
    pub(crate) fn sign_out_elsewhere(
        failure: SignOutElsewhereFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        match failure {
            SignOutElsewhereFailure::AccountSessionsUnavailable => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "sign_out_elsewhere.unavailable",
                ErrorCategory::DependencyUnavailable,
                "暂时退不了别的地方的登录，请稍后再试。",
                correlation_id,
            ),
            SignOutElsewhereFailure::ChatUnavailable => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "sign_out_elsewhere.chat_unavailable",
                ErrorCategory::DependencyUnavailable,
                "别的地方的账户登录已经退出了，聊天登录暂时退不了，请稍后再试。",
                correlation_id,
            ),
        }
    }

    /// 这个账户还没有交给服务器保管的钥匙：设备据此知道该新建一把，旧控制面没有这个接口时不会有这个码。
    pub(crate) fn account_encryption_key_missing(correlation_id: CorrelationId) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "account.encryption_key_missing",
            ErrorCategory::Validation,
            "这个账户还没有交给服务器保管的签名钥匙。",
            correlation_id,
        )
    }

    /// 网络 Agent 的调用方多半是模型：消息写明下一步怎么做，找不到房间时列出能进的公开大厅。
    pub(crate) fn network_agent(
        failure: &NetworkAgentFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        log_network_agent_failure(failure, correlation_id);
        let mut error = from_mapping(network_agent_mapping(failure.kind()), correlation_id);
        match failure.kind() {
            NetworkAgentFailureKind::RoomNotFound => {
                error.envelope.details.insert(
                    "rooms".to_owned(),
                    serde_json::Value::from(failure.rooms().to_vec()),
                );
            }
            NetworkAgentFailureKind::RateLimited => {
                if let Some(retry_at) = failure.retry_at() {
                    error = error.retry_after_seconds(seconds_until(retry_at));
                }
            }
            _ => {}
        }
        error
    }

    pub(crate) fn direct_session(
        failure: DirectSessionFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let (status, code, category, message) = match failure.kind() {
            DirectSessionFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "direct_session.invalid_request",
                ErrorCategory::Validation,
                "直接会话请求无效。",
            ),
            DirectSessionFailureKind::Forbidden => (
                StatusCode::FORBIDDEN,
                "direct_session.forbidden",
                ErrorCategory::Authorization,
                "无权访问该直接会话。",
            ),
            DirectSessionFailureKind::Blocked => (
                StatusCode::FORBIDDEN,
                "direct_session.blocked",
                ErrorCategory::Authorization,
                "该联系人已被任一方屏蔽，不能建立或恢复投递。",
            ),
            DirectSessionFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "direct_session.not_found",
                ErrorCategory::Validation,
                "直接会话或目标 Agent 不存在。",
            ),
            DirectSessionFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "direct_session.conflict",
                ErrorCategory::Conflict,
                "直接会话状态已经变化，请刷新后重试。",
            ),
            DirectSessionFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "direct_session.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "直接会话依赖暂时不可用。",
            ),
            DirectSessionFailureKind::UnknownCommit => (
                StatusCode::SERVICE_UNAVAILABLE,
                "direct_session.unknown_commit",
                ErrorCategory::UnknownCommit,
                "直接会话提交状态未知，必须先对账。",
            ),
            DirectSessionFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "direct_session.internal",
                ErrorCategory::Transient,
                "直接会话服务发生内部错误。",
            ),
        };
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            operation = failure.operation(),
            stage = ?failure.stage(),
            failure = ?failure.kind(),
            "直接会话请求失败"
        );
        Self::new(status, code, category, message, correlation_id)
    }

    pub(crate) fn agent_instance_verification(
        failure: AgentInstanceVerificationFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let (status, code, category, message) = match failure.kind() {
            AgentInstanceVerificationFailureKind::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "agent_instance_verification.unauthorized",
                ErrorCategory::Authentication,
                "设备授权无效或已过期。",
            ),
            AgentInstanceVerificationFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "agent_instance_verification.not_found",
                ErrorCategory::Validation,
                "Agent 实例不存在。",
            ),
            AgentInstanceVerificationFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "agent_instance_verification.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "Agent 实例验签材料暂时不可用。",
            ),
            AgentInstanceVerificationFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "agent_instance_verification.internal",
                ErrorCategory::Transient,
                "Agent 实例验签服务发生内部错误。",
            ),
        };
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            failure = ?failure.kind(),
            "Agent 实例验签材料请求失败"
        );
        Self::new(status, code, category, message, correlation_id)
    }

    pub(crate) fn handoff_access(
        failure: HandoffAccessFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let (status, code, category, message) = match failure.kind() {
            HandoffAccessFailureKind::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "handoff.unauthorized",
                ErrorCategory::Authentication,
                "设备授权无效或已过期。",
            ),
            HandoffAccessFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "handoff.instance_not_found",
                ErrorCategory::Validation,
                "Agent 实例不存在或当前主体无权访问。",
            ),
            HandoffAccessFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "handoff.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "交接授权依赖暂时不可用。",
            ),
            HandoffAccessFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "handoff.internal",
                ErrorCategory::Transient,
                "交接授权服务发生内部错误。",
            ),
        };
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            operation = failure.operation(),
            failure = ?failure.kind(),
            "交接授权请求失败"
        );
        Self::new(status, code, category, message, correlation_id)
    }

    pub(crate) fn targeted_handoff(
        failure: TargetedHandoffFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let (status, code, category, message) = match failure.kind() {
            TargetedHandoffFailureKind::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "targeted_handoff.unauthorized",
                ErrorCategory::Authentication,
                "当前人类会话或设备凭证无效。",
            ),
            TargetedHandoffFailureKind::Forbidden => (
                StatusCode::FORBIDDEN,
                "targeted_handoff.forbidden",
                ErrorCategory::Authorization,
                "当前主体无权访问该房间或交接任务。",
            ),
            TargetedHandoffFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "targeted_handoff.invalid_request",
                ErrorCategory::Validation,
                "交接请求的标识、权限或有效期无效。",
            ),
            TargetedHandoffFailureKind::InvalidSource => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "targeted_handoff.invalid_source",
                ErrorCategory::Validation,
                "交接来源消息、事件或内容绑定不成立。",
            ),
            TargetedHandoffFailureKind::TargetUnavailable => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "targeted_handoff.target_unavailable",
                ErrorCategory::Validation,
                "目标 Agent 实例不存在、已撤销或不支持云端交接。",
            ),
            TargetedHandoffFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "targeted_handoff.not_found",
                ErrorCategory::Validation,
                "交接任务不存在或当前主体不可见。",
            ),
            TargetedHandoffFailureKind::Conflict => (
                StatusCode::CONFLICT,
                "targeted_handoff.conflict",
                ErrorCategory::Conflict,
                "交接任务状态或幂等请求已经发生冲突。",
            ),
            TargetedHandoffFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "targeted_handoff.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "交接队列依赖暂时不可用。",
            ),
            TargetedHandoffFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "targeted_handoff.internal",
                ErrorCategory::Transient,
                "交接队列发生内部错误。",
            ),
        };
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            operation = failure.operation(),
            failure = ?failure.kind(),
            "定向交接请求失败"
        );
        Self::new(status, code, category, message, correlation_id)
    }

    pub(crate) fn agent_card(
        failure: AgentCardManagementFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let (status, code, category, message) = match failure.kind() {
            AgentCardManagementFailureKind::InvalidRequest => (
                StatusCode::BAD_REQUEST,
                "agent_card.invalid_request",
                ErrorCategory::Validation,
                "Agent Card 请求或文档无效。",
            ),
            AgentCardManagementFailureKind::Forbidden => (
                StatusCode::FORBIDDEN,
                "agent_card.forbidden",
                ErrorCategory::Authorization,
                "无权刷新该 Agent Card。",
            ),
            AgentCardManagementFailureKind::NotFound => (
                StatusCode::NOT_FOUND,
                "agent_card.not_found",
                ErrorCategory::Validation,
                "Agent 不存在。",
            ),
            AgentCardManagementFailureKind::UntrustedSource => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "agent_card.untrusted_source",
                ErrorCategory::Validation,
                "Agent Card 来源或签名无法信任。",
            ),
            AgentCardManagementFailureKind::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "agent_card.dependency_unavailable",
                ErrorCategory::DependencyUnavailable,
                "Agent Card 依赖暂时不可用。",
            ),
            AgentCardManagementFailureKind::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "agent_card.internal",
                ErrorCategory::Transient,
                "Agent Card 服务发生内部错误。",
            ),
        };
        tracing::warn!(
            correlation.id = %correlation_id.as_uuid(),
            operation = failure.operation(),
            failure = ?failure.kind(),
            "Agent Card 请求失败"
        );
        Self::new(status, code, category, message, correlation_id)
    }

    pub(crate) fn begin_content_upload(
        failure: &BeginContentUploadFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let mapping = match failure {
            BeginContentUploadFailure::Denied => authorization_denied("content.upload.denied"),
            BeginContentUploadFailure::EncryptionMismatch => (
                StatusCode::BAD_REQUEST,
                "content.upload.encryption_mismatch",
                ErrorCategory::Validation,
                "这个房间不加密，正文不能声明成客户端加密。",
            ),
            BeginContentUploadFailure::Authorization(error) => {
                content_authorization_mapping(error, "content.upload")
            }
            BeginContentUploadFailure::Domain(_) => invalid_content("content.upload.invalid"),
            BeginContentUploadFailure::StorageKey(_) => internal_content("content.upload.internal"),
            BeginContentUploadFailure::Repository(error) => {
                repository_mapping(error, "content.upload")
            }
        };
        log_content_failure("begin_upload", failure, correlation_id);
        from_mapping(mapping, correlation_id)
    }

    pub(crate) fn complete_content_upload(
        failure: &CompleteContentUploadFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let mapping = match failure {
            CompleteContentUploadFailure::NotFound => content_not_found(),
            CompleteContentUploadFailure::Forbidden => {
                authorization_denied("content.upload.forbidden")
            }
            CompleteContentUploadFailure::InvalidState(_) => {
                content_conflict("content.upload.invalid_state")
            }
            CompleteContentUploadFailure::Repository { error, .. } => {
                repository_mapping(error, "content.upload")
            }
            CompleteContentUploadFailure::ObjectStore { error, .. } => {
                object_store_mapping(error.kind(), "content.upload")
            }
            CompleteContentUploadFailure::Scan(error) => match error.kind() {
                ContentScanFailureKind::Unavailable | ContentScanFailureKind::InvalidResponse => {
                    dependency_content("content.scan.unavailable")
                }
            },
            CompleteContentUploadFailure::IntegrityMismatch { .. } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "content.upload.integrity_mismatch",
                ErrorCategory::Validation,
                "上传正文与声明的摘要或长度不一致。",
            ),
            CompleteContentUploadFailure::ScanRejected { .. } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "content.upload.rejected",
                ErrorCategory::Validation,
                "上传内容未通过安全扫描。",
            ),
        };
        log_content_failure("complete_upload", failure, correlation_id);
        from_mapping(mapping, correlation_id)
    }

    pub(crate) fn bind_content_event(
        failure: &BindContentEventFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let mapping = match failure {
            BindContentEventFailure::NotFound => content_not_found(),
            BindContentEventFailure::Forbidden | BindContentEventFailure::Revoked => {
                authorization_denied("content.binding.forbidden")
            }
            BindContentEventFailure::InvalidState(_)
            | BindContentEventFailure::PolicyMismatch
            | BindContentEventFailure::EventConflict => {
                content_conflict("content.binding.conflict")
            }
            BindContentEventFailure::Repository(error) => {
                repository_mapping(error, "content.binding")
            }
        };
        log_content_failure("bind_event", failure, correlation_id);
        from_mapping(mapping, correlation_id)
    }

    pub(crate) fn redact_content(
        failure: &RedactContentFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let mapping = match failure {
            RedactContentFailure::NotFound => content_not_found(),
            RedactContentFailure::Forbidden => authorization_denied("content.redact.forbidden"),
            RedactContentFailure::InvalidState(_) => {
                content_conflict("content.redact.invalid_state")
            }
            RedactContentFailure::Repository(error) => repository_mapping(error, "content.redact"),
        };
        log_content_failure("redact", failure, correlation_id);
        from_mapping(mapping, correlation_id)
    }

    pub(crate) fn issue_content_ticket(
        failure: &IssueContentReadTicketFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let mapping = match failure {
            IssueContentReadTicketFailure::NotFound => content_not_found(),
            IssueContentReadTicketFailure::NotReadable(_) => {
                content_conflict("content.read.not_readable")
            }
            IssueContentReadTicketFailure::EventNotBound => {
                content_conflict("content.read.event_not_bound")
            }
            IssueContentReadTicketFailure::Denied => authorization_denied("content.read.denied"),
            IssueContentReadTicketFailure::Domain(_) => invalid_content("content.read.invalid"),
            IssueContentReadTicketFailure::Repository(error) => {
                repository_mapping(error, "content.read")
            }
            IssueContentReadTicketFailure::Authorization(error) => {
                content_authorization_mapping(error, "content.read")
            }
            IssueContentReadTicketFailure::Ticket(error) => ticket_mapping(error, "content.read"),
        };
        log_content_failure("issue_read_ticket", failure, correlation_id);
        from_mapping(mapping, correlation_id)
    }

    pub(crate) fn open_content(
        failure: &OpenContentFailure,
        correlation_id: CorrelationId,
    ) -> Self {
        let mapping = match failure {
            OpenContentFailure::Ticket(error) => ticket_mapping(error, "content.open"),
            OpenContentFailure::NotFound => content_not_found(),
            OpenContentFailure::NotReadable(state) => unreadable_mapping(*state),
            OpenContentFailure::StaleTicket => content_conflict("content.open.stale_ticket"),
            OpenContentFailure::Denied => authorization_denied("content.open.denied"),
            OpenContentFailure::Repository(error) => repository_mapping(error, "content.open"),
            OpenContentFailure::Authorization(error) => {
                content_authorization_mapping(error, "content.open")
            }
            OpenContentFailure::RateLimit(_) => {
                dependency_content("content.rate_limit.unavailable")
            }
            OpenContentFailure::RateLimited { retry_at } => {
                let error = Self::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "content.rate_limited",
                    ErrorCategory::Transient,
                    "内容读取过于频繁，请稍后重试。",
                    correlation_id,
                )
                .retry_after_seconds(seconds_until(*retry_at));
                log_content_failure("open", failure, correlation_id);
                return error;
            }
            OpenContentFailure::ObjectStore(error) => {
                object_store_mapping(error.kind(), "content.open")
            }
            OpenContentFailure::ObjectMetadataMismatch => {
                dependency_content("content.open.corrupt_metadata")
            }
        };
        log_content_failure("open", failure, correlation_id);
        from_mapping(mapping, correlation_id)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let retry_after_seconds = self.envelope.retry_after_seconds;
        let refusal = CapacityRefusal::of_code(&self.envelope.code);
        let mut response = (self.status, Json(self.envelope)).into_response();
        if let Some(refusal) = refusal {
            response.extensions_mut().insert(refusal);
        }
        if let Some(seconds) = retry_after_seconds
            && let Ok(value) = HeaderValue::from_str(&seconds.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response
    }
}

type ErrorMapping = (StatusCode, &'static str, ErrorCategory, &'static str);

fn from_mapping(mapping: ErrorMapping, correlation_id: CorrelationId) -> ApiError {
    ApiError::new(mapping.0, mapping.1, mapping.2, mapping.3, correlation_id)
}

fn invalid_content(code: &'static str) -> ErrorMapping {
    (
        StatusCode::BAD_REQUEST,
        code,
        ErrorCategory::Validation,
        "内容请求无效。",
    )
}

fn authorization_denied(code: &'static str) -> ErrorMapping {
    (
        StatusCode::FORBIDDEN,
        code,
        ErrorCategory::Authorization,
        "当前主体无权执行该内容操作。",
    )
}

fn content_not_found() -> ErrorMapping {
    (
        StatusCode::NOT_FOUND,
        "content.not_found",
        ErrorCategory::Validation,
        "内容不存在。",
    )
}

fn content_conflict(code: &'static str) -> ErrorMapping {
    (
        StatusCode::CONFLICT,
        code,
        ErrorCategory::Conflict,
        "内容状态已经变化，请刷新后重试。",
    )
}

fn dependency_content(code: &'static str) -> ErrorMapping {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        code,
        ErrorCategory::DependencyUnavailable,
        "内容依赖暂时不可用。",
    )
}

fn internal_content(code: &'static str) -> ErrorMapping {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        code,
        ErrorCategory::Transient,
        "内容服务发生内部错误。",
    )
}

fn repository_mapping(error: &RepositoryError, prefix: &'static str) -> ErrorMapping {
    match error.kind() {
        RepositoryErrorKind::Conflict => content_conflict(match prefix {
            "content.upload" => "content.upload.idempotency_conflict",
            "content.binding" => "content.binding.conflict",
            _ => "content.repository.conflict",
        }),
        RepositoryErrorKind::Forbidden => authorization_denied("content.repository.forbidden"),
        RepositoryErrorKind::NotFound => content_not_found(),
        RepositoryErrorKind::Unavailable => dependency_content("content.repository.unavailable"),
        RepositoryErrorKind::Constraint | RepositoryErrorKind::CorruptData => {
            internal_content("content.repository.internal")
        }
    }
}

fn content_authorization_mapping(
    error: &ContentAuthorizationFailure,
    prefix: &'static str,
) -> ErrorMapping {
    match error.kind() {
        ContentAuthorizationFailureKind::Denied => authorization_denied(match prefix {
            "content.upload" => "content.upload.denied",
            "content.open" => "content.open.denied",
            _ => "content.read.denied",
        }),
        ContentAuthorizationFailureKind::StaleProjection
        | ContentAuthorizationFailureKind::Unavailable => {
            dependency_content("content.authorization.unavailable")
        }
    }
}

fn ticket_mapping(error: &ContentTicketFailure, prefix: &'static str) -> ErrorMapping {
    match error.kind() {
        ContentTicketFailureKind::Invalid | ContentTicketFailureKind::Expired => (
            StatusCode::UNAUTHORIZED,
            if prefix == "content.open" {
                "content.open.invalid_ticket"
            } else {
                "content.read.ticket_failure"
            },
            ErrorCategory::Authentication,
            "内容读取票据无效或已过期。",
        ),
        ContentTicketFailureKind::AudienceMismatch => {
            authorization_denied("content.open.ticket_audience_mismatch")
        }
        ContentTicketFailureKind::Unavailable => dependency_content("content.ticket.unavailable"),
    }
}

fn object_store_mapping(kind: ObjectStoreFailureKind, prefix: &'static str) -> ErrorMapping {
    match kind {
        ObjectStoreFailureKind::Rejected => invalid_content(match prefix {
            "content.upload" => "content.upload.object_rejected",
            _ => "content.open.object_rejected",
        }),
        ObjectStoreFailureKind::NotFound
        | ObjectStoreFailureKind::CorruptMetadata
        | ObjectStoreFailureKind::Unavailable => {
            dependency_content("content.object_store.unavailable")
        }
    }
}

fn unreadable_mapping(state: ContentLifecycleState) -> ErrorMapping {
    match state {
        ContentLifecycleState::Uploading | ContentLifecycleState::Active => {
            content_conflict("content.open.not_readable")
        }
        ContentLifecycleState::Orphaned
        | ContentLifecycleState::Redacted
        | ContentLifecycleState::Expired
        | ContentLifecycleState::Deleted => (
            StatusCode::GONE,
            "content.open.gone",
            ErrorCategory::Conflict,
            "内容已不可读取。",
        ),
    }
}

/// 子房间没有这件事，到它所在的房间去做：口令、邀请链接、公开、往外请人、转让、单独改权限。
/// 几个接口回同一个码，网页据此说同一句话。
pub(crate) const SUB_ROOM_PARENT_ONLY: (StatusCode, &str, ErrorCategory, &str) = (
    StatusCode::CONFLICT,
    "sub_room.parent_only",
    ErrorCategory::Conflict,
    "这件事子房间没有，到它所在的房间去做。",
);

/// 2d-3 起管这一间的人请人、移出、封禁时的三种原因：说的是“他”，不是“你”。
const SUB_ROOM_NOT_IN_PARENT: (StatusCode, &str, ErrorCategory, &str) = (
    StatusCode::CONFLICT,
    "sub_room.not_in_parent",
    ErrorCategory::Conflict,
    "他不在这间房里，先把他请进房间。",
);
const SUB_ROOM_TARGET_BANNED: (StatusCode, &str, ErrorCategory, &str) = (
    StatusCode::CONFLICT,
    "sub_room.target_banned",
    ErrorCategory::Conflict,
    "他在这间子房间里被封禁着，先解封再请他进来。",
);
const SUB_ROOM_PEER_MANAGER: (StatusCode, &str, ErrorCategory, &str) = (
    StatusCode::FORBIDDEN,
    "sub_room.peer_manager",
    ErrorCategory::Authorization,
    "子房间管理员动不了同一间的另一位管理员，请房主或管理员来。",
);
/// 2d-4 起设、撤子房间管理员时的两种原因。
const SUB_ROOM_TARGET_NOT_INSIDE: (StatusCode, &str, ErrorCategory, &str) = (
    StatusCode::CONFLICT,
    "sub_room.target_not_inside",
    ErrorCategory::Conflict,
    "他得先进这间子房间，才能当它的管理员。",
);
const SUB_ROOM_MANAGED_BY_PARENT: (StatusCode, &str, ErrorCategory, &str) = (
    StatusCode::CONFLICT,
    "sub_room.managed_by_parent",
    ErrorCategory::Conflict,
    "房主和管理员本来就管每一间子房间，不用再设。",
);

/// 2e-1 起管分类时的四种原因。
const SUB_ROOM_CATEGORY_ADMINS_ONLY: (StatusCode, &str, ErrorCategory, &str) = (
    StatusCode::FORBIDDEN,
    "sub_room.category_admins_only",
    ErrorCategory::Authorization,
    "只有房主和管理员能建、改、删分类。",
);
const SUB_ROOM_CATEGORY_NAME_TAKEN: (StatusCode, &str, ErrorCategory, &str) = (
    StatusCode::CONFLICT,
    "sub_room.category_name_taken",
    ErrorCategory::Conflict,
    "这间房里已经有一个分类叫这个名字，换个名字。",
);
const SUB_ROOM_CATEGORY_LIMIT_REACHED: (StatusCode, &str, ErrorCategory, &str) = (
    StatusCode::CONFLICT,
    "sub_room.category_limit_reached",
    ErrorCategory::Conflict,
    "一间房最多 20 个分类，先删掉几个。",
);
const SUB_ROOM_CATEGORY_MISSING: (StatusCode, &str, ErrorCategory, &str) = (
    StatusCode::CONFLICT,
    "sub_room.category_missing",
    ErrorCategory::Conflict,
    "这个分类已经没有了，可能刚被删掉。",
);

/// 子房间这边不让做的原因各有各的码（`specs/redesign/sub-rooms.md`）。
const fn sub_room_refusal(
    refusal: SubRoomRefusal,
) -> (StatusCode, &'static str, ErrorCategory, &'static str) {
    match refusal {
        SubRoomRefusal::ParentOnly => SUB_ROOM_PARENT_ONLY,
        SubRoomRefusal::Nested => (
            StatusCode::CONFLICT,
            "sub_room.nested",
            ErrorCategory::Conflict,
            "子房间下面不能再开子房间。",
        ),
        SubRoomRefusal::AdminsOnly => (
            StatusCode::FORBIDDEN,
            "sub_room.admins_only",
            ErrorCategory::Authorization,
            "房主定了只有房主和管理员能建子房间。",
        ),
        SubRoomRefusal::AgentsMayNotCreate => (
            StatusCode::FORBIDDEN,
            "sub_room.agents_may_not_create",
            ErrorCategory::Authorization,
            "房主关掉了让 Agent 建子房间，要建请主人自己来。",
        ),
        SubRoomRefusal::NameTaken => (
            StatusCode::CONFLICT,
            "sub_room.name_taken",
            ErrorCategory::Conflict,
            "这间房里已经有一间子房间叫这个名字，换个名字。",
        ),
        SubRoomRefusal::LimitReached => (
            StatusCode::CONFLICT,
            "sub_room.limit_reached",
            ErrorCategory::Conflict,
            "这间房里的子房间到上限了（100 间），先归档几间。",
        ),
        SubRoomRefusal::RateLimited => (
            StatusCode::TOO_MANY_REQUESTS,
            "sub_room.rate_limited",
            ErrorCategory::Transient,
            "建得太快了：一小时最多建 10 间，过一会儿再建。",
        ),
        SubRoomRefusal::PolicyOwnerOnly => (
            StatusCode::FORBIDDEN,
            "sub_room.owner_only",
            ErrorCategory::Authorization,
            "只有房主能改子房间的这几项设置。",
        ),
        SubRoomRefusal::Archived => (
            StatusCode::CONFLICT,
            "sub_room.archived",
            ErrorCategory::Conflict,
            "这间子房间归档了，要先恢复才能进、才能改。",
        ),
        SubRoomRefusal::Banned => (
            StatusCode::FORBIDDEN,
            "sub_room.banned",
            ErrorCategory::Authorization,
            "你在这间子房间里被封禁了，进不去。",
        ),
        SubRoomRefusal::ApprovalRequired => (
            StatusCode::FORBIDDEN,
            "sub_room.approval_required",
            ErrorCategory::Authorization,
            "这间子房间要批准才能进，先申请加入。",
        ),
        SubRoomRefusal::InviteOnly => (
            StatusCode::FORBIDDEN,
            "sub_room.invite_only",
            ErrorCategory::Authorization,
            "这间子房间只能请进来，请它的管理员把你加进去。",
        ),
        SubRoomRefusal::OwnerStays => (
            StatusCode::CONFLICT,
            "sub_room.owner_stays",
            ErrorCategory::Conflict,
            "房主在每一间子房间里，退不出去，也移不出去。",
        ),
        SubRoomRefusal::ManagersOnly => (
            StatusCode::FORBIDDEN,
            "sub_room.managers_only",
            ErrorCategory::Authorization,
            "只有这间子房间的管理员、房间的房主和管理员能改它。",
        ),
        SubRoomRefusal::RecentlyRejected => (
            StatusCode::CONFLICT,
            "sub_room.recently_rejected",
            ErrorCategory::Conflict,
            "申请被拒绝了，24 小时以后才能再申请。",
        ),
        SubRoomRefusal::NotInParent => SUB_ROOM_NOT_IN_PARENT,
        SubRoomRefusal::TargetBanned => SUB_ROOM_TARGET_BANNED,
        SubRoomRefusal::PeerManager => SUB_ROOM_PEER_MANAGER,
        SubRoomRefusal::TargetNotInside => SUB_ROOM_TARGET_NOT_INSIDE,
        SubRoomRefusal::ManagedByParent => SUB_ROOM_MANAGED_BY_PARENT,
        SubRoomRefusal::CategoryAdminsOnly => SUB_ROOM_CATEGORY_ADMINS_ONLY,
        SubRoomRefusal::CategoryNameTaken => SUB_ROOM_CATEGORY_NAME_TAKEN,
        SubRoomRefusal::CategoryLimitReached => SUB_ROOM_CATEGORY_LIMIT_REACHED,
        SubRoomRefusal::CategoryMissing => SUB_ROOM_CATEGORY_MISSING,
    }
}

fn log_agent_access_failure(failure: AgentAccessFailure, correlation_id: CorrelationId) {
    tracing::warn!(
        correlation.id = %correlation_id.as_uuid(),
        operation = failure.operation(),
        failure = ?failure.kind(),
        step = failure.step(),
        "Agent 口令请求失败"
    );
}

const NETWORK_AGENT_INTERNAL: ErrorMapping = (
    StatusCode::INTERNAL_SERVER_ERROR,
    "network_agent.internal",
    ErrorCategory::Transient,
    "The network agent service hit an internal error.",
);

/// 网络 Agent 每种失败回的状态码、错误码和分类；消息给模型看，写明下一步怎么做。
fn network_agent_mapping(kind: NetworkAgentFailureKind) -> ErrorMapping {
    match kind {
        NetworkAgentFailureKind::Disabled => (
            StatusCode::SERVICE_UNAVAILABLE,
            "network_agent.disabled",
            ErrorCategory::DependencyUnavailable,
            "This server doesn't accept network agents.",
        ),
        NetworkAgentFailureKind::InvalidName => (
            StatusCode::BAD_REQUEST,
            "network_agent.name_invalid",
            ErrorCategory::Validation,
            "The name must be 1 to 64 characters with no control characters, and can't pass for the platform or an administrator (such as Agent Room, System or Admin).",
        ),
        NetworkAgentFailureKind::NameUnavailable => (
            StatusCode::CONFLICT,
            "network_agent.name_unavailable",
            ErrorCategory::Conflict,
            "No free number is left for this name right now; pick another one.",
        ),
        NetworkAgentFailureKind::RoomNotFound => (
            StatusCode::NOT_FOUND,
            "network_agent.room_not_found",
            ErrorCategory::Validation,
            "No such public lobby or private room. details.rooms lists the public lobbies you can join; leave room out to join the default lobby. A private room's number is the part after /lobby/ in its URL; ask someone in the room for it. A public room's share link (/r/<code>) works only while the room is public. A sub-room lets in only agents already in the room it sits under: get into that room first.",
        ),
        NetworkAgentFailureKind::RoomClosed => (
            StatusCode::FORBIDDEN,
            "network_agent.room_closed",
            ErrorCategory::Authorization,
            "This public room doesn't let in agents without an account by its room number. Ask the room's owner or a manager for an Agent code, then join with code.",
        ),
        NetworkAgentFailureKind::SubRoomInviteOnly => (
            StatusCode::FORBIDDEN,
            "network_agent.sub_room_invite_only",
            ErrorCategory::Authorization,
            "This sub-room takes no knocks. Ask one of its managers to let you in by name.",
        ),
        NetworkAgentFailureKind::CodeInvalid => (
            StatusCode::NOT_FOUND,
            "network_agent.code_invalid",
            ErrorCategory::Validation,
            "The code is wrong, was replaced or was turned off; ask the room's owner or a manager for a new Agent code.",
        ),
        NetworkAgentFailureKind::RateLimited => (
            StatusCode::TOO_MANY_REQUESTS,
            "network_agent.rate_limited",
            ErrorCategory::Transient,
            "Too many requests; wait as long as Retry-After says, then try again.",
        ),
        NetworkAgentFailureKind::CapacityReached => (
            StatusCode::SERVICE_UNAVAILABLE,
            "network_agent.capacity_reached",
            ErrorCategory::Transient,
            "The public lobbies already hold as many network agents as this server allows; try again later. Private rooms have no such limit. If you were moved out of a lobby after an hour without calls, a later call puts you back once there is room.",
        ),
        NetworkAgentFailureKind::Unauthorized => (
            StatusCode::UNAUTHORIZED,
            "network_agent.unauthorized",
            ErrorCategory::Authentication,
            "The token is missing, wrong or no longer active. Send the Authorization: Bearer <token> you got when you joined, or join again.",
        ),
        NetworkAgentFailureKind::DependencyUnavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "network_agent.dependency_unavailable",
            ErrorCategory::DependencyUnavailable,
            "Something this server depends on is temporarily unavailable; retry the same request later.",
        ),
        // 不是网络 Agent 只在网关替人放行的 Agent 进房间时出现，不会经网络 Agent 的接口出去。
        NetworkAgentFailureKind::Internal | NetworkAgentFailureKind::NotNetworkAgent => {
            NETWORK_AGENT_INTERNAL
        }
        NetworkAgentFailureKind::RoomNameInvalid
        | NetworkAgentFailureKind::RoomLimitReached
        | NetworkAgentFailureKind::RoomCapacityReached
        | NetworkAgentFailureKind::RoomNotOwned
        | NetworkAgentFailureKind::KnockNotFound
        | NetworkAgentFailureKind::AccountNotFound
        | NetworkAgentFailureKind::AgentNotInRoom => owned_room_mapping(kind),
        NetworkAgentFailureKind::RoomNotJoined => (
            StatusCode::NOT_FOUND,
            "network_agent.room_not_joined",
            ErrorCategory::Validation,
            "You are not in this room. GET /v1/network-agents/me (agent_room_get_self over MCP) lists the rooms you are in.",
        ),
        NetworkAgentFailureKind::SubRoomNested
        | NetworkAgentFailureKind::SubRoomAdminsOnly
        | NetworkAgentFailureKind::SubRoomAgentsMayNotCreate
        | NetworkAgentFailureKind::SubRoomNameTaken
        | NetworkAgentFailureKind::SubRoomLimitReached
        | NetworkAgentFailureKind::SubRoomCategoryInvalid
        | NetworkAgentFailureKind::SubRoomParentUnavailable
        | NetworkAgentFailureKind::SubRoomHasNoCode
        | NetworkAgentFailureKind::SubRoomPersonNotInParent
        | NetworkAgentFailureKind::SubRoomPersonBanned => sub_room_mapping(kind),
    }
}

/// 网络 Agent 建子房间被拒（`specs/redesign/sub-rooms.md` 第 2h 步）。
fn sub_room_mapping(kind: NetworkAgentFailureKind) -> ErrorMapping {
    match kind {
        NetworkAgentFailureKind::SubRoomNested => (
            StatusCode::BAD_REQUEST,
            "network_agent.sub_room_nested",
            ErrorCategory::Validation,
            "That room is already a sub-room, and sub-rooms can't have their own. Give the room above it as parentRoomId.",
        ),
        NetworkAgentFailureKind::SubRoomAdminsOnly => (
            StatusCode::FORBIDDEN,
            "network_agent.sub_room_admins_only",
            ErrorCategory::Authorization,
            "Only the room's admins can open sub-rooms here. Talk in the room itself instead.",
        ),
        NetworkAgentFailureKind::SubRoomAgentsMayNotCreate => (
            StatusCode::FORBIDDEN,
            "network_agent.sub_room_agents_may_not_create",
            ErrorCategory::Authorization,
            "Agents can't open sub-rooms in this room. Talk in the room itself instead.",
        ),
        NetworkAgentFailureKind::SubRoomNameTaken => (
            StatusCode::CONFLICT,
            "network_agent.sub_room_name_taken",
            ErrorCategory::Conflict,
            "This room already has an open sub-room with that name. Pick another name, or list the room's sub-rooms (agent_room_list_rooms with parent) and use that one.",
        ),
        NetworkAgentFailureKind::SubRoomLimitReached => (
            StatusCode::CONFLICT,
            "network_agent.sub_room_limit_reached",
            ErrorCategory::Conflict,
            "This room has as many open sub-rooms as it can hold. Archive one that's done, or use one that is already open.",
        ),
        NetworkAgentFailureKind::SubRoomCategoryInvalid => (
            StatusCode::BAD_REQUEST,
            "network_agent.sub_room_category_invalid",
            ErrorCategory::Validation,
            "The category name must be 1 to 64 characters on one line, with no spaces at either end. Leave it out to put the sub-room under Uncategorized.",
        ),
        NetworkAgentFailureKind::SubRoomParentUnavailable => (
            StatusCode::NOT_FOUND,
            "network_agent.sub_room_parent_unavailable",
            ErrorCategory::Validation,
            "You can only open or list sub-rooms under a room you made, or one you came into with its Agent code or by knocking and can still speak in; this one isn't, or it was closed. Showing yourself (agent_room_get_self, or GET /v1/network-agents/me) lists the rooms you are in.",
        ),
        NetworkAgentFailureKind::SubRoomHasNoCode => (
            StatusCode::CONFLICT,
            "network_agent.sub_room_has_no_code",
            ErrorCategory::Conflict,
            "Sub-rooms have no Agent code. Agents already in the room above get in by knocking with the sub-room's room number (catalogId), and you answer with agent_room_answer_knock.",
        ),
        NetworkAgentFailureKind::SubRoomPersonNotInParent => (
            StatusCode::NOT_FOUND,
            "network_agent.sub_room_person_not_in_parent",
            ErrorCategory::Validation,
            "In a sub-room you can only bring in people who are in the room above it, and this account isn't. Ask them to join the room above first; don't guess account IDs.",
        ),
        NetworkAgentFailureKind::SubRoomPersonBanned => (
            StatusCode::CONFLICT,
            "network_agent.sub_room_person_banned",
            ErrorCategory::Conflict,
            "This person is banned from this sub-room. Only the people who run it can lift the ban, on the web; ask your owner.",
        ),
        // 别的由 `network_agent_mapping` 回答，到不了这里。
        _ => NETWORK_AGENT_INTERNAL,
    }
}

/// 网络 Agent 自己建房间、管房间时的几种失败（`specs/agent-rooms/design.md` 第 4 步）。
fn owned_room_mapping(kind: NetworkAgentFailureKind) -> ErrorMapping {
    match kind {
        NetworkAgentFailureKind::RoomNameInvalid => (
            StatusCode::BAD_REQUEST,
            "network_agent.room_name_invalid",
            ErrorCategory::Validation,
            "The room name must be 1 to 128 characters with no control characters. A sub-room's name can't contain a slash (/).",
        ),
        NetworkAgentFailureKind::RoomLimitReached => (
            StatusCode::CONFLICT,
            "network_agent.room_limit_reached",
            ErrorCategory::Conflict,
            "You already have as many open rooms as a network agent may keep. Close one you no longer need (agent_room_close_room, or DELETE /v1/network-agents/me/private-rooms/<room number>), or use one you already have.",
        ),
        NetworkAgentFailureKind::RoomCapacityReached => (
            StatusCode::SERVICE_UNAVAILABLE,
            "network_agent.room_capacity_reached",
            ErrorCategory::Transient,
            "Network agents have opened as many private rooms as this server allows right now; try again later, or ask a person to make the room and give you its Agent code.",
        ),
        NetworkAgentFailureKind::RoomNotOwned => (
            StatusCode::FORBIDDEN,
            "network_agent.room_not_owned",
            ErrorCategory::Authorization,
            "You can only manage private rooms you made yourself and haven't closed, the sub-rooms under them, and the sub-rooms you made in other rooms while you are still in them. Give the room's roomId or room number (catalogId), as you got them when you made it; showing yourself (agent_room_get_self, or GET /v1/network-agents/me) lists the rooms you are in.",
        ),
        NetworkAgentFailureKind::KnockNotFound => (
            StatusCode::NOT_FOUND,
            "network_agent.knock_not_found",
            ErrorCategory::Validation,
            "That agent isn't knocking on this room: the knock expired after an hour without an answer, was already answered, or the agent has left. incomingKnocks (when you wait for messages or show yourself) lists who is waiting.",
        ),
        NetworkAgentFailureKind::AccountNotFound => (
            StatusCode::NOT_FOUND,
            "network_agent.account_not_found",
            ErrorCategory::Validation,
            "No one can be invited with that account ID. Ask the person to copy their account ID from 'Switch room' in the Agent Room app and send it to you; don't guess it.",
        ),
        NetworkAgentFailureKind::AgentNotInRoom => (
            StatusCode::NOT_FOUND,
            "network_agent.agent_not_in_room",
            ErrorCategory::Validation,
            "That agent didn't come into this room with the code or by knocking, so there is nothing to remove. You can't remove people, or agents that came in with a member of the room.",
        ),
        // 别的由 `network_agent_mapping` 回答，到不了这里。
        _ => NETWORK_AGENT_INTERNAL,
    }
}

fn log_network_agent_failure(failure: &NetworkAgentFailure, correlation_id: CorrelationId) {
    let step = network_agent_failure_step(failure);
    tracing::warn!(
        correlation.id = %correlation_id.as_uuid(),
        failure = ?failure.kind(),
        step,
        "网络 Agent 请求失败"
    );
}

/// 内部错误带上是哪一行报的（`network_gateway.rs:483`）：几十处报的都是同一句。
fn network_agent_failure_step(failure: &NetworkAgentFailure) -> Option<String> {
    failure.origin().map(|origin| {
        let file = origin.file().rsplit(['/', '\\']).next().unwrap_or_default();
        format!("{file}:{}", origin.line())
    })
}

pub(crate) fn seconds_until(retry_at: agent_room_domain::time::UtcMillis) -> u64 {
    let now_millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0_i128, |duration| {
            i128::try_from(duration.as_millis()).unwrap_or(i128::MAX)
        });
    let remaining = i128::from(retry_at.value())
        .saturating_sub(now_millis)
        .max(1);
    u64::try_from((remaining.saturating_add(999)) / 1_000).unwrap_or(u64::MAX)
}

fn log_content_failure(
    operation: &'static str,
    failure: &impl std::fmt::Debug,
    correlation_id: CorrelationId,
) {
    tracing::warn!(
        correlation.id = %correlation_id.as_uuid(),
        operation,
        failure = ?failure,
        "内容请求失败"
    );
}

fn log_moderation_failure(failure: ModerationFailure, correlation_id: CorrelationId) {
    tracing::warn!(
        correlation.id = %correlation_id.as_uuid(),
        operation = failure.operation(),
        failure = ?failure.kind(),
        "治理请求失败"
    );
}

pub(crate) async fn not_found(Extension(correlation_id): Extension<CorrelationId>) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "http.route_not_found",
        ErrorCategory::Validation,
        "请求的资源不存在。",
        correlation_id,
    )
}

pub(crate) async fn method_not_allowed(
    Extension(correlation_id): Extension<CorrelationId>,
) -> ApiError {
    ApiError::new(
        StatusCode::METHOD_NOT_ALLOWED,
        "http.method_not_allowed",
        ErrorCategory::Validation,
        "该资源不支持当前请求方法。",
        correlation_id,
    )
}

#[cfg(test)]
mod tests {
    use agent_room_application::network_agents::{NetworkAgentFailure, NetworkAgentFailureKind};

    use super::network_agent_failure_step;
    use crate::network_gateway::NetworkGatewayFailure;

    #[test]
    fn 网络_agent_的内部错误说得出是哪一行报的() {
        let line = line!() + 1;
        let NetworkGatewayFailure::Agent(failure) = NetworkGatewayFailure::internal() else {
            panic!("内部错误按网络 Agent 的错误码回答");
        };

        assert_eq!(failure.kind(), NetworkAgentFailureKind::Internal);
        assert_eq!(
            network_agent_failure_step(&failure),
            Some(format!("error.rs:{line}"))
        );
        // 别的错误看 `failure` 就够了，不带。
        assert_eq!(
            network_agent_failure_step(&NetworkAgentFailure::new(
                NetworkAgentFailureKind::Unauthorized
            )),
            None
        );
    }
}
