//! 每个主体（或者别的什么，比如“某个 Agent 在某间房里”）一小时里最多做几次。只记在进程里：控制面只有
//! 一个实例，重启后从头计也无妨。

use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Mutex, PoisonError},
};

use agent_room_domain::{ids::PrincipalId, time::UtcMillis};

const HOUR_MILLIS: i64 = 3_600_000;

pub(crate) struct HourlyLimit<K = PrincipalId> {
    limit: usize,
    taken: Mutex<HashMap<K, Vec<UtcMillis>>>,
}

/// 这一小时用完了：`retry_at` 之后再来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HourlyLimitReached {
    pub(crate) retry_at: UtcMillis,
}

impl<K: Eq + Hash> HourlyLimit<K> {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            taken: Mutex::new(HashMap::new()),
        }
    }

    /// 记一次；最近一小时已经有 `limit` 次时不记，告诉什么时候能再来。
    pub(crate) fn take(&self, key: K, now: UtcMillis) -> Result<(), HourlyLimitReached> {
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        let recent = taken.entry(key).or_default();
        recent.retain(|at| now.value().saturating_sub(at.value()) < HOUR_MILLIS);
        if recent.len() >= self.limit {
            let oldest = recent
                .iter()
                .map(|at| at.value())
                .min()
                .unwrap_or(now.value());
            let retry_at = UtcMillis::new(oldest.saturating_add(HOUR_MILLIS)).unwrap_or(now);
            return Err(HourlyLimitReached { retry_at });
        }
        recent.push(now);
        Ok(())
    }
}
