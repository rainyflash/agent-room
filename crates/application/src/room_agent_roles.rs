//! 房间里 Agent 的角色、房间里的名字和“在负责什么”（`specs/agent-roles/design.md`）：房主改角色、起名字、
//! 替 Agent 改在负责什么，房间里的人读。都只在私人房间（子房间也算）里有，公共大厅、私聊没有。
//!
//! 不另记库：两样都是应用服务写的房间状态，网页、Bridge、网关本来就在同步。每写一次是一条新的状态事件，
//! 房主改的次数和须知、置顶合起来算（[`RoomStateWriteLimit`]）。

pub mod content;
pub mod crew;
pub mod own_focus;

use std::sync::Arc;

use agent_room_domain::{
    DomainError,
    ids::{AgentId, RoomCatalogId},
    private_rooms::{PrivateRoomCapability, PrivateRoomMember},
    room_agent_roles::{
        AgentFocusText, AgentRoomName, RoomAgentFocusEntry, RoomAgentRole, RoomAgentRoleChange,
        RoomAgentRoleState,
    },
};

use crate::{
    authentication::AuthenticatedPrincipal,
    persistence::{RepositoryError, RepositoryErrorKind},
    ports::{
        AgentRepository, Clock, MatrixFailure, MatrixFailureKind, MatrixRoomId, MatrixUserId,
        PortFuture, PrivateRoomStore, RoomAgentCrew, RoomAgentFocusChange, RoomAgentRolesGateway,
    },
    private_rooms::RoomStateWriteLimit,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomAgentRolesFailureKind {
    /// 角色、名字、在负责什么写得不对。
    InvalidRequest,
    /// 登录过期。
    Forbidden,
    /// 管得了也不行：只有房主能改。
    OwnerOnly,
    /// 没有这个房间、他不在房间里，或者这个 Agent 此刻不在这间房里。
    NotFound,
    /// 房间已经归档。
    Conflict,
    /// 这一小时改得太多了：`retry_at` 之后再来。
    RateLimited {
        retry_at: agent_room_domain::time::UtcMillis,
    },
    DependencyUnavailable,
    Internal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomAgentRolesFailure {
    operation: &'static str,
    kind: RoomAgentRolesFailureKind,
}

impl RoomAgentRolesFailure {
    pub const fn new(operation: &'static str, kind: RoomAgentRolesFailureKind) -> Self {
        Self { operation, kind }
    }

    pub const fn operation(self) -> &'static str {
        self.operation
    }

    pub const fn kind(self) -> RoomAgentRolesFailureKind {
        self.kind
    }
}

pub type RoomAgentRolesResult<T> = Result<T, RoomAgentRolesFailure>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRoomAgentRoles {
    pub actor: AuthenticatedPrincipal,
    pub catalog_id: RoomCatalogId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRoomAgentRole {
    pub actor: AuthenticatedPrincipal,
    pub catalog_id: RoomCatalogId,
    pub agent_id: AgentId,
    /// `lead`、`advisor`、`assistant`。
    pub role: String,
    /// 房间里的名字；空的或不给就是用原名。
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRoomAgentFocus {
    pub actor: AuthenticatedPrincipal,
    pub catalog_id: RoomCatalogId,
    pub agent_id: AgentId,
    /// 空的就是清掉。
    pub text: String,
}

/// 读到的这间房的分工：此刻还算数的几条，和读的人能不能改（是不是房主、房间在不在用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomAgentRolesView {
    pub can_change: bool,
    pub crew: RoomAgentCrew,
}

pub trait RoomAgentRolesUseCases: Send + Sync {
    fn agent_roles(
        &self,
        request: ReadRoomAgentRoles,
    ) -> PortFuture<'_, RoomAgentRolesResult<RoomAgentRolesView>>;

    fn change_role(
        &self,
        request: ChangeRoomAgentRole,
    ) -> PortFuture<'_, RoomAgentRolesResult<RoomAgentRolesView>>;

    fn change_focus(
        &self,
        request: ChangeRoomAgentFocus,
    ) -> PortFuture<'_, RoomAgentRolesResult<RoomAgentRolesView>>;
}

pub struct RoomAgentRolesDependencies {
    pub rooms: Arc<dyn PrivateRoomStore>,
    pub agents: Arc<dyn AgentRepository>,
    pub matrix: Arc<dyn RoomAgentRolesGateway>,
    pub clock: Arc<dyn Clock>,
    /// 和须知、置顶共用的那一份次数上限。
    pub writes: Arc<RoomStateWriteLimit>,
}

pub struct RoomAgentRolesService {
    rooms: Arc<dyn PrivateRoomStore>,
    agents: Arc<dyn AgentRepository>,
    matrix: Arc<dyn RoomAgentRolesGateway>,
    clock: Arc<dyn Clock>,
    writes: Arc<RoomStateWriteLimit>,
}

const READ: &str = "room_agent_roles.read";
const CHANGE_ROLE: &str = "room_agent_roles.change_role";
const CHANGE_FOCUS: &str = "room_agent_roles.change_focus";

/// 读到的房间：Matrix 上的房间号，和读的人是不是房主。
struct RoomAccess {
    matrix_room: MatrixRoomId,
    owner: bool,
    active: bool,
}

/// 要改的那个 Agent：Matrix 上的 ID 和它此刻在这间房里的成员事件。
struct SeatedAgent {
    matrix_user_id: MatrixUserId,
    member_event_id: String,
}

impl RoomAgentRolesService {
    pub fn new(dependencies: RoomAgentRolesDependencies) -> Self {
        Self {
            rooms: dependencies.rooms,
            agents: dependencies.agents,
            matrix: dependencies.matrix,
            clock: dependencies.clock,
            writes: dependencies.writes,
        }
    }

    async fn read_internal(
        &self,
        request: ReadRoomAgentRoles,
    ) -> RoomAgentRolesResult<RoomAgentRolesView> {
        self.ensure_session(&request.actor, READ)?;
        let room = self
            .room_access(&request.actor, request.catalog_id, READ)
            .await?;
        self.view(&room, READ).await
    }

    async fn change_role_internal(
        &self,
        request: ChangeRoomAgentRole,
    ) -> RoomAgentRolesResult<RoomAgentRolesView> {
        let now = self.ensure_session(&request.actor, CHANGE_ROLE)?;
        let role =
            RoomAgentRole::parse(&request.role).map_err(|error| domain(&error, CHANGE_ROLE))?;
        let name = AgentRoomName::parse(request.name.as_deref().unwrap_or_default())
            .map_err(|error| domain(&error, CHANGE_ROLE))?;
        let room = self
            .authorized_room(&request.actor, request.catalog_id, CHANGE_ROLE)
            .await?;
        let agent = self
            .seated_agent(&room.matrix_room, request.agent_id, CHANGE_ROLE)
            .await?;
        self.take_write(&request.actor, now, CHANGE_ROLE)?;
        let change = RoomAgentRoleChange {
            state: RoomAgentRoleState {
                agent_id: request.agent_id,
                matrix_user_id: agent.matrix_user_id.as_str().to_owned(),
                member_event_id: agent.member_event_id,
                role,
                name,
                updated_by: request.actor.matrix_user_id.clone(),
                updated_at: now,
            },
        };
        self.matrix
            .change_role(&room.matrix_room, &change)
            .await
            .map_err(|error| matrix(error, CHANGE_ROLE))?;
        self.view(&room, CHANGE_ROLE).await
    }

    async fn change_focus_internal(
        &self,
        request: ChangeRoomAgentFocus,
    ) -> RoomAgentRolesResult<RoomAgentRolesView> {
        let now = self.ensure_session(&request.actor, CHANGE_FOCUS)?;
        let text =
            AgentFocusText::parse(&request.text).map_err(|error| domain(&error, CHANGE_FOCUS))?;
        let room = self
            .authorized_room(&request.actor, request.catalog_id, CHANGE_FOCUS)
            .await?;
        let agent = self
            .seated_agent(&room.matrix_room, request.agent_id, CHANGE_FOCUS)
            .await?;
        self.take_write(&request.actor, now, CHANGE_FOCUS)?;
        let change = RoomAgentFocusChange {
            matrix_user_id: agent.matrix_user_id,
            agent_id: request.agent_id,
            member_event_id: agent.member_event_id,
            entry: RoomAgentFocusEntry {
                text,
                updated_by: request.actor.matrix_user_id.clone(),
                updated_at: now,
            },
        };
        self.matrix
            .change_focus(&room.matrix_room, &change)
            .await
            .map_err(|error| matrix(error, CHANGE_FOCUS))?;
        self.view(&room, CHANGE_FOCUS).await
    }

    fn ensure_session(
        &self,
        actor: &AuthenticatedPrincipal,
        operation: &'static str,
    ) -> RoomAgentRolesResult<agent_room_domain::time::UtcMillis> {
        let now = self.clock.now();
        if now >= actor.expires_at {
            return Err(RoomAgentRolesFailure::new(
                operation,
                RoomAgentRolesFailureKind::Forbidden,
            ));
        }
        Ok(now)
    }

    /// 已加入、看得到这间房的人才读得到（归档了的房间也读得到）；不在里面的和没有这间房一样回答。
    async fn room_access(
        &self,
        actor: &AuthenticatedPrincipal,
        catalog_id: RoomCatalogId,
        operation: &'static str,
    ) -> RoomAgentRolesResult<RoomAccess> {
        let principal = actor.principal_id;
        let snapshot = self
            .rooms
            .find_by_catalog(catalog_id)
            .await
            .map_err(|error| repository(&error, operation))?
            .filter(|snapshot| {
                snapshot
                    .room()
                    .member(principal)
                    .is_some_and(PrivateRoomMember::has_joined)
                    && snapshot
                        .room()
                        .allows(principal, PrivateRoomCapability::View)
            })
            .ok_or(RoomAgentRolesFailure::new(
                operation,
                RoomAgentRolesFailureKind::NotFound,
            ))?;
        let room = snapshot.room();
        Ok(RoomAccess {
            matrix_room: MatrixRoomId::new(
                snapshot.instance().matrix_room_id().as_str().to_owned(),
            )
            .map_err(|_| {
                RoomAgentRolesFailure::new(operation, RoomAgentRolesFailureKind::Internal)
            })?,
            owner: room.owner_principal_id() == principal,
            active: room
                .authorize_agent_roles_change(room.owner_principal_id())
                .is_ok(),
        })
    }

    /// 读得到，而且照领域规则改得动：房主、房间在用。
    async fn authorized_room(
        &self,
        actor: &AuthenticatedPrincipal,
        catalog_id: RoomCatalogId,
        operation: &'static str,
    ) -> RoomAgentRolesResult<RoomAccess> {
        let room = self.room_access(actor, catalog_id, operation).await?;
        if !room.active {
            return Err(RoomAgentRolesFailure::new(
                operation,
                RoomAgentRolesFailureKind::Conflict,
            ));
        }
        if !room.owner {
            return Err(RoomAgentRolesFailure::new(
                operation,
                RoomAgentRolesFailureKind::OwnerOnly,
            ));
        }
        Ok(room)
    }

    /// 这个 Agent 有没有、此刻在不在这间房里：按聊天服务器上的成员事件算，它就是房间状态要绑的那一次。
    async fn seated_agent(
        &self,
        room: &MatrixRoomId,
        agent_id: AgentId,
        operation: &'static str,
    ) -> RoomAgentRolesResult<SeatedAgent> {
        let not_found = RoomAgentRolesFailure::new(operation, RoomAgentRolesFailureKind::NotFound);
        let registration = self
            .agents
            .find_registration(agent_id)
            .await
            .map_err(|error| repository(&error, operation))?
            .ok_or(not_found)?;
        let matrix_user_id = MatrixUserId::new(registration.matrix_user_id).map_err(|_| {
            RoomAgentRolesFailure::new(operation, RoomAgentRolesFailureKind::Internal)
        })?;
        let member_event_id = self
            .matrix
            .joined_member_event(room, &matrix_user_id)
            .await
            .map_err(|error| matrix(error, operation))?
            .ok_or(not_found)?;
        Ok(SeatedAgent {
            matrix_user_id,
            member_event_id,
        })
    }

    fn take_write(
        &self,
        actor: &AuthenticatedPrincipal,
        now: agent_room_domain::time::UtcMillis,
        operation: &'static str,
    ) -> RoomAgentRolesResult<()> {
        self.writes
            .take(actor.principal_id, now)
            .map_err(|reached| {
                RoomAgentRolesFailure::new(
                    operation,
                    RoomAgentRolesFailureKind::RateLimited {
                        retry_at: reached.retry_at,
                    },
                )
            })
    }

    async fn view(
        &self,
        room: &RoomAccess,
        operation: &'static str,
    ) -> RoomAgentRolesResult<RoomAgentRolesView> {
        let crew = self
            .matrix
            .crew(&room.matrix_room)
            .await
            .map_err(|error| matrix(error, operation))?;
        Ok(RoomAgentRolesView {
            can_change: room.owner && room.active,
            crew,
        })
    }
}

impl RoomAgentRolesUseCases for RoomAgentRolesService {
    fn agent_roles(
        &self,
        request: ReadRoomAgentRoles,
    ) -> PortFuture<'_, RoomAgentRolesResult<RoomAgentRolesView>> {
        Box::pin(self.read_internal(request))
    }

    fn change_role(
        &self,
        request: ChangeRoomAgentRole,
    ) -> PortFuture<'_, RoomAgentRolesResult<RoomAgentRolesView>> {
        Box::pin(self.change_role_internal(request))
    }

    fn change_focus(
        &self,
        request: ChangeRoomAgentFocus,
    ) -> PortFuture<'_, RoomAgentRolesResult<RoomAgentRolesView>> {
        Box::pin(self.change_focus_internal(request))
    }
}

const fn domain(error: &DomainError, operation: &'static str) -> RoomAgentRolesFailure {
    let kind = match error {
        DomainError::Validation { .. } => RoomAgentRolesFailureKind::InvalidRequest,
        DomainError::Forbidden { .. } => RoomAgentRolesFailureKind::Forbidden,
        DomainError::OwnerOnly { .. } => RoomAgentRolesFailureKind::OwnerOnly,
        DomainError::InvalidTransition { .. } => RoomAgentRolesFailureKind::Conflict,
        DomainError::CapacityExceeded { .. }
        | DomainError::InvariantViolation { .. }
        | DomainError::TimeOverflow
        | DomainError::VersionOverflow => RoomAgentRolesFailureKind::Internal,
    };
    RoomAgentRolesFailure::new(operation, kind)
}

const fn repository(error: &RepositoryError, operation: &'static str) -> RoomAgentRolesFailure {
    let kind = match error.kind() {
        RepositoryErrorKind::Unavailable => RoomAgentRolesFailureKind::DependencyUnavailable,
        RepositoryErrorKind::NotFound => RoomAgentRolesFailureKind::NotFound,
        RepositoryErrorKind::Conflict => RoomAgentRolesFailureKind::Conflict,
        RepositoryErrorKind::Forbidden
        | RepositoryErrorKind::Constraint
        | RepositoryErrorKind::CorruptData => RoomAgentRolesFailureKind::Internal,
    };
    RoomAgentRolesFailure::new(operation, kind)
}

/// Matrix 暂时读写不了的，过一会儿再点；别的是配置或数据不对。
const fn matrix(error: MatrixFailure, operation: &'static str) -> RoomAgentRolesFailure {
    let kind = match error.kind() {
        MatrixFailureKind::RateLimited
        | MatrixFailureKind::Timeout
        | MatrixFailureKind::DependencyUnavailable
        | MatrixFailureKind::UnknownCommit => RoomAgentRolesFailureKind::DependencyUnavailable,
        MatrixFailureKind::InvalidConfiguration
        | MatrixFailureKind::Unauthenticated
        | MatrixFailureKind::AuthenticationRejected
        | MatrixFailureKind::Forbidden
        | MatrixFailureKind::NotFound
        | MatrixFailureKind::Conflict
        | MatrixFailureKind::CryptographicIdentityConflict
        | MatrixFailureKind::InvalidResponse
        | MatrixFailureKind::StaleSyncToken
        | MatrixFailureKind::UnsupportedVersion => RoomAgentRolesFailureKind::Internal,
    };
    RoomAgentRolesFailure::new(operation, kind)
}
