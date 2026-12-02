use std::sync::Arc;

use agent_room_domain::{
    ids::{AuditEventId, ModerationActionId, PrincipalId, RoomCatalogId},
    moderation::{
        ModerationAction, ModerationActionKind, ModerationActionStatus, ModerationAuditEvent,
        ModerationAuditOutcome, ModerationCase, ModerationCaseOutcome, ModerationRole,
        ModerationTarget, ModerationTargetKind,
    },
    rooms::RoomCatalogKind,
};
use uuid::Uuid;

use crate::{
    persistence::{RepositoryError, RepositoryErrorKind},
    ports::{
        Clock, MatrixEventId, MatrixFailure, MatrixFailureKind, MatrixOperation, MatrixResult,
        MatrixRoomId, ModerationActionReservationOutcome, ModerationAuthority,
        ModerationEffectGateway, ModerationEffectTarget, ModerationExpiryRepository,
        ModerationIdentifierFactory, ModerationMemberGateway, ModerationMemberRefusal,
        ModerationMuteLedger, ModerationReportPolicy, ModerationReportSubmissionOutcome,
        ModerationRepository, ModerationRoomContext, PortFuture, PublicModerationCase,
    },
};

use super::{
    ApplyModerationAction, CloseModerationCase, InspectModerationCapabilities, ListModerationAudit,
    ListMyModerationCases, ListPublicModerationCases, ListRoomModeration, ListRoomModerationCases,
    ModerationCapabilities, ModerationFailure, ModerationFailureKind, ModerationResult,
    ReverseModerationAction, SubmitModerationReport,
};

const MAXIMUM_AUDIT_PAGE: u16 = 200;
/// 平台的举报队列一次最多给这么多条，最早的在前；处理掉前面的，后面的就上来了。
const MAXIMUM_PUBLIC_CASES: u16 = 200;

pub trait ModerationUseCases: Send + Sync {
    fn inspect_capabilities(
        &self,
        request: InspectModerationCapabilities,
    ) -> PortFuture<'_, ModerationResult<ModerationCapabilities>>;

    fn submit_report(
        &self,
        request: SubmitModerationReport,
    ) -> PortFuture<'_, ModerationResult<ModerationCase>>;

    fn list_my_cases(
        &self,
        request: ListMyModerationCases,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationCase>>>;

    fn list_room_cases(
        &self,
        request: ListRoomModerationCases,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationCase>>>;

    /// 不是平台治理的人回 `None`（网页凭这个决定显不显示“举报”这一栏，不当作错误）。
    fn list_public_cases(
        &self,
        request: ListPublicModerationCases,
    ) -> PortFuture<'_, ModerationResult<Option<Vec<PublicModerationCase>>>>;

    fn close_case(
        &self,
        request: CloseModerationCase,
    ) -> PortFuture<'_, ModerationResult<ModerationCase>>;

    fn apply_action(
        &self,
        request: ApplyModerationAction,
    ) -> PortFuture<'_, ModerationResult<ModerationAction>>;

    fn reverse_action(
        &self,
        request: ReverseModerationAction,
    ) -> PortFuture<'_, ModerationResult<ModerationAction>>;

    fn list_room_actions(
        &self,
        request: ListRoomModeration,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationAction>>>;

    fn list_audit(
        &self,
        request: ListModerationAudit,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationAuditEvent>>>;
}

pub struct ModerationDependencies {
    pub repository: Arc<dyn ModerationRepository>,
    pub authority: Arc<dyn ModerationAuthority>,
    /// 到期自动解除用的读取，不看权限。
    pub expiry: Arc<dyn ModerationExpiryRepository>,
    /// 结束禁言之前读这个人此刻的禁言情况，同一个人一次只做一个。
    pub mutes: Arc<dyn ModerationMuteLedger>,
    pub effects: Arc<dyn ModerationEffectGateway>,
    /// 私人房间里的踢出、封禁照成员一节那一套落。
    pub members: Arc<dyn ModerationMemberGateway>,
    pub identifiers: Arc<dyn ModerationIdentifierFactory>,
    pub clock: Arc<dyn Clock>,
    pub report_policy: ModerationReportPolicy,
}

pub struct ModerationService {
    pub(super) repository: Arc<dyn ModerationRepository>,
    pub(super) authority: Arc<dyn ModerationAuthority>,
    pub(super) expiry: Arc<dyn ModerationExpiryRepository>,
    pub(super) mutes: Arc<dyn ModerationMuteLedger>,
    effects: Arc<dyn ModerationEffectGateway>,
    members: Arc<dyn ModerationMemberGateway>,
    pub(super) identifiers: Arc<dyn ModerationIdentifierFactory>,
    pub(super) clock: Arc<dyn Clock>,
    report_policy: ModerationReportPolicy,
}

impl ModerationService {
    pub fn new(dependencies: ModerationDependencies) -> Self {
        Self {
            repository: dependencies.repository,
            authority: dependencies.authority,
            expiry: dependencies.expiry,
            mutes: dependencies.mutes,
            effects: dependencies.effects,
            members: dependencies.members,
            identifiers: dependencies.identifiers,
            clock: dependencies.clock,
            report_policy: dependencies.report_policy,
        }
    }

    async fn inspect_capabilities_internal(
        &self,
        request: InspectModerationCapabilities,
    ) -> ModerationResult<ModerationCapabilities> {
        const OPERATION: &str = "moderation.inspect_capabilities";
        require_active_actor(&request.actor, self.clock.now(), OPERATION)?;
        let target = ModerationTarget::new(
            ModerationTargetKind::Room,
            request.room_catalog_id.to_string(),
        )
        .map_err(|_| failure(OPERATION, ModerationFailureKind::Internal))?;
        let room_context = self
            .authority
            .inspect_room(request.actor.principal_id, request.room_catalog_id, &target)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?
            .ok_or_else(|| failure(OPERATION, ModerationFailureKind::NotFound))?;
        let platform_role = self
            .authority
            .platform_role(request.actor.principal_id)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?;
        Ok(ModerationCapabilities {
            can_moderate_room: room_context.role.can_moderate_room(),
            can_read_audit: platform_role.can_read_audit(),
        })
    }

    async fn submit_report_internal(
        &self,
        request: SubmitModerationReport,
    ) -> ModerationResult<ModerationCase> {
        const OPERATION: &str = "moderation.submit_report";
        let now = self.clock.now();
        require_active_actor(&request.actor, now, OPERATION)?;
        let allowed = self
            .authority
            .may_report(
                request.actor.principal_id,
                &request.target,
                request.evidence.room_catalog_id(),
            )
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?;
        if !allowed {
            return Err(failure(OPERATION, ModerationFailureKind::Forbidden));
        }
        let case = ModerationCase::open(
            request.case_id,
            request.actor.principal_id,
            request.target,
            request.reason,
            request.description,
            request.evidence,
            now,
        )
        .map_err(|_| failure(OPERATION, ModerationFailureKind::InvalidRequest))?;
        let correlation_id = self.identifiers.moderation_audit_event_id();
        let audit = audit_event(
            self.identifiers.moderation_audit_event_id(),
            correlation_id,
            &request.actor,
            "moderation.report.created",
            case.target().clone(),
            ModerationAuditOutcome::Allowed,
            Some(case.reason()),
            case.evidence().room_catalog_id(),
            now,
            OPERATION,
        )?;
        match self
            .repository
            .submit_case(&case, &audit, self.report_policy)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?
        {
            ModerationReportSubmissionOutcome::Created(case)
            | ModerationReportSubmissionOutcome::Existing(case) => Ok(case),
            ModerationReportSubmissionOutcome::RateLimited { retry_at } => {
                Err(ModerationFailure::rate_limited(OPERATION, retry_at))
            }
        }
    }

    async fn list_my_cases_internal(
        &self,
        request: ListMyModerationCases,
    ) -> ModerationResult<Vec<ModerationCase>> {
        const OPERATION: &str = "moderation.list_my_cases";
        require_active_actor(&request.actor, self.clock.now(), OPERATION)?;
        self.repository
            .list_cases_for_reporter(request.actor.principal_id)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))
    }

    async fn list_room_cases_internal(
        &self,
        request: ListRoomModerationCases,
    ) -> ModerationResult<Vec<ModerationCase>> {
        const OPERATION: &str = "moderation.list_room_cases";
        require_active_actor(&request.actor, self.clock.now(), OPERATION)?;
        self.require_room_moderator(&request.actor, request.room_catalog_id, OPERATION)
            .await?;
        self.repository
            .list_room_cases(request.room_catalog_id)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))
    }

    async fn list_public_cases_internal(
        &self,
        request: ListPublicModerationCases,
    ) -> ModerationResult<Option<Vec<PublicModerationCase>>> {
        const OPERATION: &str = "moderation.list_public_cases";
        require_active_actor(&request.actor, self.clock.now(), OPERATION)?;
        let role = self
            .authority
            .platform_role(request.actor.principal_id)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?;
        if role != ModerationRole::PlatformModerator {
            return Ok(None);
        }
        self.repository
            .list_open_public_cases(MAXIMUM_PUBLIC_CASES)
            .await
            .map(Some)
            .map_err(|error| repository_failure(OPERATION, &error))
    }

    async fn close_case_internal(
        &self,
        request: CloseModerationCase,
    ) -> ModerationResult<ModerationCase> {
        const OPERATION: &str = "moderation.close_case";
        let now = self.clock.now();
        require_active_actor(&request.actor, now, OPERATION)?;
        let mut case = self
            .repository
            .find_case(request.case_id)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?
            .ok_or_else(|| failure(OPERATION, ModerationFailureKind::NotFound))?;
        // 平台治理的人哪条都能结；房间的管理者只结自己房间里的。没记房间的举报只有平台能结。
        let platform = self
            .authority
            .platform_role(request.actor.principal_id)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?;
        if platform != ModerationRole::PlatformModerator {
            let room = case
                .evidence()
                .room_catalog_id()
                .ok_or_else(|| failure(OPERATION, ModerationFailureKind::Forbidden))?;
            self.require_room_moderator(&request.actor, room, OPERATION)
                .await?;
        }
        let changed = case
            .close(request.outcome, now)
            .map_err(|_| failure(OPERATION, ModerationFailureKind::InvalidRequest))?;
        if !changed {
            return Ok(case);
        }
        let action = match request.outcome {
            ModerationCaseOutcome::Resolved => "moderation.report.resolved",
            ModerationCaseOutcome::Dismissed => "moderation.report.dismissed",
        };
        let audit = audit_event(
            self.identifiers.moderation_audit_event_id(),
            self.identifiers.moderation_audit_event_id(),
            &request.actor,
            action,
            case.target().clone(),
            ModerationAuditOutcome::Allowed,
            Some(case.reason()),
            case.evidence().room_catalog_id(),
            now,
            OPERATION,
        )?;
        self.repository
            .close_case(&case, &audit)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?
            .ok_or_else(|| failure(OPERATION, ModerationFailureKind::NotFound))
    }

    async fn apply_action_internal(
        &self,
        request: ApplyModerationAction,
    ) -> ModerationResult<ModerationAction> {
        const OPERATION: &str = "moderation.apply_action";
        let now = self.clock.now();
        require_recent_actor(&request.actor, now, request.impact_acknowledged, OPERATION)?;
        let context = self
            .authorized_room_context(
                &request.actor,
                request.room_catalog_id,
                &request.target,
                request.kind,
                OPERATION,
            )
            .await?;
        self.require_owner_over_admin(
            request.actor.principal_id,
            &context,
            request.room_catalog_id,
            request.kind,
            &request.target,
            OPERATION,
        )
        .await?;
        self.require_matching_case(request.case_id, &request.target, OPERATION)
            .await?;
        // 先找好落到哪些分片再预留：消息不在这个房间里时直接说找不到，不留一条失败的动作。
        let rooms = self
            .effect_rooms(&context, request.kind, &request.target, OPERATION)
            .await?;
        self.check_members(
            &context,
            request.room_catalog_id,
            request.kind,
            &request.target,
            OPERATION,
        )
        .await?;
        let action = ModerationAction::reserve(
            request.action_id,
            request.case_id,
            request.actor.principal_id,
            request.room_catalog_id,
            request.kind,
            request.target,
            request.reason,
            now,
            request.expires_at,
        )
        .map_err(|_| failure(OPERATION, ModerationFailureKind::InvalidRequest))?;
        let correlation_id = self.identifiers.moderation_audit_event_id();
        let requested_audit = self.action_audit(
            &action,
            "moderation.action.requested",
            ModerationAuditOutcome::Allowed,
            correlation_id,
            now,
            OPERATION,
        )?;
        let action = match self
            .repository
            .reserve_action(&action, &requested_audit)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?
        {
            ModerationActionReservationOutcome::Reserved(action) => action,
            ModerationActionReservationOutcome::Existing(existing) => return Ok(existing),
        };
        let applied = self.land_effects(&action, &context, &rooms).await;
        self.finish_applied(action, applied, correlation_id, OPERATION)
            .await
    }

    /// 记下副作用的结果：每个分片都落了就是已应用；有一个没落就记成失败，照实报依赖不可用。
    pub(super) async fn finish_applied(
        &self,
        mut action: ModerationAction,
        applied: MatrixResult<()>,
        correlation_id: AuditEventId,
        operation: &'static str,
    ) -> ModerationResult<ModerationAction> {
        match applied {
            Ok(()) => {
                action
                    .mark_applied()
                    .map_err(|_| failure(operation, ModerationFailureKind::Internal))?;
                let audit = self.action_audit(
                    &action,
                    "moderation.action.applied",
                    ModerationAuditOutcome::Allowed,
                    correlation_id,
                    self.clock.now(),
                    operation,
                )?;
                self.repository
                    .finalize_action(&action, &audit)
                    .await
                    .map_err(|error| repository_failure(operation, &error))
            }
            Err(matrix_failure) => {
                action
                    .mark_failed(matrix_failure_code(matrix_failure))
                    .map_err(|_| failure(operation, ModerationFailureKind::Internal))?;
                let audit = self.action_audit(
                    &action,
                    "moderation.action.failed",
                    ModerationAuditOutcome::Failed,
                    correlation_id,
                    self.clock.now(),
                    operation,
                )?;
                self.repository
                    .finalize_action(&action, &audit)
                    .await
                    .map_err(|error| repository_failure(operation, &error))?;
                Err(failure(
                    operation,
                    ModerationFailureKind::DependencyUnavailable,
                ))
            }
        }
    }

    /// 这个动作落到哪些分片。公开大厅人多了会分成好几个分片，每个是一个 Matrix 房间：隐藏写进
    /// 消息所在的那一个；禁言、踢出、封禁管的是人，每个活跃分片都要落，不然换个分片照样说话、
    /// 照样进来。
    pub(super) async fn effect_rooms(
        &self,
        context: &ModerationRoomContext,
        kind: ModerationActionKind,
        target: &ModerationTarget,
        operation: &'static str,
    ) -> ModerationResult<Vec<MatrixRoomId>> {
        if context.matrix_room_ids.is_empty() {
            return Err(failure(operation, ModerationFailureKind::NotFound));
        }
        match kind {
            ModerationActionKind::Hide => Ok(vec![
                self.event_room(&context.matrix_room_ids, target, operation)
                    .await?,
            ]),
            ModerationActionKind::Mute | ModerationActionKind::Kick | ModerationActionKind::Ban => {
                Ok(context.matrix_room_ids.clone())
            }
        }
    }

    /// 消息在哪个分片。只有一个分片时不用找；有好几个时以应用服务账号挨个问，最活跃的先问。都说
    /// 没有就是找不到；有分片问不了、别的又都没有时照实报依赖不可用，不当成没有。
    async fn event_room(
        &self,
        rooms: &[MatrixRoomId],
        target: &ModerationTarget,
        operation: &'static str,
    ) -> ModerationResult<MatrixRoomId> {
        if let [only] = rooms {
            return Ok(only.clone());
        }
        let event_id = MatrixEventId::new(target.reference())
            .map_err(|_| failure(operation, ModerationFailureKind::NotFound))?;
        let mut unavailable = false;
        for room in rooms {
            match self.effects.contains_event(room, &event_id).await {
                Ok(true) => return Ok(room.clone()),
                Ok(false) => {}
                Err(_) => unavailable = true,
            }
        }
        Err(failure(
            operation,
            if unavailable {
                ModerationFailureKind::DependencyUnavailable
            } else {
                ModerationFailureKind::NotFound
            },
        ))
    }

    /// 一个分片一个分片地落，哪个没落成就停下交回它的失败。已经落了的不撤：这些副作用都能重放，
    /// 管理员再做一次时，已经落了的分片什么也不变。
    pub(super) async fn apply_effects(
        &self,
        action: &ModerationAction,
        context: &ModerationRoomContext,
        rooms: &[MatrixRoomId],
    ) -> MatrixResult<()> {
        if through_members(context, action.kind()) {
            let target = member_target(action.target()).ok_or_else(|| member_failure(action))?;
            return self
                .members
                .apply(action.kind(), action.room_catalog_id(), target)
                .await;
        }
        for room in rooms {
            let target = effect_target(context, room, action.target().clone());
            self.effects.apply(action, &target).await?;
        }
        Ok(())
    }

    /// 撤回和到期解除共用：一个分片一个分片地撤，哪个没撤成就停下交回它的失败。这些撤销都能重放，
    /// 下次再撤时已经撤了的分片什么也不变。
    pub(super) async fn reverse_effects(
        &self,
        action: &ModerationAction,
        context: &ModerationRoomContext,
        rooms: &[MatrixRoomId],
    ) -> MatrixResult<()> {
        if through_members(context, action.kind()) {
            let target = member_target(action.target()).ok_or_else(|| member_failure(action))?;
            return self
                .members
                .reverse(action.kind(), action.room_catalog_id(), target)
                .await;
        }
        for room in rooms {
            let target = effect_target(context, room, action.target().clone());
            self.effects.reverse(action, &target).await?;
        }
        Ok(())
    }

    /// 私人房间里的踢出、封禁落之前先看照成员一节那一套做不做得了：房主动不了，不在房间里的人踢不了，
    /// 房间归档了什么也做不了。别的动作不看。
    pub(super) async fn check_members(
        &self,
        context: &ModerationRoomContext,
        room_catalog_id: RoomCatalogId,
        kind: ModerationActionKind,
        target: &ModerationTarget,
        operation: &'static str,
    ) -> ModerationResult<()> {
        match self
            .member_refusal(context, room_catalog_id, kind, target, operation)
            .await?
        {
            None => Ok(()),
            Some(ModerationMemberRefusal::Owner) => {
                Err(failure(operation, ModerationFailureKind::Forbidden))
            }
            Some(ModerationMemberRefusal::NotInRoom) => {
                Err(failure(operation, ModerationFailureKind::Conflict))
            }
            Some(ModerationMemberRefusal::RoomUnavailable) => {
                Err(failure(operation, ModerationFailureKind::NotFound))
            }
        }
    }

    /// 照成员一节那一套为什么做不了；不走成员记录的动作总是做得了。
    pub(super) async fn member_refusal(
        &self,
        context: &ModerationRoomContext,
        room_catalog_id: RoomCatalogId,
        kind: ModerationActionKind,
        target: &ModerationTarget,
        operation: &'static str,
    ) -> ModerationResult<Option<ModerationMemberRefusal>> {
        if !through_members(context, kind) {
            return Ok(None);
        }
        let principal = member_target(target)
            .ok_or_else(|| failure(operation, ModerationFailureKind::InvalidRequest))?;
        self.members
            .check(kind, room_catalog_id, principal)
            .await
            .map_err(|error| repository_failure(operation, &error))
    }

    async fn reverse_action_internal(
        &self,
        request: ReverseModerationAction,
    ) -> ModerationResult<ModerationAction> {
        const OPERATION: &str = "moderation.reverse_action";
        let now = self.clock.now();
        require_recent_actor(&request.actor, now, request.impact_acknowledged, OPERATION)?;
        let action = self
            .repository
            .find_action(request.action_id)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?
            .ok_or_else(|| failure(OPERATION, ModerationFailureKind::NotFound))?;
        if action.status() == ModerationActionStatus::Reversed {
            return Ok(action);
        }
        let context = self
            .authorized_room_context(
                &request.actor,
                action.room_catalog_id(),
                action.target(),
                action.kind(),
                OPERATION,
            )
            .await?;
        self.require_owner_over_admin(
            request.actor.principal_id,
            &context,
            action.room_catalog_id(),
            action.kind(),
            action.target(),
            OPERATION,
        )
        .await?;
        // 撤禁言先看这个人此刻该不该禁着：还有别的禁言在生效时不解，私人房间看他此刻的发言权。
        if action.kind() == ModerationActionKind::Mute {
            return self.reverse_mute(action, OPERATION).await;
        }
        // 撤销照当下的分片重新找：隐藏回到消息所在的分片，管人的动作在每个活跃分片上撤。
        let rooms = self
            .effect_rooms(&context, action.kind(), action.target(), OPERATION)
            .await?;
        if self
            .reverse_effects(&action, &context, &rooms)
            .await
            .is_err()
        {
            return Err(self.reverse_failed(&action, OPERATION).await);
        }
        self.record_reversed(action, OPERATION).await
    }

    /// 撤回时 Matrix 没撤成：写一条 `moderation.action.reverse_failed`，照实报依赖不可用。
    pub(super) async fn reverse_failed(
        &self,
        action: &ModerationAction,
        operation: &'static str,
    ) -> ModerationFailure {
        let audit = match self.action_audit(
            action,
            "moderation.action.reverse_failed",
            ModerationAuditOutcome::Failed,
            self.identifiers.moderation_audit_event_id(),
            self.clock.now(),
            operation,
        ) {
            Ok(audit) => audit,
            Err(failure) => return failure,
        };
        match self.repository.append_audit(&audit).await {
            Ok(()) => failure(operation, ModerationFailureKind::DependencyUnavailable),
            Err(error) => repository_failure(operation, &error),
        }
    }

    /// 副作用撤完以后记成撤回，写 `moderation.action.reversed`。
    pub(super) async fn record_reversed(
        &self,
        mut action: ModerationAction,
        operation: &'static str,
    ) -> ModerationResult<ModerationAction> {
        action
            .reverse(self.clock.now())
            .map_err(|_| failure(operation, ModerationFailureKind::Conflict))?;
        let correlation_id = self.identifiers.moderation_audit_event_id();
        let audit = self.action_audit(
            &action,
            "moderation.action.reversed",
            ModerationAuditOutcome::Allowed,
            correlation_id,
            self.clock.now(),
            operation,
        )?;
        match self.repository.finalize_action(&action, &audit).await {
            Ok(reversed) => Ok(reversed),
            Err(error) => self.ended_meanwhile(action.id(), &error, operation).await,
        }
    }

    /// 撤回落库时动作已经被撤掉了：多半是刚好到期、定时任务先一步解除了，或者另一个管理员同时点了
    /// 撤回。已经撤销的就照实交回当前记录，不当成冲突报给管理员。
    pub(super) async fn ended_meanwhile(
        &self,
        action_id: ModerationActionId,
        error: &RepositoryError,
        operation: &'static str,
    ) -> ModerationResult<ModerationAction> {
        if error.kind() == RepositoryErrorKind::Conflict
            && let Some(current) = self
                .repository
                .find_action(action_id)
                .await
                .map_err(|error| repository_failure(operation, &error))?
            && current.status() == ModerationActionStatus::Reversed
        {
            return Ok(current);
        }
        Err(repository_failure(operation, error))
    }

    async fn list_room_actions_internal(
        &self,
        request: ListRoomModeration,
    ) -> ModerationResult<Vec<ModerationAction>> {
        const OPERATION: &str = "moderation.list_room_actions";
        require_active_actor(&request.actor, self.clock.now(), OPERATION)?;
        self.require_room_moderator(&request.actor, request.room_catalog_id, OPERATION)
            .await?;
        self.repository
            .list_room_actions(request.room_catalog_id)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))
    }

    pub(super) async fn require_room_moderator(
        &self,
        actor: &crate::authentication::AuthenticatedPrincipal,
        room_catalog_id: RoomCatalogId,
        operation: &'static str,
    ) -> ModerationResult<()> {
        let target = ModerationTarget::new(ModerationTargetKind::Room, room_catalog_id.to_string())
            .map_err(|_| failure(operation, ModerationFailureKind::Internal))?;
        let context = self
            .authority
            .inspect_room(actor.principal_id, room_catalog_id, &target)
            .await
            .map_err(|error| repository_failure(operation, &error))?
            .ok_or_else(|| failure(operation, ModerationFailureKind::NotFound))?;
        if !context.role.can_moderate_room() {
            return Err(failure(operation, ModerationFailureKind::Forbidden));
        }
        Ok(())
    }

    async fn list_audit_internal(
        &self,
        request: ListModerationAudit,
    ) -> ModerationResult<Vec<ModerationAuditEvent>> {
        const OPERATION: &str = "moderation.list_audit";
        require_active_actor(&request.actor, self.clock.now(), OPERATION)?;
        if request.limit == 0 || request.limit > MAXIMUM_AUDIT_PAGE {
            return Err(failure(OPERATION, ModerationFailureKind::InvalidRequest));
        }
        let role = self
            .authority
            .platform_role(request.actor.principal_id)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))?;
        if !role.can_read_audit() {
            return Err(failure(OPERATION, ModerationFailureKind::Forbidden));
        }
        self.repository
            .list_audit(request.room_catalog_id, request.limit)
            .await
            .map_err(|error| repository_failure(OPERATION, &error))
    }

    async fn authorized_room_context(
        &self,
        actor: &crate::authentication::AuthenticatedPrincipal,
        room_catalog_id: RoomCatalogId,
        target: &ModerationTarget,
        kind: ModerationActionKind,
        operation: &'static str,
    ) -> ModerationResult<ModerationRoomContext> {
        let context = self
            .authority
            .inspect_room(actor.principal_id, room_catalog_id, target)
            .await
            .map_err(|error| repository_failure(operation, &error))?
            .ok_or_else(|| failure(operation, ModerationFailureKind::NotFound))?;
        if !context.role.allows(kind) {
            return Err(failure(operation, ModerationFailureKind::Forbidden));
        }
        Ok(context)
    }

    /// 私人房间里管人的动作（禁言、踢出、封禁）和撤回它们：对象是管理员时只有房主能动，管理员之间谁也
    /// 动不了谁，自己也解不了房主给自己的禁言（`specs/redesign/room-roles.md`）。隐藏消息不看；平台
    /// 管理员不归这一条管。Agent 动手的那一路本来就动不了管理员（`agents.rs` 的 `ensure_unprotected`）。
    async fn require_owner_over_admin(
        &self,
        actor: PrincipalId,
        context: &ModerationRoomContext,
        room_catalog_id: RoomCatalogId,
        kind: ModerationActionKind,
        target: &ModerationTarget,
        operation: &'static str,
    ) -> ModerationResult<()> {
        if context.room_kind != RoomCatalogKind::PrivateRoom
            || context.role != ModerationRole::RoomManager
            || kind == ModerationActionKind::Hide
        {
            return Ok(());
        }
        let Some(principal) = member_target(target) else {
            return Ok(());
        };
        if self
            .members
            .owner_only(room_catalog_id, actor, principal)
            .await
            .map_err(|error| repository_failure(operation, &error))?
        {
            return Err(failure(operation, ModerationFailureKind::OwnerOnly));
        }
        Ok(())
    }

    async fn require_matching_case(
        &self,
        case_id: Option<agent_room_domain::ids::ModerationCaseId>,
        target: &ModerationTarget,
        operation: &'static str,
    ) -> ModerationResult<()> {
        let Some(case_id) = case_id else {
            return Ok(());
        };
        let case = self
            .repository
            .find_case(case_id)
            .await
            .map_err(|error| repository_failure(operation, &error))?
            .ok_or_else(|| failure(operation, ModerationFailureKind::NotFound))?;
        if case.target() != target {
            return Err(failure(operation, ModerationFailureKind::Conflict));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn action_audit(
        &self,
        action: &ModerationAction,
        audit_action: &'static str,
        outcome: ModerationAuditOutcome,
        correlation_id: AuditEventId,
        occurred_at: agent_room_domain::time::UtcMillis,
        operation: &'static str,
    ) -> ModerationResult<ModerationAuditEvent> {
        ModerationAuditEvent::new(
            self.identifiers.moderation_audit_event_id(),
            occurred_at,
            action.actor_principal_id(),
            audit_action,
            action.target().clone(),
            outcome,
            Some(action.reason()),
            correlation_id,
            Some(action.room_catalog_id()),
        )
        .map_err(|_| failure(operation, ModerationFailureKind::Internal))
    }
}

impl ModerationUseCases for ModerationService {
    fn inspect_capabilities(
        &self,
        request: InspectModerationCapabilities,
    ) -> PortFuture<'_, ModerationResult<ModerationCapabilities>> {
        Box::pin(self.inspect_capabilities_internal(request))
    }

    fn submit_report(
        &self,
        request: SubmitModerationReport,
    ) -> PortFuture<'_, ModerationResult<ModerationCase>> {
        Box::pin(self.submit_report_internal(request))
    }

    fn list_my_cases(
        &self,
        request: ListMyModerationCases,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationCase>>> {
        Box::pin(self.list_my_cases_internal(request))
    }

    fn list_room_cases(
        &self,
        request: ListRoomModerationCases,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationCase>>> {
        Box::pin(self.list_room_cases_internal(request))
    }

    fn list_public_cases(
        &self,
        request: ListPublicModerationCases,
    ) -> PortFuture<'_, ModerationResult<Option<Vec<PublicModerationCase>>>> {
        Box::pin(self.list_public_cases_internal(request))
    }

    fn close_case(
        &self,
        request: CloseModerationCase,
    ) -> PortFuture<'_, ModerationResult<ModerationCase>> {
        Box::pin(self.close_case_internal(request))
    }

    fn apply_action(
        &self,
        request: ApplyModerationAction,
    ) -> PortFuture<'_, ModerationResult<ModerationAction>> {
        Box::pin(self.apply_action_internal(request))
    }

    fn reverse_action(
        &self,
        request: ReverseModerationAction,
    ) -> PortFuture<'_, ModerationResult<ModerationAction>> {
        Box::pin(self.reverse_action_internal(request))
    }

    fn list_room_actions(
        &self,
        request: ListRoomModeration,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationAction>>> {
        Box::pin(self.list_room_actions_internal(request))
    }

    fn list_audit(
        &self,
        request: ListModerationAudit,
    ) -> PortFuture<'_, ModerationResult<Vec<ModerationAuditEvent>>> {
        Box::pin(self.list_audit_internal(request))
    }
}

#[allow(clippy::too_many_arguments)]
fn audit_event(
    id: AuditEventId,
    correlation_id: AuditEventId,
    actor: &crate::authentication::AuthenticatedPrincipal,
    action: &'static str,
    target: ModerationTarget,
    outcome: ModerationAuditOutcome,
    reason: Option<agent_room_domain::moderation::ModerationReason>,
    room_catalog_id: Option<RoomCatalogId>,
    occurred_at: agent_room_domain::time::UtcMillis,
    operation: &'static str,
) -> ModerationResult<ModerationAuditEvent> {
    ModerationAuditEvent::new(
        id,
        occurred_at,
        actor.principal_id,
        action,
        target,
        outcome,
        reason,
        correlation_id,
        room_catalog_id,
    )
    .map_err(|_| failure(operation, ModerationFailureKind::Internal))
}

fn effect_target(
    context: &ModerationRoomContext,
    room: &MatrixRoomId,
    target: ModerationTarget,
) -> ModerationEffectTarget {
    ModerationEffectTarget {
        matrix_room_id: room.clone(),
        room_kind: context.room_kind,
        target,
        target_matrix_user_id: context.target_matrix_user_id.clone(),
        target_agent_matrix_user_ids: context.target_agent_matrix_user_ids.clone(),
    }
}

/// 私人房间里管人的踢出、封禁照成员一节那一套落（[`ModerationMemberGateway`]）；公开大厅和别的动作照旧
/// 只在聊天服务器上做。
fn through_members(context: &ModerationRoomContext, kind: ModerationActionKind) -> bool {
    context.room_kind == RoomCatalogKind::PrivateRoom
        && matches!(kind, ModerationActionKind::Kick | ModerationActionKind::Ban)
}

/// 管人的动作的对象是账户 ID。
pub(super) fn member_target(target: &ModerationTarget) -> Option<PrincipalId> {
    (target.kind() == ModerationTargetKind::Principal)
        .then(|| Uuid::parse_str(target.reference()).ok())
        .flatten()
        .map(PrincipalId::from_uuid)
}

/// 对象认不出是谁：这一下落不成。
const fn member_failure(action: &ModerationAction) -> MatrixFailure {
    let operation = match action.kind() {
        ModerationActionKind::Ban => MatrixOperation::Ban,
        _ => MatrixOperation::Kick,
    };
    MatrixFailure::new(operation, MatrixFailureKind::NotFound)
}

fn require_active_actor(
    actor: &crate::authentication::AuthenticatedPrincipal,
    now: agent_room_domain::time::UtcMillis,
    operation: &'static str,
) -> ModerationResult<()> {
    if now < actor.expires_at {
        Ok(())
    } else {
        Err(failure(operation, ModerationFailureKind::Forbidden))
    }
}

fn require_recent_actor(
    actor: &crate::authentication::AuthenticatedPrincipal,
    now: agent_room_domain::time::UtcMillis,
    impact_acknowledged: bool,
    operation: &'static str,
) -> ModerationResult<()> {
    require_active_actor(actor, now, operation)?;
    if actor.recently_authenticated && impact_acknowledged {
        Ok(())
    } else {
        Err(failure(operation, ModerationFailureKind::Forbidden))
    }
}

pub(super) fn repository_failure(
    operation: &'static str,
    error: &RepositoryError,
) -> ModerationFailure {
    let kind = match error.kind() {
        RepositoryErrorKind::Conflict => ModerationFailureKind::Conflict,
        RepositoryErrorKind::Forbidden => ModerationFailureKind::Forbidden,
        RepositoryErrorKind::NotFound => ModerationFailureKind::NotFound,
        RepositoryErrorKind::Constraint | RepositoryErrorKind::CorruptData => {
            ModerationFailureKind::Internal
        }
        RepositoryErrorKind::Unavailable => ModerationFailureKind::DependencyUnavailable,
    };
    failure(operation, kind)
}

pub(crate) fn matrix_failure_code(failure: MatrixFailure) -> &'static str {
    match failure.kind() {
        MatrixFailureKind::InvalidConfiguration => "matrix.invalid_configuration",
        MatrixFailureKind::Unauthenticated => "matrix.unauthenticated",
        MatrixFailureKind::AuthenticationRejected => "matrix.auth_rejected",
        MatrixFailureKind::Forbidden => "matrix.forbidden",
        MatrixFailureKind::NotFound => "matrix.not_found",
        MatrixFailureKind::Conflict => "matrix.conflict",
        MatrixFailureKind::RateLimited => "matrix.rate_limited",
        MatrixFailureKind::Timeout => "matrix.timeout",
        MatrixFailureKind::DependencyUnavailable => "matrix.unavailable",
        MatrixFailureKind::CryptographicIdentityConflict => "matrix.crypto_identity_conflict",
        MatrixFailureKind::InvalidResponse => "matrix.invalid_response",
        MatrixFailureKind::UnknownCommit => "matrix.unknown_commit",
        MatrixFailureKind::StaleSyncToken => "matrix.stale_sync_token",
        MatrixFailureKind::UnsupportedVersion => "matrix.unsupported_version",
    }
}

pub(super) const fn failure(
    operation: &'static str,
    kind: ModerationFailureKind,
) -> ModerationFailure {
    ModerationFailure::new(operation, kind)
}
