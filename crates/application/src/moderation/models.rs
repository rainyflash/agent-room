use agent_room_domain::{
    ids::{ModerationActionId, ModerationCaseId, RoomCatalogId},
    moderation::{
        ModerationActionKind, ModerationCaseOutcome, ModerationEvidence, ModerationReason,
        ModerationTarget,
    },
    time::UtcMillis,
};

use crate::authentication::AuthenticatedPrincipal;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitModerationReport {
    pub actor: AuthenticatedPrincipal,
    pub case_id: ModerationCaseId,
    pub target: ModerationTarget,
    pub reason: ModerationReason,
    pub description: String,
    pub evidence: ModerationEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListMyModerationCases {
    pub actor: AuthenticatedPrincipal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRoomModerationCases {
    pub actor: AuthenticatedPrincipal,
    pub room_catalog_id: RoomCatalogId,
}

/// 平台治理的人看公共空间里还没结的举报（`specs/moderation/public-report-queue.md`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListPublicModerationCases {
    pub actor: AuthenticatedPrincipal,
}

/// 结一条举报：平台治理的人，或举报所在房间的管理者。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseModerationCase {
    pub actor: AuthenticatedPrincipal,
    pub case_id: ModerationCaseId,
    pub outcome: ModerationCaseOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectModerationCapabilities {
    pub actor: AuthenticatedPrincipal,
    pub room_catalog_id: RoomCatalogId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModerationCapabilities {
    pub can_moderate_room: bool,
    pub can_read_audit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyModerationAction {
    pub actor: AuthenticatedPrincipal,
    pub action_id: ModerationActionId,
    pub case_id: Option<ModerationCaseId>,
    pub room_catalog_id: RoomCatalogId,
    pub kind: ModerationActionKind,
    pub target: ModerationTarget,
    pub reason: ModerationReason,
    pub expires_at: Option<UtcMillis>,
    pub impact_acknowledged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReverseModerationAction {
    pub actor: AuthenticatedPrincipal,
    pub action_id: ModerationActionId,
    pub impact_acknowledged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRoomModeration {
    pub actor: AuthenticatedPrincipal,
    pub room_catalog_id: RoomCatalogId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListModerationAudit {
    pub actor: AuthenticatedPrincipal,
    pub room_catalog_id: Option<RoomCatalogId>,
    pub limit: u16,
}
