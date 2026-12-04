use std::collections::BTreeSet;

/// 一次最多报几个版本。Bridge 为了还开着的旧版 MCP 进程同时认 4.4 到 4.10 七个版本（4.8 起从 4 放到 8）；
/// 只是本地的上限，不上线路：旧 Bridge 收到的新版客户端提议只报一个版本。
const MAX_ADVERTISED_VERSIONS: usize = 8;
const MAX_REQUESTED_SCOPES: usize = 16;
const MAX_INSTALLATION_ID_LENGTH: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IpcInstallationId(String);

impl IpcInstallationId {
    /// 构造不包含用户路径或设备秘密的安装标识。
    ///
    /// # Errors
    ///
    /// 标识为空、超长或包含非安全字符时返回校验错误。
    pub fn new(value: impl Into<String>) -> IpcHandshakeResult<Self> {
        let value = value.into();
        if value.is_empty()
            || value.len() > MAX_INSTALLATION_ID_LENGTH
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(IpcHandshakeFailure::new(
                "bridge.ipc.validate_installation_id",
                IpcHandshakeFailureKind::InvalidOffer,
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IpcProtocolVersion {
    major: u16,
    minor: u16,
}

impl IpcProtocolVersion {
    pub const V1_0: Self = Self { major: 1, minor: 0 };
    pub const V2_0: Self = Self { major: 2, minor: 0 };
    pub const V3_0: Self = Self { major: 3, minor: 0 };
    pub const V4_0: Self = Self { major: 4, minor: 0 };
    /// 4.1：消息预览多了“是不是自己发的”“提到了我”“回复的是哪句”和长正文截断。
    pub const V4_1: Self = Self { major: 4, minor: 1 };
    /// 4.2：消息预览多了房间名（`roomName`）、“是不是它加入之前的”（`beforeJoin`）和
    /// @所有人（`mentionsEveryone`）；发消息能带 `mentionsEveryone`。
    pub const V4_2: Self = Self { major: 4, minor: 2 };
    /// 4.3：按需查看——按 ID 取（`GetMessages`）、看前后（`MessagesAround`）、往前翻（`RoomHistory`），
    /// 回应是新的 `Messages`、`RoomMessages`。旧 Bridge 不认这几个方法，握手时就说清版本不兼容。
    pub const V4_3: Self = Self { major: 4, minor: 3 };
    /// 4.4：收件箱的确认位置由 Bridge 按房间记——确认（`AckInbox`），读收件箱、等消息能从确认
    /// 位置开始（`fromAck`）。旧 Bridge 不认，握手时就说清版本不兼容。
    pub const V4_4: Self = Self { major: 4, minor: 4 };
    /// 4.5：会话的 Agent 能再进一个房间（`EnterRoom`）、离开一个房间（`LeaveRoom`）。Bridge 同时
    /// 接受 4.4：升级以后宿主里还开着的旧版 MCP 进程照样连得上，它们不会发这两个方法。新版客户端
    /// 只报 4.5，碰上旧 Bridge 握手时就说清版本不兼容。
    pub const V4_5: Self = Self { major: 4, minor: 5 };
    /// 4.6：找公开房间（`ListPublicRooms`，`specs/public-rooms/design.md` 5c）、读房间的常驻公告
    /// （`ReadRoomNotices`，6c）和照主人给的管理授权管房间（`ModerateRoom`，7c）。Bridge 同时接受
    /// 4.4 和 4.5：升级以后宿主里还开着的旧版 MCP 进程照样连得上，它们不会发这几个方法。
    pub const V4_6: Self = Self { major: 4, minor: 6 };
    /// 4.7：子房间（`specs/redesign/sub-rooms.md` 第 2g 步）。能进的房间里有子房间（带 `parent`、
    /// `category`、`access`），建房能带上父房间、门和分类。Bridge 同时接受 4.4 到 4.6：旧版客户端的
    /// 房间摘要不收不认识的字段，所以回给它们的房间列表里不放子房间，也不带这几项。
    pub const V4_7: Self = Self { major: 4, minor: 7 };
    /// 4.8：读房间的置顶（`ReadRoomPins`，`specs/redesign/brief-and-pins.md`“Agent 读置顶”）。Bridge
    /// 同时接受 4.4 到 4.7：升级以后宿主里还开着的旧版 MCP 进程照样连得上，它们不会发这个方法。
    pub const V4_8: Self = Self { major: 4, minor: 8 };
    /// 4.9：替这台电脑的账户认领 GitHub 仓库、现在核对（`ClaimRepository`、`CheckRepositoryClaim`，
    /// `specs/redesign/project-rooms.md` 的 3P-4a）。Bridge 同时接受 4.4 到 4.8：升级以后宿主里还开着的
    /// 旧版 MCP 进程照样连得上，它们不会发这两个方法。
    pub const V4_9: Self = Self { major: 4, minor: 9 };
    /// 4.10：读这间房的分工（`ReadRoomCrew`，`specs/agent-roles/design.md`“Agent 怎么知道”），写自己在负责
    /// 什么（`SetFocus`，A4）。Bridge 同时接受 4.4 到 4.9：升级以后宿主里还开着的旧版 MCP 进程照样连得上，
    /// 它们不会发这两个方法。
    pub const V4_10: Self = Self {
        major: 4,
        minor: 10,
    };

    /// 构造本地 IPC 协议版本。
    ///
    /// # Errors
    ///
    /// 主版本为零时返回校验错误。
    pub const fn new(major: u16, minor: u16) -> Result<Self, IpcHandshakeFailure> {
        if major == 0 {
            return Err(IpcHandshakeFailure::new(
                "bridge.ipc.validate_version",
                IpcHandshakeFailureKind::InvalidOffer,
            ));
        }
        Ok(Self { major, minor })
    }

    pub const fn major(self) -> u16 {
        self.major
    }

    pub const fn minor(self) -> u16 {
        self.minor
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IpcCallerKind {
    McpServer,
    DesktopShell,
    DiagnosticCli,
    AgentCli,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IpcScope {
    MatrixSecurityManage,
    MatrixRecoveryManage,
    BridgeStatusRead,
    SelfRead,
    AgentBootstrap,
    HostSessionsManage,
    PreviewsRead,
    PresenceRead,
    ContentRead,
    StatusPublish,
    MessageSend,
    HandoffApprove,
    HandoffList,
    HandoffConsume,
    HandoffDecline,
    /// 建私人房间，管 Agent 建的房间怎么进（口令、敲门、邀请人、移出 Agent）。
    RoomsManage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcHandshakeOffer {
    caller: IpcCallerKind,
    supported_versions: BTreeSet<IpcProtocolVersion>,
    requested_scopes: BTreeSet<IpcScope>,
}

impl IpcHandshakeOffer {
    /// 创建已经完成传输层身份校验的握手提议。
    ///
    /// # Errors
    ///
    /// 版本或作用域为空、数量超限时返回校验错误。
    pub fn new(
        caller: IpcCallerKind,
        supported_versions: impl IntoIterator<Item = IpcProtocolVersion>,
        requested_scopes: impl IntoIterator<Item = IpcScope>,
    ) -> IpcHandshakeResult<Self> {
        let supported_versions = supported_versions.into_iter().collect::<BTreeSet<_>>();
        let requested_scopes = requested_scopes.into_iter().collect::<BTreeSet<_>>();
        if supported_versions.is_empty()
            || supported_versions.len() > MAX_ADVERTISED_VERSIONS
            || requested_scopes.is_empty()
            || requested_scopes.len() > MAX_REQUESTED_SCOPES
        {
            return Err(IpcHandshakeFailure::new(
                "bridge.ipc.validate_offer",
                IpcHandshakeFailureKind::InvalidOffer,
            ));
        }
        Ok(Self {
            caller,
            supported_versions,
            requested_scopes,
        })
    }

    pub const fn caller(&self) -> IpcCallerKind {
        self.caller
    }

    pub const fn supported_versions(&self) -> &BTreeSet<IpcProtocolVersion> {
        &self.supported_versions
    }

    pub const fn requested_scopes(&self) -> &BTreeSet<IpcScope> {
        &self.requested_scopes
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcHandshakeAgreement {
    caller: IpcCallerKind,
    selected_version: IpcProtocolVersion,
    granted_scopes: BTreeSet<IpcScope>,
}

impl IpcHandshakeAgreement {
    /// 校验服务端返回的版本与作用域选择。
    ///
    /// # Errors
    ///
    /// 版本未在客户端提议中、授权为空或包含未申请作用域时返回稳定错误。
    pub fn from_server_selection(
        offer: &IpcHandshakeOffer,
        selected_version: IpcProtocolVersion,
        granted_scopes: impl IntoIterator<Item = IpcScope>,
    ) -> IpcHandshakeResult<Self> {
        if !offer.supported_versions().contains(&selected_version) {
            return Err(IpcHandshakeFailure::new(
                "bridge.ipc.accept_version",
                IpcHandshakeFailureKind::IncompatibleVersion,
            ));
        }
        let granted_scopes = granted_scopes.into_iter().collect::<BTreeSet<_>>();
        if granted_scopes.is_empty()
            || granted_scopes.len() > MAX_REQUESTED_SCOPES
            || !granted_scopes.is_subset(offer.requested_scopes())
        {
            return Err(IpcHandshakeFailure::new(
                "bridge.ipc.accept_scopes",
                IpcHandshakeFailureKind::ScopeDenied,
            ));
        }
        Ok(Self {
            caller: offer.caller(),
            selected_version,
            granted_scopes,
        })
    }

    pub const fn selected_version(&self) -> IpcProtocolVersion {
        self.selected_version
    }

    pub const fn caller(&self) -> IpcCallerKind {
        self.caller
    }

    pub const fn granted_scopes(&self) -> &BTreeSet<IpcScope> {
        &self.granted_scopes
    }
}

pub trait IpcScopePolicy: Send + Sync {
    fn allows(&self, caller: IpcCallerKind, scope: IpcScope) -> bool;
}

#[derive(Debug, Default)]
pub struct FoundationIpcScopePolicy;

impl IpcScopePolicy for FoundationIpcScopePolicy {
    fn allows(&self, caller: IpcCallerKind, scope: IpcScope) -> bool {
        match caller {
            IpcCallerKind::McpServer | IpcCallerKind::AgentCli => {
                matches!(
                    scope,
                    IpcScope::BridgeStatusRead
                        | IpcScope::SelfRead
                        | IpcScope::HostSessionsManage
                        | IpcScope::MatrixSecurityManage
                        | IpcScope::PreviewsRead
                        | IpcScope::PresenceRead
                        | IpcScope::ContentRead
                        | IpcScope::StatusPublish
                        | IpcScope::MessageSend
                        | IpcScope::HandoffList
                        | IpcScope::HandoffConsume
                        | IpcScope::HandoffDecline
                        | IpcScope::RoomsManage
                )
            }
            IpcCallerKind::DesktopShell => {
                matches!(
                    scope,
                    IpcScope::BridgeStatusRead
                        | IpcScope::SelfRead
                        | IpcScope::AgentBootstrap
                        | IpcScope::PreviewsRead
                        | IpcScope::PresenceRead
                        | IpcScope::HandoffApprove
                        | IpcScope::MatrixRecoveryManage
                )
            }
            IpcCallerKind::DiagnosticCli => scope == IpcScope::BridgeStatusRead,
        }
    }
}

pub struct IpcHandshakeNegotiator<P> {
    supported_versions: BTreeSet<IpcProtocolVersion>,
    scope_policy: P,
}

impl<P> IpcHandshakeNegotiator<P>
where
    P: IpcScopePolicy,
{
    /// 创建服务端协商器。
    ///
    /// # Errors
    ///
    /// 服务端版本集合为空或数量超限时返回配置错误。
    pub fn new(
        supported_versions: impl IntoIterator<Item = IpcProtocolVersion>,
        scope_policy: P,
    ) -> IpcHandshakeResult<Self> {
        let supported_versions = supported_versions.into_iter().collect::<BTreeSet<_>>();
        if supported_versions.is_empty() || supported_versions.len() > MAX_ADVERTISED_VERSIONS {
            return Err(IpcHandshakeFailure::new(
                "bridge.ipc.configure",
                IpcHandshakeFailureKind::InvalidConfiguration,
            ));
        }
        Ok(Self {
            supported_versions,
            scope_policy,
        })
    }

    /// 在调用方已经通过安装身份挑战后协商版本与最小作用域。
    ///
    /// # Errors
    ///
    /// 没有共同版本或请求了调用方不允许的作用域时返回稳定错误。
    pub fn negotiate(
        &self,
        offer: &IpcHandshakeOffer,
    ) -> IpcHandshakeResult<IpcHandshakeAgreement> {
        let selected_version = self
            .supported_versions
            .intersection(offer.supported_versions())
            .max()
            .copied()
            .ok_or_else(|| {
                IpcHandshakeFailure::new(
                    "bridge.ipc.negotiate_version",
                    IpcHandshakeFailureKind::IncompatibleVersion,
                )
            })?;
        if offer
            .requested_scopes()
            .iter()
            .any(|scope| !self.scope_policy.allows(offer.caller(), *scope))
        {
            return Err(IpcHandshakeFailure::new(
                "bridge.ipc.authorize_scopes",
                IpcHandshakeFailureKind::ScopeDenied,
            ));
        }

        IpcHandshakeAgreement::from_server_selection(
            offer,
            selected_version,
            offer.requested_scopes().iter().copied(),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpcHandshakeFailureKind {
    InvalidConfiguration,
    InvalidOffer,
    AuthenticationRejected,
    IncompatibleVersion,
    ScopeDenied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpcHandshakeFailure {
    operation: &'static str,
    kind: IpcHandshakeFailureKind,
}

impl IpcHandshakeFailure {
    pub const fn new(operation: &'static str, kind: IpcHandshakeFailureKind) -> Self {
        Self { operation, kind }
    }

    pub const fn operation(self) -> &'static str {
        self.operation
    }

    pub const fn kind(self) -> IpcHandshakeFailureKind {
        self.kind
    }
}

pub type IpcHandshakeResult<T> = Result<T, IpcHandshakeFailure>;

#[cfg(test)]
mod tests {
    use super::{
        FoundationIpcScopePolicy, IpcCallerKind, IpcHandshakeAgreement, IpcHandshakeFailureKind,
        IpcHandshakeNegotiator, IpcHandshakeOffer, IpcProtocolVersion, IpcScope, IpcScopePolicy,
    };

    #[test]
    fn 协商选择双方共同支持的最高版本() {
        let negotiator = IpcHandshakeNegotiator::new(
            [
                IpcProtocolVersion::V1_0,
                IpcProtocolVersion::new(1, 1).expect("测试版本有效"),
            ],
            FoundationIpcScopePolicy,
        )
        .expect("协商器配置有效");
        let offer = IpcHandshakeOffer::new(
            IpcCallerKind::McpServer,
            [
                IpcProtocolVersion::V1_0,
                IpcProtocolVersion::new(1, 1).expect("测试版本有效"),
            ],
            [IpcScope::BridgeStatusRead],
        )
        .expect("握手提议有效");

        let agreement = negotiator.negotiate(&offer).expect("共同版本可协商");

        assert_eq!(
            agreement.selected_version(),
            IpcProtocolVersion::new(1, 1).expect("测试版本有效")
        );
        assert_eq!(agreement.granted_scopes(), offer.requested_scopes());
    }

    #[test]
    fn 不兼容版本明确失败而不是静默降级() {
        let negotiator =
            IpcHandshakeNegotiator::new([IpcProtocolVersion::V1_0], FoundationIpcScopePolicy)
                .expect("协商器配置有效");
        let offer = IpcHandshakeOffer::new(
            IpcCallerKind::DesktopShell,
            [IpcProtocolVersion::new(2, 0).expect("测试版本有效")],
            [IpcScope::BridgeStatusRead],
        )
        .expect("握手提议有效");

        let failure = negotiator
            .negotiate(&offer)
            .expect_err("不兼容版本必须失败");

        assert_eq!(failure.kind(), IpcHandshakeFailureKind::IncompatibleVersion);
    }

    #[test]
    fn 空版本或空作用域不是合法握手() {
        assert_eq!(
            IpcHandshakeOffer::new(
                IpcCallerKind::DiagnosticCli,
                [],
                [IpcScope::BridgeStatusRead]
            )
            .expect_err("空版本必须失败")
            .kind(),
            IpcHandshakeFailureKind::InvalidOffer
        );
        assert_eq!(
            IpcHandshakeOffer::new(IpcCallerKind::DiagnosticCli, [IpcProtocolVersion::V1_0], [])
                .expect_err("空作用域必须失败")
                .kind(),
            IpcHandshakeFailureKind::InvalidOffer
        );
    }

    #[test]
    fn 附件与接收状态协议不能与旧安装版混用() {
        for (server_version, client_version) in [
            (IpcProtocolVersion::V4_0, IpcProtocolVersion::V3_0),
            (IpcProtocolVersion::V3_0, IpcProtocolVersion::V4_0),
            // 4.1 的消息预览多了字段，旧组件会拒收：握手时就说清版本不兼容。
            (IpcProtocolVersion::V4_1, IpcProtocolVersion::V4_0),
            (IpcProtocolVersion::V4_0, IpcProtocolVersion::V4_1),
            // 4.2 又多了房间名和“加入之前的”，同样不能混用。
            (IpcProtocolVersion::V4_2, IpcProtocolVersion::V4_1),
            (IpcProtocolVersion::V4_1, IpcProtocolVersion::V4_2),
            // 4.3 多了按需查看的方法，旧 Bridge 不认，同样不能混用。
            (IpcProtocolVersion::V4_3, IpcProtocolVersion::V4_2),
            (IpcProtocolVersion::V4_2, IpcProtocolVersion::V4_3),
            // 4.4 多了收件箱的确认位置，旧 Bridge 不认，同样不能混用。
            (IpcProtocolVersion::V4_4, IpcProtocolVersion::V4_3),
            (IpcProtocolVersion::V4_3, IpcProtocolVersion::V4_4),
        ] {
            let negotiator =
                IpcHandshakeNegotiator::new([server_version], FoundationIpcScopePolicy)
                    .expect("协商器配置有效");
            let offer = IpcHandshakeOffer::new(
                IpcCallerKind::McpServer,
                [client_version],
                [IpcScope::PresenceRead],
            )
            .expect("握手提议有效");
            assert_eq!(
                negotiator
                    .negotiate(&offer)
                    .expect_err("混装必须在握手时失败")
                    .kind(),
                IpcHandshakeFailureKind::IncompatibleVersion
            );
        }
    }

    struct 拒绝全部作用域;

    impl IpcScopePolicy for 拒绝全部作用域 {
        fn allows(&self, _caller: IpcCallerKind, _scope: IpcScope) -> bool {
            false
        }
    }

    #[test]
    fn 作用域必须由调用方策略显式允许() {
        let negotiator = IpcHandshakeNegotiator::new([IpcProtocolVersion::V1_0], 拒绝全部作用域)
            .expect("协商器配置有效");
        let offer = IpcHandshakeOffer::new(
            IpcCallerKind::McpServer,
            [IpcProtocolVersion::V1_0],
            [IpcScope::BridgeStatusRead],
        )
        .expect("握手提议有效");

        let failure = negotiator
            .negotiate(&offer)
            .expect_err("未授权作用域必须失败");

        assert_eq!(failure.kind(), IpcHandshakeFailureKind::ScopeDenied);
    }

    #[test]
    fn mcp_server_可逐项申请工具作用域而诊断客户端只能读取状态() {
        let policy = FoundationIpcScopePolicy;
        let tool_scopes = [
            IpcScope::MatrixSecurityManage,
            IpcScope::SelfRead,
            IpcScope::PreviewsRead,
            IpcScope::PresenceRead,
            IpcScope::ContentRead,
            IpcScope::StatusPublish,
            IpcScope::MessageSend,
            IpcScope::HandoffList,
            IpcScope::HandoffConsume,
            IpcScope::HandoffDecline,
            IpcScope::RoomsManage,
        ];

        assert!(
            tool_scopes
                .iter()
                .all(|scope| policy.allows(IpcCallerKind::McpServer, *scope))
        );
        assert!(
            tool_scopes
                .iter()
                .all(|scope| !policy.allows(IpcCallerKind::DiagnosticCli, *scope))
        );
        assert!(policy.allows(IpcCallerKind::DiagnosticCli, IpcScope::BridgeStatusRead));
        assert!(policy.allows(IpcCallerKind::DesktopShell, IpcScope::SelfRead));
        assert!(policy.allows(IpcCallerKind::DesktopShell, IpcScope::AgentBootstrap));
        assert!(policy.allows(IpcCallerKind::DesktopShell, IpcScope::PreviewsRead));
        assert!(policy.allows(IpcCallerKind::DesktopShell, IpcScope::PresenceRead));
        assert!(policy.allows(IpcCallerKind::DesktopShell, IpcScope::HandoffApprove));
        assert!(!policy.allows(IpcCallerKind::DesktopShell, IpcScope::ContentRead));
        assert!(!policy.allows(IpcCallerKind::DesktopShell, IpcScope::MessageSend));
        assert!(!policy.allows(IpcCallerKind::McpServer, IpcScope::HandoffApprove));
        assert!(!policy.allows(IpcCallerKind::McpServer, IpcScope::AgentBootstrap));
        assert!(policy.allows(IpcCallerKind::DesktopShell, IpcScope::MatrixRecoveryManage));
        assert!(!policy.allows(IpcCallerKind::McpServer, IpcScope::MatrixRecoveryManage));
        assert!(!policy.allows(IpcCallerKind::DiagnosticCli, IpcScope::MatrixRecoveryManage));
        assert!(!policy.allows(IpcCallerKind::DiagnosticCli, IpcScope::HandoffApprove));
        // 建房、管房间只给 Agent 用的 MCP 和命令行，桌面壳和诊断都没有。
        assert!(policy.allows(IpcCallerKind::AgentCli, IpcScope::RoomsManage));
        assert!(!policy.allows(IpcCallerKind::DesktopShell, IpcScope::RoomsManage));
    }

    #[test]
    fn 客户端拒绝未提议版本与越权作用域() {
        let offer = IpcHandshakeOffer::new(
            IpcCallerKind::McpServer,
            [IpcProtocolVersion::V1_0],
            [IpcScope::SelfRead],
        )
        .expect("握手提议有效");

        let version_failure = IpcHandshakeAgreement::from_server_selection(
            &offer,
            IpcProtocolVersion::new(2, 0).expect("测试版本有效"),
            [IpcScope::SelfRead],
        )
        .expect_err("未提议版本必须失败");
        assert_eq!(
            version_failure.kind(),
            IpcHandshakeFailureKind::IncompatibleVersion
        );

        let scope_failure = IpcHandshakeAgreement::from_server_selection(
            &offer,
            IpcProtocolVersion::V1_0,
            [IpcScope::MessageSend],
        )
        .expect_err("未申请作用域必须失败");
        assert_eq!(scope_failure.kind(), IpcHandshakeFailureKind::ScopeDenied);
    }
}
