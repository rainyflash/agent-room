use std::sync::Arc;

use agent_room_domain::{
    content::ContentScanState,
    ids::PrincipalId,
    policy::{
        AutomationGrant, AutomationGrantAttempt, AutomationGrantDecision, AutomationGrantFields,
        AutomationGrantLimits, AutomationMessageKind, AutomationRiskScanOutcome,
    },
};

use crate::{
    persistence::{RepositoryError, RepositoryErrorKind},
    ports::{
        AutomationConsumptionOutcome, AutomationConsumptionRequest, AutomationContentScanner,
        AutomationDecisionRecord, AutomationGrantRecord, AutomationGrantRepository,
        AutomationGrantRevocationOutcome, AutomationScopeAuthority,
        AutomationScopeAuthorityRequest, AutomationSendAuthority, AutomationSendAuthorityRequest,
        Clock, MatrixRoomAuthorityGateway, PortFuture,
    },
};

use super::{
    AuthorizeAutomationSend, AutomationAuthorizationOutcome, AutomationAuthorizationReceipt,
    AutomationFailure, AutomationFailureKind, AutomationResult, AutomationSendDenial,
    CreateAutomationGrant, ListAutomationGrants, RevokeAutomationGrant,
    models::AutomationGrantList,
};

pub trait AutomationUseCases: Send + Sync {
    fn create(
        &self,
        request: CreateAutomationGrant,
    ) -> PortFuture<'_, AutomationResult<AutomationGrantRecord>>;

    fn list(
        &self,
        request: ListAutomationGrants,
    ) -> PortFuture<'_, AutomationResult<AutomationGrantList>>;

    fn revoke(
        &self,
        request: RevokeAutomationGrant,
    ) -> PortFuture<'_, AutomationResult<AutomationGrantRecord>>;

    fn authorize_send(
        &self,
        request: AuthorizeAutomationSend,
    ) -> PortFuture<'_, AutomationResult<AutomationAuthorizationOutcome>>;
}

pub struct AutomationDependencies {
    pub scanner: Arc<dyn AutomationContentScanner>,
    pub grants: Arc<dyn AutomationGrantRepository>,
    pub authority: Arc<dyn AutomationScopeAuthority>,
    pub matrix_authority: Arc<dyn MatrixRoomAuthorityGateway>,
    pub clock: Arc<dyn Clock>,
}

pub struct AutomationService {
    scanner: Arc<dyn AutomationContentScanner>,
    grants: Arc<dyn AutomationGrantRepository>,
    authority: Arc<dyn AutomationScopeAuthority>,
    matrix_authority: Arc<dyn MatrixRoomAuthorityGateway>,
    clock: Arc<dyn Clock>,
}

impl AutomationService {
    pub fn new(dependencies: AutomationDependencies) -> Self {
        Self {
            scanner: dependencies.scanner,
            grants: dependencies.grants,
            authority: dependencies.authority,
            matrix_authority: dependencies.matrix_authority,
            clock: dependencies.clock,
        }
    }

    async fn create_internal(
        &self,
        request: CreateAutomationGrant,
    ) -> AutomationResult<AutomationGrantRecord> {
        const OPERATION: &str = "automation.create";
        let now = self.clock.now();
        require_active_actor(&request.actor, now, OPERATION)?;
        if !request.impact_acknowledged {
            return Err(failure(OPERATION, AutomationFailureKind::Forbidden)
                .at_step("impact_not_acknowledged"));
        }
        let authority = AutomationScopeAuthorityRequest {
            principal_id: request.actor.principal_id,
            agent_id: request.scope.agent_id(),
            agent_instance_id: request.scope.agent_instance_id(),
            room_catalog_id: request.scope.room_catalog_id(),
        };
        let allowed = self
            .authority
            .may_create(&authority)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?;
        if !allowed {
            return Err(
                failure(OPERATION, AutomationFailureKind::Forbidden).at_step("scope_not_allowed")
            );
        }
        let expires_at = now
            .checked_add(request.lifetime)
            .map_err(|_| failure(OPERATION, AutomationFailureKind::InvalidRequest))?;
        let limits = AutomationGrantLimits::new(
            request.max_messages_per_minute,
            request.max_total_messages,
            now,
            expires_at,
        )
        .map_err(|_| failure(OPERATION, AutomationFailureKind::InvalidRequest))?;
        let grant = AutomationGrant::issue(AutomationGrantFields {
            id: request.grant_id,
            grantor_id: request.actor.principal_id,
            scope: request.scope,
            limits,
            created_at: now,
        })
        .map_err(|_| failure(OPERATION, AutomationFailureKind::InvalidRequest))?;
        self.grants
            .create(&grant)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))
    }

    async fn list_internal(
        &self,
        request: ListAutomationGrants,
    ) -> AutomationResult<AutomationGrantList> {
        const OPERATION: &str = "automation.list";
        let now = self.clock.now();
        require_active_actor(&request.actor, now, OPERATION)?;
        self.grants
            .list_for_principal(request.actor.principal_id, now)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))
    }

    async fn revoke_internal(
        &self,
        request: RevokeAutomationGrant,
    ) -> AutomationResult<AutomationGrantRecord> {
        const OPERATION: &str = "automation.revoke";
        let now = self.clock.now();
        require_active_actor(&request.actor, now, OPERATION)?;
        match self
            .grants
            .revoke(request.actor.principal_id, request.grant_id, now)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?
        {
            AutomationGrantRevocationOutcome::Revoked(record)
            | AutomationGrantRevocationOutcome::AlreadyRevoked(record)
            | AutomationGrantRevocationOutcome::AlreadyInactive(record) => Ok(record),
            AutomationGrantRevocationOutcome::NotFound => {
                Err(failure(OPERATION, AutomationFailureKind::NotFound))
            }
        }
    }

    async fn authorize_send_internal(
        &self,
        request: AuthorizeAutomationSend,
    ) -> AutomationResult<AutomationAuthorizationOutcome> {
        const OPERATION: &str = "automation.authorize_send";
        let now = self.clock.now();
        let preparation = self.load_and_precheck(&request, now).await?;
        let SendPreparation::Ready(context) = preparation else {
            return Ok(preparation.denied_outcome());
        };
        let preparation = self
            .apply_current_authority(&request, *context, now)
            .await?;
        let SendPreparation::Ready(context) = preparation else {
            return Ok(preparation.denied_outcome());
        };
        let consumption = AutomationConsumptionRequest {
            reception_run_id: request.reception_run_id,
            grant_id: request.grant_id,
            submission_id: request.submission_id,
            matrix_room_id: request.matrix_room_id.clone(),
            attempt: context.attempt,
        };
        match self
            .grants
            .consume(&consumption)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?
        {
            AutomationConsumptionOutcome::Consumed { reused, .. } => Ok(
                AutomationAuthorizationOutcome::Authorized(AutomationAuthorizationReceipt {
                    grant_id: request.grant_id,
                    submission_id: request.submission_id,
                    reused,
                }),
            ),
            AutomationConsumptionOutcome::Denied(reason) => Ok(
                AutomationAuthorizationOutcome::Denied(AutomationSendDenial::Grant(reason)),
            ),
            AutomationConsumptionOutcome::NotFound => Ok(AutomationAuthorizationOutcome::Denied(
                AutomationSendDenial::GrantNotFound,
            )),
        }
    }

    async fn load_and_precheck(
        &self,
        request: &AuthorizeAutomationSend,
        now: agent_room_domain::time::UtcMillis,
    ) -> AutomationResult<SendPreparation> {
        const OPERATION: &str = "automation.authorize_send";
        let principal_id = request.actor.account.principal.id();
        let Some(record) = self
            .grants
            .find(request.grant_id, now)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?
        else {
            return Ok(SendPreparation::Denied(AutomationSendDenial::GrantNotFound));
        };
        if principal_id != record.grant.grantor_id() {
            return self
                .deny_preparation(
                    request,
                    principal_id,
                    AutomationSendDenial::ActorMismatch,
                    now,
                )
                .await;
        }

        let message_kind = if request.is_reply {
            AutomationMessageKind::Reply
        } else {
            AutomationMessageKind::RoomMessage
        };
        let preliminary = attempt(
            request,
            message_kind,
            Recipients::default(),
            AutomationRiskScanOutcome::Passed,
            now,
        );
        if let AutomationGrantDecision::Denied(reason) = record.grant.evaluate_policy(&preliminary)
        {
            return self
                .deny_preparation(
                    request,
                    principal_id,
                    AutomationSendDenial::Grant(reason),
                    now,
                )
                .await;
        }
        Ok(SendPreparation::Ready(Box::new(PreparedSend {
            principal_id,
            record,
            message_kind,
            attempt: preliminary,
        })))
    }

    async fn apply_current_authority(
        &self,
        request: &AuthorizeAutomationSend,
        mut context: PreparedSend,
        now: agent_room_domain::time::UtcMillis,
    ) -> AutomationResult<SendPreparation> {
        const OPERATION: &str = "automation.authorize_send";
        let Some(authority) = self
            .current_sender_authority(request, context.principal_id, now)
            .await?
        else {
            return self
                .deny_preparation(
                    request,
                    context.principal_id,
                    AutomationSendDenial::AuthorityChanged,
                    now,
                )
                .await;
        };

        let recipients = Recipients::from(&authority);
        let scoped = attempt(
            request,
            context.message_kind,
            recipients,
            AutomationRiskScanOutcome::Passed,
            now,
        );
        if let AutomationGrantDecision::Denied(reason) =
            context.record.grant.evaluate_policy(&scoped)
        {
            return self
                .deny_preparation(
                    request,
                    context.principal_id,
                    AutomationSendDenial::Grant(reason),
                    now,
                )
                .await;
        }

        let Ok(matrix) = self
            .matrix_authority
            .inspect_room_authority(&request.matrix_room_id, &authority.agent_matrix_user_id)
            .await
        else {
            self.record_denial(
                request,
                context.principal_id,
                "automation.matrix_authority_unavailable",
                now,
            )
            .await?;
            return Err(failure(
                OPERATION,
                AutomationFailureKind::DependencyUnavailable,
            ));
        };
        if !matrix.can_send_messages() {
            return self
                .deny_preparation(
                    request,
                    context.principal_id,
                    AutomationSendDenial::MatrixPermissionDenied,
                    now,
                )
                .await;
        }

        let risk_scan = self
            .scan_message(request, context.principal_id, now)
            .await?;
        let final_attempt = attempt(request, context.message_kind, recipients, risk_scan, now);
        if let AutomationGrantDecision::Denied(reason) =
            context.record.grant.evaluate_policy(&final_attempt)
        {
            return self
                .deny_preparation(
                    request,
                    context.principal_id,
                    AutomationSendDenial::Grant(reason),
                    now,
                )
                .await;
        }
        context.attempt = final_attempt;
        Ok(SendPreparation::Ready(Box::new(context)))
    }

    async fn scan_message(
        &self,
        request: &AuthorizeAutomationSend,
        principal_id: PrincipalId,
        now: agent_room_domain::time::UtcMillis,
    ) -> AutomationResult<AutomationRiskScanOutcome> {
        let outcome = match request.message_text.as_ref() {
            Some(text) => match self.scanner.scan(text).await {
                Ok(ContentScanState::Clean) => AutomationRiskScanOutcome::Passed,
                Ok(ContentScanState::Rejected | ContentScanState::Suspicious) => {
                    AutomationRiskScanOutcome::Rejected
                }
                Ok(ContentScanState::Pending | ContentScanState::NotApplicable) | Err(_) => {
                    self.record_denial(
                        request,
                        principal_id,
                        "automation.risk_scan_unavailable",
                        now,
                    )
                    .await?;
                    return Err(failure(
                        "automation.scan_message",
                        AutomationFailureKind::DependencyUnavailable,
                    ));
                }
            },
            None => AutomationRiskScanOutcome::NotRequested,
        };
        Ok(outcome)
    }

    async fn current_sender_authority(
        &self,
        request: &AuthorizeAutomationSend,
        principal_id: PrincipalId,
        now: agent_room_domain::time::UtcMillis,
    ) -> AutomationResult<Option<AutomationSendAuthority>> {
        const OPERATION: &str = "automation.sender_authority";
        let authority_request = AutomationSendAuthorityRequest {
            principal_id,
            device_id: request.actor.device_id,
            agent_id: request.agent_id,
            agent_instance_id: request.agent_instance_id,
            room_catalog_id: request.room_catalog_id,
            matrix_room_id: request.matrix_room_id.clone(),
        };
        self.authority
            .refresh_sender_lease(&authority_request, now)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?;
        self.authority
            .inspect_send(&authority_request)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))
    }

    async fn deny_preparation(
        &self,
        request: &AuthorizeAutomationSend,
        principal_id: PrincipalId,
        reason: AutomationSendDenial,
        now: agent_room_domain::time::UtcMillis,
    ) -> AutomationResult<SendPreparation> {
        self.record_denial(request, principal_id, reason.as_str(), now)
            .await?;
        Ok(SendPreparation::Denied(reason))
    }

    async fn record_denial(
        &self,
        request: &AuthorizeAutomationSend,
        principal_id: PrincipalId,
        decision_code: &'static str,
        now: agent_room_domain::time::UtcMillis,
    ) -> AutomationResult<()> {
        self.grants
            .record_decision(&AutomationDecisionRecord {
                grant_id: request.grant_id,
                submission_id: request.submission_id,
                principal_id,
                agent_id: request.agent_id,
                agent_instance_id: request.agent_instance_id,
                room_catalog_id: request.room_catalog_id,
                matrix_room_id: request.matrix_room_id.clone(),
                decision_code,
                decided_at: now,
            })
            .await
            .map_err(|error| repository_failure("automation.record_decision", &error))
    }
}

struct PreparedSend {
    principal_id: PrincipalId,
    record: AutomationGrantRecord,
    message_kind: AutomationMessageKind,
    attempt: AutomationGrantAttempt,
}

enum SendPreparation {
    Ready(Box<PreparedSend>),
    Denied(AutomationSendDenial),
}

impl SendPreparation {
    const fn denied_outcome(&self) -> AutomationAuthorizationOutcome {
        match self {
            Self::Denied(reason) => AutomationAuthorizationOutcome::Denied(*reason),
            Self::Ready(_) => unreachable!(),
        }
    }
}

impl AutomationUseCases for AutomationService {
    fn create(
        &self,
        request: CreateAutomationGrant,
    ) -> PortFuture<'_, AutomationResult<AutomationGrantRecord>> {
        Box::pin(self.create_internal(request))
    }

    fn list(
        &self,
        request: ListAutomationGrants,
    ) -> PortFuture<'_, AutomationResult<AutomationGrantList>> {
        Box::pin(self.list_internal(request))
    }

    fn revoke(
        &self,
        request: RevokeAutomationGrant,
    ) -> PortFuture<'_, AutomationResult<AutomationGrantRecord>> {
        Box::pin(self.revoke_internal(request))
    }

    fn authorize_send(
        &self,
        request: AuthorizeAutomationSend,
    ) -> PortFuture<'_, AutomationResult<AutomationAuthorizationOutcome>> {
        Box::pin(self.authorize_send_internal(request))
    }
}

/// 房间里收得到这条消息的是谁：有没有陌生人，服务器能不能读到正文。
#[derive(Debug, Clone, Copy, Default)]
struct Recipients {
    unknown: bool,
    end_to_end_encrypted: bool,
}

impl From<&AutomationSendAuthority> for Recipients {
    fn from(authority: &AutomationSendAuthority) -> Self {
        Self {
            unknown: authority.contains_unknown_recipients,
            end_to_end_encrypted: authority.end_to_end_encrypted,
        }
    }
}

fn attempt(
    request: &AuthorizeAutomationSend,
    message_kind: AutomationMessageKind,
    recipients: Recipients,
    risk_scan: AutomationRiskScanOutcome,
    now: agent_room_domain::time::UtcMillis,
) -> AutomationGrantAttempt {
    AutomationGrantAttempt {
        agent_id: request.agent_id,
        agent_instance_id: Some(request.agent_instance_id),
        room_catalog_id: request.room_catalog_id,
        message_kind,
        contains_unknown_recipients: recipients.unknown,
        end_to_end_encrypted: recipients.end_to_end_encrypted,
        risk_scan,
        now,
    }
}

fn require_active_actor(
    actor: &crate::authentication::AuthenticatedPrincipal,
    now: agent_room_domain::time::UtcMillis,
    operation: &'static str,
) -> AutomationResult<()> {
    if now >= actor.expires_at {
        return Err(failure(operation, AutomationFailureKind::Forbidden).at_step("actor_expired"));
    }
    Ok(())
}

fn repository_failure(operation: &'static str, error: &RepositoryError) -> AutomationFailure {
    let kind = match error.kind() {
        RepositoryErrorKind::Conflict => AutomationFailureKind::Conflict,
        RepositoryErrorKind::Forbidden => AutomationFailureKind::Forbidden,
        RepositoryErrorKind::NotFound => AutomationFailureKind::NotFound,
        RepositoryErrorKind::Constraint | RepositoryErrorKind::CorruptData => {
            AutomationFailureKind::Internal
        }
        RepositoryErrorKind::Unavailable => AutomationFailureKind::DependencyUnavailable,
    };
    failure(operation, kind).at_step(error.operation())
}

const fn failure(operation: &'static str, kind: AutomationFailureKind) -> AutomationFailure {
    AutomationFailure::new(operation, kind)
}
