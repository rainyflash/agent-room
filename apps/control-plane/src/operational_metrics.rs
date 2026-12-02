use std::{error::Error, fmt, time::Duration};

use sqlx::{FromRow, PgPool};
use tokio::{sync::oneshot, task::JoinHandle, time::MissedTickBehavior};

use crate::{network_gateway::waiting, telemetry_metrics::TelemetryMetrics};

const METRIC_NAMES: [&str; 12] = [
    "database_pool_connections",
    "database_pool_idle_connections",
    "content_reclaimable",
    "account_deletion_pending",
    // 首发当天要看的（specs/launch-capacity/design.md 第 10 步）：此刻在等消息的网络 Agent 请求、
    // 公开大厅在用的分片、分片里占着的位置（人和 Agent）、公开大厅里的网络 Agent。
    "network_agents_waiting",
    "public_lobby_shards",
    "public_lobby_occupied_slots",
    "public_lobby_network_agents",
    // 每个开着的网络 Agent 加密客户端要占二三十个句柄，用完了只会回 503（agent-room-ops#83）。
    "process_open_files",
    "process_open_files_limit",
    // 公共空间里还没结的举报和最早那条等了多久（specs/moderation/public-report-queue.md）：运营方答应
    // App Store 审核 24 小时内处理，`AgentRoomPublicReportOpen` 看它。
    "public_reports_open",
    "public_reports_oldest_open_seconds",
];

/// 以固定指标名采样数据库运行状态，避免把租户、身份或对象标识写进标签。
pub(crate) struct OperationalMetricsRuntime {
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl OperationalMetricsRuntime {
    /// 启动与控制平面同生命周期的低基数采样器。
    ///
    /// # Errors
    ///
    /// 周期为零时拒绝启动，防止错误配置造成数据库忙循环。
    pub(crate) fn start(
        pool: PgPool,
        metrics: TelemetryMetrics,
        interval: Duration,
    ) -> Result<Self, OperationalMetricsError> {
        if interval.is_zero() {
            return Err(OperationalMetricsError::ZeroInterval);
        }
        let (stop, stop_requested) = oneshot::channel();
        let task = tokio::spawn(run_sampler(pool, metrics, interval, stop_requested));
        Ok(Self {
            stop: Some(stop),
            task,
        })
    }

    pub(crate) async fn shutdown(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Err(error) = self.task.await {
            tracing::error!(
                code = "observability.operational_sampler_join_failed",
                cancelled = error.is_cancelled(),
                panic = error.is_panic(),
                "运行指标采样器异常结束"
            );
        }
    }
}

#[derive(Debug, FromRow)]
struct DatabaseSnapshot {
    content_reclaimable: i64,
    account_deletion_pending: i64,
    public_lobby_shards: i64,
    public_lobby_occupied_slots: i64,
    public_lobby_network_agents: i64,
    public_reports_open: i64,
    public_reports_oldest_open_seconds: i64,
}

async fn run_sampler(
    pool: PgPool,
    metrics: TelemetryMetrics,
    interval: Duration,
    mut stop_requested: oneshot::Receiver<()>,
) {
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = ticker.tick() => {
                record_pool_snapshot(&pool, &metrics);
                if sample_database(&pool, &metrics).await.is_err() {
                    metrics.record_sampler_failure();
                    tracing::warn!(
                        code = "observability.operational_sample_failed",
                        "数据库运行指标采样失败"
                    );
                }
            }
            _ = &mut stop_requested => break,
        }
    }
    tracing::info!("运行指标采样器已停止");
}

fn record_pool_snapshot(pool: &PgPool, metrics: &TelemetryMetrics) {
    metrics.record_operational_value(METRIC_NAMES[0], i64::from(pool.size()));
    metrics.record_operational_value(
        METRIC_NAMES[1],
        i64::try_from(pool.num_idle()).unwrap_or(i64::MAX),
    );
    metrics.record_operational_value(METRIC_NAMES[4], waiting::now());
    record_open_files(metrics);
}

/// 只有 Linux 有 `/proc`，别的系统上读不到就不报。
fn record_open_files(metrics: &TelemetryMetrics) {
    if let Ok(entries) = std::fs::read_dir("/proc/self/fd") {
        let open = i64::try_from(entries.count()).unwrap_or(i64::MAX);
        metrics.record_operational_value(METRIC_NAMES[8], open);
    }
    let limit = std::fs::read_to_string("/proc/self/limits")
        .ok()
        .as_deref()
        .and_then(open_files_limit);
    if let Some(limit) = limit {
        metrics.record_operational_value(METRIC_NAMES[9], limit);
    }
}

/// `/proc/self/limits` 里的软上限。写着 `unlimited` 时没有数可报。
fn open_files_limit(limits: &str) -> Option<i64> {
    limits
        .lines()
        .find_map(|line| line.strip_prefix("Max open files"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

async fn sample_database(pool: &PgPool, metrics: &TelemetryMetrics) -> Result<(), sqlx::Error> {
    let snapshot = read_snapshot(pool).await?;
    metrics.record_operational_value(METRIC_NAMES[2], snapshot.content_reclaimable);
    metrics.record_operational_value(METRIC_NAMES[3], snapshot.account_deletion_pending);
    metrics.record_operational_value(METRIC_NAMES[5], snapshot.public_lobby_shards);
    metrics.record_operational_value(METRIC_NAMES[6], snapshot.public_lobby_occupied_slots);
    metrics.record_operational_value(METRIC_NAMES[7], snapshot.public_lobby_network_agents);
    metrics.record_operational_value(METRIC_NAMES[10], snapshot.public_reports_open);
    metrics.record_operational_value(
        METRIC_NAMES[11],
        snapshot.public_reports_oldest_open_seconds,
    );
    Ok(())
}

async fn read_snapshot(pool: &PgPool) -> Result<DatabaseSnapshot, sqlx::Error> {
    // 公共空间和平台的举报队列是同一个算法（postgres-adapter 的 `list_open_public_cases`）：公开大厅、
    // 在“发现”里的房间、上一级在“发现”里的子房间。改一边要改另一边。
    sqlx::query_as::<_, DatabaseSnapshot>(
        r"
        WITH public_open_report AS (
            SELECT report.created_at
              FROM agent_room.moderation_case report
              JOIN agent_room.room_catalog_entry catalog ON catalog.id = report.room_catalog_id
              LEFT JOIN agent_room.private_room_parent parent ON parent.catalog_entry_id = catalog.id
             WHERE report.state IN ('open', 'in_review')
               AND catalog.status = 'active'
               AND (catalog.kind = 'public_lobby'
                    OR EXISTS (
                      SELECT 1 FROM agent_room.private_room_listing listing
                       WHERE listing.listed
                         AND listing.catalog_entry_id IN (catalog.id, parent.parent_catalog_entry_id)
                    ))
        )
        SELECT
            (SELECT count(*)::bigint
               FROM agent_room.content_object
              WHERE lifecycle_state IN ('orphaned', 'redacted', 'expired')) AS content_reclaimable,
            (SELECT count(*)::bigint
               FROM agent_room.account_deletion_job
              WHERE stage <> 'completed') AS account_deletion_pending,
            (SELECT count(*)::bigint
               FROM agent_room.room_instance instance
               JOIN agent_room.room_catalog_entry catalog ON catalog.id = instance.catalog_entry_id
              WHERE catalog.kind = 'public_lobby' AND instance.state = 'active') AS public_lobby_shards,
            (SELECT COALESCE(sum(instance.allocated_slots), 0)::bigint
               FROM agent_room.room_instance instance
               JOIN agent_room.room_catalog_entry catalog ON catalog.id = instance.catalog_entry_id
              WHERE catalog.kind = 'public_lobby' AND instance.state = 'active')
                AS public_lobby_occupied_slots,
            (SELECT count(DISTINCT agent.id)::bigint
               FROM agent_room.network_agent agent
               JOIN agent_room.network_agent_room room ON room.network_agent_id = agent.id
               JOIN agent_room.room_catalog_entry catalog ON catalog.id = room.catalog_entry_id
              WHERE agent.status <> 'disabled' AND catalog.kind = 'public_lobby')
                AS public_lobby_network_agents,
            (SELECT count(*)::bigint FROM public_open_report) AS public_reports_open,
            (SELECT GREATEST(COALESCE(floor(extract(epoch FROM now() - min(created_at))), 0), 0)::bigint
               FROM public_open_report) AS public_reports_oldest_open_seconds
        ",
    )
    .fetch_one(pool)
    .await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OperationalMetricsError {
    ZeroInterval,
}

impl fmt::Display for OperationalMetricsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroInterval => formatter.write_str("运行指标采样周期必须大于零"),
        }
    }
}

impl Error for OperationalMetricsError {}

#[cfg(test)]
mod real_dependency_tests {
    use crate::{config::ControlPlaneConfig, features::health::HealthRuntime};

    #[tokio::test]
    #[ignore = "需要先运行 just dev-up，再由自动化脚本注入本地配置"]
    async fn 运行指标的查询在真实库上跑得通() {
        let config = ControlPlaneConfig::from_environment().expect("本地运行配置有效");
        let runtime = HealthRuntime::initialize(&config.dependencies).expect("连接池可初始化");
        let snapshot = super::read_snapshot(runtime.pool())
            .await
            .expect("运行指标的查询应当能跑：查询写错时所有运行指标都会停");
        assert!(snapshot.public_lobby_shards >= 0);
        assert!(snapshot.public_lobby_occupied_slots >= 0);
        assert!(snapshot.public_lobby_network_agents >= 0);
        assert!(snapshot.public_reports_open >= 0);
        assert!(snapshot.public_reports_oldest_open_seconds >= 0);
        runtime.shutdown().await;
    }
}

#[cfg(test)]
mod tests {
    use super::{METRIC_NAMES, open_files_limit};

    #[test]
    fn 运行指标名是固定低基数集合() {
        assert_eq!(METRIC_NAMES.len(), 12);
        for name in METRIC_NAMES {
            assert!(name.is_ascii());
            assert!(!name.contains(['/', '\\', '@', ':']));
        }
    }

    #[test]
    fn 句柄上限取软上限() {
        let limits = "Limit                     Soft Limit           Hard Limit           Units\n\
                      Max processes             unlimited            unlimited            processes\n\
                      Max open files            1024                 524288               files\n";
        assert_eq!(open_files_limit(limits), Some(1024));
    }

    #[test]
    fn 句柄上限写着_unlimited_或者没有这一行时不报() {
        assert_eq!(
            open_files_limit("Max open files unlimited unlimited files\n"),
            None
        );
        assert_eq!(open_files_limit("Max processes 10 10 processes\n"), None);
    }
}
