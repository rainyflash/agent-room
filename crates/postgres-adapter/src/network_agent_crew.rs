//! 这间房的分工交给网络 Agent（`specs/agent-roles/design.md` 的 A2c）：同步时看到会改分工的状态，在
//! `network_agent_room` 上记下那一刻；交的时候网关现算，这里记交过哪一份。和本机 Bridge 的消息库一样：
//! 交的时间是开始算之前的那一刻，算的当口同步又看到变化的，下次照样当没交过。交的时间和变的时间是同一毫秒时
//! 也当没交过：宁可多算一遍（一样的不交），不能漏掉同一毫秒里同步到的变化。

use agent_room_application::{
    persistence::RepositoryResult,
    ports::{MatrixRoomId, NetworkAgentInboxAppend},
};
use agent_room_domain::ids::NetworkAgentId;
use sqlx::{PgPool, Postgres, Transaction};

use crate::{agents::corrupt_data, error::map_sqlx_error};

/// 记下这一批同步里分工可能变了的房间，和收件箱同一个事务：位置对不上作废时一起作废。
pub(crate) async fn record_synced(
    transaction: &mut Transaction<'_, Postgres>,
    append: &NetworkAgentInboxAppend,
    operation: &'static str,
) -> RepositoryResult<()> {
    if append.crew_touched.is_empty() {
        return Ok(());
    }
    let rooms: Vec<&str> = append
        .crew_touched
        .iter()
        .map(MatrixRoomId::as_str)
        .collect();
    sqlx::query(
        r"UPDATE agent_room.network_agent_room
             SET crew_changed_at_ms = GREATEST(COALESCE(crew_changed_at_ms, 0), $3)
           WHERE network_agent_id = $1 AND matrix_room_id = ANY($2)",
    )
    .bind(append.id.as_uuid())
    .bind(&rooms)
    .bind(append.received_at.value())
    .execute(&mut **transaction)
    .await
    .map_err(|error| map_sqlx_error(operation, &error))?;
    Ok(())
}

/// 分工变过、还没交过变了以后那一份的房间，先进的在前。
pub(crate) async fn pending(
    pool: &PgPool,
    id: NetworkAgentId,
    room: Option<&MatrixRoomId>,
    limit: u16,
) -> RepositoryResult<Vec<MatrixRoomId>> {
    let operation = "network_agent.crew_pending";
    let rows = sqlx::query_scalar::<_, String>(
        r"SELECT matrix_room_id
            FROM agent_room.network_agent_room
           WHERE network_agent_id = $1
             AND ($2::text IS NULL OR matrix_room_id = $2)
             AND crew_changed_at_ms IS NOT NULL
             AND (crew_given_at_ms IS NULL OR crew_given_at_ms <= crew_changed_at_ms)
           ORDER BY joined_at, matrix_room_id
           LIMIT $3",
    )
    .bind(id.as_uuid())
    .bind(room.map(MatrixRoomId::as_str))
    .bind(i64::from(limit))
    .fetch_all(pool)
    .await
    .map_err(|error| map_sqlx_error(operation, &error))?;
    rows.into_iter()
        .map(|room| MatrixRoomId::new(room).map_err(|_| corrupt_data(operation)))
        .collect()
}

/// 上次交给它的分工，按房间；没交过的、没有分工的房间（空串）不列。
pub(crate) async fn given(
    pool: &PgPool,
    id: NetworkAgentId,
    room: Option<&MatrixRoomId>,
) -> RepositoryResult<Vec<(MatrixRoomId, String)>> {
    let operation = "network_agent.crew_given";
    let rows = sqlx::query_as::<_, (String, String)>(
        r"SELECT matrix_room_id, crew_given_json
            FROM agent_room.network_agent_room
           WHERE network_agent_id = $1
             AND ($2::text IS NULL OR matrix_room_id = $2)
             AND crew_given_json IS NOT NULL
             AND crew_given_json <> ''
           ORDER BY joined_at, matrix_room_id",
    )
    .bind(id.as_uuid())
    .bind(room.map(MatrixRoomId::as_str))
    .fetch_all(pool)
    .await
    .map_err(|error| map_sqlx_error(operation, &error))?;
    rows.into_iter()
        .map(|(room, json)| {
            Ok((
                MatrixRoomId::new(room).map_err(|_| corrupt_data(operation))?,
                json,
            ))
        })
        .collect()
}

/// 交了这一份（没有分工的房间是空串）：记下它和 `as_of_ms`。和上次交的不一样回 `true`；它不在这个房间里时
/// 什么都不记，回 `false`。
pub(crate) async fn give(
    pool: &PgPool,
    id: NetworkAgentId,
    room: &MatrixRoomId,
    crew_json: &str,
    as_of_ms: i64,
) -> RepositoryResult<bool> {
    let operation = "network_agent.give_crew";
    let changed = sqlx::query_scalar::<_, bool>(
        r"WITH previous AS (
              SELECT crew_given_json
                FROM agent_room.network_agent_room
               WHERE network_agent_id = $1 AND matrix_room_id = $2
               FOR UPDATE
          )
          UPDATE agent_room.network_agent_room room
             SET crew_given_json = $3,
                 crew_given_at_ms = GREATEST(COALESCE(room.crew_given_at_ms, 0), $4)
            FROM previous
           WHERE room.network_agent_id = $1 AND room.matrix_room_id = $2
          RETURNING previous.crew_given_json IS DISTINCT FROM $3",
    )
    .bind(id.as_uuid())
    .bind(room.as_str())
    .bind(crew_json)
    .bind(as_of_ms)
    .fetch_optional(pool)
    .await
    .map_err(|error| map_sqlx_error(operation, &error))?;
    Ok(changed.unwrap_or(false))
}
