//! 给本机 Agent 的“分工”里的人（`specs/agent-roles/design.md` 的 A2b）：Bridge 用设备签名问
//! `GET /devices/current/rooms/{c}/crew-people?agentId=<问的 Agent>&agentIds=<别的 Agent，逗号分隔>`，
//! 回房间里别的 Agent 是谁的、房主和管理员。问的 Agent 得是这台设备的账户的、此刻在这间房里，由用例把关。
//!
//! 签名对着请求原样的方法和整个请求目标（带查询），正文是空串。回答是新的，只有 Bridge 读。

use std::sync::Arc;

use agent_room_application::{
    devices::DeviceAuthorizationUseCases,
    ports::{RoomAgentKind, RoomAgentOwnerRecord, SecretFactory},
    room_people::crew_people::{CrewPeople, CrewPerson, ReadCrewPeople, RoomCrewPeopleUseCases},
};
use agent_room_domain::ids::{AgentId, RoomCatalogId};
use axum::{
    Json, Router,
    extract::{Extension, Path, Query, RawQuery, State, rejection::QueryRejection},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};

use super::{failure_response, invalid, parse_agent_ids};
use crate::{
    correlation::CorrelationId,
    features::{
        authentication::no_store, devices::authenticate_signed_device_request,
        resource_ids::parse_uuid_v7,
    },
};

#[derive(Clone)]
pub(crate) struct RoomCrewPeopleHttpState {
    pub(crate) crew: Arc<dyn RoomCrewPeopleUseCases>,
    pub(crate) devices: Arc<dyn DeviceAuthorizationUseCases>,
    pub(crate) secrets: Arc<dyn SecretFactory>,
}

pub(crate) fn router(state: RoomCrewPeopleHttpState) -> Router {
    Router::new()
        .route(
            "/devices/current/rooms/{catalog_id}/crew-people",
            get(crew_people),
        )
        .with_state(state)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CrewPeopleQuery {
    agent_id: String,
    /// 逗号分隔；房间里没有别的 Agent 时不带。
    #[serde(default)]
    agent_ids: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CrewPeopleResponse {
    agents: Vec<CrewAgentResponse>,
    people: Vec<CrewPersonResponse>,
    other_people: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CrewAgentResponse {
    agent_id: String,
    kind: &'static str,
    /// 主人的名字；网络 Agent 没有。
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CrewPersonResponse {
    matrix_user_id: String,
    name: String,
    role: &'static str,
}

impl From<RoomAgentOwnerRecord> for CrewAgentResponse {
    fn from(record: RoomAgentOwnerRecord) -> Self {
        Self {
            agent_id: record.agent_id.to_string(),
            kind: match record.kind {
                RoomAgentKind::Local => "local",
                RoomAgentKind::Network => "network",
            },
            owner: record.owner.map(|owner| owner.display_name),
        }
    }
}

impl From<CrewPerson> for CrewPersonResponse {
    fn from(person: CrewPerson) -> Self {
        Self {
            matrix_user_id: person.matrix_user_id,
            name: person.display_name,
            role: person.role.as_str(),
        }
    }
}

impl From<CrewPeople> for CrewPeopleResponse {
    fn from(crew: CrewPeople) -> Self {
        Self {
            agents: crew
                .agents
                .into_iter()
                .map(CrewAgentResponse::from)
                .collect(),
            people: crew
                .people
                .into_iter()
                .map(CrewPersonResponse::from)
                .collect(),
            other_people: crew.other_people,
        }
    }
}

async fn crew_people(
    State(state): State<RoomCrewPeopleHttpState>,
    Extension(correlation_id): Extension<CorrelationId>,
    Path(catalog): Path<String>,
    RawQuery(raw_query): RawQuery,
    query: Result<Query<CrewPeopleQuery>, QueryRejection>,
    headers: HeaderMap,
) -> Response {
    let Ok(catalog_id) = parse_uuid_v7(&catalog).map(RoomCatalogId::from_uuid) else {
        return no_store(invalid("room_people.invalid_catalog", correlation_id));
    };
    let Some((asking_agent, agent_ids)) = query.ok().and_then(|Query(query)| {
        let asking = parse_uuid_v7(&query.agent_id)
            .ok()
            .map(AgentId::from_uuid)?;
        let others = match query.agent_ids.as_deref() {
            None | Some("") => Vec::new(),
            Some(value) => parse_agent_ids(value)?,
        };
        Some((asking, others))
    }) else {
        return no_store(invalid("room_people.invalid_agent_ids", correlation_id));
    };
    let target = format!(
        "/devices/current/rooms/{catalog}/crew-people?{}",
        raw_query.unwrap_or_default()
    );
    let device = match authenticate_signed_device_request(
        state.devices.as_ref(),
        state.secrets.as_ref(),
        &headers,
        "GET",
        &target,
        "",
        correlation_id,
    )
    .await
    {
        Ok(device) => device,
        Err(response) => return response,
    };
    match state
        .crew
        .crew_people(ReadCrewPeople {
            catalog_id,
            asking_agent,
            device_principal: Some(device.account.principal.id()),
            agent_ids,
        })
        .await
    {
        Ok(crew) => no_store(Json(CrewPeopleResponse::from(crew)).into_response()),
        Err(failure) => no_store(failure_response(failure, correlation_id)),
    }
}

#[cfg(test)]
mod tests;
