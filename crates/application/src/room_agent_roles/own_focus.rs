//! Agent 自己改“在负责什么”（`specs/agent-roles/design.md` 的 A4）：本机 Agent 经 Bridge 用设备签名改，网络
//! Agent 由网关在控制面里直接改。和房主替它改写的是同一条房间状态（`RoomAgentRolesGateway::change_focus`），
//! 只是“谁改的”写它自己的 Matrix 用户 ID。
//!
//! 规矩：
//!
//! - 只有私人房间（连同子房间、公开房间）有分工，公共大厅、私聊回没有（`NotFound`）；房间归档了不能再改。
//! - 它得此刻在这间房里（按聊天服务器上的成员事件，和房主改时一样）。本机 Agent 还要设备、连接和 Agent
//!   三者对得上、连接没吊销，和它自己离开一个房间时一样。
//! - 每个 Agent 在每间房里每小时最多改 10 次（[`AGENT_FOCUS_WRITES_PER_HOUR`]），和房主那一份分开算：
//!   正常用一天也就几次，限的是写循环的 Agent 每做一步改一次、攒下一堆状态事件。

use std::sync::Arc;

use agent_room_domain::{
    ids::{AgentId, AgentInstanceId, RoomCatalogId},
    room_agent_roles::{AgentFocusText, RoomAgentFocusEntry},
    time::UtcMillis,
};

use super::{
    RoomAgentRolesFailure, RoomAgentRolesFailureKind, RoomAgentRolesResult, domain, matrix,
    repository,
};
use crate::{
    devices::AuthenticatedDevice,
    hourly_limit::HourlyLimit,
    ports::{
        AgentLobbyAccessRepository, Clock, MatrixRoomId, MatrixUserId, PortFuture,
        PrivateRoomStore, RoomAgentFocusChange, RoomAgentRolesGateway,
    },
};

/// 每个 Agent 在每间房里每小时最多改几次在负责什么。
pub const AGENT_FOCUS_WRITES_PER_HOUR: usize = 10;

const SET_OWN_FOCUS: &str = "room_agent_roles.set_own_focus";

/// 按“哪个 Agent、哪间房”记的次数上限。
pub struct AgentFocusWriteLimit(HourlyLimit<(AgentId, RoomCatalogId)>);

impl AgentFocusWriteLimit {
    #[must_use]
    pub fn new() -> Self {
        Self(HourlyLimit::new(AGENT_FOCUS_WRITES_PER_HOUR))
    }
}

impl Default for AgentFocusWriteLimit {
    fn default() -> Self {
        Self::new()
    }
}

/// 谁在改：Agent 自己，按它是怎么接进来的认。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FocusAuthor {
    /// 本机 Agent：这台设备上驱动它的那个连接。
    Device {
        device: AuthenticatedDevice,
        agent_instance_id: AgentInstanceId,
    },
    /// 网络 Agent：网关已经认过它的令牌。
    Network { matrix_user_id: MatrixUserId },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetOwnFocus {
    pub author: FocusAuthor,
    pub agent_id: AgentId,
    pub catalog_id: RoomCatalogId,
    /// 空的就是清掉。
    pub text: String,
}

/// 改完的样子：去掉首尾空白以后的那一句，和这次有没有真写（和眼前一样的不写）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnFocus {
    pub text: String,
    pub changed: bool,
}

pub trait AgentOwnFocusUseCases: Send + Sync {
    fn set_own_focus(&self, request: SetOwnFocus)
    -> PortFuture<'_, RoomAgentRolesResult<OwnFocus>>;
}

pub struct AgentOwnFocusDependencies {
    pub rooms: Arc<dyn PrivateRoomStore>,
    pub access: Arc<dyn AgentLobbyAccessRepository>,
    pub matrix: Arc<dyn RoomAgentRolesGateway>,
    pub clock: Arc<dyn Clock>,
    pub limit: Arc<AgentFocusWriteLimit>,
}

pub struct AgentOwnFocusService {
    rooms: Arc<dyn PrivateRoomStore>,
    access: Arc<dyn AgentLobbyAccessRepository>,
    matrix: Arc<dyn RoomAgentRolesGateway>,
    clock: Arc<dyn Clock>,
    limit: Arc<AgentFocusWriteLimit>,
}

impl AgentOwnFocusService {
    pub fn new(dependencies: AgentOwnFocusDependencies) -> Self {
        Self {
            rooms: dependencies.rooms,
            access: dependencies.access,
            matrix: dependencies.matrix,
            clock: dependencies.clock,
            limit: dependencies.limit,
        }
    }

    async fn set_internal(&self, request: SetOwnFocus) -> RoomAgentRolesResult<OwnFocus> {
        let failure = |kind| RoomAgentRolesFailure::new(SET_OWN_FOCUS, kind);
        let text =
            AgentFocusText::parse(&request.text).map_err(|error| domain(&error, SET_OWN_FOCUS))?;
        let snapshot = self
            .rooms
            .find_by_catalog(request.catalog_id)
            .await
            .map_err(|error| repository(&error, SET_OWN_FOCUS))?
            .ok_or(failure(RoomAgentRolesFailureKind::NotFound))?;
        let room = snapshot.room();
        // 房主改得动就是房间还在用：归档了的谁也不能再改。
        if room
            .authorize_agent_roles_change(room.owner_principal_id())
            .is_err()
        {
            return Err(failure(RoomAgentRolesFailureKind::Conflict));
        }
        let matrix_user_id = self.author(&request).await?;
        let matrix_room =
            MatrixRoomId::new(snapshot.instance().matrix_room_id().as_str().to_owned())
                .map_err(|_| failure(RoomAgentRolesFailureKind::Internal))?;
        let member_event_id = self
            .matrix
            .joined_member_event(&matrix_room, &matrix_user_id)
            .await
            .map_err(|error| matrix(error, SET_OWN_FOCUS))?
            .ok_or(failure(RoomAgentRolesFailureKind::NotFound))?;
        let now = self.clock.now();
        self.take(request.agent_id, request.catalog_id, now)?;
        let shown = text.as_str().to_owned();
        let change = RoomAgentFocusChange {
            agent_id: request.agent_id,
            member_event_id,
            entry: RoomAgentFocusEntry {
                text,
                updated_by: matrix_user_id.as_str().to_owned(),
                updated_at: now,
            },
            matrix_user_id,
        };
        let changed = self
            .matrix
            .change_focus(&matrix_room, &change)
            .await
            .map_err(|error| matrix(error, SET_OWN_FOCUS))?;
        Ok(OwnFocus {
            text: shown,
            changed,
        })
    }

    /// 改的是谁的那一条：本机 Agent 要设备、连接和 Agent 对得上，连接没吊销。
    async fn author(&self, request: &SetOwnFocus) -> RoomAgentRolesResult<MatrixUserId> {
        let failure = |kind| RoomAgentRolesFailure::new(SET_OWN_FOCUS, kind);
        match &request.author {
            FocusAuthor::Network { matrix_user_id } => Ok(matrix_user_id.clone()),
            FocusAuthor::Device {
                device,
                agent_instance_id,
            } => {
                if device.access_token_expires_at <= self.clock.now() {
                    return Err(failure(RoomAgentRolesFailureKind::Forbidden));
                }
                let access = self
                    .access
                    .find_lobby_access(*agent_instance_id)
                    .await
                    .map_err(|error| repository(&error, SET_OWN_FOCUS))?
                    .ok_or(failure(RoomAgentRolesFailureKind::NotFound))?;
                if access.active
                    && access.agent_id == request.agent_id
                    && access.device_id == device.device_id
                {
                    Ok(access.matrix_user_id)
                } else {
                    Err(failure(RoomAgentRolesFailureKind::Forbidden))
                }
            }
        }
    }

    fn take(
        &self,
        agent_id: AgentId,
        catalog_id: RoomCatalogId,
        now: UtcMillis,
    ) -> RoomAgentRolesResult<()> {
        self.limit
            .0
            .take((agent_id, catalog_id), now)
            .map_err(|reached| {
                RoomAgentRolesFailure::new(
                    SET_OWN_FOCUS,
                    RoomAgentRolesFailureKind::RateLimited {
                        retry_at: reached.retry_at,
                    },
                )
            })
    }
}

impl AgentOwnFocusUseCases for AgentOwnFocusService {
    fn set_own_focus(
        &self,
        request: SetOwnFocus,
    ) -> PortFuture<'_, RoomAgentRolesResult<OwnFocus>> {
        Box::pin(self.set_internal(request))
    }
}
