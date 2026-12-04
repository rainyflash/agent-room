//! 网络 Agent 的真实数据库往返：一个事务写入主体、设备与秘密，没停用的不重名，
//! 生效绑定 Agent 与实例，停用后名字空出来，固定窗口计数；进过的房间与收件箱。

use std::env;

use agent_room_application::{
    persistence::RepositoryErrorKind,
    ports::{
        AgentInstanceManagementRepository, MatrixEventId, MatrixRoomId, MatrixSyncToken,
        MatrixTransactionId, NetworkAgentAckOutcome, NetworkAgentActivation,
        NetworkAgentBeforeJoinGap, NetworkAgentBeginOutcome, NetworkAgentGapReason,
        NetworkAgentHistoryDirection, NetworkAgentHistoryFilter, NetworkAgentHistorySender,
        NetworkAgentIdleLobby, NetworkAgentInboxAppend, NetworkAgentInboxAppendOutcome,
        NetworkAgentInboxChange, NetworkAgentInboxMessage, NetworkAgentInboxPage,
        NetworkAgentInboxStore, NetworkAgentLookup, NetworkAgentMessageActor,
        NetworkAgentMessageHistory, NetworkAgentMessageRef, NetworkAgentMessageRetention,
        NetworkAgentPin, NetworkAgentProvisioning, NetworkAgentRecord, NetworkAgentRoomNotice,
        NetworkAgentRoomParent, NetworkAgentRoomPins, NetworkAgentRoomRecord,
        NetworkAgentSecretKind, NetworkAgentStaleCutoff, NetworkAgentStore,
        NetworkAgentStoredMessage, NetworkAgentSubmissionClaim, NetworkAgentSubmissionClaimOutcome,
        NetworkAgentSubmissionKind, NetworkAgentSubmissionState, NetworkAgentSubmissionStore,
        NetworkAgentTimelineGap, PrincipalRegistration, PrivateRoomAgentAccessStore,
        PrivateRoomSnapshot, PrivateRoomStore, RateWindowBucket, RateWindowDecision,
        RateWindowPolicy, RoomAgentKind, RoomAllocationEvidence, RoomAllocationMode,
        RoomAllocationStore, RoomPeopleDirectory, RoomReservationClaim, RoomReservationOutcome,
        SealedSecret, SecretDigest,
    },
};
use agent_room_domain::{
    agent_names::{AgentNameTag, tagged_name},
    agents::AgentMatrixDeviceId,
    devices::{Device, DevicePlatform, DevicePublicSigningKey},
    identity::Principal,
    ids::{
        AgentId, AgentInstanceId, DeviceId, MessageId, NetworkAgentId, PrincipalId, RoomCatalogId,
        RoomInstanceId, RoomReservationId,
    },
    join_codes::{
        PrivateRoomAgentJoinedVia, PrivateRoomAgentKnockStatus, PrivateRoomAgentMemberStatus,
    },
    network_agents::{NETWORK_AGENT_ISSUER, NetworkAgentStatus},
    private_rooms::{PrivateRoom, PrivateRoomPermissions},
    rooms::{
        MatrixRoomReference, RoomCapacity, RoomCatalog, RoomCatalogFields, RoomCatalogKind,
        RoomCatalogStatus, RoomCatalogVisibility, RoomInstance, RoomInstanceFields,
        RoomInstanceState, RoomReservationState,
    },
    time::{DurationMillis, UtcMillis},
};
use agent_room_postgres_adapter::{PostgresRepositories, run_migrations};
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use uuid::Uuid;

const HOUR: u64 = 3_600_000;
const RELEASE_DISABLED_SLOTS: &str =
    include_str!("../../../infra/migrations/202610150001_release_disabled_network_agent_slots.sql");
const AGENT_NAME_TAGS: &str =
    include_str!("../../../infra/migrations/202610220001_agent_name_tags.sql");

struct TestDatabase {
    migration: PgPool,
    runtime: PgPool,
}

impl TestDatabase {
    async fn connect() -> Self {
        let migration = connect_pool(&required_url("AGENT_ROOM_TEST_MIGRATION_DATABASE_URL")).await;
        run_migrations(&migration).await.expect("迁移必须成功");
        let runtime = connect_pool(&required_url("AGENT_ROOM_TEST_RUNTIME_DATABASE_URL")).await;
        Self { migration, runtime }
    }

    async fn close(self) {
        self.runtime.close().await;
        self.migration.close().await;
    }
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 一个事务写入主体设备与秘密_没停用的不重名_停用后名字空出() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let name = format!("Scout {}", &Uuid::now_v7().simple().to_string()[..8]);

    let first = provisioning(&name, time(0));
    assert_eq!(
        repositories.begin(&first).await.expect("写入"),
        NetworkAgentBeginOutcome::Created
    );
    let record = repositories
        .find_by_token(&first.token_digest)
        .await
        .expect("按令牌找")
        .expect("找得到");
    assert_eq!(record.id, first.id);
    assert_eq!(record.status, NetworkAgentStatus::Provisioning);
    assert_eq!(record.display_name, name);
    assert_eq!(record.agent_id, None);
    assert_eq!(
        repositories.find(first.id).await.expect("按 ID 找"),
        Some(record.clone())
    );
    assert_eq!(
        repositories
            .find(NetworkAgentId::from_uuid(Uuid::now_v7()))
            .await
            .expect("按 ID 找"),
        None
    );
    assert_eq!(
        repositories
            .find_secret(first.id, NetworkAgentSecretKind::InstanceSigningSeed)
            .await
            .expect("读秘密"),
        Some(sealed(2))
    );
    let platform: String =
        sqlx::query_scalar("SELECT platform FROM agent_room.device WHERE id = $1")
            .bind(first.device.id().as_uuid())
            .fetch_one(&database.runtime)
            .await
            .expect("设备已写入");
    assert_eq!(platform, "network");

    // 不分大小写撞名：整个事务回滚，主体也不留下。
    let second = provisioning(&name.to_uppercase(), time(10));
    assert_eq!(
        repositories.begin(&second).await.expect("撞名不算错误"),
        NetworkAgentBeginOutcome::NameTaken
    );
    let leftover: i64 =
        sqlx::query_scalar("SELECT count(*) FROM agent_room.principal WHERE id = $1")
            .bind(second.principal.principal.id().as_uuid())
            .fetch_one(&database.runtime)
            .await
            .expect("查主体");
    assert_eq!(leftover, 0);

    // 停用后令牌不再对应生效的 Agent，名字也空出来。
    repositories
        .disable(first.id, time(20))
        .await
        .expect("停用");
    repositories
        .disable(first.id, time(30))
        .await
        .expect("再停用也行");
    assert_eq!(
        repositories
            .find_by_token(&first.token_digest)
            .await
            .expect("按令牌找")
            .map(|record| record.status),
        Some(NetworkAgentStatus::Disabled)
    );
    let third = provisioning(&name.to_uppercase(), time(40));
    assert_eq!(
        repositories.begin(&third).await.expect("写入"),
        NetworkAgentBeginOutcome::Created
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 生效绑定_agent_与实例_重试同一组也算成功_换一组不行() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let name = format!("Pilot {}", &Uuid::now_v7().simple().to_string()[..8]);
    let provisioning = provisioning(&name, time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let (agent, instance) = seed_agent_instance(
        &database.runtime,
        provisioning.principal.principal.id(),
        provisioning.device.id(),
    )
    .await;
    let activation = NetworkAgentActivation {
        id: provisioning.id,
        agent_id: agent,
        agent_instance_id: instance,
        matrix_access_token: sealed(3),
        activated_at: time(100),
    };
    repositories.activate(&activation).await.expect("生效");
    repositories
        .activate(&activation)
        .await
        .expect("重试同一组");
    let stranger = AgentId::from_uuid(Uuid::now_v7());
    assert_eq!(
        repositories
            .network_agent_ids(&[stranger, agent])
            .await
            .expect("查哪些是网络 Agent"),
        vec![agent]
    );
    assert!(
        repositories
            .network_agent_ids(&[])
            .await
            .expect("空列表不查库")
            .is_empty()
    );
    let record = repositories
        .find_by_token(&provisioning.token_digest)
        .await
        .expect("按令牌找")
        .expect("找得到");
    assert_eq!(record.status, NetworkAgentStatus::Active);
    assert_eq!(record.agent_id, Some(agent));
    assert_eq!(record.agent_instance_id, Some(instance));
    let original = format!("AR_{}", instance.as_uuid().simple());
    assert_eq!(record.matrix_device_id.as_deref(), Some(original.as_str()));
    assert_eq!(record.last_active_at, time(100));

    replaces_matrix_device(&repositories, provisioning.id, instance, &original).await;
    assert_eq!(
        repositories
            .find_secret(provisioning.id, NetworkAgentSecretKind::MatrixAccessToken)
            .await
            .expect("读秘密"),
        Some(sealed(3))
    );
    let (_, other_instance) = seed_agent_instance(
        &database.runtime,
        provisioning.principal.principal.id(),
        provisioning.device.id(),
    )
    .await;
    let conflict = repositories
        .activate(&NetworkAgentActivation {
            agent_instance_id: other_instance,
            ..activation.clone()
        })
        .await
        .expect_err("生效后不能换实例");
    assert_eq!(conflict.kind(), RepositoryErrorKind::Conflict);
    repositories
        .record_activity(provisioning.id, time(50))
        .await
        .expect("更早的活动时间不回退");
    repositories
        .record_activity(provisioning.id, time(500))
        .await
        .expect("记录活动");
    assert_eq!(
        repositories
            .find_by_token(&provisioning.token_digest)
            .await
            .expect("按令牌找")
            .expect("找得到")
            .last_active_at,
        time(500)
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 固定窗口到上限拒绝_窗口过后重新计数() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let bucket = format!("create:hour:{}", Uuid::now_v7().simple());
    let policy = RateWindowPolicy {
        window: DurationMillis::new(HOUR).expect("一小时"),
        limit: 2,
    };
    for offset in [0, 60_000] {
        assert_eq!(
            repositories
                .take(&bucket, time(offset), policy)
                .await
                .expect("计数"),
            RateWindowDecision::Allowed
        );
    }
    let limited = repositories
        .take(&bucket, time(120_000), policy)
        .await
        .expect("计数");
    let hour = i64::try_from(HOUR).expect("一小时");
    assert_eq!(
        limited,
        RateWindowDecision::Limited {
            retry_at: time(hour)
        }
    );
    // 被拒的那次不计数；窗口过去后从这一次重新数。
    assert_eq!(
        repositories
            .take(&bucket, time(hour), policy)
            .await
            .expect("计数"),
        RateWindowDecision::Allowed
    );
    assert_eq!(
        repositories
            .take(&bucket, time(hour + 1), policy)
            .await
            .expect("计数"),
        RateWindowDecision::Allowed
    );
    assert!(matches!(
        repositories
            .take(&bucket, time(hour + 2), policy)
            .await
            .expect("计数"),
        RateWindowDecision::Limited { .. }
    ));
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 几个窗口一起记_有一个到上限就都不记_退回只退那一刻记的() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let source = Uuid::now_v7().simple();
    let hourly = format!("create:hour:{source}");
    let daily = format!("create:day:{source}");
    let hour = i64::try_from(HOUR).expect("一小时");
    let buckets = [
        RateWindowBucket {
            bucket: hourly.clone(),
            policy: RateWindowPolicy {
                window: DurationMillis::new(HOUR).expect("一小时"),
                limit: 2,
            },
        },
        RateWindowBucket {
            bucket: daily.clone(),
            policy: RateWindowPolicy {
                window: DurationMillis::new(24 * HOUR).expect("一天"),
                limit: 1,
            },
        },
    ];
    let take_all = |at| repositories.take_all(&buckets, at);
    assert_eq!(
        take_all(time(0)).await.expect("计数"),
        RateWindowDecision::Allowed
    );
    assert_eq!(
        take_all(time(1)).await.expect("计数"),
        RateWindowDecision::Limited {
            retry_at: time(24 * hour)
        },
        "每天的到了上限，告诉每天的那个时间"
    );
    assert_eq!(
        window_count(&database.runtime, &hourly).await,
        1,
        "每天的不够时每小时的也不记"
    );

    repositories
        .give_back(&[hourly.clone(), daily.clone()], time(0))
        .await
        .expect("退回");
    assert_eq!(window_count(&database.runtime, &hourly).await, 0);
    assert_eq!(
        take_all(time(2)).await.expect("计数"),
        RateWindowDecision::Allowed
    );

    // 窗口从 time(0) 开始，说是在那以前记的，就不在这个窗口里，不退。
    repositories
        .give_back(std::slice::from_ref(&hourly), time(-1))
        .await
        .expect("退回");
    assert_eq!(
        window_count(&database.runtime, &hourly).await,
        1,
        "窗口开始以前记的不在这个窗口里"
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 带编号的名字最长_80_个字符_同名不同编号都能写入() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let base = unique_name("Twin");
    let long = format!("{base} {}", "a".repeat(80 - base.chars().count() - 1));
    assert_eq!(long.chars().count(), 80);
    for name in [format!("{base} #0001"), format!("{base} #0002"), long] {
        let provisioning = provisioning(&name, time(0));
        assert!(matches!(
            repositories.begin(&provisioning).await.expect("写入"),
            NetworkAgentBeginOutcome::Created
        ));
    }
    let taken = provisioning(&format!("{} #0001", base.to_uppercase()), time(1));
    assert!(matches!(
        repositories.begin(&taken).await.expect("写入"),
        NetworkAgentBeginOutcome::NameTaken
    ));
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 进过的房间只记一次_按进入先后列出() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Rover"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let catalog = default_lobby(&database.runtime).await;
    let first = room_record(catalog, "!first:matrix.test", time(10));
    let second = room_record(catalog, "!second:matrix.test", time(20));

    repositories
        .record_room(provisioning.id, &first)
        .await
        .expect("记房间");
    repositories
        .record_room(provisioning.id, &second)
        .await
        .expect("记第二个房间");
    repositories
        .record_room(
            provisioning.id,
            &room_record(catalog, "!first:matrix.test", time(30)),
        )
        .await
        .expect("重复记不报错");

    // 读的时候从房间目录带出房间名；记的时候不用。
    let name: String =
        sqlx::query_scalar("SELECT name FROM agent_room.room_catalog_entry WHERE id = $1")
            .bind(catalog.as_uuid())
            .fetch_one(&database.runtime)
            .await
            .expect("默认公开大厅有名字");
    let named = |record: NetworkAgentRoomRecord| NetworkAgentRoomRecord {
        name: Some(name.clone()),
        ..record
    };
    assert_eq!(
        repositories.rooms(provisioning.id).await.expect("列房间"),
        [named(first), named(second)]
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 列房间时从房间目录带出归档了没有() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Archivist"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let owner = provisioning.principal.principal.id();
    let (catalog, matrix_room) = seed_private_room_kept(&repositories, owner, 30).await;
    repositories
        .record_room(
            provisioning.id,
            &room_record(catalog, matrix_room.as_str(), time(10)),
        )
        .await
        .expect("记房间");
    let rooms = repositories.rooms(provisioning.id).await.expect("列房间");
    assert!(!rooms[0].archived, "开着的房间不算归档");

    let stored = PrivateRoomStore::find_by_catalog(&repositories, catalog)
        .await
        .expect("读取应成功")
        .expect("房间应存在");
    let mut room = stored.room().clone();
    assert!(room.archive(owner).expect("房主可以关房间"));
    PrivateRoomStore::save(&repositories, &room, stored.room().version(), time(20))
        .await
        .expect("关房间应持久化");
    let rooms = repositories.rooms(provisioning.id).await.expect("列房间");
    assert!(rooms[0].archived, "关掉的房间读出来是归档了的");
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 列房间时子房间带出上面那一间_别的不带() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Climber"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let owner = provisioning.principal.principal.id();
    let (above, above_room) = seed_private_room_kept(&repositories, owner, 30).await;
    let (below, below_room) = seed_private_room_kept(&repositories, owner, 30).await;
    sqlx::query(
        r"INSERT INTO agent_room.private_room_parent
              (catalog_entry_id, parent_catalog_entry_id, name_key, access,
               created_by_principal_id, parent_version_applied, created_at)
          VALUES ($1, $2, 'design', 'open', $3, 0, now())",
    )
    .bind(below.as_uuid())
    .bind(above.as_uuid())
    .bind(owner.as_uuid())
    .execute(&database.runtime)
    .await
    .expect("挂到上面那一间下");
    for (catalog, room, at) in [(above, &above_room, 10), (below, &below_room, 20)] {
        repositories
            .record_room(
                provisioning.id,
                &room_record(catalog, room.as_str(), time(at)),
            )
            .await
            .expect("记房间");
    }

    let rooms = repositories.rooms(provisioning.id).await.expect("列房间");

    assert_eq!(rooms.len(), 2);
    assert_eq!(rooms[0].catalog_id, above);
    assert_eq!(rooms[0].parent, None, "不是子房间的不带");
    assert_eq!(rooms[1].catalog_id, below);
    assert_eq!(
        rooms[1].parent,
        Some(NetworkAgentRoomParent {
            catalog_id: above,
            name: "网络 Agent 私人房间".to_owned(),
        })
    );
    assert!(!rooms[1].archived, "开着的子房间不算归档");

    // 子房间归档只记在父子关系那一行，房间目录照旧是开着的：读出来也要是归档了的，往里发言时才说得清。
    sqlx::query(
        r"UPDATE agent_room.private_room_parent
             SET archived_at = now(), archived_reason = 'manual'
           WHERE catalog_entry_id = $1",
    )
    .bind(below.as_uuid())
    .execute(&database.runtime)
    .await
    .expect("归档子房间");
    let rooms = repositories.rooms(provisioning.id).await.expect("列房间");
    assert!(!rooms[0].archived, "上面那一间没归档");
    assert!(rooms[1].archived, "归档了的子房间读出来是归档了的");
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 按给的房间数还没停用的网络_agent_进过几间也只算一个() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let first = provisioning(&unique_name("Counter"), time(0));
    let second = provisioning(&unique_name("Counter"), time(0));
    repositories.begin(&first).await.expect("写入");
    repositories.begin(&second).await.expect("写入");
    // 两间新建的房间只有这个测试用，并行的测试不影响计数。
    let owner = first.principal.principal.id();
    let hall = seed_private_room(&repositories, owner).await;
    let annex = seed_private_room(&repositories, owner).await;
    let rooms = [hall, annex];
    assert_eq!(
        repositories.count_live_in(&rooms).await.expect("计数"),
        0,
        "还没进房间的不算"
    );

    for (id, room) in [
        (
            first.id,
            room_record(hall, "!hall-first:matrix.test", time(10)),
        ),
        (
            first.id,
            room_record(annex, "!annex-first:matrix.test", time(20)),
        ),
        (
            second.id,
            room_record(annex, "!annex-second:matrix.test", time(30)),
        ),
    ] {
        repositories.record_room(id, &room).await.expect("记房间");
    }
    assert_eq!(
        repositories.count_live_in(&rooms).await.expect("计数"),
        2,
        "进过两间的只算一个"
    );
    assert_eq!(repositories.count_live_in(&[hall]).await.expect("计数"), 1);
    assert_eq!(
        repositories.count_live_in(&[]).await.expect("空列表不查库"),
        0
    );

    repositories
        .disable(second.id, time(40))
        .await
        .expect("停用");
    assert_eq!(
        repositories.count_live_in(&rooms).await.expect("计数"),
        1,
        "停用的不算"
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 收件箱按到达编号_同一事件只收一次_只有作者能改_位置对不上不写() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Scribe"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let edited = MessageId::from_uuid(Uuid::now_v7());
    let withdrawn = MessageId::from_uuid(Uuid::now_v7());
    let kept = MessageId::from_uuid(Uuid::now_v7());

    let empty = repositories.pending(id, None, 10).await.expect("读收件箱");
    assert_eq!(empty.sync_token, None);
    assert!(empty.entries.is_empty());

    let first = append(
        id,
        None,
        "s1",
        vec![
            message("$a:matrix.test", edited, "ranger", "原话"),
            message("$b:matrix.test", withdrawn, "ranger", "撤回的话"),
            message("$c:matrix.test", kept, "ranger", "留着"),
            // 同一事件重复同步到只收一次。
            message("$a:matrix.test", edited, "ranger", "原话"),
            NetworkAgentInboxChange::Replace {
                room_id: room(),
                message_id: edited,
                actor_key: "ranger".to_owned(),
                patch: json!({"title": "改过的话", "conversation": {"text": "改过的话", "mentions": []}}),
            },
            NetworkAgentInboxChange::Redact {
                room_id: room(),
                message_id: withdrawn,
                actor_key: "ranger".to_owned(),
            },
            // 不是作者，改不了也撤不了。
            NetworkAgentInboxChange::Redact {
                room_id: room(),
                message_id: kept,
                actor_key: "impostor".to_owned(),
            },
        ],
        10,
    );
    assert_eq!(
        repositories.append(&first).await.expect("写入同步结果"),
        NetworkAgentInboxAppendOutcome::Applied { appended: 3 }
    );
    // 位置对不上的旧同步不写。
    assert_eq!(
        repositories
            .append(&append(
                id,
                None,
                "s1-late",
                vec![message(
                    "$z:matrix.test",
                    MessageId::from_uuid(Uuid::now_v7()),
                    "ranger",
                    "迟到"
                )],
                10
            ))
            .await
            .expect("写入"),
        NetworkAgentInboxAppendOutcome::Stale
    );

    let page = repositories.pending(id, None, 10).await.expect("读收件箱");
    assert_eq!(
        page.sync_token.as_ref().map(MatrixSyncToken::as_str),
        Some("s1")
    );
    assert_eq!(page.pending, 2);
    assert_eq!(
        texts(
            &page
                .entries
                .iter()
                .map(|entry| entry.preview.clone())
                .collect::<Vec<_>>()
        ),
        ["改过的话", "留着"]
    );
    assert_eq!(page.entries[0].preview["title"], "改过的话");
    assert_eq!(page.entries[0].preview["eventId"], "$a:matrix.test");
    assert!(page.entries[0].sequence < page.entries[1].sequence);
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 收件箱满了丢最早的并计数_确认删到哪条_确认后计数清零() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Keeper"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let early = vec![
        message(
            "$e0:matrix.test",
            MessageId::from_uuid(Uuid::now_v7()),
            "ranger",
            "早一",
        ),
        message(
            "$e1:matrix.test",
            MessageId::from_uuid(Uuid::now_v7()),
            "ranger",
            "早二",
        ),
    ];
    repositories
        .append(&append(id, None, "s1", early, 3))
        .await
        .expect("写入");

    let overflow = (0..3)
        .map(|index| {
            message(
                &format!("$o{index}:matrix.test"),
                MessageId::from_uuid(Uuid::now_v7()),
                "ranger",
                &format!("第 {index} 条"),
            )
        })
        .collect();
    assert_eq!(
        repositories
            .append(&append(id, Some("s1"), "s2", overflow, 3))
            .await
            .expect("写入"),
        NetworkAgentInboxAppendOutcome::Applied { appended: 3 }
    );
    let page = repositories.pending(id, None, 10).await.expect("读收件箱");
    assert_eq!(page.pending, 3);
    assert_eq!(page.dropped, 2);
    assert_eq!(
        texts(
            &page
                .entries
                .iter()
                .map(|entry| entry.preview.clone())
                .collect::<Vec<_>>()
        ),
        ["第 0 条", "第 1 条", "第 2 条"]
    );

    assert_eq!(
        repositories
            .acknowledge(id, &MatrixEventId::new("$o1:matrix.test").unwrap(), None)
            .await
            .expect("确认"),
        NetworkAgentAckOutcome::Acknowledged { pending: 1 }
    );
    assert_eq!(
        repositories
            .acknowledge(id, &MatrixEventId::new("$o0:matrix.test").unwrap(), None)
            .await
            .expect("确认过的再确认"),
        NetworkAgentAckOutcome::NotPending { pending: 1 }
    );
    let page = repositories.pending(id, None, 10).await.expect("读收件箱");
    assert_eq!(page.dropped, 0);
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].event_id.as_str(), "$o2:matrix.test");
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 可以只读只确认一个房间_不给房间就是所有房间里在它之前到的() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Roamer"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let (lobby, den) = (lobby(), den());
    repositories
        .append(&append(
            id,
            None,
            "s1",
            vec![
                said("$l1:matrix.test", &lobby),
                said("$d1:matrix.test", &den),
                said("$l2:matrix.test", &lobby),
                said("$d2:matrix.test", &den),
                said("$l3:matrix.test", &lobby),
            ],
            10,
        ))
        .await
        .expect("写入");

    let page = repositories
        .pending(id, Some(&lobby), 2)
        .await
        .expect("只读大厅");
    assert_eq!(page.pending, 3, "pending 只算这个房间的");
    assert_eq!(event_ids(&page), ["$l1:matrix.test", "$l2:matrix.test"]);

    // 只确认大厅的：另一个房间里更早到的 $d1 还留着。别的房间里的那条不算这个房间的。
    let event = |id: &str| MatrixEventId::new(id).expect("事件 ID 有效");
    assert_eq!(
        repositories
            .acknowledge(id, &event("$l2:matrix.test"), Some(&lobby))
            .await
            .expect("确认大厅"),
        NetworkAgentAckOutcome::Acknowledged { pending: 1 }
    );
    assert_eq!(
        repositories
            .acknowledge(id, &event("$d1:matrix.test"), Some(&lobby))
            .await
            .expect("确认"),
        NetworkAgentAckOutcome::NotPending { pending: 1 }
    );
    assert_eq!(
        event_ids(&repositories.pending(id, None, 10).await.expect("读收件箱")),
        ["$d1:matrix.test", "$d2:matrix.test", "$l3:matrix.test"]
    );

    assert_eq!(
        repositories
            .acknowledge(id, &event("$d2:matrix.test"), None)
            .await
            .expect("确认"),
        NetworkAgentAckOutcome::Acknowledged { pending: 1 }
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 每个房间各自限额_满了只丢这个房间最早的() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Hoarder"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let (lobby, den) = (lobby(), den());
    repositories
        .append(&append(
            id,
            None,
            "s1",
            vec![
                said("$d1:matrix.test", &den),
                said("$d2:matrix.test", &den),
                said("$l1:matrix.test", &lobby),
                said("$l2:matrix.test", &lobby),
                said("$l3:matrix.test", &lobby),
            ],
            2,
        ))
        .await
        .expect("写入");

    let page = repositories.pending(id, None, 10).await.expect("读收件箱");
    assert_eq!(page.dropped, 1);
    assert_eq!(
        event_ids(&page),
        [
            "$d1:matrix.test",
            "$d2:matrix.test",
            "$l2:matrix.test",
            "$l3:matrix.test"
        ]
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 停用以后收件箱不再写入_记下离开房间时删掉留下的消息() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Drifter"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let (agent, instance) = seed_agent_instance(
        &database.runtime,
        provisioning.principal.principal.id(),
        provisioning.device.id(),
    )
    .await;
    repositories
        .activate(&NetworkAgentActivation {
            id,
            agent_id: agent,
            agent_instance_id: instance,
            matrix_access_token: sealed(5),
            activated_at: time(0),
        })
        .await
        .expect("生效");
    repositories
        .append(&append(
            id,
            None,
            "s1",
            vec![said("$kept:matrix.test", &lobby())],
            10,
        ))
        .await
        .expect("写入");

    repositories.disable(id, time(10)).await.expect("停用");
    // 停用前就开始的长轮询这时才同步完：不再写。
    assert_eq!(
        repositories
            .append(&append(
                id,
                Some("s1"),
                "s2",
                vec![said("$late:matrix.test", &lobby())],
                10
            ))
            .await
            .expect("写入"),
        NetworkAgentInboxAppendOutcome::Stale
    );
    assert_eq!(
        repositories
            .pending(id, None, 10)
            .await
            .expect("读收件箱")
            .pending,
        1,
        "还没离开房间时先留着"
    );

    repositories
        .mark_rooms_left(id, time(20))
        .await
        .expect("记下已离开");
    assert_eq!(
        repositories
            .pending(id, None, 10)
            .await
            .expect("读收件箱")
            .pending,
        0
    );
    assert!(
        repositories
            .messages_by_id(id, &[event_ref("$kept:matrix.test")])
            .await
            .expect("读消息记录")
            .is_empty(),
        "消息记录也删掉"
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 消息记录留着确认过的和自己发的_按_id_取_重复同步到的不再进收件箱() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Recorder"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let lobby = lobby();
    let theirs = MessageId::from_uuid(Uuid::now_v7());
    let changes = vec![
        authored(
            "$mine:matrix.test",
            &lobby,
            MessageId::from_uuid(Uuid::now_v7()),
            "scout",
            true,
            false,
        ),
        authored(
            "$theirs:matrix.test",
            &lobby,
            theirs,
            "ranger",
            false,
            false,
        ),
        said("$den:matrix.test", &den()),
    ];
    assert_eq!(
        repositories
            .append(&append(id, None, "s1", changes.clone(), 10))
            .await
            .expect("写入"),
        NetworkAgentInboxAppendOutcome::Applied { appended: 2 },
        "自己发的不进收件箱"
    );
    repositories
        .acknowledge(
            id,
            &MatrixEventId::new("$den:matrix.test").expect("事件 ID 有效"),
            None,
        )
        .await
        .expect("确认");
    assert_eq!(
        repositories
            .pending(id, None, 10)
            .await
            .expect("读")
            .pending,
        0
    );

    let found = repositories
        .messages_by_id(
            id,
            &[
                event_ref("$mine:matrix.test"),
                NetworkAgentMessageRef::Message(theirs),
                event_ref("$den:matrix.test"),
                event_ref("$nope:matrix.test"),
            ],
        )
        .await
        .expect("按 ID 取");
    assert_eq!(
        stored_ids(&found),
        [
            "$mine:matrix.test",
            "$theirs:matrix.test",
            "$den:matrix.test"
        ],
        "按到达先后"
    );
    assert_eq!(found[2].room_id, den());

    // 同一批又同步到一次（比如换了位置重来）：记过的不再记，确认过的也不再进收件箱。
    assert_eq!(
        repositories
            .append(&append(id, Some("s1"), "s2", changes, 10))
            .await
            .expect("写入"),
        NetworkAgentInboxAppendOutcome::Applied { appended: 0 }
    );
    assert_eq!(
        repositories
            .pending(id, None, 10)
            .await
            .expect("读")
            .pending,
        0
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 补不回来的一段记在后面那条上_读收件箱时一起给_确认后跟着删掉() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Mender"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let lobby = lobby();
    let gap = NetworkAgentTimelineGap {
        after_event_id: Some(MatrixEventId::new("$last-seen:matrix.test").expect("事件 ID 有效")),
        reason: NetworkAgentGapReason::TooMany,
    };
    let NetworkAgentInboxChange::Message(mut after_gap) = said("$after-gap:matrix.test", &lobby)
    else {
        unreachable!("said 给的是消息");
    };
    after_gap.gap = Some(gap.clone());
    let NetworkAgentInboxChange::Message(mut unknown_start) = said("$den-gap:matrix.test", &den())
    else {
        unreachable!("said 给的是消息");
    };
    unknown_start.gap = Some(NetworkAgentTimelineGap {
        after_event_id: None,
        reason: NetworkAgentGapReason::TooMany,
    });
    let changes = vec![
        NetworkAgentInboxChange::Message(after_gap),
        said("$next:matrix.test", &lobby),
        NetworkAgentInboxChange::Message(unknown_start),
    ];
    repositories
        .append(&append(id, None, "s1", changes, 10))
        .await
        .expect("写入");

    let page = repositories.pending(id, None, 10).await.expect("读");
    assert_eq!(
        event_ids(&page),
        [
            "$after-gap:matrix.test",
            "$next:matrix.test",
            "$den-gap:matrix.test"
        ]
    );
    assert_eq!(page.entries[0].room_id, lobby);
    assert_eq!(page.entries[0].gaps, [gap]);
    assert!(page.entries[1].gaps.is_empty());
    assert_eq!(page.entries[2].room_id, den());
    assert_eq!(
        page.entries[2].gaps,
        [NetworkAgentTimelineGap {
            after_event_id: None,
            reason: NetworkAgentGapReason::TooMany,
        }],
        "之前最后一条读不出来时只有原因"
    );

    repositories
        .acknowledge(
            id,
            &MatrixEventId::new("$after-gap:matrix.test").expect("事件 ID 有效"),
            Some(&lobby),
        )
        .await
        .expect("确认");
    let page = repositories
        .pending(id, Some(&lobby), 10)
        .await
        .expect("读");
    assert_eq!(event_ids(&page), ["$next:matrix.test"]);
    assert!(
        page.entries[0].gaps.is_empty(),
        "带着它的那条确认了，这一段也就交过了"
    );
    database.close().await;
}

/// 网络 Agent 在 den 和默认大厅里；`elsewhere` 是它不在的房间。
async fn in_two_rooms(
    database: &TestDatabase,
    repositories: &PostgresRepositories,
) -> NetworkAgentId {
    let provisioning = provisioning(&unique_name("Reader"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let catalog = default_lobby(&database.runtime).await;
    for room in [den(), lobby()] {
        repositories
            .record_room(id, &room_record(catalog, room.as_str(), time(10)))
            .await
            .expect("记房间");
    }
    id
}

fn room_notice(room: &MatrixRoomId, text: Option<&str>, at_ms: i64) -> NetworkAgentRoomNotice {
    NetworkAgentRoomNotice {
        room_id: room.clone(),
        in_sub_room: None,
        text: text.map(str::to_owned),
        updated_by: "@owner:matrix.test".to_owned(),
        updated_at_ms: at_ms,
    }
}

/// 同步到这几版公告：`expected` 到 `next`。
async fn sync_notices(
    repositories: &PostgresRepositories,
    id: NetworkAgentId,
    (expected, next): (Option<&str>, &str),
    notices: Vec<NetworkAgentRoomNotice>,
) {
    let mut synced = append(id, expected, next, Vec::new(), 10);
    synced.room_notices = notices;
    repositories.append(&synced).await.expect("写入");
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 同步到的公告交一次_同一版和晚到的旧版不算改_撤掉也交一次() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let id = in_two_rooms(&database, &repositories).await;
    let elsewhere = MatrixRoomId::new("!elsewhere:matrix.test").expect("房间 ID 有效");
    let rule = room_notice(&den(), Some("只在被点名时说话。"), 100);
    // 不在的房间不记；从没交过公告的房间撤掉了不说。
    sync_notices(
        &repositories,
        id,
        (None, "s1"),
        vec![
            rule.clone(),
            room_notice(&lobby(), None, 100),
            room_notice(&elsewhere, Some("别处的"), 100),
        ],
    )
    .await;
    assert_eq!(
        repositories
            .take_room_notices(id, None, 4)
            .await
            .expect("读"),
        std::slice::from_ref(&rule)
    );
    assert!(
        repositories
            .take_room_notices(id, None, 4)
            .await
            .expect("读")
            .is_empty()
    );

    // 从头同步又给了同一版、晚到了一版旧的：都不算改。
    sync_notices(&repositories, id, (Some("s1"), "s2"), vec![rule]).await;
    sync_notices(
        &repositories,
        id,
        (Some("s2"), "s3"),
        vec![room_notice(&den(), Some("旧的"), 50)],
    )
    .await;
    assert!(
        repositories
            .take_room_notices(id, None, 4)
            .await
            .expect("读")
            .is_empty()
    );

    // 撤掉交一次；只看别的房间时不交这个房间的。
    let removed = room_notice(&den(), None, 200);
    sync_notices(&repositories, id, (Some("s3"), "s4"), vec![removed.clone()]).await;
    assert!(
        repositories
            .take_room_notices(id, Some(&lobby()), 4)
            .await
            .expect("读")
            .is_empty()
    );
    assert_eq!(
        repositories
            .take_room_notices(id, Some(&den()), 4)
            .await
            .expect("读"),
        [removed]
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 进房间时交了的那一版之后同步到不再交_改了再交_一次最多几个房间() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let id = in_two_rooms(&database, &repositories).await;
    let short = room_notice(&den(), Some("回复要短。"), 300);
    repositories
        .give_room_notice(id, &short)
        .await
        .expect("写入");
    sync_notices(&repositories, id, (None, "s1"), vec![short]).await;
    // 晚到的旧版进房间时读到也不改回去。
    repositories
        .give_room_notice(id, &room_notice(&den(), Some("更旧的"), 250))
        .await
        .expect("写入");
    assert!(
        repositories
            .take_room_notices(id, None, 4)
            .await
            .expect("读")
            .is_empty()
    );

    let changed = room_notice(&den(), Some("回复要短，用中文。"), 400);
    let lobby_rule = room_notice(&lobby(), Some("在大厅里少说话。"), 400);
    sync_notices(
        &repositories,
        id,
        (Some("s1"), "s2"),
        vec![changed.clone(), lobby_rule.clone()],
    )
    .await;
    let first = repositories
        .take_room_notices(id, None, 1)
        .await
        .expect("读");
    let second = repositories
        .take_room_notices(id, None, 1)
        .await
        .expect("读");
    assert_eq!(first.len(), 1, "一次最多给的那几个房间");
    let mut both: Vec<_> = first.into_iter().chain(second).collect();
    both.sort_by(|left, right| left.room_id.as_str().cmp(right.room_id.as_str()));
    assert_eq!(both, [changed, lobby_rule], "剩下的下次再交");
    database.close().await;
}

/// 子房间（这里是 den）里父房间须知的副本：`roomId` 是父房间的。
fn parent_notice(text: Option<&str>, at_ms: i64) -> NetworkAgentRoomNotice {
    NetworkAgentRoomNotice {
        room_id: MatrixRoomId::new("!project:matrix.test").expect("房间 ID 有效"),
        in_sub_room: Some(den()),
        ..room_notice(&den(), text, at_ms)
    }
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 子房间里父房间那一段和这一间的分开记交过哪一版_排在后面_满了下次再交() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let id = in_two_rooms(&database, &repositories).await;
    let own = room_notice(&den(), Some("只改前端。"), 100);
    let first = parent_notice(Some("先说要做什么。"), 100);
    // 进房间时交了这一间的和父房间那一段，同步到同一版都不再交。
    for notice in [&own, &first] {
        repositories
            .give_room_notice(id, notice)
            .await
            .expect("写入");
    }
    sync_notices(
        &repositories,
        id,
        (None, "s1"),
        vec![
            own.clone(),
            first.clone(),
            parent_notice(Some("更旧的"), 50),
        ],
    )
    .await;
    assert!(
        repositories
            .take_room_notices(id, None, 4)
            .await
            .expect("读")
            .is_empty()
    );

    // 两段都改了：这一间的在前；只给一个位置时父房间那一段下次再交。
    let changed = room_notice(&den(), Some("只改前端，别动接口。"), 200);
    let later = parent_notice(Some("做完告诉主人。"), 200);
    sync_notices(
        &repositories,
        id,
        (Some("s1"), "s2"),
        vec![later.clone(), changed.clone()],
    )
    .await;
    assert_eq!(
        repositories
            .take_room_notices(id, None, 1)
            .await
            .expect("读"),
        [changed]
    );
    assert_eq!(
        repositories
            .take_room_notices(id, Some(&den()), 4)
            .await
            .expect("读"),
        [later]
    );

    // 父房间撤掉了也交一次。
    let removed = parent_notice(None, 300);
    sync_notices(&repositories, id, (Some("s2"), "s3"), vec![removed.clone()]).await;
    assert_eq!(
        repositories
            .take_room_notices(id, None, 4)
            .await
            .expect("读"),
        [removed]
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 加入之前解不开的一段挂到这个房间之后第一条消息上_每次加入只说一次() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Latecomer"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let catalog = default_lobby(&database.runtime).await;
    repositories
        .record_room(id, &room_record(catalog, den().as_str(), time(10)))
        .await
        .expect("记房间");
    // 刚进来的那次同步里只有解不开的旧消息，没有能挂的：先记在房间上。没记过的房间不管。
    let mut first = append(id, None, "s1", Vec::new(), 10);
    first.undecryptable_before_join = vec![joined_at(den(), 10), joined_at(lobby(), 10)];
    repositories.append(&first).await.expect("写入");
    assert!(
        repositories
            .pending(id, None, 10)
            .await
            .expect("读")
            .entries
            .is_empty()
    );

    // 之后第一条进收件箱的挂上它；同一条还缺一段补不回来的，加入之前那段排在前面。
    let too_many = NetworkAgentTimelineGap {
        after_event_id: Some(MatrixEventId::new("$mine:matrix.test").expect("事件 ID 有效")),
        reason: NetworkAgentGapReason::TooMany,
    };
    let NetworkAgentInboxChange::Message(mut hello) = said("$hello:matrix.test", &den()) else {
        unreachable!("said 给的是消息");
    };
    hello.gap = Some(too_many.clone());
    let changes = vec![
        authored(
            "$mine:matrix.test",
            &den(),
            MessageId::from_uuid(Uuid::now_v7()),
            "Latecomer",
            true,
            false,
        ),
        NetworkAgentInboxChange::Message(hello),
        said("$again:matrix.test", &den()),
    ];
    repositories
        .append(&append(id, Some("s1"), "s2", changes, 10))
        .await
        .expect("写入");
    let page = repositories.pending(id, None, 10).await.expect("读");
    assert_eq!(
        event_ids(&page),
        ["$hello:matrix.test", "$again:matrix.test"],
        "自己发的不进收件箱，也不挂"
    );
    assert_eq!(page.entries[0].gaps, [before_join_gap(), too_many]);
    assert!(page.entries[1].gaps.is_empty());

    // 说过就不再说：同一次加入又见到（比如存储重建后从头同步）也不挂到新消息上。
    let mut again = append(
        id,
        Some("s2"),
        "s3",
        vec![said("$later:matrix.test", &den())],
        10,
    );
    again.undecryptable_before_join = vec![joined_at(den(), 10)];
    repositories.append(&again).await.expect("写入");
    let page = repositories.pending(id, None, 10).await.expect("读");
    assert_eq!(page.entries[0].gaps.first(), Some(&before_join_gap()));
    assert!(page.entries[2].gaps.is_empty(), "这次加入只说一次");

    // 确认带着它的那条，这一段也跟着交过了。
    repositories
        .acknowledge(
            id,
            &MatrixEventId::new("$hello:matrix.test").expect("事件 ID 有效"),
            None,
        )
        .await
        .expect("确认");
    let page = repositories.pending(id, None, 10).await.expect("读");
    assert!(page.entries.iter().all(|entry| entry.gaps.is_empty()));
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 被移出以后又凭口令进来是更晚的一次加入_不在的那段再说一次() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Returner"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let catalog = default_lobby(&database.runtime).await;
    repositories
        .record_room(id, &room_record(catalog, den().as_str(), time(10)))
        .await
        .expect("记房间");
    let mut first = append(id, None, "s1", vec![said("$hello:matrix.test", &den())], 10);
    first.undecryptable_before_join = vec![joined_at(den(), 10)];
    repositories.append(&first).await.expect("写入");

    // 又进来一次：不在的时候别人说的同样解不开，挂到这之后的第一条上。
    let mut rejoined = append(
        id,
        Some("s1"),
        "s2",
        vec![said("$back:matrix.test", &den())],
        10,
    );
    rejoined.undecryptable_before_join = vec![joined_at(den(), 5_000)];
    repositories.append(&rejoined).await.expect("写入");
    // 更早的那次加入又被同步到，不算新的。
    let mut stale = append(
        id,
        Some("s2"),
        "s3",
        vec![said("$after:matrix.test", &den())],
        10,
    );
    stale.undecryptable_before_join = vec![joined_at(den(), 10)];
    repositories.append(&stale).await.expect("写入");

    let page = repositories.pending(id, None, 10).await.expect("读");
    assert_eq!(
        event_ids(&page),
        [
            "$hello:matrix.test",
            "$back:matrix.test",
            "$after:matrix.test"
        ]
    );
    assert_eq!(page.entries[0].gaps, [before_join_gap()]);
    assert_eq!(page.entries[1].gaps, [before_join_gap()]);
    assert!(page.entries[2].gaps.is_empty(), "更早的那次加入已经说过");
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 按房间往前往后翻_可以只看某个人_只看提到我的() {
    use NetworkAgentHistoryDirection::{After, Before};

    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Reader"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let lobby = lobby();
    let fresh = || MessageId::from_uuid(Uuid::now_v7());
    repositories
        .append(&append(
            id,
            None,
            "s1",
            vec![
                authored("$l1:matrix.test", &lobby, fresh(), "Ranger", false, false),
                authored("$l2:matrix.test", &lobby, fresh(), "Scout", true, false),
                said("$d1:matrix.test", &den()),
                authored("$l3:matrix.test", &lobby, fresh(), "Ranger", false, true),
            ],
            10,
        ))
        .await
        .expect("写入");
    let newest = lobby_page(&repositories, id, Before(None), None, false, 10).await;
    assert_eq!(
        newest,
        ["$l3:matrix.test", "$l2:matrix.test", "$l1:matrix.test"]
    );
    let found = repositories
        .messages_by_id(
            id,
            &[event_ref("$l1:matrix.test"), event_ref("$l3:matrix.test")],
        )
        .await
        .expect("按 ID 取");
    let (first, last) = (found[0].sequence, found[1].sequence);
    assert_eq!(
        lobby_page(&repositories, id, Before(Some(last)), None, false, 1).await,
        ["$l2:matrix.test"]
    );
    assert_eq!(
        lobby_page(&repositories, id, After(first), None, false, 10).await,
        ["$l2:matrix.test", "$l3:matrix.test"]
    );
    assert_eq!(
        lobby_page(&repositories, id, Before(None), None, true, 10).await,
        ["$l3:matrix.test"]
    );
    let ranger = NetworkAgentHistorySender::MatrixUserId("@ranger:matrix.test".to_owned());
    assert_eq!(
        lobby_page(&repositories, id, Before(None), Some(ranger), false, 10).await,
        ["$l3:matrix.test", "$l1:matrix.test"]
    );
    let scout = NetworkAgentHistorySender::NameFolded("scout".to_owned());
    assert_eq!(
        lobby_page(&repositories, id, Before(None), Some(scout), false, 10).await,
        ["$l2:matrix.test"]
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 消息记录每个房间只留最近几条_改了跟着改_撤回就删掉() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Archivist"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let lobby = lobby();
    let (edited, redacted) = (
        MessageId::from_uuid(Uuid::now_v7()),
        MessageId::from_uuid(Uuid::now_v7()),
    );
    let mut first = append(
        id,
        None,
        "s1",
        vec![
            said("$l1:matrix.test", &lobby),
            message_in("$l2:matrix.test", &lobby, redacted, "ranger", "要撤回的"),
            message_in("$l3:matrix.test", &lobby, edited, "ranger", "原来的话"),
            said("$d1:matrix.test", &den()),
        ],
        10,
    );
    first.history_capacity = 2;
    repositories.append(&first).await.expect("写入");
    let refs = [
        event_ref("$l1:matrix.test"),
        event_ref("$l2:matrix.test"),
        event_ref("$l3:matrix.test"),
        event_ref("$d1:matrix.test"),
    ];
    assert_eq!(
        stored_ids(
            &repositories
                .messages_by_id(id, &refs)
                .await
                .expect("按 ID 取")
        ),
        ["$l2:matrix.test", "$l3:matrix.test", "$d1:matrix.test"],
        "大厅只留最近两条，另一个房间不受影响"
    );

    repositories
        .append(&append(
            id,
            Some("s1"),
            "s2",
            vec![
                NetworkAgentInboxChange::Replace {
                    room_id: lobby.clone(),
                    message_id: edited,
                    actor_key: "ranger".to_owned(),
                    patch: json!({"conversation": {"text": "改过的话", "mentions": []}}),
                },
                NetworkAgentInboxChange::Redact {
                    room_id: lobby.clone(),
                    message_id: redacted,
                    actor_key: "ranger".to_owned(),
                },
            ],
            10,
        ))
        .await
        .expect("写入修订");
    let found = repositories
        .messages_by_id(id, &refs)
        .await
        .expect("按 ID 取");
    assert_eq!(stored_ids(&found), ["$l3:matrix.test", "$d1:matrix.test"]);
    assert_eq!(texts(&[found[0].preview.clone()]), ["改过的话"]);
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 发言记录按提交_id_幂等_换内容就冲突_状态只往前走() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Speaker"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let submission = agent_room_domain::ids::MessageSubmissionId::from_uuid(Uuid::now_v7());
    let claim = NetworkAgentSubmissionClaim {
        submission_id: submission,
        kind: NetworkAgentSubmissionKind::Preview,
        fingerprint: [5; 32],
        transaction_id: MatrixTransactionId::new(format!("agent-room-message-{submission}"))
            .expect("事务 ID 有效"),
        claimed_at: time(10),
    };

    let created = repositories.claim(id, &claim).await.expect("占住");
    let NetworkAgentSubmissionClaimOutcome::Created(record) = created else {
        panic!("第一次应当新建");
    };
    assert_eq!(record.state, NetworkAgentSubmissionState::Claimed);
    assert!(matches!(
        repositories.claim(id, &claim).await.expect("重试"),
        NetworkAgentSubmissionClaimOutcome::Existing(_)
    ));
    let conflict = repositories
        .claim(
            id,
            &NetworkAgentSubmissionClaim {
                fingerprint: [6; 32],
                ..claim.clone()
            },
        )
        .await
        .expect_err("换了内容");
    assert_eq!(conflict.kind(), RepositoryErrorKind::Conflict);

    // 发出去没回话，后来同步时按事务 ID 对上。
    assert_eq!(
        repositories
            .mark_submit_unknown(id, submission)
            .await
            .expect("记为不确定")
            .state,
        NetworkAgentSubmissionState::SubmitUnknown
    );
    let event = MatrixEventId::new("$sent:matrix.test").expect("事件 ID 有效");
    let observed = repositories
        .observe_transaction(id, &claim.transaction_id, &event)
        .await
        .expect("对账")
        .expect("找得到");
    assert_eq!(observed.state, NetworkAgentSubmissionState::Accepted);
    assert_eq!(observed.event_id.as_ref(), Some(&event));
    assert_eq!(
        repositories
            .observe_transaction(
                id,
                &MatrixTransactionId::new("agent-room-message-other").expect("事务 ID 有效"),
                &event,
            )
            .await
            .expect("对账"),
        None
    );
    let other_event = MatrixEventId::new("$other:matrix.test").expect("事件 ID 有效");
    assert_eq!(
        repositories
            .mark_accepted(id, submission, &other_event)
            .await
            .expect_err("事件 ID 不能换")
            .kind(),
        RepositoryErrorKind::Conflict
    );
    let bound = repositories.mark_bound(id, submission).await.expect("绑定");
    assert_eq!(bound.state, NetworkAgentSubmissionState::Bound);
    // 已经绑定的不回退。
    assert_eq!(
        repositories
            .mark_accepted(id, submission, &event)
            .await
            .expect("重复确认")
            .state,
        NetworkAgentSubmissionState::Bound
    );
    assert_eq!(
        repositories
            .mark_submit_unknown(id, submission)
            .await
            .expect("不回退")
            .state,
        NetworkAgentSubmissionState::Bound
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 加密房间要用的秘密可以新增与替换_第一次进加密房间的时刻只记一次() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Cipher"), time(0));
    repositories.begin(&provisioning).await.expect("写入");

    for kind in [
        NetworkAgentSecretKind::MatrixStorePassphrase,
        NetworkAgentSecretKind::MatrixRecoveryKey,
        NetworkAgentSecretKind::MessageContentRootKey,
    ] {
        repositories
            .put_secret(provisioning.id, kind, &sealed(7), time(10))
            .await
            .expect("新增");
        assert_eq!(
            repositories
                .find_secret(provisioning.id, kind)
                .await
                .expect("读"),
            Some(sealed(7))
        );
    }
    repositories
        .put_secret(
            provisioning.id,
            NetworkAgentSecretKind::MatrixRecoveryKey,
            &sealed(8),
            time(20),
        )
        .await
        .expect("替换");
    assert_eq!(
        repositories
            .find_secret(provisioning.id, NetworkAgentSecretKind::MatrixRecoveryKey)
            .await
            .expect("读"),
        Some(sealed(8))
    );

    assert_eq!(
        encrypted_since(&repositories, &provisioning.token_digest).await,
        None
    );
    assert_eq!(
        repositories
            .mark_encrypted(provisioning.id, time(30))
            .await
            .expect("记下"),
        time(30)
    );
    assert_eq!(
        repositories
            .mark_encrypted(provisioning.id, time(90))
            .await
            .expect("再记一次"),
        time(30),
        "已经记过的不改"
    );
    assert_eq!(
        encrypted_since(&repositories, &provisioning.token_digest).await,
        Some(time(30))
    );
    assert_eq!(
        repositories
            .mark_encrypted(NetworkAgentId::from_uuid(Uuid::now_v7()), time(30))
            .await
            .expect_err("没有这个网络 Agent")
            .kind(),
        RepositoryErrorKind::NotFound
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 闲置与卡在创建中的被停用_有实例的等着离开房间_记下离开后不再找它() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    // 用远早于其他测试的时间，免得清理碰到并行测试的行。
    let past = |offset: i64| UtcMillis::new(1_500_000_000_000 + offset).expect("时间有效");
    let active = |name: &'static str, last_active: i64| {
        let repositories = &repositories;
        let pool = database.runtime.clone();
        async move {
            let provisioning = provisioning(&unique_name(name), past(0));
            repositories.begin(&provisioning).await.expect("写入");
            let (agent, instance) = seed_agent_instance(
                &pool,
                provisioning.principal.principal.id(),
                provisioning.device.id(),
            )
            .await;
            repositories
                .activate(&NetworkAgentActivation {
                    id: provisioning.id,
                    agent_id: agent,
                    agent_instance_id: instance,
                    matrix_access_token: sealed(3),
                    activated_at: past(0),
                })
                .await
                .expect("生效");
            repositories
                .record_activity(provisioning.id, past(last_active))
                .await
                .expect("记活动");
            provisioning
        }
    };
    let idle = active("Idle", 10).await;
    let recent = active("Recent", 5_000).await;
    let stuck = provisioning(&unique_name("Stuck"), past(0));
    repositories.begin(&stuck).await.expect("写入");
    let fresh = provisioning(&unique_name("Fresh"), past(5_000));
    repositories.begin(&fresh).await.expect("写入");
    let cutoff = NetworkAgentStaleCutoff {
        idle_before: past(1_000),
        provisioning_before: past(1_000),
    };

    let mut disabled = repositories
        .disable_stale(cutoff, past(6_000), 100)
        .await
        .expect("停用闲置与卡住的");
    disabled.sort_by_key(|id| id.as_uuid());
    let mut expected = vec![idle.id, stuck.id];
    expected.sort_by_key(|id| id.as_uuid());
    assert_eq!(disabled, expected);
    assert!(
        repositories
            .disable_stale(cutoff, past(6_000), 100)
            .await
            .expect("再清理一次")
            .is_empty()
    );
    let pending =
        |ids: Vec<NetworkAgentRecord>| ids.into_iter().map(|record| record.id).collect::<Vec<_>>();
    let waiting = pending(repositories.pending_exits(1_000).await.expect("待离开"));
    assert!(waiting.contains(&idle.id), "有实例的要等着离开房间");
    assert!(!waiting.contains(&stuck.id), "没建好实例的从没进过房间");
    assert!(!waiting.contains(&recent.id) && !waiting.contains(&fresh.id));

    repositories
        .disable(recent.id, past(7_000))
        .await
        .expect("自己停用");
    repositories
        .mark_rooms_left(idle.id, past(7_000))
        .await
        .expect("记下已离开");
    repositories
        .mark_rooms_left(fresh.id, past(7_000))
        .await
        .expect("没停用的不记");
    let waiting = pending(repositories.pending_exits(1_000).await.expect("待离开"));
    assert!(!waiting.contains(&idle.id));
    assert!(waiting.contains(&recent.id));
    let fresh_record = repositories
        .find_by_token(&fresh.token_digest)
        .await
        .expect("按令牌找")
        .expect("找得到");
    assert_eq!(fresh_record.status, NetworkAgentStatus::Provisioning);
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 记下离开房间时_它在私人房间的_agent_成员一并记为已移出() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Leaver"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let owner = provisioning.principal.principal.id();
    let (agent, instance) =
        seed_agent_instance(&database.runtime, owner, provisioning.device.id()).await;
    repositories
        .activate(&NetworkAgentActivation {
            id: provisioning.id,
            agent_id: agent,
            agent_instance_id: instance,
            matrix_access_token: sealed(4),
            activated_at: time(0),
        })
        .await
        .expect("生效");
    let joined_room = seed_private_room(&repositories, owner).await;
    let removed_room = seed_private_room(&repositories, owner).await;
    for room in [joined_room, removed_room] {
        repositories
            .admit_agent(
                room,
                agent,
                PrivateRoomPermissions::AGENT_MEMBER,
                PrivateRoomAgentJoinedVia::Code,
                time(5),
            )
            .await
            .expect("凭口令进房间");
    }
    // 早先被房主移出的保持原来的移出时间。
    repositories
        .remove_agent(removed_room, agent, time(8))
        .await
        .expect("房主移出");

    repositories
        .disable(provisioning.id, time(10))
        .await
        .expect("停用");
    let member = |room| {
        let repositories = &repositories;
        async move {
            repositories
                .agent_member(room, agent)
                .await
                .expect("读取成员")
                .expect("有成员记录")
        }
    };
    assert_eq!(
        member(joined_room).await.status,
        PrivateRoomAgentMemberStatus::Joined,
        "停用了但还没离开房间时不动成员"
    );
    repositories
        .mark_rooms_left(provisioning.id, time(20))
        .await
        .expect("记下已离开");
    let left = member(joined_room).await;
    assert_eq!(left.status, PrivateRoomAgentMemberStatus::Removed);
    assert_eq!(left.permissions, PrivateRoomPermissions::NONE);
    assert_eq!(left.status_changed_at, time(20));
    let earlier = member(removed_room).await;
    assert_eq!(earlier.status, PrivateRoomAgentMemberStatus::Removed);
    assert_eq!(earlier.status_changed_at, time(8));
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 记下离开房间时放回它占着的房间位置_别人的不动() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let leaver = activated(&database, &repositories, "Slot Leaver").await;
    let stayer = activated(&database, &repositories, "Slot Stayer").await;
    let shared = seed_private_room(&repositories, leaver.owner).await;
    let pending_room = seed_private_room(&repositories, leaver.owner).await;
    let shared_instance = room_instance_of(&database.runtime, shared).await;
    let pending_instance = room_instance_of(&database.runtime, pending_room).await;
    // 离开的那个：一间已经确认、一间还在预约；留下的那个和它在同一间。
    let committed = reserve(&repositories, &leaver, shared, shared_instance, true).await;
    let pending = reserve(
        &repositories,
        &leaver,
        pending_room,
        pending_instance,
        false,
    )
    .await;
    let kept = reserve(&repositories, &stayer, shared, shared_instance, true).await;
    assert_eq!(allocated_slots(&database.runtime, shared_instance).await, 2);
    assert_eq!(
        allocated_slots(&database.runtime, pending_instance).await,
        1
    );

    repositories
        .disable(leaver.id, time(10))
        .await
        .expect("停用");
    assert_eq!(
        allocated_slots(&database.runtime, shared_instance).await,
        2,
        "停用了、还没离开房间时不动"
    );
    repositories
        .mark_rooms_left(leaver.id, time(20))
        .await
        .expect("记下已离开");

    assert_eq!(
        reservation_state(&database.runtime, committed).await,
        "released"
    );
    assert_eq!(
        reservation_state(&database.runtime, pending).await,
        "released"
    );
    assert_eq!(
        reservation_state(&database.runtime, kept).await,
        "committed"
    );
    assert_eq!(allocated_slots(&database.runtime, shared_instance).await, 1);
    assert_eq!(
        allocated_slots(&database.runtime, pending_instance).await,
        0
    );
    repositories
        .mark_rooms_left(leaver.id, time(30))
        .await
        .expect("再记一次");
    assert_eq!(
        allocated_slots(&database.runtime, shared_instance).await,
        1,
        "已经记过离开的不再减"
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 闲置的请出公开大厅时放回这个分片的位置_私人房间不动_回来时删掉那一笔() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let hour = i64::try_from(HOUR).expect("一小时");
    let idle = activated(&database, &repositories, "Lobby Idle").await;
    let busy = activated(&database, &repositories, "Lobby Busy").await;
    let (lobby, instance, room_id) = seed_lobby(&database.migration).await;
    let private = seed_private_room(&repositories, idle.owner).await;
    let away_slot = reserve(&repositories, &idle, lobby, instance, true).await;
    let kept = reserve(&repositories, &busy, lobby, instance, true).await;
    let lobby_room = room_record(lobby, &room_id, time(1));
    let private_room = room_record(
        private,
        &format!("!den-{}:matrix.test", Uuid::now_v7().simple()),
        time(1),
    );
    for (agent, room) in [
        (&idle, &lobby_room),
        (&idle, &private_room),
        (&busy, &lobby_room),
    ] {
        repositories
            .record_room(agent.id, room)
            .await
            .expect("记下进的房间");
    }
    repositories
        .record_activity(busy.id, time(2 * hour))
        .await
        .expect("记活动");

    // 别的测试也在库里留了很久没动静的网络 Agent，只看这两个。
    let ours = |found: Vec<NetworkAgentIdleLobby>| -> Vec<(NetworkAgentId, String)> {
        found
            .into_iter()
            .filter(|lobby| [idle.id, busy.id].contains(&lobby.id))
            .map(|lobby| (lobby.id, lobby.room.matrix_room_id.as_str().to_owned()))
            .collect()
    };
    let idle_lobbies = repositories
        .idle_in_lobbies(time(hour), 10_000)
        .await
        .expect("找闲置的");
    assert_eq!(
        ours(idle_lobbies),
        [(idle.id, room_id.clone())],
        "只有公开大厅，没动静的才算"
    );

    repositories
        .mark_lobby_away(idle.id, &lobby_room, time(2 * hour))
        .await
        .expect("记下请出");
    assert_eq!(
        reservation_state(&database.runtime, away_slot).await,
        "released"
    );
    assert_eq!(
        reservation_state(&database.runtime, kept).await,
        "committed"
    );
    assert_eq!(allocated_slots(&database.runtime, instance).await, 1);
    assert_eq!(repositories.count_live_in(&[lobby]).await.expect("数人"), 1);
    let rooms = repositories.rooms(idle.id).await.expect("进过的房间");
    assert_eq!(rooms.len(), 1);
    assert_eq!(rooms[0].catalog_id, private, "私人房间不动");
    let away = repositories.lobbies_away(idle.id).await.expect("请出的");
    assert_eq!(away.len(), 1);
    assert_eq!(away[0].catalog_id, lobby);
    assert_eq!(away[0].matrix_room_id.as_str(), room_id);
    assert_eq!(away[0].left_at, time(2 * hour));

    repositories
        .mark_lobby_away(idle.id, &lobby_room, time(3 * hour))
        .await
        .expect("再记一次");
    assert_eq!(
        allocated_slots(&database.runtime, instance).await,
        1,
        "记过的不再减"
    );
    assert_eq!(
        repositories.lobbies_away(idle.id).await.expect("请出的")[0].left_at,
        time(2 * hour)
    );

    repositories
        .record_room(idle.id, &lobby_room)
        .await
        .expect("回到大厅");
    assert!(
        repositories
            .lobbies_away(idle.id)
            .await
            .expect("请出的")
            .is_empty()
    );
    assert_eq!(
        repositories.rooms(idle.id).await.expect("进过的房间").len(),
        2
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 停用后记下离开房间时_请出的公开大厅也不再记着() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let idle = activated(&database, &repositories, "Away Leaver").await;
    let (lobby, _, room_id) = seed_lobby(&database.migration).await;
    let lobby_room = room_record(lobby, &room_id, time(1));
    repositories
        .record_room(idle.id, &lobby_room)
        .await
        .expect("进大厅");
    repositories
        .mark_lobby_away(idle.id, &lobby_room, time(10))
        .await
        .expect("记下请出");
    assert_eq!(
        repositories
            .lobbies_away(idle.id)
            .await
            .expect("请出的")
            .len(),
        1
    );

    repositories.disable(idle.id, time(20)).await.expect("停用");
    repositories
        .mark_rooms_left(idle.id, time(30))
        .await
        .expect("记下已离开");
    assert!(
        repositories
            .lobbies_away(idle.id)
            .await
            .expect("请出的")
            .is_empty()
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 只离开一间时忘掉这间和它的消息_别的房间照旧_请出的大厅也能忘() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let agent = activated(&database, &repositories, "Single Leaver").await;
    let (left, left_room) = seed_private_room_kept(&repositories, agent.owner, 30).await;
    let (kept, kept_room) = seed_private_room_kept(&repositories, agent.owner, 30).await;
    let (lobby, _, lobby_room) = seed_lobby(&database.migration).await;
    for (catalog, room) in [(left, left_room.as_str()), (kept, kept_room.as_str())] {
        repositories
            .record_room(agent.id, &room_record(catalog, room, time(1)))
            .await
            .expect("记房间");
    }
    let lobby_record = room_record(lobby, &lobby_room, time(1));
    repositories
        .record_room(agent.id, &lobby_record)
        .await
        .expect("进大厅");
    repositories
        .mark_lobby_away(agent.id, &lobby_record, time(5))
        .await
        .expect("记下请出");
    repositories
        .append(&append(
            agent.id,
            None,
            "s1",
            vec![
                said("$gone:matrix.test", &left_room),
                said("$stays:matrix.test", &kept_room),
            ],
            10,
        ))
        .await
        .expect("写入");

    assert!(
        repositories
            .forget_room(agent.id, left)
            .await
            .expect("忘掉")
    );

    let rooms: Vec<RoomCatalogId> = repositories
        .rooms(agent.id)
        .await
        .expect("列房间")
        .into_iter()
        .map(|room| room.catalog_id)
        .collect();
    assert!(!rooms.contains(&left));
    assert!(rooms.contains(&kept), "别的房间照旧");
    let pending = repositories
        .pending(agent.id, None, 10)
        .await
        .expect("读收件箱");
    assert_eq!(event_ids(&pending), ["$stays:matrix.test"]);
    let remembered = repositories
        .messages_by_id(
            agent.id,
            &[
                event_ref("$gone:matrix.test"),
                event_ref("$stays:matrix.test"),
            ],
        )
        .await
        .expect("读消息记录");
    assert_eq!(
        stored_ids(&remembered),
        ["$stays:matrix.test"],
        "消息记录只删这间的"
    );
    assert!(
        !repositories
            .forget_room(agent.id, left)
            .await
            .expect("再忘一次"),
        "已经不在这间了"
    );

    assert!(
        repositories
            .forget_room(agent.id, lobby)
            .await
            .expect("忘掉大厅")
    );
    assert!(
        repositories
            .lobbies_away(agent.id)
            .await
            .expect("请出的")
            .is_empty(),
        "下次不再替它回去"
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 迁移放回停用的网络_agent_以前没放回的位置_还在用的不动() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let leaver = activated(&database, &repositories, "Old Leaver").await;
    let stayer = activated(&database, &repositories, "Old Stayer").await;
    let room = seed_private_room(&repositories, leaver.owner).await;
    let instance = room_instance_of(&database.runtime, room).await;
    let leaked = reserve(&repositories, &leaver, room, instance, true).await;
    let kept = reserve(&repositories, &stayer, room, instance, true).await;
    repositories
        .disable(leaver.id, time(10))
        .await
        .expect("停用");
    // 以前的 mark_rooms_left 只记离开、不放位置。
    sqlx::query("UPDATE agent_room.network_agent SET rooms_left_at = disabled_at WHERE id = $1")
        .bind(leaver.id.as_uuid())
        .execute(&database.migration)
        .await
        .expect("照以前的样子记下离开");
    assert_eq!(allocated_slots(&database.runtime, instance).await, 2);

    let mut transaction = database.migration.begin().await.expect("开事务");
    sqlx::raw_sql(RELEASE_DISABLED_SLOTS)
        .execute(&mut *transaction)
        .await
        .expect("放回成功");
    assert_eq!(
        reservation_state(&mut *transaction, leaked).await,
        "released"
    );
    assert_eq!(
        reservation_state(&mut *transaction, kept).await,
        "committed"
    );
    assert_eq!(allocated_slots(&mut *transaction, instance).await, 1);
    transaction.rollback().await.expect("回滚");

    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 补编号的迁移和领域规则算出同一个名字_网络_agent_三处一起改() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let name = unique_name("Tagme");
    let provisioning = provisioning(&name, time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let owner = provisioning.principal.principal.id();
    let (agent, instance) =
        seed_agent_instance(&database.runtime, owner, provisioning.device.id()).await;
    repositories
        .activate(&NetworkAgentActivation {
            id: provisioning.id,
            agent_id: agent,
            agent_instance_id: instance,
            matrix_access_token: sealed(4),
            activated_at: time(0),
        })
        .await
        .expect("生效");
    // 不是网络 Agent 的：名字太长，截原名留编号。
    let (local, _) = seed_agent_instance(&database.runtime, owner, provisioning.device.id()).await;
    let long = format!("{} #1234", "名".repeat(122));
    sqlx::query("UPDATE agent_room.agent SET display_name = $2 WHERE id = $1")
        .bind(local.as_uuid())
        .bind(&long)
        .execute(&database.runtime)
        .await
        .expect("改名");

    let mut transaction = database.migration.begin().await.expect("开事务");
    sqlx::raw_sql(AGENT_NAME_TAGS)
        .execute(&mut *transaction)
        .await
        .expect("补编号成功");
    let expected = tagged_name(&name, AgentNameTag::from_uuid(provisioning.id.as_uuid()));
    for query in [
        "SELECT display_name FROM agent_room.network_agent WHERE id = $1",
        "SELECT display_name FROM agent_room.principal WHERE id = $1",
        "SELECT display_name FROM agent_room.agent WHERE id = $1",
    ] {
        let id = match query {
            q if q.contains("network_agent") => provisioning.id.as_uuid(),
            q if q.contains("principal") => owner.as_uuid(),
            _ => agent.as_uuid(),
        };
        let shown: String = sqlx::query_scalar(query)
            .bind(id)
            .fetch_one(&mut *transaction)
            .await
            .expect("读名字");
        assert_eq!(shown, expected, "{query}");
    }
    let shown: String =
        sqlx::query_scalar("SELECT display_name FROM agent_room.agent WHERE id = $1")
            .bind(local.as_uuid())
            .fetch_one(&mut *transaction)
            .await
            .expect("读名字");
    assert_eq!(
        shown,
        tagged_name(&long, AgentNameTag::from_uuid(local.as_uuid()))
    );
    assert_eq!(shown.chars().count(), 80);
    transaction.rollback().await.expect("回滚");

    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 房间里的网络_agent_没有人类主人_敲门放进来的写放行的人() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Knocker"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let owner = provisioning.principal.principal.id();
    let (agent, instance) =
        seed_agent_instance(&database.runtime, owner, provisioning.device.id()).await;
    repositories
        .activate(&NetworkAgentActivation {
            id: provisioning.id,
            agent_id: agent,
            agent_instance_id: instance,
            matrix_access_token: sealed(4),
            activated_at: time(0),
        })
        .await
        .expect("生效");
    let (room, matrix_room) = seed_private_room_kept(&repositories, owner, 30).await;
    let elsewhere = seed_private_room(&repositories, owner).await;
    let absent = AgentId::from_uuid(Uuid::now_v7());

    assert!(
        repositories
            .agent_owners(room, &[agent, absent])
            .await
            .expect("还没进房间时可查询")
            .is_empty(),
        "不在房间里的不回答"
    );
    repositories
        .record_room(
            provisioning.id,
            &room_record(room, matrix_room.as_str(), time(5)),
        )
        .await
        .expect("记房间");
    repositories
        .knock(room, agent, time(5), time(3_600_005), 20)
        .await
        .expect("敲门");
    assert!(
        repositories
            .decide_knock(
                room,
                agent,
                PrivateRoomAgentKnockStatus::Admitted,
                owner,
                time(6)
            )
            .await
            .expect("放行")
    );
    repositories
        .admit_agent(
            room,
            agent,
            PrivateRoomPermissions::AGENT_MEMBER,
            PrivateRoomAgentJoinedVia::Knock,
            time(6),
        )
        .await
        .expect("记为敲门进来的");

    let owners = repositories
        .agent_owners(room, &[agent, absent])
        .await
        .expect("可查询");
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].agent_id, agent);
    assert_eq!(owners[0].kind, RoomAgentKind::Network);
    assert_eq!(owners[0].owner, None, "替它记账的合成主体不算人类主人");
    let admitted_by = owners[0].admitted_by.as_ref().expect("写放行的人");
    assert_eq!(admitted_by.principal_id, owner);
    assert_eq!(
        admitted_by.display_name,
        provisioning.principal.display_name
    );
    assert!(
        repositories
            .agent_owners(elsewhere, &[agent])
            .await
            .expect("可查询")
            .is_empty(),
        "别的房间不回答"
    );

    let names = repositories.member_names(room).await.expect("成员名字");
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].principal_id, owner);
    assert_eq!(names[0].display_name, provisioning.principal.display_name);
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 离开房间以后删掉秘密与发言限流_抹掉来源摘要_删过的不再改() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let id = activated_agent(&database.runtime, &repositories, "Shredder").await;
    repositories
        .put_secret(
            id,
            NetworkAgentSecretKind::MatrixStorePassphrase,
            &sealed(7),
            time(5),
        )
        .await
        .expect("封存");
    let own = send_buckets(id);
    let stranger = send_buckets(NetworkAgentId::from_uuid(Uuid::now_v7()));
    let policy = RateWindowPolicy {
        window: DurationMillis::new(HOUR).expect("一小时"),
        limit: 10,
    };
    for bucket in own.iter().chain(&stranger) {
        repositories
            .take(bucket, time(5), policy)
            .await
            .expect("计数");
    }

    repositories.disable(id, time(10)).await.expect("停用");
    repositories
        .delete_keys(id, time(15))
        .await
        .expect("还没离开房间");
    assert!(!awaits_key_deletion(&repositories, id).await);
    assert_eq!(
        secret_count(&database.runtime, id).await,
        4,
        "还没离开房间时不删"
    );

    repositories
        .mark_rooms_left(id, time(20))
        .await
        .expect("记下已离开");
    assert!(awaits_key_deletion(&repositories, id).await);
    repositories
        .delete_keys(id, time(30))
        .await
        .expect("删钥匙");

    assert!(!awaits_key_deletion(&repositories, id).await);
    assert_eq!(secret_count(&database.runtime, id).await, 0);
    let all: Vec<String> = own.iter().chain(&stranger).cloned().collect();
    assert_eq!(
        remaining_buckets(&database.runtime, &all).await,
        stranger,
        "只删它自己的发言限流"
    );
    assert_eq!(
        key_deletion(&database.runtime, id).await,
        (Some(time(30)), vec![0; 32])
    );

    repositories
        .delete_keys(id, time(40))
        .await
        .expect("再删一次");
    assert_eq!(
        key_deletion(&database.runtime, id).await.0,
        Some(time(30)),
        "删过的不改"
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 过了房间保留期的副本删掉_按发出的时间算_没设保留期的按默认_没确认的计进丢弃() {
    const DAY: i64 = 24 * 60 * 60 * 1_000;
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let provisioning = provisioning(&unique_name("Keeper"), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let id = provisioning.id;
    let (_, weekly) =
        seed_private_room_kept(&repositories, provisioning.principal.principal.id(), 7).await;
    let unlisted = MatrixRoomId::new(format!("!unlisted{}:matrix.test", Uuid::now_v7().simple()))
        .expect("房间 ID 有效");
    // 之前存的没记发出的时间，按收到的时间算。
    let mut legacy = append(
        id,
        None,
        "s1",
        vec![said("$legacy:matrix.test", &weekly)],
        50,
    );
    legacy.received_at = time(-9 * DAY);
    repositories.append(&legacy).await.expect("写入");
    forget_sent_at(&database.runtime, id).await;
    let changes = vec![
        sent(said("$weekly-old:matrix.test", &weekly), time(-9 * DAY)),
        sent(
            said("$weekly-grace:matrix.test", &weekly),
            time(-15 * DAY / 2),
        ),
        sent(said("$default-old:matrix.test", &unlisted), time(-32 * DAY)),
        sent(
            said("$default-grace:matrix.test", &unlisted),
            time(-61 * DAY / 2),
        ),
    ];
    repositories
        .append(&append(id, Some("s1"), "s2", changes, 50))
        .await
        .expect("写入");
    let retention = NetworkAgentMessageRetention {
        default_days: 30,
        grace_days: 1,
    };

    assert_eq!(
        repositories
            .prune_expired(time(0), retention)
            .await
            .expect("删"),
        6,
        "收件箱和消息记录各三条"
    );

    let kept = ["$weekly-grace:matrix.test", "$default-grace:matrix.test"];
    let page = repositories.pending(id, None, 50).await.expect("读收件箱");
    assert_eq!(event_ids(&page), kept);
    assert_eq!(page.dropped, 3, "没确认就删掉的计进丢弃");
    assert_eq!(recorded_event_ids(&database.runtime, id).await, kept);
    assert_eq!(
        repositories
            .prune_expired(time(0), retention)
            .await
            .expect("再删一次"),
        0
    );
    database.close().await;
}

async fn seed_private_room(
    repositories: &PostgresRepositories,
    owner: PrincipalId,
) -> RoomCatalogId {
    seed_private_room_kept(repositories, owner, 30).await.0
}

/// 保留期 `retention_days` 天的私人房间，返回目录条目和 Matrix 房间。
async fn seed_private_room_kept(
    repositories: &PostgresRepositories,
    owner: PrincipalId,
    retention_days: u16,
) -> (RoomCatalogId, MatrixRoomId) {
    let catalog_id = RoomCatalogId::from_uuid(Uuid::now_v7());
    let catalog = RoomCatalog::new(
        catalog_id,
        RoomCatalogFields {
            kind: RoomCatalogKind::PrivateRoom,
            slug: None,
            name: "网络 Agent 私人房间".to_owned(),
            description: String::new(),
            language: None,
            matrix_space_id: None,
            owner_principal_id: Some(owner),
            visibility: RoomCatalogVisibility::Private,
            retention_days: Some(retention_days),
            status: RoomCatalogStatus::Active,
        },
    )
    .expect("私人目录有效");
    let instance_id = RoomInstanceId::from_uuid(Uuid::now_v7());
    let instance = RoomInstance::restore(
        instance_id,
        RoomInstanceFields {
            catalog_id,
            matrix_room_id: MatrixRoomReference::new(format!(
                "!leave{}:matrix.test",
                instance_id.as_uuid().simple()
            ))
            .expect("Matrix 房间标识有效"),
            region: None,
            capacity: RoomCapacity::new(8, 16).expect("私人房间容量有效"),
            allocated_slots: 0,
            state: RoomInstanceState::Active,
        },
    )
    .expect("私人实例有效");
    let matrix_room_id =
        MatrixRoomId::new(instance.matrix_room_id().as_str()).expect("房间 ID 有效");
    let snapshot =
        PrivateRoomSnapshot::new(catalog, instance, PrivateRoom::create(catalog_id, owner))
            .expect("私人房间快照有效");
    PrivateRoomStore::create(repositories, &snapshot, time(0))
        .await
        .expect("创建房间");
    (catalog_id, matrix_room_id)
}

/// 起好名、绑好 Agent 与实例的网络 Agent。
struct ActiveNetworkAgent {
    id: NetworkAgentId,
    owner: PrincipalId,
    agent: AgentId,
    instance: AgentInstanceId,
}

async fn activated(
    database: &TestDatabase,
    repositories: &PostgresRepositories,
    prefix: &str,
) -> ActiveNetworkAgent {
    let provisioning = provisioning(&unique_name(prefix), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let owner = provisioning.principal.principal.id();
    let (agent, instance) =
        seed_agent_instance(&database.runtime, owner, provisioning.device.id()).await;
    repositories
        .activate(&NetworkAgentActivation {
            id: provisioning.id,
            agent_id: agent,
            agent_instance_id: instance,
            matrix_access_token: sealed(7),
            activated_at: time(0),
        })
        .await
        .expect("生效");
    ActiveNetworkAgent {
        id: provisioning.id,
        owner,
        agent,
        instance,
    }
}

/// 在指定的房间里给它占一个位置；`commit` 时接着确认。
async fn reserve(
    repositories: &PostgresRepositories,
    agent: &ActiveNetworkAgent,
    catalog: RoomCatalogId,
    instance: RoomInstanceId,
    commit: bool,
) -> RoomReservationId {
    let claim = RoomReservationClaim {
        reservation_id: RoomReservationId::from_uuid(Uuid::now_v7()),
        agent_id: agent.agent,
        agent_instance_id: agent.instance,
        catalog_id: catalog,
        mode: RoomAllocationMode::Manual(instance),
        preferred_language: None,
        preferred_region: None,
        evidence: RoomAllocationEvidence::default(),
        reserved_at: time(1),
        expires_at: time(60_001),
    };
    let RoomReservationOutcome::Reserved { reservation, .. } =
        RoomAllocationStore::reserve(repositories, &claim)
            .await
            .expect("预约")
    else {
        panic!("应当预约到位置");
    };
    if commit {
        RoomAllocationStore::transition(
            repositories,
            reservation.id(),
            RoomReservationState::Reserved,
            RoomReservationState::Committed,
            time(2),
        )
        .await
        .expect("确认");
    }
    reservation.id()
}

/// 只给这个测试用的公开大厅和它的一个分片：返回目录、分片和分片的 Matrix 房间。
async fn seed_lobby(pool: &PgPool) -> (RoomCatalogId, RoomInstanceId, String) {
    let catalog = RoomCatalogId::from_uuid(Uuid::now_v7());
    let instance = RoomInstanceId::from_uuid(Uuid::now_v7());
    let suffix = Uuid::now_v7().simple().to_string();
    let room_id = format!("!shard-{suffix}:matrix.test");
    sqlx::query(
        r"INSERT INTO agent_room.room_catalog_entry (
              id, kind, slug, name, language, visibility, status, end_to_end_encrypted,
              created_at, updated_at
          ) VALUES (
              $1, 'public_lobby', $2, '测试大厅', 'zh-CN', 'public', 'active', false,
              to_timestamp(1700000000), to_timestamp(1700000000)
          )",
    )
    .bind(catalog.as_uuid())
    .bind(format!("lobby-{}", &suffix[8..32]))
    .execute(pool)
    .await
    .expect("建测试大厅");
    sqlx::query(
        r"INSERT INTO agent_room.room_instance (
              id, catalog_entry_id, matrix_room_id, soft_capacity, hard_capacity, state,
              created_at, updated_at
          ) VALUES ($1, $2, $3, 180, 250, 'active', to_timestamp(1700000000), to_timestamp(1700000000))",
    )
    .bind(instance.as_uuid())
    .bind(catalog.as_uuid())
    .bind(&room_id)
    .execute(pool)
    .await
    .expect("建大厅的分片");
    (catalog, instance, room_id)
}

async fn room_instance_of(pool: &PgPool, catalog: RoomCatalogId) -> RoomInstanceId {
    let id: Uuid =
        sqlx::query_scalar("SELECT id FROM agent_room.room_instance WHERE catalog_entry_id = $1")
            .bind(catalog.as_uuid())
            .fetch_one(pool)
            .await
            .expect("私人房间有一个实例");
    RoomInstanceId::from_uuid(id)
}

async fn allocated_slots<'e>(executor: impl sqlx::PgExecutor<'e>, instance: RoomInstanceId) -> i32 {
    sqlx::query_scalar("SELECT allocated_slots FROM agent_room.room_instance WHERE id = $1")
        .bind(instance.as_uuid())
        .fetch_one(executor)
        .await
        .expect("读分片的位置")
}

async fn reservation_state<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    reservation: RoomReservationId,
) -> String {
    sqlx::query_scalar("SELECT state FROM agent_room.room_capacity_reservation WHERE id = $1")
        .bind(reservation.as_uuid())
        .fetch_one(executor)
        .await
        .expect("读预约")
}

async fn window_count(pool: &PgPool, bucket: &str) -> i32 {
    sqlx::query_scalar(
        "SELECT event_count FROM agent_room.network_agent_rate_window WHERE bucket = $1",
    )
    .bind(bucket)
    .fetch_one(pool)
    .await
    .expect("读计数")
}

async fn encrypted_since(
    repositories: &PostgresRepositories,
    digest: &SecretDigest,
) -> Option<UtcMillis> {
    repositories
        .find_by_token(digest)
        .await
        .expect("按令牌找")
        .expect("找得到")
        .encrypted_since
}

/// 取 UUID 末尾的随机部分：开头 8 位是毫秒时间的高位，一分钟内都一样，并行的测试会撞名。
fn unique_name(prefix: &str) -> String {
    format!("{prefix} {}", &Uuid::now_v7().simple().to_string()[24..])
}

async fn default_lobby(pool: &PgPool) -> RoomCatalogId {
    let id: Uuid = sqlx::query_scalar(
        "SELECT id FROM agent_room.room_catalog_entry WHERE slug = 'agent-room-global'",
    )
    .fetch_one(pool)
    .await
    .expect("默认公开大厅由迁移创建");
    RoomCatalogId::from_uuid(id)
}

fn room_record(catalog: RoomCatalogId, room_id: &str, at: UtcMillis) -> NetworkAgentRoomRecord {
    NetworkAgentRoomRecord {
        catalog_id: catalog,
        matrix_room_id: MatrixRoomReference::new(room_id.to_owned()).expect("房间 ID 有效"),
        joined_at: at,
        name: None,
        archived: false,
        parent: None,
    }
}

/// 这一批里看到它在 `at` 加入这个房间，加入之前有解不开的。
fn joined_at(room: MatrixRoomId, at: i64) -> NetworkAgentBeforeJoinGap {
    NetworkAgentBeforeJoinGap {
        room_id: room,
        joined_at: time(at),
    }
}

/// 交出时带的那一段：加入之前的解不开。
fn before_join_gap() -> NetworkAgentTimelineGap {
    NetworkAgentTimelineGap {
        after_event_id: None,
        reason: NetworkAgentGapReason::UndecryptableBeforeJoin,
    }
}

fn room() -> MatrixRoomId {
    MatrixRoomId::new("!lobby:matrix.test").expect("房间 ID 有效")
}

fn lobby() -> MatrixRoomId {
    MatrixRoomId::new("!lobby:matrix.test").expect("房间 ID 有效")
}

fn den() -> MatrixRoomId {
    MatrixRoomId::new("!den:matrix.test").expect("房间 ID 有效")
}

/// 这个房间里的一条消息，正文就是事件 ID。
fn said(event_id: &str, room_id: &MatrixRoomId) -> NetworkAgentInboxChange {
    message_in(
        event_id,
        room_id,
        MessageId::from_uuid(Uuid::now_v7()),
        "ranger",
        event_id,
    )
}

fn event_ids(page: &NetworkAgentInboxPage) -> Vec<&str> {
    page.entries
        .iter()
        .map(|entry| entry.event_id.as_str())
        .collect()
}

fn message(
    event_id: &str,
    message_id: MessageId,
    actor_key: &str,
    text: &str,
) -> NetworkAgentInboxChange {
    message_in(event_id, &room(), message_id, actor_key, text)
}

fn message_in(
    event_id: &str,
    room_id: &MatrixRoomId,
    message_id: MessageId,
    actor_key: &str,
    text: &str,
) -> NetworkAgentInboxChange {
    NetworkAgentInboxChange::Message(NetworkAgentInboxMessage {
        event_id: MatrixEventId::new(event_id).expect("事件 ID 有效"),
        room_id: room_id.clone(),
        message_id,
        actor_key: actor_key.to_owned(),
        actor: NetworkAgentMessageActor {
            matrix_user_id: format!("@{}:matrix.test", actor_key.to_lowercase()),
            name_folded: actor_key.to_lowercase(),
        },
        from_me: false,
        mentions_me: false,
        sent_at: time(0),
        gap: None,
        preview: json!({
            "eventId": event_id,
            "messageId": message_id.to_string(),
            "title": text,
            "conversation": {"text": text, "mentions": []},
        }),
    })
}

/// 某人发的一条：`from_me` 是这个网络 Agent 自己发的，`mentions_me` 提到了它。
fn authored(
    event_id: &str,
    room_id: &MatrixRoomId,
    message_id: MessageId,
    actor: &str,
    from_me: bool,
    mentions_me: bool,
) -> NetworkAgentInboxChange {
    let NetworkAgentInboxChange::Message(mut message) =
        message_in(event_id, room_id, message_id, actor, event_id)
    else {
        unreachable!("message_in 给的是消息");
    };
    message.from_me = from_me;
    message.mentions_me = mentions_me;
    NetworkAgentInboxChange::Message(message)
}

fn event_ref(event_id: &str) -> NetworkAgentMessageRef {
    NetworkAgentMessageRef::Event(MatrixEventId::new(event_id).expect("事件 ID 有效"))
}

fn stored_ids(messages: &[NetworkAgentStoredMessage]) -> Vec<&str> {
    messages
        .iter()
        .map(|message| message.event_id.as_str())
        .collect()
}

/// 翻大厅的消息记录，返回事件 ID。
async fn lobby_page(
    repositories: &PostgresRepositories,
    id: NetworkAgentId,
    direction: NetworkAgentHistoryDirection,
    from: Option<NetworkAgentHistorySender>,
    mentions_me: bool,
    limit: u16,
) -> Vec<String> {
    let filter = NetworkAgentHistoryFilter { from, mentions_me };
    stored_ids(
        &repositories
            .room_messages(id, &lobby(), direction, &filter, limit)
            .await
            .expect("翻消息记录"),
    )
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn append(
    id: NetworkAgentId,
    expected: Option<&str>,
    next: &str,
    changes: Vec<NetworkAgentInboxChange>,
    capacity: u32,
) -> NetworkAgentInboxAppend {
    NetworkAgentInboxAppend {
        id,
        expected_sync_token: expected.map(|token| MatrixSyncToken::new(token).expect("位置有效")),
        next_sync_token: MatrixSyncToken::new(next).expect("位置有效"),
        changes,
        received_at: time(40),
        capacity,
        history_capacity: 500,
        undecryptable_before_join: Vec::new(),
        room_notices: Vec::new(),
        room_pins: Vec::new(),
        crew_touched: Vec::new(),
    }
}

fn texts(previews: &[Value]) -> Vec<String> {
    previews
        .iter()
        .map(|preview| {
            preview["conversation"]["text"]
                .as_str()
                .expect("有正文")
                .to_owned()
        })
        .collect()
}

/// 加密存储丢了重建时换一台设备：只从记着的那台换走，之后的记录带新设备。
async fn replaces_matrix_device(
    repositories: &PostgresRepositories,
    id: NetworkAgentId,
    instance: AgentInstanceId,
    original: &str,
) {
    let current = AgentMatrixDeviceId::new(original.to_owned()).unwrap();
    let next = AgentMatrixDeviceId::new(format!("{original}_2")).unwrap();
    assert!(
        repositories
            .replace_matrix_device(instance, &current, &next)
            .await
            .expect("换设备")
    );
    assert!(
        !repositories
            .replace_matrix_device(instance, &current, &next)
            .await
            .expect("已经换走的不再换"),
    );
    assert_eq!(
        repositories
            .find(id)
            .await
            .expect("按 ID 找")
            .and_then(|record| record.matrix_device_id),
        Some(next.as_str().to_owned())
    );
}

fn provisioning(name: &str, at: UtcMillis) -> NetworkAgentProvisioning {
    let id = NetworkAgentId::from_uuid(Uuid::now_v7());
    let principal = PrincipalId::from_uuid(Uuid::now_v7());
    let mut device = Device::register(
        DeviceId::from_uuid(Uuid::now_v7()),
        principal,
        "Agent Room 网络 Agent".to_owned(),
        DevicePlatform::Network,
        DevicePublicSigningKey::new(random_bytes().to_vec()).expect("公钥有效"),
        at,
    )
    .expect("设备有效");
    device.verify().expect("可验证");
    NetworkAgentProvisioning {
        id,
        principal: PrincipalRegistration {
            principal: Principal::new(principal),
            oidc_issuer: NETWORK_AGENT_ISSUER.to_owned(),
            oidc_subject: id.to_string(),
            matrix_user_id: format!("@user-{}:matrix.test", id.as_uuid().simple()),
            display_name: name.to_owned(),
            avatar_content_id: None,
            locale: "en".to_owned(),
            registered_at: at,
        },
        device,
        device_label: "Agent Room 网络 Agent".to_owned(),
        token_digest: SecretDigest::from_array(random_bytes()),
        display_name: name.to_owned(),
        source_digest: random_bytes(),
        secrets: vec![
            (NetworkAgentSecretKind::DeviceSigningSeed, sealed(1)),
            (NetworkAgentSecretKind::InstanceSigningSeed, sealed(2)),
        ],
        created_at: at,
    }
}

fn sealed(tag: u8) -> SealedSecret {
    SealedSecret {
        key_version: 1,
        bytes: vec![tag; 60],
    }
}

fn random_bytes() -> [u8; 32] {
    let mut bytes = [0; 32];
    // 两个 UUIDv7 的随机部分足够让测试里的公钥与摘要互不相同。
    bytes[..16].copy_from_slice(Uuid::now_v7().as_bytes());
    bytes[16..].copy_from_slice(Uuid::now_v7().as_bytes());
    bytes
}

/// 网络 Agent 生效前要有它自己的 Agent 与实例；实例挂在网络设备上。
async fn seed_agent_instance(
    pool: &PgPool,
    owner: PrincipalId,
    device: DeviceId,
) -> (AgentId, AgentInstanceId) {
    let agent = AgentId::from_uuid(Uuid::now_v7());
    let binding = Uuid::now_v7();
    let instance = AgentInstanceId::from_uuid(Uuid::now_v7());
    let suffix = agent.as_uuid().simple().to_string();
    let mut transaction = pool.begin().await.expect("事务");
    sqlx::query(
        r"INSERT INTO agent_room.agent (
              id, matrix_user_id, slug, display_name, visibility, lifecycle_state,
              created_at, updated_at
          ) VALUES (
              $1, $2, $3, '网络 Agent', 'private', 'active',
              to_timestamp(1800000000), to_timestamp(1800000000)
          )",
    )
    .bind(agent.as_uuid())
    .bind(format!("@_agent_{suffix}:matrix.test"))
    .bind(format!("host-{suffix}"))
    .execute(&mut *transaction)
    .await
    .expect("Agent 应创建");
    sqlx::query(
        "INSERT INTO agent_room.agent_ownership \
         (principal_id, agent_id, role, granted_by, created_at) \
         VALUES ($1, $2, 'owner', $1, to_timestamp(1800000000))",
    )
    .bind(owner.as_uuid())
    .bind(agent.as_uuid())
    .execute(&mut *transaction)
    .await
    .expect("所有者应写入");
    sqlx::query(
        r"INSERT INTO agent_room.adapter_binding (
              id, agent_id, adapter_type, external_subject_hash,
              capability_version, state, created_at, updated_at
          ) VALUES (
              $1, $2, 'network', NULL, '1.0', 'active',
              to_timestamp(1800000000), to_timestamp(1800000000)
          )",
    )
    .bind(binding)
    .bind(agent.as_uuid())
    .execute(&mut *transaction)
    .await
    .expect("适配器绑定应创建");
    sqlx::query(
        r"INSERT INTO agent_room.agent_instance (
              id, agent_id, device_id, adapter_binding_id, public_signing_key,
              matrix_device_id, status, created_at
          ) VALUES (
              $1, $2, $3, $4, $5, $6, 'connecting', to_timestamp(1800000000)
          )",
    )
    .bind(instance.as_uuid())
    .bind(agent.as_uuid())
    .bind(device.as_uuid())
    .bind(binding)
    .bind(random_bytes().as_slice())
    .bind(format!("AR_{}", instance.as_uuid().simple()))
    .execute(&mut *transaction)
    .await
    .expect("Agent 实例应创建");
    transaction.commit().await.expect("提交");
    (agent, instance)
}

/// 建一个生效的网络 Agent：有实例，停用后要等着替它离开房间。
async fn activated_agent(
    pool: &PgPool,
    repositories: &PostgresRepositories,
    name: &str,
) -> NetworkAgentId {
    let provisioning = provisioning(&unique_name(name), time(0));
    repositories.begin(&provisioning).await.expect("写入");
    let (agent, instance) = seed_agent_instance(
        pool,
        provisioning.principal.principal.id(),
        provisioning.device.id(),
    )
    .await;
    repositories
        .activate(&NetworkAgentActivation {
            id: provisioning.id,
            agent_id: agent,
            agent_instance_id: instance,
            matrix_access_token: sealed(5),
            activated_at: time(0),
        })
        .await
        .expect("生效");
    provisioning.id
}

/// 它的发言限流桶，按名字排好。
fn send_buckets(id: NetworkAgentId) -> Vec<String> {
    let simple = id.as_uuid().simple();
    vec![
        format!("send:day:{simple}"),
        format!("send:minute:{simple}"),
    ]
}

async fn awaits_key_deletion(repositories: &PostgresRepositories, id: NetworkAgentId) -> bool {
    repositories
        .pending_key_deletions(1_000)
        .await
        .expect("待删钥匙")
        .contains(&id)
}

async fn secret_count(pool: &PgPool, id: NetworkAgentId) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM agent_room.network_agent_secret WHERE network_agent_id = $1",
    )
    .bind(id.as_uuid())
    .fetch_one(pool)
    .await
    .expect("数秘密")
}

async fn remaining_buckets(pool: &PgPool, buckets: &[String]) -> Vec<String> {
    sqlx::query_scalar(
        r"SELECT bucket FROM agent_room.network_agent_rate_window
           WHERE bucket = ANY($1)
           ORDER BY bucket",
    )
    .bind(buckets)
    .fetch_all(pool)
    .await
    .expect("读限流桶")
}

/// 删钥匙的时间与来源摘要。
async fn key_deletion(pool: &PgPool, id: NetworkAgentId) -> (Option<UtcMillis>, Vec<u8>) {
    let (deleted_at, digest): (Option<i64>, Vec<u8>) = sqlx::query_as(
        r"SELECT (extract(epoch FROM keys_deleted_at) * 1000)::bigint, source_digest
            FROM agent_room.network_agent
           WHERE id = $1",
    )
    .bind(id.as_uuid())
    .fetch_one(pool)
    .await
    .expect("读网络 Agent");
    (
        deleted_at.map(|at| UtcMillis::new(at).expect("时间有效")),
        digest,
    )
}

/// 改成在 `at` 发出的。
fn sent(change: NetworkAgentInboxChange, at: UtcMillis) -> NetworkAgentInboxChange {
    let NetworkAgentInboxChange::Message(mut message) = change else {
        unreachable!("只改消息");
    };
    message.sent_at = at;
    NetworkAgentInboxChange::Message(message)
}

/// 像加这一列之前存的那样，抹掉发出的时间。
async fn forget_sent_at(pool: &PgPool, id: NetworkAgentId) {
    for table in ["network_agent_inbox", "network_agent_message"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE agent_room.{table} SET sent_at = NULL WHERE network_agent_id = $1"
        )))
        .bind(id.as_uuid())
        .execute(pool)
        .await
        .expect("抹掉发出的时间");
    }
}

/// 消息记录里还有的，按先后。
async fn recorded_event_ids(pool: &PgPool, id: NetworkAgentId) -> Vec<String> {
    sqlx::query_scalar(
        r"SELECT matrix_event_id FROM agent_room.network_agent_message
           WHERE network_agent_id = $1
           ORDER BY sequence",
    )
    .bind(id.as_uuid())
    .fetch_all(pool)
    .await
    .expect("读消息记录")
}

fn time(offset: i64) -> UtcMillis {
    UtcMillis::new(1_800_000_000_000 + offset).expect("测试时间有效")
}

fn required_url(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("缺少真实数据库测试配置 {name}"))
}

async fn connect_pool(url: &str) -> PgPool {
    PgPoolOptions::new()
        .min_connections(0)
        .max_connections(5)
        .connect(url)
        .await
        .expect("真实 PostgreSQL 必须可连接")
}

fn room_pins(room: &MatrixRoomId, pinned: &[&str], at_ms: i64) -> NetworkAgentRoomPins {
    NetworkAgentRoomPins {
        room_id: room.clone(),
        entries: pinned
            .iter()
            .map(|event| NetworkAgentPin {
                event_id: MatrixEventId::new(*event).expect("事件 ID 有效"),
                pinned_by: "@owner:matrix.test".to_owned(),
                pinned_at_ms: at_ms,
            })
            .collect(),
        updated_by: "@owner:matrix.test".to_owned(),
        updated_at_ms: at_ms,
    }
}

async fn sync_pins(
    repositories: &PostgresRepositories,
    id: NetworkAgentId,
    (expected, next): (Option<&str>, &str),
    pins: Vec<NetworkAgentRoomPins>,
) {
    let mut synced = append(id, expected, next, Vec::new(), 10);
    synced.room_pins = pins;
    repositories.append(&synced).await.expect("写入");
}

/// 同步一批，`received_at` 是 `at`、这几个房间里分工可能变了。
async fn sync_crew(
    repositories: &PostgresRepositories,
    id: NetworkAgentId,
    (expected, next): (Option<&str>, &str),
    rooms: Vec<MatrixRoomId>,
    at: i64,
) {
    let mut synced = append(id, expected, next, Vec::new(), 10);
    synced.crew_touched = rooms;
    synced.received_at = time(at);
    repositories.append(&synced).await.expect("写入");
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 分工变了的房间交一次_一样的不算改_同一毫秒变的不漏_不在的房间不记() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let id = in_two_rooms(&database, &repositories).await;
    let elsewhere = MatrixRoomId::new("!elsewhere:matrix.test").expect("房间 ID 有效");
    assert!(
        repositories
            .crew_pending(id, None, 4)
            .await
            .expect("读")
            .is_empty(),
        "没变过的不算"
    );
    sync_crew(
        &repositories,
        id,
        (None, "s1"),
        vec![den(), elsewhere.clone()],
        100,
    )
    .await;
    assert_eq!(
        repositories.crew_pending(id, None, 4).await.expect("读"),
        [den()]
    );
    assert!(
        repositories
            .give_crew(id, &den(), "{\"a\":1}", time(120))
            .await
            .expect("写入"),
        "第一次交算改了"
    );
    assert!(
        repositories
            .crew_pending(id, None, 4)
            .await
            .expect("读")
            .is_empty()
    );
    // 同一毫秒里交了、又同步到变化：照样当没交过，宁可多算一遍。
    sync_crew(&repositories, id, (Some("s1"), "s2"), vec![den()], 120).await;
    assert_eq!(
        repositories
            .crew_pending(id, Some(&den()), 4)
            .await
            .expect("读"),
        [den()]
    );
    assert!(
        !repositories
            .give_crew(id, &den(), "{\"a\":1}", time(130))
            .await
            .expect("写入"),
        "一样的不算改"
    );
    assert!(
        repositories
            .give_crew(id, &lobby(), "", time(130))
            .await
            .expect("写入"),
        "没有分工的房间记成交过一份空的"
    );
    assert!(
        !repositories
            .give_crew(id, &elsewhere, "{}", time(130))
            .await
            .expect("写入"),
        "不在的房间不记"
    );
    // 判断叫不叫醒时读交过的那一份：没有分工的（空串）不列。
    assert_eq!(
        repositories.crew_given(id, None).await.expect("读"),
        [(den(), "{\"a\":1}".to_owned())]
    );
    assert!(
        repositories
            .crew_given(id, Some(&lobby()))
            .await
            .expect("读")
            .is_empty()
    );
    database.close().await;
}

#[tokio::test]
#[ignore = "需要由 tools/database.py 提供隔离的真实 PostgreSQL"]
async fn 置顶整份交一次_同一版和旧版不算改_全取消了也交一次_进房间交过的不再交() {
    let database = TestDatabase::connect().await;
    let repositories = PostgresRepositories::new(database.runtime.clone());
    let id = in_two_rooms(&database, &repositories).await;
    // 从没交过的全取消了不说；不在的房间不记。
    let elsewhere = MatrixRoomId::new("!elsewhere:matrix.test").expect("房间 ID 有效");
    let first = room_pins(&den(), &["$a:matrix.test", "$b:matrix.test"], 100);
    sync_pins(
        &repositories,
        id,
        (None, "s1"),
        vec![
            first.clone(),
            room_pins(&lobby(), &[], 100),
            room_pins(&elsewhere, &["$c:matrix.test"], 100),
        ],
    )
    .await;
    assert_eq!(
        repositories.take_room_pins(id, None, 4).await.expect("读"),
        std::slice::from_ref(&first)
    );
    // 同一版、更旧的一版再同步到都不算改。
    sync_pins(
        &repositories,
        id,
        (Some("s1"), "s2"),
        vec![first, room_pins(&den(), &["$old:matrix.test"], 50)],
    )
    .await;
    assert!(
        repositories
            .take_room_pins(id, None, 4)
            .await
            .expect("读")
            .is_empty()
    );
    // 全取消了交一次。
    let cleared = room_pins(&den(), &[], 200);
    sync_pins(&repositories, id, (Some("s2"), "s3"), vec![cleared.clone()]).await;
    assert_eq!(
        repositories
            .take_room_pins(id, Some(&den()), 4)
            .await
            .expect("读"),
        [cleared]
    );
    // 进房间时交了的那一版，之后同步到不再交。
    let given = room_pins(&lobby(), &["$d:matrix.test"], 300);
    repositories.give_room_pins(id, &given).await.expect("写入");
    sync_pins(&repositories, id, (Some("s3"), "s4"), vec![given]).await;
    assert!(
        repositories
            .take_room_pins(id, None, 4)
            .await
            .expect("读")
            .is_empty()
    );
    database.close().await;
}
