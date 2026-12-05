use agent_room_domain::policy::AutomationGrantDenial;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationFailureKind {
    InvalidRequest,
    Forbidden,
    NotFound,
    Conflict,
    DependencyUnavailable,
    Internal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutomationFailure {
    operation: &'static str,
    kind: AutomationFailureKind,
    step: Option<&'static str>,
}

impl AutomationFailure {
    pub(crate) const fn new(operation: &'static str, kind: AutomationFailureKind) -> Self {
        Self {
            operation,
            kind,
            step: None,
        }
    }

    pub(crate) const fn at_step(self, step: &'static str) -> Self {
        Self {
            step: Some(step),
            ..self
        }
    }

    pub const fn operation(self) -> &'static str {
        self.operation
    }

    /// 失败落在这次操作里的哪一步：存储报的那一步的名字（比如
    /// `automation_grant.consume.outside_reception`），或者用例里拒绝的那一处。只给日志用：
    /// 自动发言授权回 Forbidden 的地方有好几处，有的是有意拒绝（Agent 自己的会话拿着授权号发话，
    /// 而这间房开着后台回复），有的才是真被误拦，不带它就分不出来（agent-room-ops#158）。
    pub const fn step(self) -> Option<&'static str> {
        self.step
    }

    pub const fn kind(self) -> AutomationFailureKind {
        self.kind
    }
}

pub type AutomationResult<T> = Result<T, AutomationFailure>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationSendDenial {
    GrantNotFound,
    Grant(AutomationGrantDenial),
    ActorMismatch,
    AuthorityChanged,
    MatrixPermissionDenied,
}

impl AutomationSendDenial {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GrantNotFound => "automation.grant_not_found",
            Self::Grant(reason) => reason.as_str(),
            Self::ActorMismatch => "automation.actor_mismatch",
            Self::AuthorityChanged => "automation.authority_changed",
            Self::MatrixPermissionDenied => "automation.matrix_permission_denied",
        }
    }
}
