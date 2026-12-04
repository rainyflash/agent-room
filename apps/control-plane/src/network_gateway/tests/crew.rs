//! 这间房的分工（A2c）：进房间时给现在的，记成交过了；同步里看到会改分工的状态以后，交消息时现算，一样的
//! 不交。没有分工的房间（公共大厅）不给，也不去读整份房间状态。
//!
//! Agent 自己改在负责什么（A4）：照它进过的房间认房间号，以它的 Matrix 用户 ID 交给用例。

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use agent_room_application::{
    ports::{
        MatrixEventId, MatrixEventType, MatrixResult, MatrixRoomId, MatrixRoomSync,
        MatrixRoomSyncKind, MatrixSyncBatch, MatrixSyncToken, MatrixTimelineEvent, MatrixUserId,
        PortFuture, RoomAgentCrew, RoomAgentFocusChange, RoomAgentKind, RoomAgentOwnerRecord,
        RoomAgentRolesGateway, RoomCrewAgent, RoomPersonName,
    },
    room_agent_roles::{
        RoomAgentRolesFailure, RoomAgentRolesFailureKind, RoomAgentRolesResult,
        own_focus::{AgentOwnFocusUseCases, FocusAuthor, OwnFocus, SetOwnFocus},
    },
    room_people::{
        RoomPeopleFailure, RoomPeopleResult,
        crew_people::{
            CrewPeople, CrewPerson, CrewPersonRole, ReadCrewPeople, RoomCrewPeopleUseCases,
        },
    },
};
use agent_room_domain::{
    ids::{AgentId, PrincipalId},
    room_agent_roles::{
        AgentRoomName, ROOM_AGENT_ROLE_EVENT_TYPE, RoomAgentRole, RoomAgentRoleChange,
        RoomAgentRoleState,
    },
    time::UtcMillis,
};
use serde_json::json;
use uuid::Uuid;

use super::{
    FakeSignatures, Harness, KnownInstances, NetworkAgentMessaging, OTHER_AGENT, OWN_AGENT,
    PRIVATE_ROOM, ROOM, TOKEN, TokioClock, agent, everything, harness_in, matrix_user,
};
use crate::network_gateway::{
    EncryptedSessions, NetworkAgentMessageDraft, NetworkAgentMessages, NetworkGateway,
    NetworkGatewayDependencies, NetworkGatewayFailure, crew::CrewSources,
};

/// 假的“Agent 自己改在负责什么”：记下请求；`failure` 有值时照它回答，没有就当写上了。
#[derive(Default)]
struct FakeFocus {
    requests: Mutex<Vec<SetOwnFocus>>,
    failure: Mutex<Option<RoomAgentRolesFailureKind>>,
}

impl AgentOwnFocusUseCases for FakeFocus {
    fn set_own_focus(
        &self,
        request: SetOwnFocus,
    ) -> PortFuture<'_, RoomAgentRolesResult<OwnFocus>> {
        let text = request.text.trim().to_owned();
        self.requests.lock().unwrap().push(request);
        let failure = *self.failure.lock().unwrap();
        Box::pin(async move {
            match failure {
                Some(kind) => Err(RoomAgentRolesFailure::new("test", kind)),
                None => Ok(OwnFocus {
                    text,
                    changed: true,
                }),
            }
        })
    }
}

/// 假的应用服务：整份房间状态挑出来的分工照 `crew` 给，记着读了几次。
#[derive(Default)]
struct FakeRoles {
    crew: Mutex<RoomAgentCrew>,
    reads: Mutex<usize>,
}

impl RoomAgentRolesGateway for FakeRoles {
    fn joined_member_event<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        _user_id: &'a MatrixUserId,
    ) -> PortFuture<'a, MatrixResult<Option<String>>> {
        Box::pin(async { unreachable!("网关不改角色") })
    }

    fn crew<'a>(
        &'a self,
        room_id: &'a MatrixRoomId,
    ) -> PortFuture<'a, MatrixResult<RoomAgentCrew>> {
        assert_eq!(room_id.as_str(), PRIVATE_ROOM);
        *self.reads.lock().unwrap() += 1;
        let crew = self.crew.lock().unwrap().clone();
        Box::pin(async move { Ok(crew) })
    }

    fn change_role<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        _change: &'a RoomAgentRoleChange,
    ) -> PortFuture<'a, MatrixResult<()>> {
        Box::pin(async { unreachable!("网关不改角色") })
    }

    fn change_focus<'a>(
        &'a self,
        _room_id: &'a MatrixRoomId,
        _change: &'a RoomAgentFocusChange,
    ) -> PortFuture<'a, MatrixResult<bool>> {
        Box::pin(async { unreachable!("网关不改在负责什么") })
    }
}

/// 假的控制面用例：另一个 Agent 是小张的，房主是小张；`no_roles` 时说这间房没有分工。
#[derive(Default)]
struct FakePeople {
    requests: Mutex<Vec<ReadCrewPeople>>,
    no_roles: bool,
}

impl RoomCrewPeopleUseCases for FakePeople {
    fn crew_people(&self, request: ReadCrewPeople) -> PortFuture<'_, RoomPeopleResult<CrewPeople>> {
        let asked = request.agent_ids.clone();
        self.requests.lock().unwrap().push(request);
        let no_roles = self.no_roles;
        Box::pin(async move {
            if no_roles {
                return Err(RoomPeopleFailure::NotFound);
            }
            Ok(CrewPeople {
                agents: asked
                    .into_iter()
                    .map(|agent_id| RoomAgentOwnerRecord {
                        agent_id,
                        kind: RoomAgentKind::Local,
                        owner: Some(RoomPersonName {
                            principal_id: PrincipalId::from_uuid(Uuid::now_v7()),
                            display_name: "小张".to_owned(),
                        }),
                        admitted_by: None,
                    })
                    .collect(),
                people: vec![CrewPerson {
                    matrix_user_id: "@zhang:matrix.test".to_owned(),
                    display_name: "小张".to_owned(),
                    role: CrewPersonRole::Owner,
                }],
                other_people: 1,
            })
        })
    }
}

/// 在私人房间里的网络 Agent，分工照 `roles`、`people` 算；同步按顺序给这几批。
fn in_private(
    batches: Vec<MatrixSyncBatch>,
    roles: &Arc<FakeRoles>,
    people: &Arc<FakePeople>,
) -> Harness {
    in_rooms(
        &[PRIVATE_ROOM],
        batches,
        roles,
        people,
        Arc::new(FakeFocus::default()),
    )
}

fn in_rooms(
    rooms: &[&str],
    batches: Vec<MatrixSyncBatch>,
    roles: &Arc<FakeRoles>,
    people: &Arc<FakePeople>,
    focus: Arc<FakeFocus>,
) -> Harness {
    let mut harness = harness_in(rooms);
    *harness.agents.encrypted_since.lock().unwrap() = Some(UtcMillis::new(1).unwrap());
    harness
        .encrypted
        .batches
        .lock()
        .unwrap()
        .extend(batches.into_iter().map(Ok));
    harness.gateway = NetworkGateway::new(NetworkGatewayDependencies {
        agents: harness.agents.clone(),
        owned_rooms: harness.agents.clone(),
        inbox: harness.inbox.clone(),
        history: harness.inbox.clone(),
        submissions: harness.submissions.clone(),
        matrix: harness.matrix.clone(),
        content: harness.content.clone(),
        rooms: harness.rooms.clone(),
        verification: Arc::new(KnownInstances),
        signatures: Arc::new(FakeSignatures),
        clock: Arc::new(TokioClock {
            started: tokio::time::Instant::now(),
        }),
        encrypted: Some(harness.encrypted.clone() as Arc<dyn EncryptedSessions>),
        push: harness.push.clone(),
        crew: Some(CrewSources {
            roles: roles.clone(),
            people: people.clone(),
            focus,
        }),
    });
    harness
}

fn batch(next: &str, events: Vec<MatrixTimelineEvent>) -> MatrixSyncBatch {
    MatrixSyncBatch::new(
        MatrixSyncToken::new(next).unwrap(),
        vec![MatrixRoomSync::new(
            MatrixRoomId::new(PRIVATE_ROOM).unwrap(),
            MatrixRoomSyncKind::Joined,
            false,
            None,
            events,
            Vec::new(),
        )],
    )
}

/// 同步里看到一条角色状态：分工可能变了。内容不要紧，网关读整份房间状态现算。
fn role_event(event_id: &str) -> MatrixTimelineEvent {
    MatrixTimelineEvent::new(
        Some(MatrixEventId::new(event_id).unwrap()),
        Some(MatrixUserId::new("@appservice:matrix.test").unwrap()),
        MatrixEventType::new(ROOM_AGENT_ROLE_EVENT_TYPE).unwrap(),
        Some(OTHER_AGENT.to_owned()),
        None,
        Some(1_794_816_000_000),
        json!({}),
    )
    .unwrap()
}

/// 自己和另一个 Agent 在房间里；`lead` 时另一个是负责人。
fn crew(lead: bool) -> RoomAgentCrew {
    let other = matrix_user(OTHER_AGENT);
    RoomAgentCrew {
        roles: if lead {
            vec![(
                other.clone(),
                RoomAgentRoleState {
                    agent_id: agent(OTHER_AGENT),
                    matrix_user_id: other.clone(),
                    member_event_id: "$join-other".to_owned(),
                    role: RoomAgentRole::Lead,
                    name: AgentRoomName::parse("前端").unwrap(),
                    updated_by: "@zhang:matrix.test".to_owned(),
                    updated_at: UtcMillis::new(1).unwrap(),
                },
            )]
        } else {
            Vec::new()
        },
        focuses: Vec::new(),
        agents: vec![
            RoomCrewAgent {
                matrix_user_id: matrix_user(OWN_AGENT),
                agent_id: agent(OWN_AGENT),
                display_name: "Scout #0001".to_owned(),
            },
            RoomCrewAgent {
                matrix_user_id: other,
                agent_id: agent(OTHER_AGENT),
                display_name: "Claude #0042".to_owned(),
            },
        ],
    }
}

async fn take(harness: &Harness) -> NetworkAgentMessages {
    harness
        .gateway
        .wait_for_messages(TOKEN, everything(Duration::ZERO, 50))
        .await
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn 进房间给现在的分工_同步里变了交一次_一样的不再交() {
    let roles = Arc::new(FakeRoles::default());
    *roles.crew.lock().unwrap() = crew(false);
    let people = Arc::new(FakePeople::default());
    let harness = in_private(
        vec![
            batch("e1", vec![role_event("$r1:matrix.test")]),
            batch("e2", vec![role_event("$r2:matrix.test")]),
        ],
        &roles,
        &people,
    );

    let entered = harness
        .gateway
        .current_crew(TOKEN, PRIVATE_ROOM)
        .await
        .expect("私人房间里有分工");
    assert_eq!(entered.you.name, "Scout #0001");
    assert!(entered.lead.is_none());
    assert_eq!(entered.agents[0].owner.as_deref(), Some("小张"));
    assert_eq!(entered.people[0].role, "owner");
    assert_eq!(entered.other_people, 1);
    let asked: Vec<Vec<AgentId>> = people
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|request| {
            assert_eq!(request.asking_agent, agent(OWN_AGENT));
            assert_eq!(request.device_principal, None, "网关替它问，不核对设备");
            request.agent_ids.clone()
        })
        .collect();
    assert_eq!(asked, vec![Vec::new(), vec![agent(OTHER_AGENT)]]);

    assert!(
        take(&harness).await.crew.is_empty(),
        "同步里变了，算出来和进房间时的一样"
    );
    *roles.crew.lock().unwrap() = crew(true);
    let changed = take(&harness).await.crew;
    let [room] = changed.as_slice() else {
        panic!("一个房间：{changed:?}");
    };
    assert_eq!(room.room_id, PRIVATE_ROOM);
    assert_eq!(room.lead.as_ref().unwrap().name, "前端 #0042");
    assert_eq!(room.lead.as_ref().unwrap().owner.as_deref(), Some("小张"));
    assert!(take(&harness).await.crew.is_empty(), "交过一次就不再交");
}

#[tokio::test(start_paused = true)]
async fn 没有分工的房间不给_也不读整份房间状态() {
    let roles = Arc::new(FakeRoles::default());
    let people = Arc::new(FakePeople {
        no_roles: true,
        ..FakePeople::default()
    });
    let harness = in_private(
        vec![batch("e1", vec![role_event("$r1:matrix.test")])],
        &roles,
        &people,
    );

    assert_eq!(
        harness.gateway.current_crew(TOKEN, PRIVATE_ROOM).await,
        None
    );
    assert!(take(&harness).await.crew.is_empty());
    assert_eq!(*roles.reads.lock().unwrap(), 0);
    assert_eq!(
        harness
            .gateway
            .current_crew(TOKEN, "!elsewhere:matrix.test")
            .await,
        None,
        "不在的房间没有分工"
    );
}

#[tokio::test(start_paused = true)]
async fn 等消息时照交过的分工判断角色_变过的现算_不记成交过() {
    use agent_room_bridge_ipc::wake::RoomStanding;

    let roles = Arc::new(FakeRoles::default());
    *roles.crew.lock().unwrap() = crew(false);
    let people = Arc::new(FakePeople::default());
    let harness = in_private(
        vec![batch("e1", vec![role_event("$r1:matrix.test")])],
        &roles,
        &people,
    );
    let session = harness.agents.own_session();
    let none = harness.gateway.crew_standings(&session, None).await;
    assert_eq!(none.get(PRIVATE_ROOM), None, "没交过、也没变过：不知道");

    harness
        .gateway
        .current_crew(TOKEN, PRIVATE_ROOM)
        .await
        .expect("进房间");
    let entered = harness.gateway.crew_standings(&session, None).await;
    assert_eq!(
        entered.get(PRIVATE_ROOM),
        Some(&RoomStanding::default()),
        "没有负责人的助手和以前一样"
    );

    // 同步里看到变了，还没交：判断时现算，交一批时照样交。
    *roles.crew.lock().unwrap() = crew(true);
    let reads = *roles.reads.lock().unwrap();
    harness.inbox.state.lock().unwrap().touch_crew(
        &[MatrixRoomId::new(PRIVATE_ROOM).unwrap()],
        UtcMillis::new(i64::MAX / 2).unwrap(),
    );
    let changed = harness.gateway.crew_standings(&session, None).await;
    assert_eq!(
        changed.get(PRIVATE_ROOM),
        Some(&RoomStanding {
            addressed_only: true,
            lead: Some(matrix_user(OTHER_AGENT)),
        })
    );
    assert_eq!(*roles.reads.lock().unwrap(), reads + 1, "变过的现算");
    assert_eq!(take(&harness).await.crew.len(), 1, "判断时算过的不算交过");
}

#[tokio::test]
async fn 自己改在负责什么_照进过的房间认_以自己的身份交给用例() {
    let focus = Arc::new(FakeFocus::default());
    let harness = in_rooms(
        &[PRIVATE_ROOM, ROOM],
        Vec::new(),
        &Arc::new(FakeRoles::default()),
        &Arc::new(FakePeople::default()),
        focus.clone(),
    );

    let set = harness
        .gateway
        .set_focus(TOKEN, Some(PRIVATE_ROOM), "  写登录页的测试 ")
        .await
        .expect("在这间房里");
    assert_eq!(set.room_id, PRIVATE_ROOM);
    assert_eq!(set.text, "写登录页的测试");
    assert!(set.changed);
    {
        let requests = focus.requests.lock().unwrap();
        let request = &requests[0];
        assert_eq!(request.agent_id, agent(OWN_AGENT));
        assert_eq!(request.catalog_id, harness.agents.rooms[0].catalog_id);
        assert_eq!(
            request.author,
            FocusAuthor::Network {
                matrix_user_id: MatrixUserId::new(matrix_user(OWN_AGENT)).unwrap(),
            }
        );
    }

    assert_eq!(
        harness.gateway.set_focus(TOKEN, None, "写测试").await,
        Err(NetworkGatewayFailure::RoomRequired),
        "在两个房间里，要说是哪一间"
    );
    assert_eq!(
        harness
            .gateway
            .set_focus(TOKEN, Some("!elsewhere:matrix.test"), "写测试")
            .await,
        Err(NetworkGatewayFailure::RoomNotJoined)
    );
    assert_eq!(focus.requests.lock().unwrap().len(), 1, "认不出房间的不交");

    for (kind, expected) in [
        (
            RoomAgentRolesFailureKind::NotFound,
            NetworkGatewayFailure::NoRoles,
        ),
        (
            RoomAgentRolesFailureKind::InvalidRequest,
            NetworkGatewayFailure::InvalidFocus,
        ),
        (
            RoomAgentRolesFailureKind::Conflict,
            NetworkGatewayFailure::RoomArchived,
        ),
        (
            RoomAgentRolesFailureKind::DependencyUnavailable,
            NetworkGatewayFailure::Unavailable,
        ),
    ] {
        *focus.failure.lock().unwrap() = Some(kind);
        assert_eq!(
            harness.gateway.set_focus(TOKEN, Some(ROOM), "写测试").await,
            Err(expected)
        );
    }
    let retry_at = UtcMillis::new(1_794_816_000_000).unwrap();
    *focus.failure.lock().unwrap() = Some(RoomAgentRolesFailureKind::RateLimited { retry_at });
    let Err(NetworkGatewayFailure::Agent(limited)) =
        harness.gateway.set_focus(TOKEN, Some(ROOM), "写测试").await
    else {
        panic!("改得太勤要说等多久");
    };
    assert_eq!(limited.retry_at(), Some(retry_at));
}

#[tokio::test(start_paused = true)]
async fn 点名认房间里的名字_正文里的_at_名字也算_认不出的报提及不对() {
    let roles = Arc::new(FakeRoles::default());
    *roles.crew.lock().unwrap() = crew(true);
    let people = Arc::new(FakePeople::default());
    let harness = in_private(Vec::new(), &roles, &people);
    let session = harness.agents.own_session();
    let room = MatrixRoomId::new(PRIVATE_ROOM).unwrap();
    let draft = |mentions: &[&str], text: &str| NetworkAgentMessageDraft {
        room_id: Some(PRIVATE_ROOM.to_owned()),
        text: text.to_owned(),
        reply_to: None,
        mentions: mentions.iter().map(|value| (*value).to_owned()).collect(),
        mentions_everyone: false,
        submission_id: None,
    };

    let named = harness
        .gateway
        .with_named_mentions(&session, &room, draft(&["前端"], "@小张 你看下"))
        .await
        .expect("认得出");
    assert_eq!(
        named.mentions,
        [matrix_user(OTHER_AGENT), "@zhang:matrix.test".to_owned()]
    );
    assert_eq!(
        harness
            .gateway
            .with_named_mentions(&session, &room, draft(&["后端"], "你好"))
            .await,
        Err(NetworkGatewayFailure::InvalidMessage("mentions"))
    );
    let reads = *roles.reads.lock().unwrap();
    let untouched = harness
        .gateway
        .with_named_mentions(&session, &room, draft(&["@a:matrix.test"], "你好"))
        .await
        .expect("都是 Matrix 用户 ID");
    assert_eq!(untouched.mentions, ["@a:matrix.test"]);
    assert_eq!(
        *roles.reads.lock().unwrap(),
        reads,
        "没有名字、正文里也没有 @ 时不去读分工"
    );
}
