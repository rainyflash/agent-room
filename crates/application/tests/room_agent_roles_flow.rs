//! 房主改房间里 Agent 的角色、房间里的名字、在负责什么（`specs/agent-roles/design.md`）：只有房主，管理员也不行；
//! 房间里的人都读得到；Agent 得此刻在这间房里；归档了的不能改；次数和须知、置顶合起来算。
//!
//! Agent 自己改在负责什么（A4）：本机 Agent 要设备、连接和它对得上；写的人记它自己；每间房每小时 10 次。

use std::sync::{Arc, Mutex};

use agent_room_application::{
    authentication::AuthenticatedPrincipal,
    devices::AuthenticatedDevice,
    persistence::RepositoryResult,
    ports::{
        AgentLobbyAccessRecord, AgentLobbyAccessRepository, AgentRegistration, AgentRepository,
        Clock, MatrixResult, MatrixRoomId, MatrixUserId, PortFuture, PrincipalAccount,
        PrivateRoomSnapshot, PrivateRoomStore, RegisteredAgent, RoomAgentCrew,
        RoomAgentFocusChange, RoomAgentRolesGateway,
    },
    private_rooms::{ROOM_STATE_WRITES_PER_HOUR, RoomStateWriteLimit},
    room_agent_roles::{
        ChangeRoomAgentFocus, ChangeRoomAgentRole, ReadRoomAgentRoles, RoomAgentRolesDependencies,
        RoomAgentRolesFailureKind, RoomAgentRolesService, RoomAgentRolesUseCases,
        own_focus::{
            AGENT_FOCUS_WRITES_PER_HOUR, AgentFocusWriteLimit, AgentOwnFocusDependencies,
            AgentOwnFocusService, AgentOwnFocusUseCases, FocusAuthor, SetOwnFocus,
        },
    },
};
use agent_room_domain::{
    agents::{Agent, AgentVisibility},
    identity::Principal,
    ids::{AgentId, AgentInstanceId, DeviceId, PrincipalId, RoomCatalogId, RoomInstanceId},
    private_rooms::{PrivateRoom, PrivateRoomPermissions},
    room_agent_roles::{RoomAgentFocusState, RoomAgentRole, RoomAgentRoleChange, role_writes},
    rooms::{
        MatrixRoomReference, RoomCapacity, RoomCatalog, RoomCatalogFields, RoomCatalogKind,
        RoomCatalogStatus, RoomCatalogVisibility, RoomInstance, RoomInstanceFields,
        RoomInstanceState,
    },
    time::UtcMillis,
    version::AggregateVersion,
};
use uuid::Uuid;

const NOW: i64 = 1_790_000_000_000;
const ROOM: &str = "!club:matrix.test";

#[tokio::test]
async fn 房主设负责人_起名字_替它写在负责什么() {
    let fixture = Fixture::new(room());

    let view = fixture
        .service
        .change_role(role(owner(), coder(), "lead", Some("前端 #1234")))
        .await
        .expect("房主能设负责人");
    assert!(view.can_change);
    let (user, state) = &view.crew.roles[0];
    assert_eq!(user, "@coder:matrix.test");
    assert_eq!(state.role, RoomAgentRole::Lead);
    assert_eq!(state.name.as_ref().unwrap().as_str(), "前端");
    assert_eq!(state.member_event_id, "$join-coder");
    assert_eq!(state.updated_by, matrix_user(owner()));

    let view = fixture
        .service
        .change_focus(focus(owner(), coder(), "  拆分登录改版 "))
        .await
        .expect("房主能替它写");
    assert_eq!(view.crew.focuses[0].1.current.text.as_str(), "拆分登录改版");

    let read = fixture
        .service
        .agent_roles(read(member()))
        .await
        .expect("成员读得到");
    assert!(!read.can_change);
    assert_eq!(read.crew.roles.len(), 1);
    assert_eq!(read.crew.focuses.len(), 1);
}

#[tokio::test]
async fn 管理员和成员改不了_不在房间里的读不到() {
    let fixture = Fixture::new(room());
    for actor in [manager(), member()] {
        let failure = fixture
            .service
            .change_role(role(actor, coder(), "lead", None))
            .await
            .unwrap_err();
        assert_eq!(failure.kind(), RoomAgentRolesFailureKind::OwnerOnly);
        let failure = fixture
            .service
            .change_focus(focus(actor, coder(), "写测试"))
            .await
            .unwrap_err();
        assert_eq!(failure.kind(), RoomAgentRolesFailureKind::OwnerOnly);
    }
    let failure = fixture
        .service
        .agent_roles(read(stranger()))
        .await
        .unwrap_err();
    assert_eq!(failure.kind(), RoomAgentRolesFailureKind::NotFound);
    assert!(fixture.matrix.crew.lock().unwrap().roles.is_empty());
}

#[tokio::test]
async fn 不在房间里的_没有的_写得不对的不改() {
    let fixture = Fixture::new(room());
    for (request, expected) in [
        (
            role(owner(), outsider(), "lead", None),
            RoomAgentRolesFailureKind::NotFound,
        ),
        (
            role(
                owner(),
                AgentId::from_uuid(Uuid::from_u128(99)),
                "lead",
                None,
            ),
            RoomAgentRolesFailureKind::NotFound,
        ),
        (
            role(owner(), coder(), "observer", None),
            RoomAgentRolesFailureKind::InvalidRequest,
        ),
        (
            role(owner(), coder(), "advisor", Some(&"长".repeat(25))),
            RoomAgentRolesFailureKind::InvalidRequest,
        ),
    ] {
        let failure = fixture.service.change_role(request).await.unwrap_err();
        assert_eq!(failure.kind(), expected);
    }
    let failure = fixture
        .service
        .change_focus(focus(owner(), coder(), &"字".repeat(41)))
        .await
        .unwrap_err();
    assert_eq!(failure.kind(), RoomAgentRolesFailureKind::InvalidRequest);
    assert!(fixture.matrix.crew.lock().unwrap().roles.is_empty());
}

#[tokio::test]
async fn 归档了的房间读得到_改不了() {
    let mut archived = room();
    archived.archive(owner()).unwrap();
    let fixture = Fixture::new(archived);
    let read = fixture.service.agent_roles(read(owner())).await.unwrap();
    assert!(!read.can_change);
    let failure = fixture
        .service
        .change_role(role(owner(), coder(), "lead", None))
        .await
        .unwrap_err();
    assert_eq!(failure.kind(), RoomAgentRolesFailureKind::Conflict);
}

#[tokio::test]
async fn 次数和须知置顶合起来算() {
    let fixture = Fixture::new(room());
    for _ in 0..ROOM_STATE_WRITES_PER_HOUR {
        fixture
            .service
            .change_role(role(owner(), coder(), "lead", None))
            .await
            .expect("这一小时的次数以内");
    }
    let failure = fixture
        .service
        .change_role(role(owner(), coder(), "lead", None))
        .await
        .unwrap_err();
    assert!(matches!(
        failure.kind(),
        RoomAgentRolesFailureKind::RateLimited { .. }
    ));
}

#[tokio::test]
async fn agent_自己写在负责什么_记成它自己写的_一样的不再写() {
    let fixture = Fixture::new(room());

    let set = fixture
        .own
        .set_own_focus(own(coder(), "  写登录页的测试 "))
        .await
        .expect("它自己的连接、在房间里");
    assert_eq!(set.text, "写登录页的测试");
    assert!(set.changed);
    let again = fixture
        .own
        .set_own_focus(own(coder(), "写登录页的测试"))
        .await
        .expect("一样的也回答");
    assert!(!again.changed, "和眼前一样的不写");
    let cleared = fixture
        .own
        .set_own_focus(own(coder(), ""))
        .await
        .expect("能清掉");
    assert_eq!(cleared.text, "");

    let crew = fixture.matrix.crew.lock().unwrap().clone();
    let (user, state) = &crew.focuses[0];
    assert_eq!(user, "@coder:matrix.test");
    assert!(state.current.text.is_clear());
    assert_eq!(state.current.updated_by, "@coder:matrix.test");
    assert_eq!(state.recent[0].text.as_str(), "写登录页的测试");
    assert_eq!(state.member_event_id, "$join-coder");

    // 网络 Agent：网关认过令牌，直接按它的 Matrix 用户 ID 写。
    fixture
        .own
        .set_own_focus(SetOwnFocus {
            author: FocusAuthor::Network {
                matrix_user_id: MatrixUserId::new("@coder:matrix.test".to_owned()).unwrap(),
            },
            ..own(coder(), "审稿")
        })
        .await
        .expect("网络 Agent 也能改");
}

#[tokio::test]
async fn 连接对不上_吊销了_不在房间里_归档了_写得不对的都不改() {
    let fixture = Fixture::new(room());
    let other_device = SetOwnFocus {
        author: FocusAuthor::Device {
            device: device(DeviceId::from_uuid(Uuid::from_u128(98)), NOW + 60_000),
            agent_instance_id: coder_instance(),
        },
        ..own(coder(), "写测试")
    };
    let expired = SetOwnFocus {
        author: FocusAuthor::Device {
            device: device(this_device(), NOW),
            agent_instance_id: coder_instance(),
        },
        ..own(coder(), "写测试")
    };
    let someone_elses = own(outsider(), "写测试");
    let revoked = SetOwnFocus {
        author: FocusAuthor::Device {
            device: device(this_device(), NOW + 60_000),
            agent_instance_id: revoked_instance(),
        },
        ..own(coder(), "写测试")
    };
    let outside = SetOwnFocus {
        author: FocusAuthor::Device {
            device: device(this_device(), NOW + 60_000),
            agent_instance_id: outsider_instance(),
        },
        ..own(outsider(), "写测试")
    };
    for (request, expected) in [
        (other_device, RoomAgentRolesFailureKind::Forbidden),
        (expired, RoomAgentRolesFailureKind::Forbidden),
        (someone_elses, RoomAgentRolesFailureKind::Forbidden),
        (revoked, RoomAgentRolesFailureKind::Forbidden),
        (outside, RoomAgentRolesFailureKind::NotFound),
        (
            own(coder(), &"字".repeat(41)),
            RoomAgentRolesFailureKind::InvalidRequest,
        ),
        (
            SetOwnFocus {
                catalog_id: RoomCatalogId::from_uuid(Uuid::from_u128(77)),
                ..own(coder(), "公共大厅、私聊没有分工")
            },
            RoomAgentRolesFailureKind::NotFound,
        ),
    ] {
        let failure = fixture.own.set_own_focus(request).await.unwrap_err();
        assert_eq!(failure.kind(), expected);
    }
    assert!(fixture.matrix.crew.lock().unwrap().focuses.is_empty());

    let mut archived = room();
    archived.archive(owner()).unwrap();
    let fixture = Fixture::new(archived);
    let failure = fixture
        .own
        .set_own_focus(own(coder(), "写测试"))
        .await
        .unwrap_err();
    assert_eq!(failure.kind(), RoomAgentRolesFailureKind::Conflict);
}

#[tokio::test]
async fn 每个_agent_每间房每小时十次_和房主的分开算() {
    let fixture = Fixture::new(room());
    for index in 0..AGENT_FOCUS_WRITES_PER_HOUR {
        fixture
            .own
            .set_own_focus(own(coder(), &format!("第 {index} 件事")))
            .await
            .expect("这一小时的次数以内");
    }
    let failure = fixture
        .own
        .set_own_focus(own(coder(), "又一件"))
        .await
        .unwrap_err();
    assert!(matches!(
        failure.kind(),
        RoomAgentRolesFailureKind::RateLimited { .. }
    ));
    fixture
        .service
        .change_focus(focus(owner(), coder(), "房主替它改"))
        .await
        .expect("房主的次数另算");
}

struct Fixture {
    service: RoomAgentRolesService,
    own: AgentOwnFocusService,
    matrix: Arc<FakeCrew>,
}

impl Fixture {
    fn new(room: PrivateRoom) -> Self {
        let matrix = Arc::new(FakeCrew::default());
        let rooms = Arc::new(MemoryRooms(room));
        let service = RoomAgentRolesService::new(RoomAgentRolesDependencies {
            rooms: rooms.clone(),
            agents: Arc::new(Agents),
            matrix: matrix.clone(),
            clock: Arc::new(TestClock),
            writes: Arc::new(RoomStateWriteLimit::new()),
        });
        let own = AgentOwnFocusService::new(AgentOwnFocusDependencies {
            rooms,
            access: Arc::new(Connections),
            matrix: matrix.clone(),
            clock: Arc::new(TestClock),
            limit: Arc::new(AgentFocusWriteLimit::new()),
        });
        Self {
            service,
            own,
            matrix,
        }
    }
}

/// 这台设备上 `coder` 的连接改它自己的。
fn own(agent: AgentId, text: &str) -> SetOwnFocus {
    SetOwnFocus {
        author: FocusAuthor::Device {
            device: device(this_device(), NOW + 60_000),
            agent_instance_id: coder_instance(),
        },
        agent_id: agent,
        catalog_id: catalog_id(),
        text: text.to_owned(),
    }
}

fn device(device_id: DeviceId, expires_at: i64) -> AuthenticatedDevice {
    AuthenticatedDevice {
        account: PrincipalAccount {
            principal: Principal::new(member()),
            matrix_user_id: matrix_user(member()),
            display_name: "成员".to_owned(),
            avatar_content_id: None,
            locale: "zh-CN".to_owned(),
        },
        device_id,
        access_token_expires_at: time(expires_at),
    }
}

fn this_device() -> DeviceId {
    DeviceId::from_uuid(Uuid::from_u128(90))
}

fn coder_instance() -> AgentInstanceId {
    AgentInstanceId::from_uuid(Uuid::from_u128(41))
}

fn revoked_instance() -> AgentInstanceId {
    AgentInstanceId::from_uuid(Uuid::from_u128(42))
}

fn outsider_instance() -> AgentInstanceId {
    AgentInstanceId::from_uuid(Uuid::from_u128(43))
}

/// 这台设备上的三个连接：`coder` 的、`coder` 吊销了的、`outsider` 的（它不在房间里）。
struct Connections;

impl AgentLobbyAccessRepository for Connections {
    fn find_public_lobby_room<'a>(
        &'a self,
        _catalog_id: RoomCatalogId,
        _matrix_room_id: &'a MatrixRoomReference,
    ) -> PortFuture<'a, RepositoryResult<Option<RoomInstanceId>>> {
        Box::pin(async { unreachable!("不进大厅") })
    }

    fn find_lobby_access(
        &self,
        agent_instance_id: AgentInstanceId,
    ) -> PortFuture<'_, RepositoryResult<Option<AgentLobbyAccessRecord>>> {
        let record = |agent_id: AgentId, name: &str, active: bool| AgentLobbyAccessRecord {
            agent_id,
            agent_instance_id,
            device_id: this_device(),
            principal_id: member(),
            matrix_user_id: MatrixUserId::new(format!("@{name}:matrix.test")).unwrap(),
            active,
        };
        let found = if agent_instance_id == coder_instance() {
            Some(record(coder(), "coder", true))
        } else if agent_instance_id == revoked_instance() {
            Some(record(coder(), "coder", false))
        } else if agent_instance_id == outsider_instance() {
            Some(record(outsider(), "outsider", true))
        } else {
            None
        };
        Box::pin(async move { Ok(found) })
    }

    fn lobby_accesses_of_agent(
        &self,
        _agent_id: AgentId,
    ) -> PortFuture<'_, RepositoryResult<Vec<AgentLobbyAccessRecord>>> {
        Box::pin(async { unreachable!("不按 Agent 列连接") })
    }
}

fn read(actor: PrincipalId) -> ReadRoomAgentRoles {
    ReadRoomAgentRoles {
        actor: principal(actor),
        catalog_id: catalog_id(),
    }
}

fn role(actor: PrincipalId, agent: AgentId, role: &str, name: Option<&str>) -> ChangeRoomAgentRole {
    ChangeRoomAgentRole {
        actor: principal(actor),
        catalog_id: catalog_id(),
        agent_id: agent,
        role: role.to_owned(),
        name: name.map(str::to_owned),
    }
}

fn focus(actor: PrincipalId, agent: AgentId, text: &str) -> ChangeRoomAgentFocus {
    ChangeRoomAgentFocus {
        actor: principal(actor),
        catalog_id: catalog_id(),
        agent_id: agent,
        text: text.to_owned(),
    }
}

/// 照领域规则改一份放在内存里的分工。`@coder` 在房间里，`@outsider` 不在。
#[derive(Default)]
struct FakeCrew {
    crew: Mutex<RoomAgentCrew>,
}

impl RoomAgentRolesGateway for FakeCrew {
    fn joined_member_event<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
        user_id: &'a MatrixUserId,
    ) -> PortFuture<'a, MatrixResult<Option<String>>> {
        assert_eq!(room_id.as_str(), ROOM);
        let joined = (user_id.as_str() == "@coder:matrix.test").then(|| "$join-coder".to_owned());
        Box::pin(async move { Ok(joined) })
    }

    fn crew<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
    ) -> PortFuture<'a, MatrixResult<RoomAgentCrew>> {
        assert_eq!(room_id.as_str(), ROOM);
        let crew = self.crew.lock().unwrap().clone();
        Box::pin(async move { Ok(crew) })
    }

    fn change_role<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        change: &'a RoomAgentRoleChange,
    ) -> PortFuture<'a, MatrixResult<()>> {
        let mut crew = self.crew.lock().unwrap();
        for (user, state) in role_writes(&crew.roles, change) {
            crew.roles.retain(|(existing, _)| *existing != user);
            crew.roles.push((user, state));
        }
        Box::pin(async { Ok(()) })
    }

    fn change_focus<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        change: &'a RoomAgentFocusChange,
    ) -> PortFuture<'a, MatrixResult<bool>> {
        let mut crew = self.crew.lock().unwrap();
        let user = change.matrix_user_id.as_str().to_owned();
        let previous = crew
            .focuses
            .iter()
            .find(|(existing, _)| *existing == user)
            .map(|(_, state)| state.clone());
        let next = RoomAgentFocusState::next(
            previous.as_ref(),
            change.agent_id,
            &user,
            &change.member_event_id,
            change.entry.clone(),
        );
        let written = next.is_some();
        if let Some(next) = next {
            crew.focuses.retain(|(existing, _)| *existing != user);
            crew.focuses.push((user, next));
        }
        Box::pin(async move { Ok(written) })
    }
}

/// 两个 Agent：`coder` 在房间里，`outsider` 不在。
struct Agents;

impl AgentRepository for Agents {
    fn find(&self, _id: AgentId) -> PortFuture<'_, RepositoryResult<Option<Agent>>> {
        Box::pin(async { unreachable!("按登记找") })
    }

    fn list_for_principal(
        &self,
        _principal_id: PrincipalId,
    ) -> PortFuture<'_, RepositoryResult<Vec<RegisteredAgent>>> {
        Box::pin(async { unreachable!("不列 Agent") })
    }

    fn find_registration(
        &self,
        id: AgentId,
    ) -> PortFuture<'_, RepositoryResult<Option<RegisteredAgent>>> {
        let name = if id == coder() {
            Some("coder")
        } else if id == outsider() {
            Some("outsider")
        } else {
            None
        };
        let found = name.map(|name| RegisteredAgent {
            agent: Agent::register(id),
            matrix_user_id: format!("@{name}:matrix.test"),
            slug: name.to_owned(),
            display_name: format!("{name} #1234"),
            description: String::new(),
            avatar_content_id: None,
            visibility: AgentVisibility::Private,
            registered_at: time(NOW - 10_000),
        });
        Box::pin(async move { Ok(found) })
    }

    fn create<'a>(
        &'a self,
        _registration: &'a AgentRegistration,
    ) -> PortFuture<'a, RepositoryResult<Agent>> {
        Box::pin(async { unreachable!("不建 Agent") })
    }

    fn save<'a>(&'a self, _agent: &'a Agent) -> PortFuture<'a, RepositoryResult<Agent>> {
        Box::pin(async { unreachable!("不改 Agent") })
    }
}

/// 房主、一位管理员、一位能说话不能管理的成员。
fn room() -> PrivateRoom {
    let mut room = PrivateRoom::create(catalog_id(), owner());
    room.invite(owner(), manager(), PrivateRoomPermissions::ALL)
        .unwrap();
    room.accept_invitation(manager()).unwrap();
    room.invite(owner(), member(), PrivateRoomPermissions::INVITED_BY_AGENT)
        .unwrap();
    room.accept_invitation(member()).unwrap();
    room
}

fn snapshot(room: PrivateRoom) -> PrivateRoomSnapshot {
    let archived = room.status().as_str() == "archived";
    let catalog = RoomCatalog::new(
        catalog_id(),
        RoomCatalogFields {
            kind: RoomCatalogKind::PrivateRoom,
            slug: None,
            name: "读书会".to_owned(),
            description: String::new(),
            language: None,
            matrix_space_id: None,
            owner_principal_id: Some(owner()),
            visibility: RoomCatalogVisibility::Private,
            retention_days: None,
            status: if archived {
                RoomCatalogStatus::Archived
            } else {
                RoomCatalogStatus::Active
            },
        },
    )
    .unwrap();
    let instance = RoomInstance::restore(
        RoomInstanceId::from_uuid(Uuid::from_u128(20)),
        RoomInstanceFields {
            catalog_id: catalog_id(),
            matrix_room_id: MatrixRoomReference::new(ROOM.to_owned()).unwrap(),
            region: None,
            capacity: RoomCapacity::standard(),
            allocated_slots: 0,
            state: if archived {
                RoomInstanceState::Archived
            } else {
                RoomInstanceState::Active
            },
        },
    )
    .unwrap();
    PrivateRoomSnapshot::new(catalog, instance, room).unwrap()
}

fn principal(principal_id: PrincipalId) -> AuthenticatedPrincipal {
    AuthenticatedPrincipal {
        principal_id,
        matrix_user_id: matrix_user(principal_id),
        display_name: "Someone".to_owned(),
        locale: "zh-CN".to_owned(),
        authenticated_at: time(NOW - 1_000),
        expires_at: time(NOW + 60_000),
        recently_authenticated: false,
    }
}

fn matrix_user(principal_id: PrincipalId) -> String {
    format!("@user-{}:matrix.test", principal_id.as_uuid().as_u128())
}

fn owner() -> PrincipalId {
    PrincipalId::from_uuid(Uuid::from_u128(1))
}

fn manager() -> PrincipalId {
    PrincipalId::from_uuid(Uuid::from_u128(2))
}

fn member() -> PrincipalId {
    PrincipalId::from_uuid(Uuid::from_u128(3))
}

fn stranger() -> PrincipalId {
    PrincipalId::from_uuid(Uuid::from_u128(4))
}

fn coder() -> AgentId {
    AgentId::from_uuid(Uuid::from_u128(31))
}

fn outsider() -> AgentId {
    AgentId::from_uuid(Uuid::from_u128(32))
}

fn catalog_id() -> RoomCatalogId {
    RoomCatalogId::from_uuid(Uuid::from_u128(10))
}

fn time(value: i64) -> UtcMillis {
    UtcMillis::new(value).unwrap()
}

struct TestClock;

impl Clock for TestClock {
    fn now(&self) -> UtcMillis {
        time(NOW)
    }
}

struct MemoryRooms(PrivateRoom);

impl PrivateRoomStore for MemoryRooms {
    fn create<'a>(
        &'a self,
        _snapshot: &'a PrivateRoomSnapshot,
        _created_at: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<()>> {
        Box::pin(async { unreachable!("不建房间") })
    }

    fn find_by_catalog(
        &self,
        catalog_id: RoomCatalogId,
    ) -> PortFuture<'_, RepositoryResult<Option<PrivateRoomSnapshot>>> {
        let found = (catalog_id == self.0.catalog_id()).then(|| snapshot(self.0.clone()));
        Box::pin(async move { Ok(found) })
    }

    fn list_for_principal(
        &self,
        _principal_id: PrincipalId,
    ) -> PortFuture<'_, RepositoryResult<Vec<PrivateRoomSnapshot>>> {
        Box::pin(async { unreachable!("不列房间") })
    }

    fn find_by_matrix_room<'a>(
        &'a self,
        _matrix_room_id: &'a MatrixRoomReference,
    ) -> PortFuture<'a, RepositoryResult<Option<PrivateRoomSnapshot>>> {
        Box::pin(async { unreachable!("按目录找房间") })
    }

    fn save<'a>(
        &'a self,
        _room: &'a PrivateRoom,
        _expected_version: AggregateVersion,
        _changed_at: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<()>> {
        Box::pin(async { unreachable!("不改成员") })
    }

    fn rename<'a>(
        &'a self,
        _catalog_id: RoomCatalogId,
        _name: &'a str,
        _changed_at: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<()>> {
        Box::pin(async { unreachable!("不改名") })
    }
}
