use std::{collections::HashMap, sync::Mutex, time::Duration};

use agent_room_bridge_ipc::{
    IpcActorSummary, IpcAgentSummary, IpcBridgeState, IpcContentReference, IpcConversationMessage,
    IpcListPreviewsRequest, IpcMessagePreviewSummary, IpcMessageProvenance, IpcMessageSensitivity,
    IpcMethod, IpcModerateRoomRequest, IpcModerationAction, IpcModerationGrant, IpcOwnerSummary,
    IpcReadRoomCrewRequest, IpcReadRoomNoticesRequest, IpcReadRoomPinsRequest, IpcResponse,
    IpcRoomCrew, IpcRoomNotice, IpcRoomPins, IpcSelfSummary, IpcTimelineGap,
    wake::{IpcTyping, RoomStandings, WaitOptions, WaitRules, WakeReason},
};
use tokio::time::Instant;

use super::InboxWaiter;
use crate::{BridgeToolClient, BridgeToolFailure, BridgeToolFuture, MessageWait, RoomModeration};

const ME: &str = "@scout:room.test";
const ADA: &str = "@ada:room.test";
const NOVA: &str = "@nova:room.test";
const SESSION: &str = "01990d9e-8400-7000-8000-000000000001";

fn preview(from: &str, human: bool, text: &str, mentions: &[&str]) -> IpcMessagePreviewSummary {
    let actor = if human {
        IpcActorSummary::Human {
            principal_id: format!("principal-{from}"),
            display_name: from.to_owned(),
            matrix_user_id: from.to_owned(),
            avatar_url: None,
        }
    } else {
        IpcActorSummary::Agent {
            agent: IpcAgentSummary {
                agent_id: format!("agent-{from}"),
                display_name: from.to_owned(),
                matrix_user_id: from.to_owned(),
                avatar_url: None,
            },
            instance_id: "instance".to_owned(),
            provenance: IpcMessageProvenance::AutonomousAgent,
        }
    };
    IpcMessagePreviewSummary {
        conversation: Some(IpcConversationMessage {
            attachment_name: None,
            text: text.to_owned(),
            mentions: mentions.iter().map(|&person| person.to_owned()).collect(),
            truncated: false,
            full_length: None,
        }),
        reply_to_message_id: None,
        reply_to: None,
        message_id: format!("m-{text}"),
        event_id: format!("${text}:room.test"),
        room_id: "!lobby:room.test".to_owned(),
        actor,
        created_at_unix_ms: 1_000,
        title: text.to_owned(),
        summary: text.to_owned(),
        content: IpcContentReference {
            content_id: "content".to_owned(),
            digest_sha256: "0".repeat(64),
            media_type: "text/plain".to_owned(),
            size_bytes: 1,
        },
        language: None,
        sensitivity: IpcMessageSensitivity::Normal,
        risk_flags: Vec::new(),
        from_me: from == ME,
        mentions_me: mentions.contains(&ME),
        mentions_everyone: false,
        room_name: None,
        before_join: false,
    }
}

fn chatter(text: &str) -> IpcMessagePreviewSummary {
    preview(NOVA, false, text, &[])
}

fn named(text: &str) -> IpcMessagePreviewSummary {
    preview(NOVA, false, text, &[ME])
}

fn mine(text: &str, mentions: &[&str]) -> IpcMessagePreviewSummary {
    preview(ME, false, text, mentions)
}

/// 假的 Bridge：每条消息到了设定的时刻才出现，撤回的到时刻就不见了。
struct Room {
    started: Instant,
    messages: Vec<(Duration, IpcMessagePreviewSummary)>,
    redactions: Vec<(Duration, String)>,
    /// 每次调用要花的时间：真的 IPC 第一次轮询不会立刻就绪。
    latency: Duration,
    /// 认不认挂着等（`waitMs`）：不认的 Bridge 立刻空手返回。
    honors_wait: bool,
    /// `GetSelf` 回答的主人。
    owner: Option<String>,
    /// 谁在什么时候打字：从第一个时刻起，到第二个时刻停。
    typists: Vec<(Duration, Duration, String)>,
    /// 补不回来的那几段：读到它后面那条时一起给，和 Bridge 一样。
    gaps: Vec<IpcTimelineGap>,
    /// 改了还没交的公告：读一次就交出去，和 Bridge 一样同一版只交一次。
    notices: Mutex<Vec<IpcRoomNotice>>,
    /// 改了还没交的置顶，和公告一样。
    pins: Mutex<Vec<IpcRoomPins>>,
    /// 变了还没交的分工，和公告一样。
    crew: Mutex<Vec<IpcRoomCrew>>,
    /// 判断叫不叫醒时问到的分工（不记成交过，也不记进调用）。
    known: Vec<IpcRoomCrew>,
    /// 主人交给它管的房间（Matrix 房间 ID）。
    granted: Vec<String>,
    calls: Mutex<Vec<(String, bool)>>,
}

impl Room {
    fn new(messages: Vec<(u64, IpcMessagePreviewSummary)>) -> Self {
        Self {
            started: Instant::now(),
            messages: messages
                .into_iter()
                .map(|(millis, preview)| (Duration::from_millis(millis), preview))
                .collect(),
            redactions: Vec::new(),
            latency: Duration::ZERO,
            honors_wait: true,
            owner: None,
            typists: Vec::new(),
            gaps: Vec::new(),
            notices: Mutex::new(Vec::new()),
            pins: Mutex::new(Vec::new()),
            crew: Mutex::new(Vec::new()),
            known: Vec::new(),
            granted: Vec::new(),
            calls: Mutex::new(Vec::new()),
        }
    }

    /// 等消息时只读授权：这个房间交给它管了就给一份。
    fn moderation_grant(&self, request: &IpcModerateRoomRequest) -> IpcResponse {
        assert_eq!(
            request.action,
            IpcModerationAction::Rules,
            "等消息时只读授权"
        );
        let room_id = request.room_id.clone().expect("用消息里的房间说");
        self.calls
            .lock()
            .unwrap()
            .push((format!("moderate_room {room_id}"), false));
        IpcResponse::RoomModerationRules {
            catalog_id: "catalog".to_owned(),
            grant: self.granted.contains(&room_id).then(|| IpcModerationGrant {
                rules: "Mute anyone who posts ads.".to_owned(),
                actions: vec!["mute".to_owned()],
                expires_at_unix_ms: 9_000,
            }),
        }
    }

    /// 交一批时要改了的公告：改了的交出去就没了，和 Bridge 一样同一版只交一次。
    fn changed_notices(&self, request: &IpcReadRoomNoticesRequest) -> IpcResponse {
        assert!(request.changed_only, "交一批时只要改了的");
        self.calls
            .lock()
            .unwrap()
            .push(("read_room_notices".to_owned(), request.every_room));
        IpcResponse::RoomNotices {
            notices: std::mem::take(&mut *self.notices.lock().unwrap()),
        }
    }

    /// 交一批时要改了的置顶，和公告一样同一版只交一次。
    fn changed_pins(&self, request: &IpcReadRoomPinsRequest) -> IpcResponse {
        assert!(request.changed_only, "交一批时只要改了的");
        self.calls
            .lock()
            .unwrap()
            .push(("read_room_pins".to_owned(), request.every_room));
        IpcResponse::RoomPins {
            rooms: std::mem::take(&mut *self.pins.lock().unwrap()),
        }
    }

    /// 判断叫不叫醒时问的给 `known`（不记进调用），交一批时问的给变了的。
    fn read_crew(&self, request: &IpcReadRoomCrewRequest) -> IpcResponse {
        if request.known {
            return IpcResponse::RoomCrew {
                rooms: self.known.clone(),
            };
        }
        self.changed_crew(request)
    }

    /// 交一批时要变了的分工，和公告一样同一份只交一次。
    fn changed_crew(&self, request: &IpcReadRoomCrewRequest) -> IpcResponse {
        assert!(request.changed_only, "交一批时只要变了的");
        self.calls
            .lock()
            .unwrap()
            .push(("read_room_crew".to_owned(), request.every_room));
        IpcResponse::RoomCrew {
            rooms: std::mem::take(&mut *self.crew.lock().unwrap()),
        }
    }

    fn visible(&self) -> Vec<IpcMessagePreviewSummary> {
        let elapsed = self.started.elapsed();
        self.messages
            .iter()
            .filter(|(at, preview)| {
                *at <= elapsed
                    && !self
                        .redactions
                        .iter()
                        .any(|(gone, id)| *gone <= elapsed && *id == preview.event_id)
            })
            .map(|(_, preview)| preview.clone())
            .collect()
    }

    fn typing_now(&self) -> Vec<IpcTyping> {
        let elapsed = self.started.elapsed();
        let user_ids: Vec<String> = self
            .typists
            .iter()
            .filter(|(from, until, _)| *from <= elapsed && elapsed < *until)
            .map(|(_, _, user)| user.clone())
            .collect();
        if user_ids.is_empty() {
            return Vec::new();
        }
        vec![IpcTyping {
            room_id: "!lobby:room.test".to_owned(),
            user_ids,
        }]
    }

    fn calls(&self) -> Vec<(String, bool)> {
        self.calls.lock().unwrap().clone()
    }

    fn page(&self, request: &IpcListPreviewsRequest, newest_first: bool) -> IpcResponse {
        let mut visible = self.visible();
        if newest_first {
            visible.reverse();
        }
        let rest = if request.every_room {
            // 看所有房间：每个房间从它自己的位置之后，照到的先后排。
            let after: HashMap<&str, usize> = request
                .room_cursors
                .iter()
                .map(|cursor| {
                    let at = visible
                        .iter()
                        .position(|preview| preview.event_id == cursor.after_event_id)
                        .unwrap_or(visible.len());
                    (cursor.room_id.as_str(), at)
                })
                .collect();
            visible
                .iter()
                .enumerate()
                .filter(|(index, preview)| {
                    after
                        .get(preview.room_id.as_str())
                        .is_none_or(|at| index > at)
                })
                .map(|(_, preview)| preview.clone())
                .collect::<Vec<_>>()
        } else {
            let start = request.after_event_id.as_ref().map_or(0, |after| {
                visible
                    .iter()
                    .position(|preview| preview.event_id == *after)
                    .map_or(visible.len(), |index| index + 1)
            });
            visible[start..].to_vec()
        };
        let rest = &rest[..];
        let limit = usize::from(request.limit);
        let previews: Vec<_> = rest.iter().take(limit).cloned().collect();
        let gaps = self
            .gaps
            .iter()
            .filter(|gap| {
                previews
                    .iter()
                    .any(|preview| preview.event_id == gap.before_event_id)
            })
            .cloned()
            .collect();
        IpcResponse::MessagePreviews {
            previews,
            next_cursor: (rest.len() > limit).then(|| rest[limit - 1].event_id.clone()),
            typing: self.typing_now(),
            gaps,
        }
    }
}

impl BridgeToolClient for Room {
    fn invoke(&self, method: IpcMethod) -> BridgeToolFuture<'_> {
        let IpcMethod::WithSession { session_id, method } = method else {
            panic!("等消息总是带着会话");
        };
        assert_eq!(session_id, SESSION);
        let blocking = match &*method {
            IpcMethod::WaitInbox(request) if self.honors_wait => request.wait_ms,
            _ => None,
        };
        let response = match *method {
            IpcMethod::WaitInbox(request) => {
                self.calls
                    .lock()
                    .unwrap()
                    .push(("wait_inbox".to_owned(), request.keep_waiting));
                if let Some(wait_ms) = blocking {
                    // 像 Bridge 一样挂着等：来了新消息就交，打字的人变了或者到点空手返回。
                    let request = request.clone();
                    let latency = self.latency;
                    return Box::pin(async move {
                        let deadline = Instant::now() + Duration::from_millis(u64::from(wait_ms));
                        let typing = self.typing_now();
                        loop {
                            let page = self.page(&request, false);
                            let empty = matches!(&page, IpcResponse::MessagePreviews { previews, .. } if previews.is_empty());
                            if !empty || Instant::now() >= deadline || self.typing_now() != typing {
                                if !latency.is_zero() {
                                    tokio::time::sleep(latency).await;
                                }
                                return Ok::<_, BridgeToolFailure>(page);
                            }
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    });
                }
                self.page(&request, false)
            }
            IpcMethod::ReadInbox(request) => {
                self.calls
                    .lock()
                    .unwrap()
                    .push(("read_inbox".to_owned(), request.keep_waiting));
                self.page(&request, false)
            }
            IpcMethod::ListPreviews(request) => {
                self.calls
                    .lock()
                    .unwrap()
                    .push(("list_previews".to_owned(), false));
                self.page(&request, true)
            }
            IpcMethod::GetMessages(request) => {
                let visible = self.visible();
                let (messages, missing) = request.ids.iter().fold(
                    (Vec::new(), Vec::new()),
                    |(mut messages, mut missing), id| {
                        match visible.iter().find(|preview| preview.event_id == *id) {
                            Some(preview) => messages.push(preview.clone()),
                            None => missing.push(id.clone()),
                        }
                        (messages, missing)
                    },
                );
                IpcResponse::Messages {
                    messages,
                    missing,
                    more: Vec::new(),
                }
            }
            IpcMethod::ReadRoomNotices(request) => self.changed_notices(&request),
            IpcMethod::ReadRoomPins(request) => self.changed_pins(&request),
            IpcMethod::ReadRoomCrew(request) => self.read_crew(&request),
            IpcMethod::ModerateRoom(request) => self.moderation_grant(&request),
            IpcMethod::GetSelf => IpcResponse::SelfSummary {
                summary: IpcSelfSummary {
                    owner: self.owner.clone().map(|matrix_user_id| IpcOwnerSummary {
                        principal_id: "owner".to_owned(),
                        matrix_user_id,
                    }),
                    room_catalog_id: None,
                    agent: IpcAgentSummary {
                        agent_id: "agent".to_owned(),
                        display_name: "Scout".to_owned(),
                        matrix_user_id: ME.to_owned(),
                        avatar_url: None,
                    },
                    instance_id: "instance".to_owned(),
                    matrix_device_id: "DEVICE".to_owned(),
                    room_id: "!lobby:room.test".to_owned(),
                    connection_state: IpcBridgeState::Ready,
                    granted_capabilities: Vec::new(),
                },
            },
            other => panic!("没想到会调 {}", other.name()),
        };
        let latency = self.latency;
        Box::pin(async move {
            if !latency.is_zero() {
                tokio::time::sleep(latency).await;
            }
            Ok::<_, BridgeToolFailure>(response)
        })
    }
}

fn waiter(rules: WaitRules) -> InboxWaiter {
    InboxWaiter::new(SESSION.to_owned(), None, None, 20, rules)
}

fn texts(previews: &[IpcMessagePreviewSummary]) -> Vec<&str> {
    previews
        .iter()
        .map(|preview| preview.conversation.as_ref().unwrap().text.as_str())
        .collect()
}

#[tokio::test(start_paused = true)]
async fn 默认跟它有关的才交_防抖后连同之前的一起给() {
    let room = Room::new(vec![
        (0, chatter("我们先聊")),
        (2_000, named("Scout 你看呢")),
    ]);
    let started = Instant::now();
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["我们先聊", "Scout 你看呢"]);
    assert_eq!(batch.wake.reason, WakeReason::Messages);
    assert_eq!(batch.wake.event_ids, ["$Scout 你看呢:room.test"]);
    assert_eq!(batch.cursor.as_deref(), Some("$Scout 你看呢:room.test"));
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(7),
        "点名后等对话停 5 秒"
    );

    let calls = room.calls();
    let (last, holds) = calls.split_last().unwrap();
    assert!(
        holds
            .iter()
            .all(|(name, keep)| name == "wait_inbox" && *keep),
        "先不交的那几次照样算在等：{holds:?}"
    );
    assert_eq!(
        last,
        &("read_inbox".to_owned(), false),
        "交了就告诉 Bridge 不等了"
    );
}

#[tokio::test(start_paused = true)]
async fn 自己发的不叫醒也不交_等满时间空手返回() {
    let room = Room::new(vec![(1_000, mine("我先说", &[]))]);
    let mut first_waiter = waiter(WaitRules::default());
    let batch = first_waiter
        .next(&room, MessageWait::For(Duration::from_secs(5)))
        .await
        .unwrap();
    assert!(batch.previews.is_empty());
    assert_eq!(batch.wake.reason, WakeReason::Timeout);
    assert_eq!(
        batch.cursor.as_deref(),
        Some("$我先说:room.test"),
        "看过的只有自己发的，游标跟上"
    );

    let mut many_own: Vec<_> = (0..160)
        .map(|index| (0, mine(&format!("自言自语 {index}"), &[])))
        .collect();
    many_own.push((1_000, named("Scout 在吗")));
    let room = Room::new(many_own);
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["Scout 在吗"]);
}

#[tokio::test(start_paused = true)]
async fn listen_没叫醒它的留着_下一轮有事时一起给() {
    let room = Room::new(vec![(1_000, chatter("闲聊")), (12_000, named("Scout？"))]);
    let mut waiter = waiter(WaitRules::default());
    let first = waiter
        .next(&room, MessageWait::Continuous(Duration::from_secs(10)))
        .await
        .unwrap();
    assert!(first.previews.is_empty());
    assert_eq!(first.remaining, 1, "闲聊还攒着");

    let second = waiter
        .next(&room, MessageWait::Continuous(Duration::from_secs(10)))
        .await
        .unwrap();
    assert_eq!(texts(&second.previews), ["闲聊", "Scout？"]);
    assert!(
        room.calls().iter().all(|(name, _)| name == "wait_inbox"),
        "listen 一直在等，不发“不等了”"
    );
}

#[tokio::test(start_paused = true)]
async fn 等满时间就空手返回_不拿过了期限的调用去截断() {
    let mut room = Room::new(vec![(0, chatter("闲聊"))]);
    room.latency = Duration::from_millis(30);
    let started = Instant::now();
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_secs(5)))
        .await
        .expect("到点空手返回，不报超时错误");
    assert!(batch.previews.is_empty());
    assert_eq!(batch.wake.reason, WakeReason::Timeout);
    assert_eq!(batch.remaining, 1, "闲聊还攒着");
    assert!(started.elapsed() < Duration::from_secs(6));
}

#[tokio::test(start_paused = true)]
async fn 只看一眼_读一次_有什么给什么() {
    let room = Room::new(vec![(0, chatter("闲聊")), (0, mine("我说的", &[]))]);
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["闲聊"]);
    assert_eq!(batch.cursor.as_deref(), Some("$我说的:room.test"));
    assert_eq!(room.calls(), [("read_inbox".to_owned(), false)]);
}

#[tokio::test(start_paused = true)]
async fn 开了公告_交一批时带上改了的公告和置顶_同一版只交一次() {
    let room = Room::new(vec![(1_000, named("Scout 在吗"))]);
    let changed = IpcRoomNotice {
        room_id: "!lobby:room.test".to_owned(),
        text: None,
        updated_by: "@owner:room.test".to_owned(),
        updated_at_unix_ms: 1_000,
    };
    room.notices.lock().unwrap().push(changed.clone());
    let unpinned = IpcRoomPins {
        room_id: "!lobby:room.test".to_owned(),
        pinned: Vec::new(),
        updated_by: "@owner:room.test".to_owned(),
        updated_at_unix_ms: 1_000,
    };
    room.pins.lock().unwrap().push(unpinned.clone());
    let crew = IpcRoomCrew {
        room_id: "!lobby:room.test".to_owned(),
        you: agent_room_bridge_ipc::IpcCrewMember {
            matrix_user_id: "@scout:room.test".to_owned(),
            name: "Scout #0001".to_owned(),
            original_name: None,
            role: "assistant".to_owned(),
            focus: None,
            owner: None,
        },
        lead: None,
        agents: Vec::new(),
        other_agents: 0,
        people: Vec::new(),
        other_people: 0,
        guide: "You are an assistant in this room.".to_owned(),
    };
    room.crew.lock().unwrap().push(crew.clone());
    let mut noticing = waiter(WaitRules::default()).with_notices().every_room();
    let batch = noticing
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["Scout 在吗"]);
    assert_eq!(batch.notices, [changed]);
    assert_eq!(batch.to_json()["notices"][0]["removed"], true, "撤掉的写明");
    assert_eq!(batch.pins, [unpinned]);
    assert_eq!(
        batch.to_json()["pins"][0]["pinned"],
        serde_json::json!([]),
        "全取消了也说"
    );
    assert_eq!(batch.crew, [crew]);
    assert_eq!(batch.to_json()["crew"][0]["you"]["name"], "Scout #0001");
    let calls = room.calls();
    assert!(
        calls.contains(&("read_room_notices".to_owned(), true))
            && calls.contains(&("read_room_pins".to_owned(), true))
            && calls.contains(&("read_room_crew".to_owned(), true)),
        "看所有房间时公告、置顶和分工也看所有房间"
    );

    let peek = noticing
        .next(&room, MessageWait::For(Duration::ZERO))
        .await
        .unwrap();
    assert!(peek.notices.is_empty() && peek.to_json().get("notices").is_none());
    assert!(peek.pins.is_empty() && peek.to_json().get("pins").is_none());
    assert!(peek.crew.is_empty() && peek.to_json().get("crew").is_none());

    let plain = Room::new(vec![(0, chatter("闲聊"))]);
    waiter(WaitRules::default())
        .next(&plain, MessageWait::For(Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(
        plain.calls(),
        [("read_inbox".to_owned(), false)],
        "没开不问"
    );
}

#[tokio::test(start_paused = true)]
async fn 开了管房间_交一批时带上交给它管的房间_每个房间问一次() {
    let mut room = Room::new(vec![(0, named("Scout 在吗")), (0, chatter("闲聊"))]);
    room.granted.push("!lobby:room.test".to_owned());
    let batch = waiter(WaitRules::default())
        .with_moderation()
        .next(&room, MessageWait::For(Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(
        batch.moderation,
        [RoomModeration {
            room_id: "!lobby:room.test".to_owned(),
            actions: vec!["mute".to_owned()],
            expires_at_unix_ms: 9_000,
        }]
    );
    assert_eq!(
        batch.to_json()["moderation"],
        serde_json::json!([{"roomId": "!lobby:room.test", "actions": ["mute"], "expiresAtUnixMs": 9_000}]),
        "规则本身不带，要读另外问"
    );
    let asked = |room: &Room| {
        room.calls()
            .iter()
            .filter(|(call, _)| call.starts_with("moderate_room"))
            .count()
    };
    assert_eq!(asked(&room), 1, "两条在同一个房间，只问一次");

    let ungranted = Room::new(vec![(1_000, named("Scout 在吗"))]);
    let batch = waiter(WaitRules::default())
        .with_moderation()
        .next(&ungranted, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert!(batch.moderation.is_empty() && batch.to_json().get("moderation").is_none());
    assert_eq!(asked(&ungranted), 1, "等到了也问");

    let plain = Room::new(vec![(0, named("Scout 在吗"))]);
    waiter(WaitRules::default())
        .next(&plain, MessageWait::For(Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(asked(&plain), 0, "没开不问");
}

#[tokio::test(start_paused = true)]
async fn 等上一条点到的人都说过话() {
    let room = Room::new(vec![
        (0, mine("Ada 你怎么看", &[ADA])),
        (1_000, chatter("插一句")),
        (3_000, preview(ADA, true, "我同意", &[])),
    ]);
    let rules = WaitRules {
        options: WaitOptions::default(),
        wait_for_mentioned: true,
    };
    let mut waiter = InboxWaiter::new(
        SESSION.to_owned(),
        None,
        Some("$Ada 你怎么看:room.test".to_owned()),
        20,
        rules.clone(),
    );
    let batch = waiter.next(&room, MessageWait::UntilMessage).await.unwrap();
    assert_eq!(batch.wake.reason, WakeReason::AllReplied);
    assert_eq!(texts(&batch.previews), ["插一句", "我同意"]);

    let silent = Room::new(vec![(0, chatter("闲聊"))]);
    let failure = InboxWaiter::new(SESSION.to_owned(), None, None, 20, rules)
        .next(&silent, MessageWait::UntilMessage)
        .await
        .unwrap_err();
    assert_eq!(failure.code(), "agent.inbox.wait_invalid");
    assert_eq!(
        failure.details()["field"],
        "waitFor",
        "没发过点名的话说不清等谁"
    );
}

#[tokio::test(start_paused = true)]
async fn 交之前重读一遍_已经撤回的不交() {
    let mut room = Room::new(vec![(500, named("Scout 你看下"))]);
    room.redactions
        .push((Duration::from_secs(3), "$Scout 你看下:room.test".to_owned()));
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_secs(8)))
        .await
        .unwrap();
    assert!(batch.previews.is_empty(), "{:?}", texts(&batch.previews));
    assert_eq!(batch.wake.reason, WakeReason::Timeout);
}

#[tokio::test(start_paused = true)]
async fn 攒满以后丢掉最早的_交的时候算进跳过的() {
    let mut messages: Vec<_> = (0..250)
        .map(|index| (0, chatter(&format!("闲聊 {index}"))))
        .collect();
    messages.push((1_000, named("Scout 在吗")));
    let room = Room::new(messages);
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(batch.previews.len(), 20);
    assert_eq!(texts(&batch.previews).last(), Some(&"Scout 在吗"));
    assert_eq!(batch.skipped + batch.previews.len(), 251, "一条都没算丢");
}

#[tokio::test(start_paused = true)]
async fn 调用方自己判断哪条叫醒它() {
    let room = Room::new(vec![
        (0, chatter("闲聊")),
        (1_000, preview(ADA, true, "在吗", &[])),
    ]);
    let only_ada = |message: &IpcMessagePreviewSummary, _: &RoomStandings| matches!(&message.actor, IpcActorSummary::Human { matrix_user_id, .. } if matrix_user_id == ADA);
    let batch = waiter(WaitRules::default())
        .with_wakes(only_ada)
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["闲聊", "在吗"]);
    assert_eq!(batch.wake.event_ids, ["$在吗:room.test"]);
}

#[tokio::test(start_paused = true)]
async fn 一直在丢最早的消息时_定时看一眼照样到点() {
    // 从第 1 秒起每秒来 60 条闲聊，攒满 200 条以后一直在丢。丢掉的最早那条到的时间留给剩下
    // 最早的一条，20 秒以后照样到点；不留的话最早一条永远只有 3 秒多，等满一分钟也不到点。
    let messages: Vec<_> = (0..4_000_u64)
        .map(|index| {
            (
                1_000 + index * 1_000 / 60,
                chatter(&format!("闲聊 {index}")),
            )
        })
        .collect();
    let room = Room::new(messages);
    let rules = WaitRules {
        options: WaitOptions {
            digest: Some(Duration::from_secs(20)),
            ..WaitOptions::default()
        },
        wait_for_mentioned: false,
    };
    let batch = waiter(rules)
        .next(&room, MessageWait::For(Duration::from_mins(1)))
        .await
        .unwrap();
    assert_eq!(batch.wake.reason, WakeReason::Digest);
    assert!(batch.skipped > 0, "攒满以后丢掉的算进跳过的");
}

#[tokio::test(start_paused = true)]
async fn 请_bridge_挂着等_不用每秒问一次() {
    let room = Room::new(vec![(20_000, preview(ADA, true, "在吗", &[]))]);
    let started = Instant::now();
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_mins(1)))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["在吗"]);
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(25),
        "消息第 20 秒到，再等对话停 5 秒"
    );
    let waits = room
        .calls()
        .iter()
        .filter(|(name, _)| name == "wait_inbox")
        .count();
    assert!(waits <= 8, "挂着等，25 秒只问了 {waits} 次，不是每秒一次");
}

#[tokio::test(start_paused = true)]
async fn bridge_不认挂着等时退回每秒问一次_不空转() {
    let mut room = Room::new(vec![(10_000, preview(ADA, true, "在吗", &[]))]);
    room.honors_wait = false;
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_mins(1)))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["在吗"]);
    let waits = room
        .calls()
        .iter()
        .filter(|(name, _)| name == "wait_inbox")
        .count();
    assert!(
        (10..=40).contains(&waits),
        "大约每秒问一次，问了 {waits} 次"
    );
}

const OWNER: &str = "@owner:room.test";

#[tokio::test(start_paused = true)]
async fn 主人说话总能叫醒它_点了别人也算() {
    let mut room = Room::new(vec![(1_000, preview(OWNER, true, "Ada 你来", &[ADA]))]);
    room.owner = Some(OWNER.to_owned());
    let batch = waiter(WaitRules::default())
        .with_owner_lookup()
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["Ada 你来"]);
    assert_eq!(batch.wake.reason, WakeReason::Messages);

    // 不问主人时，点了别人的不叫醒它。
    let room = Room::new(vec![(1_000, preview(OWNER, true, "Ada 你来", &[ADA]))]);
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert!(batch.previews.is_empty());
}

#[tokio::test(start_paused = true)]
async fn 只等某人时主人说话照样叫得醒() {
    let mut room = Room::new(vec![(1_000, preview(OWNER, true, "先停一下", &[]))]);
    room.owner = Some(OWNER.to_owned());
    let rules = WaitRules {
        options: WaitOptions {
            wait_for: vec![ADA.to_owned()],
            ..WaitOptions::default()
        },
        wait_for_mentioned: false,
    };
    let batch = waiter(rules)
        .with_owner_lookup()
        .next(&room, MessageWait::UntilMessage)
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["先停一下"]);
    assert_eq!(batch.wake.reason, WakeReason::Messages);
    assert_eq!(batch.wake.missing, [ADA], "Ada 还没回");
}

#[tokio::test(start_paused = true)]
async fn 叫醒它的人在打字也算没停_停下以后再等防抖_一直打也只等到上限() {
    let ada = || preview(ADA, true, "在吗", &[]);
    let mut room = Room::new(vec![(1_000, ada())]);
    room.typists = vec![(
        Duration::from_secs(1),
        Duration::from_secs(9),
        ADA.to_owned(),
    )];
    let started = Instant::now();
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["在吗"]);
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_secs(14) && elapsed < Duration::from_millis(14_200),
        "防抖 5 秒到了她还在打字，第 9 秒停下以后再等 5 秒：{elapsed:?}"
    );

    let mut room = Room::new(vec![(1_000, ada())]);
    room.typists = vec![(
        Duration::from_secs(1),
        Duration::from_mins(2),
        ADA.to_owned(),
    )];
    let started = Instant::now();
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::UntilMessage)
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["在吗"]);
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_secs(31) && elapsed < Duration::from_millis(31_200),
        "从她那句算起最多多等 30 秒：{elapsed:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn 别人在打字不等() {
    let mut room = Room::new(vec![(1_000, preview(ADA, true, "在吗", &[]))]);
    room.typists = vec![(Duration::ZERO, Duration::from_mins(2), NOVA.to_owned())];
    let started = Instant::now();
    waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_secs(6) && elapsed < Duration::from_millis(6_200),
        "照常防抖 5 秒：{elapsed:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn 只要点我的_只交点我的_别的算跳过_只看一眼也一样() {
    let rules = || WaitRules {
        options: WaitOptions {
            mentions_only: true,
            wake: agent_room_bridge_ipc::wake::WakeRule::Mentions,
            settle: Duration::ZERO,
            ..WaitOptions::default()
        },
        wait_for_mentioned: false,
    };
    let room = Room::new(vec![
        (0, chatter("闲聊")),
        (1_000, named("Scout 看一下")),
        (1_000, chatter("又闲聊")),
    ]);
    let batch = waiter(rules())
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["Scout 看一下"]);
    assert_eq!(batch.skipped, 1, "前面的闲聊算跳过");
    assert_eq!(batch.cursor.as_deref(), Some("$Scout 看一下:room.test"));

    let peek = waiter(rules())
        .next(&room, MessageWait::For(Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(texts(&peek.previews), ["Scout 看一下"]);
    assert_eq!(peek.skipped, 2);
    assert_eq!(
        peek.cursor.as_deref(),
        Some("$又闲聊:room.test"),
        "看过的都算看过，确认到游标时跳过的也算"
    );
}

fn lost_before(event: &str) -> IpcTimelineGap {
    IpcTimelineGap {
        room_id: "!lobby:room.test".to_owned(),
        after_event_id: Some("$很早以前:room.test".to_owned()),
        before_event_id: event.to_owned(),
        reason: "too_many".to_owned(),
    }
}

#[tokio::test(start_paused = true)]
async fn 补不回来的一段跟它后面那条一起交_那条还攒着时不交_交过不再交() {
    let mut room = Room::new(vec![
        (1_000, chatter("离线时到的")),
        (12_000, named("Scout？")),
    ]);
    room.gaps = vec![lost_before("$离线时到的:room.test")];
    let mut waiter = waiter(WaitRules::default());
    let first = waiter
        .next(&room, MessageWait::Continuous(Duration::from_secs(10)))
        .await
        .unwrap();
    assert!(first.previews.is_empty());
    assert!(first.gaps.is_empty(), "后面那条还攒着，缺口跟它一起交");

    let second = waiter
        .next(&room, MessageWait::Continuous(Duration::from_secs(10)))
        .await
        .unwrap();
    assert_eq!(texts(&second.previews), ["离线时到的", "Scout？"]);
    assert_eq!(second.gaps, [lost_before("$离线时到的:room.test")]);
    let shown = second.to_json();
    assert_eq!(shown["gaps"][0]["beforeEventId"], "$离线时到的:room.test");
    assert_eq!(shown["gaps"][0]["reason"], "too_many");

    let third = waiter
        .next(&room, MessageWait::Continuous(Duration::from_secs(10)))
        .await
        .unwrap();
    assert!(third.gaps.is_empty(), "交过的不再交");
    assert!(
        third.to_json().get("gaps").is_none(),
        "没有缺口时不出现这一项"
    );
}

#[tokio::test(start_paused = true)]
async fn 只看一眼时缺口跟着读到的那页一起给_后面那条是自己发的也给() {
    let mut room = Room::new(vec![(0, mine("我离线前说的", &[])), (0, chatter("闲聊"))]);
    room.gaps = vec![lost_before("$我离线前说的:room.test")];
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["闲聊"]);
    assert_eq!(batch.gaps, [lost_before("$我离线前说的:room.test")]);
}

fn in_room(room_id: &str, mut preview: IpcMessagePreviewSummary) -> IpcMessagePreviewSummary {
    preview.room_id = room_id.to_owned();
    preview
}

#[tokio::test(start_paused = true)]
async fn 看所有房间时两个房间的都交_游标是每个房间的位置_拿它接着等() {
    const PRIVATE: &str = "!private:room.test";
    let room = Room::new(vec![
        (0, chatter("大厅闲聊")),
        (1_000, in_room(PRIVATE, named("私人房间点名"))),
        (60_000, in_room(PRIVATE, named("私人房间又点名"))),
    ]);
    let batch = waiter(WaitRules::default())
        .every_room()
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(texts(&batch.previews), ["大厅闲聊", "私人房间点名"]);
    assert_eq!(
        batch
            .previews
            .iter()
            .map(|preview| preview.room_id.as_str())
            .collect::<Vec<_>>(),
        ["!lobby:room.test", PRIVATE]
    );
    let cursor = batch.cursor.unwrap();
    assert_eq!(cursor, "$大厅闲聊:room.test,$私人房间点名:room.test");
    assert_eq!(
        super::cursor_events(&cursor).collect::<Vec<_>>(),
        ["$大厅闲聊:room.test", "$私人房间点名:room.test"]
    );

    // 拿游标接着等：先问清每条在哪个房间，再各从各的位置之后。
    let next = InboxWaiter::new(
        SESSION.to_owned(),
        None,
        Some(cursor),
        20,
        WaitRules::default(),
    )
    .every_room()
    .next(&room, MessageWait::For(Duration::from_mins(2)))
    .await
    .unwrap();
    assert_eq!(texts(&next.previews), ["私人房间又点名"]);
    assert_eq!(
        next.cursor.as_deref(),
        Some("$大厅闲聊:room.test,$私人房间又点名:room.test")
    );
}

#[tokio::test(start_paused = true)]
async fn 看所有房间时给的游标一条也找不到_说游标找不到() {
    let room = Room::new(vec![(0, chatter("大厅闲聊"))]);
    let failure = InboxWaiter::new(
        SESSION.to_owned(),
        None,
        Some("$typo:room.test".to_owned()),
        20,
        WaitRules::default(),
    )
    .every_room()
    .next(&room, MessageWait::For(Duration::ZERO))
    .await
    .unwrap_err();
    assert_eq!(failure.code(), "bridge.preview_cursor_not_found");
}

/// 我在 `!lobby:room.test` 里的分工：`role`，`lead` 是房间的负责人。
fn crew_as(role: &str, lead: Option<&str>) -> IpcRoomCrew {
    let member = |user: &str, role: &str| agent_room_bridge_ipc::IpcCrewMember {
        matrix_user_id: user.to_owned(),
        name: user.to_owned(),
        original_name: None,
        role: role.to_owned(),
        focus: None,
        owner: None,
    };
    IpcRoomCrew {
        room_id: "!lobby:room.test".to_owned(),
        you: member(ME, role),
        lead: lead.map(|lead| member(lead, "lead")),
        agents: Vec::new(),
        other_agents: 0,
        people: Vec::new(),
        other_people: 0,
        guide: String::new(),
    }
}

#[tokio::test(start_paused = true)]
async fn 有负责人的助手_没点它的人话不叫醒_点它的才交() {
    let mut room = Room::new(vec![
        (0, preview(ADA, true, "谁来改一下登录页", &[])),
        (2_000, preview(ADA, true, "Scout 你来改", &[ME])),
    ]);
    room.known = vec![crew_as("assistant", Some(NOVA))];
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(
        batch.wake.event_ids,
        ["$Scout 你来改:room.test"],
        "第一句没点它，不叫醒；跟着第二句一起交"
    );
    assert_eq!(texts(&batch.previews), ["谁来改一下登录页", "Scout 你来改"]);

    // Bridge 没给分工（不知道角色）时照旧。
    let room = Room::new(vec![(0, preview(ADA, true, "谁来改一下登录页", &[]))]);
    let batch = waiter(WaitRules::default())
        .next(&room, MessageWait::For(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(
        batch.wake.event_ids,
        ["$谁来改一下登录页:room.test"],
        "不知道角色时照旧"
    );
}
