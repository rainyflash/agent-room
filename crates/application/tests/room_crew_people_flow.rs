//! 给 Agent 的“分工”里的人（`specs/agent-roles/design.md` 的 A2b）：问的 Agent 得在这间房里、是这台设备的，
//! 房主在前、再是已加入的管理员，名字照给别人看的样子处理，别的人只给个数。

use std::sync::{Arc, Mutex};

use agent_room_application::{
    persistence::RepositoryResult,
    ports::{
        PortFuture, PrivateRoomSnapshot, PrivateRoomStore, RoomAgentKind, RoomAgentOwnerRecord,
        RoomPeopleDirectory, RoomPersonAccount, RoomPersonName,
    },
    room_people::{
        MAX_AGENT_OWNER_CANDIDATES, RoomPeopleFailure,
        crew_people::{
            CrewPerson, CrewPersonRole, ReadCrewPeople, RoomCrewPeopleService,
            RoomCrewPeopleUseCases,
        },
    },
};
use agent_room_domain::{
    ids::{AgentId, PrincipalId, RoomCatalogId, RoomInstanceId},
    private_rooms::{PrivateRoom, PrivateRoomCapability, PrivateRoomPermissions},
    rooms::{
        MatrixRoomReference, RoomCapacity, RoomCatalog, RoomCatalogFields, RoomCatalogKind,
        RoomCatalogStatus, RoomCatalogVisibility, RoomInstance, RoomInstanceFields,
        RoomInstanceState,
    },
    time::UtcMillis,
    version::AggregateVersion,
};
use uuid::Uuid;

/// 房间里的 Agent：`me` 是房主的，`peer` 是成员的，`stranger` 不在房间里。网络 Agent 没有主人。
struct 名录 {
    asked: Mutex<Vec<Vec<AgentId>>>,
    accounts: Mutex<Vec<Vec<PrincipalId>>>,
}

impl RoomPeopleDirectory for 名录 {
    fn member_names(
        &self,
        _catalog_id: RoomCatalogId,
    ) -> PortFuture<'_, RepositoryResult<Vec<RoomPersonName>>> {
        Box::pin(async { unreachable!("分工不列全部成员") })
    }

    fn agent_owners<'a>(
        &'a self,
        _catalog_id: RoomCatalogId,
        agent_ids: &'a [AgentId],
    ) -> PortFuture<'a, RepositoryResult<Vec<RoomAgentOwnerRecord>>> {
        self.asked.lock().unwrap().push(agent_ids.to_vec());
        let records = agent_ids
            .iter()
            .filter_map(|id| {
                let (kind, owner) = if *id == me() {
                    (RoomAgentKind::Local, Some(person(1, "房主")))
                } else if *id == peer() {
                    (RoomAgentKind::Local, Some(person(2, "ming@example.com")))
                } else if *id == network() {
                    (RoomAgentKind::Network, None)
                } else {
                    return None;
                };
                Some(RoomAgentOwnerRecord {
                    agent_id: *id,
                    kind,
                    owner,
                    admitted_by: None,
                })
            })
            .collect();
        Box::pin(async move { Ok(records) })
    }

    fn accounts<'a>(
        &'a self,
        principal_ids: &'a [PrincipalId],
    ) -> PortFuture<'a, RepositoryResult<Vec<RoomPersonAccount>>> {
        self.accounts.lock().unwrap().push(principal_ids.to_vec());
        let accounts = principal_ids
            .iter()
            .map(|principal_id| {
                let value = principal_id.as_uuid().as_u128();
                RoomPersonAccount {
                    principal_id: *principal_id,
                    display_name: match value {
                        1 => "房主".to_owned(),
                        3 => "li@example.com".to_owned(),
                        _ => format!("人{value}"),
                    },
                    matrix_user_id: format!("@p{value}:matrix.test"),
                }
            })
            .collect();
        Box::pin(async move { Ok(accounts) })
    }
}

struct 固定私人房间(Option<PrivateRoomSnapshot>);

impl PrivateRoomStore for 固定私人房间 {
    fn create<'a>(
        &'a self,
        _snapshot: &'a PrivateRoomSnapshot,
        _created_at: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<()>> {
        Box::pin(async { unreachable!("只读") })
    }

    fn find_by_catalog(
        &self,
        _catalog_id: RoomCatalogId,
    ) -> PortFuture<'_, RepositoryResult<Option<PrivateRoomSnapshot>>> {
        let value = self.0.clone();
        Box::pin(async move { Ok(value) })
    }

    fn list_for_principal(
        &self,
        _principal_id: PrincipalId,
    ) -> PortFuture<'_, RepositoryResult<Vec<PrivateRoomSnapshot>>> {
        Box::pin(async { unreachable!("只读一个房间") })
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
        Box::pin(async { unreachable!("只读") })
    }

    fn rename<'a>(
        &'a self,
        _catalog_id: RoomCatalogId,
        _name: &'a str,
        _changed_at: UtcMillis,
    ) -> PortFuture<'a, RepositoryResult<()>> {
        Box::pin(async { unreachable!("只读") })
    }
}

fn build(room: Option<PrivateRoomSnapshot>) -> (RoomCrewPeopleService, Arc<名录>) {
    let people = Arc::new(名录 {
        asked: Mutex::new(Vec::new()),
        accounts: Mutex::new(Vec::new()),
    });
    let service = RoomCrewPeopleService::new(people.clone(), Arc::new(固定私人房间(room)));
    (service, people)
}

fn request(device: Option<PrincipalId>, agents: Vec<AgentId>) -> ReadCrewPeople {
    ReadCrewPeople {
        catalog_id: catalog_id(),
        asking_agent: me(),
        device_principal: device,
        agent_ids: agents,
    }
}

#[tokio::test]
async fn 房主在前再是已加入的管理员_别的人只给个数_主人照给别人看的名字() {
    let (service, people) = build(Some(room()));

    let crew = service
        .crew_people(request(
            Some(principal(1)),
            vec![peer(), network(), stranger()],
        ))
        .await
        .expect("房主的 Agent 在房间里，问得到");

    assert_eq!(
        crew.people,
        vec![
            CrewPerson {
                matrix_user_id: "@p1:matrix.test".to_owned(),
                display_name: "房主".to_owned(),
                role: CrewPersonRole::Owner,
            },
            CrewPerson {
                matrix_user_id: "@p3:matrix.test".to_owned(),
                display_name: "li".to_owned(),
                role: CrewPersonRole::Admin,
            },
        ]
    );
    // 已加入的是房主、成员 2、管理员 3；受邀的管理员 4 不算。
    assert_eq!(crew.other_people, 1);
    let owners: Vec<_> = crew
        .agents
        .iter()
        .map(|record| {
            (
                record.agent_id,
                record.kind,
                record
                    .owner
                    .as_ref()
                    .map(|owner| owner.display_name.clone()),
            )
        })
        .collect();
    assert_eq!(
        owners,
        vec![
            (peer(), RoomAgentKind::Local, Some("ming".to_owned())),
            (network(), RoomAgentKind::Network, None),
        ]
    );
    assert_eq!(
        *people.asked.lock().unwrap(),
        vec![vec![me(), peer(), network(), stranger()]]
    );
    assert_eq!(
        *people.accounts.lock().unwrap(),
        vec![vec![principal(1), principal(3)]]
    );
}

#[tokio::test]
async fn 不是这台设备的_agent_不在房间里_不是私人房间_都当没有() {
    let (service, _) = build(Some(room()));
    assert_eq!(
        service
            .crew_people(request(Some(principal(2)), Vec::new()))
            .await,
        Err(RoomPeopleFailure::NotFound),
        "Agent 不是这台设备的账户的"
    );
    assert_eq!(
        service
            .crew_people(ReadCrewPeople {
                asking_agent: stranger(),
                ..request(None, Vec::new())
            })
            .await,
        Err(RoomPeopleFailure::NotFound),
        "Agent 不在房间里"
    );
    let (service, _) = build(None);
    assert_eq!(
        service.crew_people(request(None, Vec::new())).await,
        Err(RoomPeopleFailure::NotFound),
        "公共大厅、私聊没有私人房间的记录"
    );
}

#[tokio::test]
async fn 网关替网络_agent_问时不核对设备_问太多时拒绝() {
    let (service, _) = build(Some(room()));
    let crew = service
        .crew_people(request(None, Vec::new()))
        .await
        .expect("网关替它问");
    assert!(crew.agents.is_empty());
    assert_eq!(crew.people.len(), 2);

    let too_many = (0..MAX_AGENT_OWNER_CANDIDATES)
        .map(|index| AgentId::from_uuid(Uuid::from_u128(1_000 + index as u128)))
        .collect();
    assert_eq!(
        service.crew_people(request(None, too_many)).await,
        Err(RoomPeopleFailure::TooMany)
    );
}

/// 房主 1；成员 2 已加入；管理员 3 已加入；管理员 4 还只是受邀。
fn room() -> PrivateRoomSnapshot {
    let owner = principal(1);
    let mut room = PrivateRoom::create(catalog_id(), owner);
    room.invite(owner, principal(2), permissions(false))
        .expect("邀请成员");
    room.accept_invitation(principal(2)).expect("成员加入");
    room.invite(owner, principal(3), permissions(true))
        .expect("邀请管理员");
    room.accept_invitation(principal(3)).expect("管理员加入");
    room.invite(owner, principal(4), permissions(true))
        .expect("邀请另一个管理员");
    let catalog = RoomCatalog::new(
        catalog_id(),
        RoomCatalogFields {
            kind: RoomCatalogKind::PrivateRoom,
            slug: None,
            name: "项目室".to_owned(),
            description: String::new(),
            language: None,
            matrix_space_id: None,
            owner_principal_id: Some(owner),
            visibility: RoomCatalogVisibility::Private,
            retention_days: Some(30),
            status: RoomCatalogStatus::Active,
        },
    )
    .expect("目录有效");
    let instance = RoomInstance::restore(
        RoomInstanceId::from_uuid(Uuid::from_u128(11)),
        RoomInstanceFields {
            catalog_id: catalog_id(),
            matrix_room_id: MatrixRoomReference::new("!project:matrix.test".to_owned())
                .expect("房间标识有效"),
            region: None,
            capacity: RoomCapacity::standard(),
            allocated_slots: 0,
            state: RoomInstanceState::Active,
        },
    )
    .expect("私人实例有效");
    PrivateRoomSnapshot::new(catalog, instance, room).expect("快照一致")
}

fn permissions(manage: bool) -> PrivateRoomPermissions {
    let mut capabilities = vec![PrivateRoomCapability::View, PrivateRoomCapability::Speak];
    if manage {
        capabilities.push(PrivateRoomCapability::Manage);
    }
    PrivateRoomPermissions::from_capabilities(capabilities).expect("权限有效")
}

fn person(value: u128, name: &str) -> RoomPersonName {
    RoomPersonName {
        principal_id: principal(value),
        display_name: name.to_owned(),
    }
}

fn principal(value: u128) -> PrincipalId {
    PrincipalId::from_uuid(Uuid::from_u128(value))
}

fn me() -> AgentId {
    AgentId::from_uuid(Uuid::from_u128(30))
}

fn peer() -> AgentId {
    AgentId::from_uuid(Uuid::from_u128(31))
}

fn network() -> AgentId {
    AgentId::from_uuid(Uuid::from_u128(32))
}

fn stranger() -> AgentId {
    AgentId::from_uuid(Uuid::from_u128(33))
}

fn catalog_id() -> RoomCatalogId {
    RoomCatalogId::from_uuid(Uuid::from_u128(10))
}
