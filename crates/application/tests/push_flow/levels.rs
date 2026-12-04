//! 每个房间的档（`specs/ios-app/push.md`“每个房间推什么”）：房间默认只推 @ 我，私聊默认有消息就推；
//! 设了马上生效；不加密房间里设成有消息就推时没点你的也合并着推；邀请不看档。

use agent_room_application::push::{
    GatewayNotification, PushFailureKind, PushSettings, PushUseCases, RoomPushLevelRequest,
    RoomPushLevelView,
};
use agent_room_domain::push::PushRoomLevel;

use super::{
    AGENT, ANN, BOB, DIRECT, Fixture, NOW, PUBLIC, PushHintRequest, ROOM, encrypted, hint, opened,
    principal, unencrypted,
};

fn request(user: &str, room: &str) -> RoomPushLevelRequest {
    RoomPushLevelRequest {
        actor: principal(user),
        matrix_room_id: room.to_owned(),
    }
}

async fn set(fixture: &Fixture, room: &str, level: PushRoomLevel) -> RoomPushLevelView {
    fixture
        .service
        .set_room_level(request(ANN, room), level)
        .await
        .expect("能设")
}

/// Bob 在房间里点了 Ann 一下，推完回这一轮推了、跳过了几条。
async fn mention_ann(fixture: &Fixture, event: &str) -> (u32, u32) {
    fixture
        .matrix
        .add_event(event, BOB, fixture.clock.at() - 100);
    fixture
        .service
        .announce(hint(BOB, event, &[ANN]), None)
        .await
        .expect("能报");
    let round = fixture.service.flush_due().await;
    (round.delivered, round.skipped)
}

#[tokio::test]
async fn 房间的三档_设了马上生效() {
    let fixture = Fixture::new();
    fixture.register(ANN, 1).await;
    let view = fixture
        .service
        .room_level(request(ANN, ROOM))
        .await
        .expect("能读");
    assert_eq!(view.level, PushRoomLevel::Mentions, "房间默认只推 @ 我");
    assert_eq!(view.default_level, PushRoomLevel::Mentions);
    assert_eq!(mention_ann(&fixture, "$1").await, (1, 0));

    // 上一条推的时候读过设置、留着；设了以后不等那 15 秒。
    let view = set(&fixture, ROOM, PushRoomLevel::Off).await;
    assert_eq!(view.level, PushRoomLevel::Off);
    assert_eq!(view.default_level, PushRoomLevel::Mentions);
    assert_eq!(fixture.matrix.level(ANN, ROOM), Some(PushRoomLevel::Off));
    assert_eq!(mention_ann(&fixture, "$2").await, (0, 1), "不推送");

    set(&fixture, ROOM, PushRoomLevel::All).await;
    let pushkey = fixture.devices.all()[0].pushkey.clone();
    fixture
        .service
        .gateway_notify(encrypted("$3", &pushkey))
        .await;
    fixture.clock.advance(10_000);
    assert_eq!(fixture.service.flush_due().await.delivered, 1);
    let sent = fixture.apns.sent();
    assert_eq!(
        opened(&sent.last().expect("推了").payload["ar"]["c"])["kind"],
        "activity"
    );
    assert_eq!(
        fixture
            .service
            .room_level(request(ANN, ROOM))
            .await
            .map(|view| view.level),
        Ok(PushRoomLevel::All)
    );
}

#[tokio::test]
async fn 私聊默认有消息就推_设成只推_at_我以后只推点了你的() {
    let fixture = Fixture::new();
    fixture.register(ANN, 1).await;
    assert_eq!(
        fixture.service.room_level(request(ANN, DIRECT)).await,
        Ok(RoomPushLevelView {
            level: PushRoomLevel::All,
            default_level: PushRoomLevel::All,
        })
    );
    set(&fixture, DIRECT, PushRoomLevel::Mentions).await;
    let say = |event: &'static str, mentions: &'static [&'static str]| {
        let fixture = &fixture;
        async move {
            fixture.matrix.add_event(event, AGENT, NOW - 100);
            fixture
                .service
                .announce(
                    PushHintRequest {
                        matrix_room_id: DIRECT.to_owned(),
                        ..hint(AGENT, event, mentions)
                    },
                    Some("跑完了".to_owned()),
                )
                .await
                .expect("能报");
            let round = fixture.service.flush_due().await;
            (round.delivered, round.skipped)
        }
    };
    assert_eq!(say("$plain", &[]).await, (0, 1), "没点她");
    assert_eq!(say("$called", &[ANN]).await, (1, 0), "点了她");
    let sent = fixture.apns.sent();
    assert_eq!(opened(&sent[0].payload["ar"]["c"])["kind"], "direct");
}

#[tokio::test]
async fn 不加密房间_有消息就推时没点你的也合并着推() {
    let fixture = Fixture::new();
    fixture.register(ANN, 1).await;
    let pushkey = fixture.devices.all()[0].pushkey.clone();
    let none: &[&str] = &[];

    fixture
        .service
        .gateway_notify(unencrypted("$quiet", &pushkey, Some(none)))
        .await;
    fixture.clock.advance(10_000);
    let round = fixture.service.flush_due().await;
    assert_eq!((round.delivered, round.skipped), (0, 1), "默认只推 @ 我");

    set(&fixture, PUBLIC, PushRoomLevel::All).await;
    fixture
        .service
        .gateway_notify(unencrypted("$chat", &pushkey, Some(none)))
        .await;
    fixture.clock.advance(10_000);
    assert_eq!(fixture.service.flush_due().await.delivered, 1);
    let activity = &fixture.apns.sent()[0];
    assert_eq!(opened(&activity.payload["ar"]["c"])["kind"], "activity");
    assert!(activity.payload["ar"].get("t").is_none(), "合并的不带正文");

    set(&fixture, PUBLIC, PushRoomLevel::Mentions).await;
    for (event, mentions) in [("$named", Some(&[ANN][..])), ("$legacy", None)] {
        fixture
            .service
            .gateway_notify(unencrypted(event, &pushkey, mentions))
            .await;
    }
    fixture.clock.advance(10_000);
    assert_eq!(
        fixture.service.flush_due().await.delivered,
        2,
        "点了她的、内容里没写点了谁的都当提到她"
    );
    let sent = fixture.apns.sent();
    assert!(
        sent[1..]
            .iter()
            .all(|request| opened(&request.payload["ar"]["c"])["kind"] == "mention")
    );
}

#[tokio::test]
async fn 邀请不看房间的档() {
    let fixture = Fixture::new();
    fixture.register(ANN, 1).await;
    set(&fixture, ROOM, PushRoomLevel::Off).await;
    let pushkey = fixture.devices.all()[0].pushkey.clone();
    fixture
        .service
        .gateway_notify(GatewayNotification {
            event_id: Some("$invite".to_owned()),
            room_id: Some(ROOM.to_owned()),
            event_type: Some("m.room.member".to_owned()),
            sender: Some(BOB.to_owned()),
            membership: Some("invite".to_owned()),
            user_is_target: true,
            pushkeys: vec![pushkey],
            ..GatewayNotification::default()
        })
        .await;
    assert_eq!(fixture.service.flush_due().await.delivered, 1);
}

#[tokio::test]
async fn 设档要在房间里_读不到推送规则时按默认推() {
    let fixture = Fixture::new();
    fixture.register(ANN, 1).await;
    for (user, room) in [
        ("@carol:agentroom.chat", ROOM),
        (ANN, "!elsewhere:agentroom.chat"),
    ] {
        assert_eq!(
            fixture
                .service
                .set_room_level(request(user, room), PushRoomLevel::All)
                .await
                .map_err(|failure| failure.kind),
            Err(PushFailureKind::RoomUnknown),
            "{user} {room}"
        );
    }

    set(&fixture, ROOM, PushRoomLevel::Off).await;
    fixture.matrix.rules_unavailable(true);
    assert_eq!(
        fixture
            .service
            .room_level(request(ANN, ROOM))
            .await
            .map_err(|failure| failure.kind),
        Err(PushFailureKind::Dependency)
    );
    assert_eq!(
        fixture
            .service
            .set_room_level(request(ANN, ROOM), PushRoomLevel::All)
            .await
            .map_err(|failure| failure.kind),
        Err(PushFailureKind::Dependency)
    );
    let reads = fixture.matrix.rule_reads();
    assert_eq!(mention_ann(&fixture, "$1").await, (1, 0), "读不到按默认推");
    assert_eq!(mention_ann(&fixture, "$2").await, (1, 0));
    assert_eq!(
        fixture.matrix.rule_reads(),
        reads + 2,
        "读不到的那一份不留着，下一条再读"
    );

    let disabled = Fixture::with_settings(PushSettings::disabled());
    assert_eq!(
        disabled
            .service
            .room_level(request(ANN, ROOM))
            .await
            .map_err(|failure| failure.kind),
        Err(PushFailureKind::Unavailable)
    );
}
