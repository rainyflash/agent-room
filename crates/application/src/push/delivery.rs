//! 到点的推出去：先看免打扰、暂停提醒、房间的档、读到的位置，再封存“谁、在哪”，带上正文，交给 APNs。

use agent_room_domain::push::PushKind;
use futures_util::{StreamExt as _, future, stream};

use super::{
    PersonalWorkspace, PushRound, PushService,
    levels::RoomPushRules,
    payload::{PushContext, apns_payload, text_plaintext},
    state::{Delivery, DeliveryText},
};
use crate::ports::{ApnsOutcome, ApnsRequest, ApnsUrgency, SealedPushPreview};

/// 个人工作区和推送规则读一次用多久：读到的位置会变，不能留太久。改房间的档时马上作废
/// （[`PushService::forget_preferences`]），所以切了马上生效。
const PREFERENCES_TTL_MS: i64 = 15_000;
const MAX_CACHED_PREFERENCES: usize = 5_000;
/// 推之前要看的一个人的设置：个人工作区（读到的位置、免打扰、暂停提醒）和每间房的档。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Preferences {
    pub workspace: PersonalWorkspace,
    pub rules: RoomPushRules,
}

/// 一轮里同时发几条。
const CONCURRENT_DELIVERIES: usize = 8;

enum Outcome {
    Delivered,
    Skipped,
    Failed,
    Unregistered,
}

impl PushService {
    pub(super) async fn flush_internal(&self) -> PushRound {
        let now = self.now();
        let due = self.state().take_due(now);
        let mut round = PushRound::default();
        if due.is_empty() {
            return round;
        }
        let outcomes: Vec<Outcome> = stream::iter(due)
            .map(|delivery| self.deliver(delivery, now))
            .buffer_unordered(CONCURRENT_DELIVERIES)
            .collect()
            .await;
        for outcome in outcomes {
            match outcome {
                Outcome::Delivered => round.delivered += 1,
                Outcome::Skipped => round.skipped += 1,
                Outcome::Failed => round.failed += 1,
                Outcome::Unregistered => round.unregistered += 1,
            }
        }
        round
    }

    async fn deliver(&self, delivery: Delivery, now: i64) -> Outcome {
        let preferences = self.preferences(&delivery.device.matrix_user_id, now).await;
        if should_skip(&preferences, &delivery, now) {
            if delivery.kind == PushKind::Activity {
                self.state()
                    .forget_activity(delivery.device.id, &delivery.room.matrix_room_id);
            }
            return Outcome::Skipped;
        }
        let Some((context, text)) = self.seal(&delivery) else {
            return Outcome::Failed;
        };
        let tag = self
            .sealer
            .room_tag(&delivery.device.pushkey, &delivery.room.matrix_room_id);
        let alerts = delivery.kind.alerts();
        let request = ApnsRequest {
            token: delivery.device.token.clone(),
            environment: delivery.device.environment,
            urgency: if alerts {
                ApnsUrgency::Alert
            } else {
                ApnsUrgency::Passive
            },
            collapse_id: (!alerts && !tag.is_empty()).then(|| tag.clone()),
            payload: apns_payload(
                delivery.kind,
                delivery.device.locale.language(),
                &tag,
                &context,
                text.as_ref(),
            ),
        };
        match self.apns.send(&request).await {
            ApnsOutcome::Delivered => Outcome::Delivered,
            ApnsOutcome::Unregistered => {
                self.unregister(&delivery).await;
                Outcome::Unregistered
            }
            ApnsOutcome::Rejected | ApnsOutcome::Unavailable => Outcome::Failed,
        }
    }

    /// 封存“谁、在哪”，再按情况封存正文（服务器读得到的那种）。
    fn seal(&self, delivery: &Delivery) -> Option<(SealedPushPreview, Option<SealedPushPreview>)> {
        let key = &delivery.device.preview_key;
        let context = PushContext {
            kind: delivery.kind,
            event_id: delivery.event_id.as_deref(),
            sender: delivery.sender_name.as_deref(),
            room: &delivery.room,
            count: delivery.count,
        };
        let sealed_context = self.sealer.seal(&context.plaintext(), key).ok()?;
        let text = match &delivery.text {
            DeliveryText::None => None,
            DeliveryText::Sealed(sealed) => Some(sealed.clone()),
            DeliveryText::Plain(text) => delivery
                .event_id
                .as_deref()
                .and_then(|event_id| self.sealer.seal(&text_plaintext(event_id, text), key).ok()),
        };
        Some((sealed_context, text))
    }

    /// APNs 说令牌没了：删这台设备和它在 Synapse 上的 pusher。
    async fn unregister(&self, delivery: &Delivery) {
        let device = &delivery.device;
        if self
            .devices
            .remove_push_device_by_id(device.id)
            .await
            .is_ok()
        {
            let _ = self
                .matrix
                .remove_pusher(
                    &device.matrix_user_id,
                    &self.settings.pusher_app_id(device.environment),
                    &device.pushkey,
                )
                .await;
        }
    }

    /// 读个人工作区和推送规则，留 15 秒。哪一样读不到就当那一样什么都没写过（工作区：宁可多推一条；
    /// 规则：按房间的默认），这一次不留。
    async fn preferences(&self, user: &str, now: i64) -> Preferences {
        if let Some((preferences, at)) = self.cached_preferences().get(user)
            && now - at < PREFERENCES_TTL_MS
        {
            return preferences.clone();
        }
        let (document, ruleset) = future::join(
            self.matrix.personal_workspace(user),
            self.matrix.push_rules(user),
        )
        .await;
        let complete = document.is_ok() && ruleset.is_ok();
        let preferences = Preferences {
            workspace: document.map_or_else(
                |_| PersonalWorkspace::empty(),
                |document| PersonalWorkspace::parse(document.as_ref()),
            ),
            rules: ruleset.map_or_else(
                |_| RoomPushRules::empty(),
                |ruleset| RoomPushRules::parse(ruleset.as_ref()),
            ),
        };
        if complete {
            let mut cache = self.cached_preferences();
            if cache.len() >= MAX_CACHED_PREFERENCES {
                cache.retain(|_, (_, at)| now - *at < PREFERENCES_TTL_MS);
            }
            cache.insert(user.to_owned(), (preferences.clone(), now));
        }
        preferences
    }

    /// 这个人刚改了设置：下一次推之前重新读。
    pub(super) fn forget_preferences(&self, user: &str) {
        self.cached_preferences().remove(user);
    }

    fn cached_preferences(
        &self,
    ) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, (Preferences, i64)>> {
        self.preferences
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// 暂停提醒、开了免打扰、房间的档不推这一种、已经在别的设备上读到了，都不推。邀请不看档和读到的位置
/// （房间里还没有他）。
fn should_skip(preferences: &Preferences, delivery: &Delivery, now: i64) -> bool {
    let workspace = &preferences.workspace;
    let room = &delivery.room;
    if workspace.paused_at(now) || workspace.muted.contains(&room.matrix_room_id) {
        return true;
    }
    let level = preferences.rules.level(&room.matrix_room_id, &room.kind);
    if !level.allows(delivery.kind, delivery.explicit) {
        return true;
    }
    delivery.kind != PushKind::Invite
        && workspace.has_read(
            &delivery.room.matrix_room_id,
            delivery.event_id.as_deref(),
            delivery.event_at,
        )
}
