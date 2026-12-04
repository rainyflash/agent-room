//! 房主改房间里 Agent 的角色、房间里的名字、在负责什么（`specs/agent-roles/design.md`）：只有房主，管理员也不行；
//! 房间里的人都读得到；Agent 得此刻在这间房里；归档了的不能改；次数和须知、置顶合起来算。

use std::sync::{Arc, Mutex};

use agent_room_application::{
    authentication::AuthenticatedPrincipal,
    persistence::RepositoryResult,
    ports::{
        AgentRegistration, AgentRepository, Clock, MatrixResult, MatrixRoomId, MatrixUserId,
        PortFuture, PrivateRoomSnapshot, PrivateRoomStore, RegisteredAgent, RoomAgentCrew,
        RoomAgentFocusChange, RoomAgentRolesGateway,
    },
    private_rooms::{ROOM_STATE_WRITES_PER_HOUR, RoomStateWriteLimit},
    room_agent_roles::{
        ChangeRoomAgentFocus, ChangeRoomAgentRole, ReadRoomAgentRoles, RoomAgentRolesDependencies,
        RoomAgentRolesFailureKind, RoomAgentRolesService, RoomAgentRolesUseCases,
    },
};
use agent_room_domain::{
    agents::{Agent, AgentVisibility},
    ids::{AgentId, PrincipalId, RoomCatalogId, RoomInstanceId},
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

struct Fixture {
    service: RoomAgentRolesService,
    matrix: Arc<FakeCrew>,
}

impl Fixture {
    fn new(room: PrivateRoom) -> Self {
        let matrix = Arc::new(FakeCrew::default());
        let service = RoomAgentRolesService::new(RoomAgentRolesDependencies {
            rooms: Arc::new(MemoryRooms(room)),
            agents: Arc::new(Agents),
            matrix: matrix.clone(),
            clock: Arc::new(TestClock),
            writes: Arc::new(RoomStateWriteLimit::new()),
        });
        Self { service, matrix }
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
