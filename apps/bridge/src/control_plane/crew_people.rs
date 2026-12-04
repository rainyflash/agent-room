//! 分工里的人（`specs/agent-roles/design.md` 的 A2b）：经控制面
//! `GET /devices/current/rooms/{c}/crew-people?agentId=…&agentIds=…` 问房间里别的 Agent 是谁的、房主和
//! 管理员叫什么。签名对着方法和整个请求目标（带查询），正文是空串；控制面核对问的 Agent 是这台电脑的账户的、
//! 此刻在这间房里。

use std::sync::Arc;

use agent_room_application::ports::PortFuture;
use agent_room_bridge_core::session::ControlPlaneRequestAuthorizer;
use agent_room_domain::ids::{AgentId, RoomCatalogId};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use url::Url;
use uuid::Uuid;

use super::{
    ControlPlaneHttpConfig, ControlPlaneHttpConfigurationError, configured_client,
    read_limited_response_body, signed_request_headers,
};

/// 一次最多问几个别的 Agent，和控制面一样（连同问的那个一共 100）。
pub const MAX_CREW_PEOPLE_AGENTS: usize = 99;

/// 控制面最多回几个房主、管理员。
const MAX_PEOPLE: usize = 10;

/// 名字最多几个字，和名片一样。
const MAX_NAME_CHARACTERS: usize = 80;

/// 房间里一个别的 Agent 是谁的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrewAgentOwner {
    pub agent_id: AgentId,
    /// 网络 Agent 没有主人。
    pub network: bool,
    /// 主人的名字；网络 Agent、查不到的没有。
    pub owner: Option<String>,
}

/// 房主或管理员。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrewPersonAnswer {
    pub matrix_user_id: String,
    pub name: String,
    /// `owner`、`admin`。
    pub role: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrewPeopleAnswer {
    pub agents: Vec<CrewAgentOwner>,
    pub people: Vec<CrewPersonAnswer>,
    pub other_people: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrewPeopleFailure {
    /// 控制面说这间房不是私人房间，或者这个 Agent 不在里面：当作没有人可列。
    NotFound,
    /// 没授权、连不上、超时、控制面回别的错误。
    Unavailable,
    /// 控制面回的不像样。
    InvalidResponse,
}

pub trait ControlPlaneCrewPeople: Send + Sync {
    fn crew_people<'a>(
        &'a self,
        catalog_id: RoomCatalogId,
        me: AgentId,
        others: &'a [AgentId],
    ) -> PortFuture<'a, Result<CrewPeopleAnswer, CrewPeopleFailure>>;
}

pub struct ReqwestControlPlaneCrewPeople {
    client: Client,
    base_url: Url,
    authorizer: Arc<dyn ControlPlaneRequestAuthorizer>,
}

impl ReqwestControlPlaneCrewPeople {
    /// 创建按设备签名问分工里的人的 HTTP 网关。
    ///
    /// # Errors
    ///
    /// 控制面地址、明文传输边界、超时或 HTTP 客户端配置无效时返回错误。
    pub fn new(
        config: &ControlPlaneHttpConfig,
        authorizer: Arc<dyn ControlPlaneRequestAuthorizer>,
    ) -> Result<Self, ControlPlaneHttpConfigurationError> {
        let (client, base_url) = configured_client(config)?;
        Ok(Self {
            client,
            base_url,
            authorizer,
        })
    }

    async fn get(&self, target: &str) -> Result<Vec<u8>, CrewPeopleFailure> {
        let authorized = self
            .authorizer
            .authorize("GET", target, "")
            .await
            .map_err(|_| CrewPeopleFailure::Unavailable)?;
        let url = self
            .base_url
            .join(target.trim_start_matches('/'))
            .map_err(|_| CrewPeopleFailure::Unavailable)?;
        let request = signed_request_headers(self.client.get(url), &authorized, "GET", target)
            .map_err(|()| CrewPeopleFailure::Unavailable)?;
        let response = request
            .send()
            .await
            .map_err(|_| CrewPeopleFailure::Unavailable)?;
        match response.status() {
            status if status.is_success() => read_limited_response_body(response)
                .await
                .map_err(|()| CrewPeopleFailure::InvalidResponse),
            StatusCode::NOT_FOUND => Err(CrewPeopleFailure::NotFound),
            _ => Err(CrewPeopleFailure::Unavailable),
        }
    }
}

/// 请求目标：别的 Agent 按给的先后、逗号连起来；没有时不带 `agentIds`。
#[must_use]
pub fn crew_people_target(catalog_id: RoomCatalogId, me: AgentId, others: &[AgentId]) -> String {
    let mut target = format!("/devices/current/rooms/{catalog_id}/crew-people?agentId={me}");
    if !others.is_empty() {
        target.push_str("&agentIds=");
        target.push_str(
            &others
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    target
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CrewPeopleResponse {
    agents: Vec<AgentResponse>,
    people: Vec<PersonResponse>,
    other_people: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AgentResponse {
    agent_id: String,
    kind: String,
    #[serde(default)]
    owner: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PersonResponse {
    matrix_user_id: String,
    name: String,
    role: String,
}

impl ControlPlaneCrewPeople for ReqwestControlPlaneCrewPeople {
    fn crew_people<'a>(
        &'a self,
        catalog_id: RoomCatalogId,
        me: AgentId,
        others: &'a [AgentId],
    ) -> PortFuture<'a, Result<CrewPeopleAnswer, CrewPeopleFailure>> {
        Box::pin(async move {
            let others = &others[..others.len().min(MAX_CREW_PEOPLE_AGENTS)];
            let bytes = self
                .get(&crew_people_target(catalog_id, me, others))
                .await?;
            parse_answer(&bytes, others)
        })
    }
}

/// 读控制面的回答。只认问过的 Agent，名字要一行、不太长；有一样不对整份不认。
fn parse_answer(bytes: &[u8], asked: &[AgentId]) -> Result<CrewPeopleAnswer, CrewPeopleFailure> {
    let response: CrewPeopleResponse =
        serde_json::from_slice(bytes).map_err(|_| CrewPeopleFailure::InvalidResponse)?;
    if response.agents.len() > asked.len() || response.people.len() > MAX_PEOPLE {
        return Err(CrewPeopleFailure::InvalidResponse);
    }
    let agents = response
        .agents
        .into_iter()
        .map(|agent| {
            let agent_id = Uuid::parse_str(&agent.agent_id)
                .ok()
                .map(AgentId::from_uuid)
                .filter(|id| asked.contains(id))?;
            let network = match agent.kind.as_str() {
                "local" => false,
                "network" => true,
                _ => return None,
            };
            let owner = match agent.owner {
                Some(name) => Some(valid_name(&name)?),
                None => None,
            };
            Some(CrewAgentOwner {
                agent_id,
                network,
                owner,
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(CrewPeopleFailure::InvalidResponse)?;
    let people = response
        .people
        .into_iter()
        .map(|person| {
            let role_known = matches!(person.role.as_str(), "owner" | "admin");
            let matrix_ok = person.matrix_user_id.starts_with('@')
                && person.matrix_user_id.contains(':')
                && person.matrix_user_id.len() <= 255
                && !person.matrix_user_id.chars().any(char::is_whitespace);
            (role_known && matrix_ok).then_some(())?;
            Some(CrewPersonAnswer {
                matrix_user_id: person.matrix_user_id,
                name: valid_name(&person.name)?,
                role: person.role,
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(CrewPeopleFailure::InvalidResponse)?;
    Ok(CrewPeopleAnswer {
        agents,
        people,
        other_people: response.other_people,
    })
}

fn valid_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    (!trimmed.is_empty()
        && trimmed.chars().count() <= MAX_NAME_CHARACTERS
        && !trimmed.chars().any(char::is_control))
    .then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn agent(value: u128) -> AgentId {
        AgentId::from_uuid(Uuid::from_u128(value))
    }

    #[test]
    fn 请求目标带问的_agent_没有别的时不带_agent_ids() {
        let catalog = RoomCatalogId::from_uuid(Uuid::from_u128(10));
        assert_eq!(
            crew_people_target(catalog, agent(1), &[]),
            format!(
                "/devices/current/rooms/{}/crew-people?agentId={}",
                Uuid::from_u128(10),
                Uuid::from_u128(1)
            )
        );
        assert!(
            crew_people_target(catalog, agent(1), &[agent(2), agent(3)]).ends_with(&format!(
                "&agentIds={},{}",
                Uuid::from_u128(2),
                Uuid::from_u128(3)
            ))
        );
    }

    #[test]
    fn 读回答_没问过的_agent_认不出的身份_多行的名字整份不认() {
        let good = json!({
            "agents": [
                { "agentId": Uuid::from_u128(2).to_string(), "kind": "local", "owner": " 小明 " },
                { "agentId": Uuid::from_u128(3).to_string(), "kind": "network" },
            ],
            "people": [{ "matrixUserId": "@owner:matrix.test", "name": "小明", "role": "owner" }],
            "otherPeople": 4,
        });
        let answer = parse_answer(good.to_string().as_bytes(), &[agent(2), agent(3)]).unwrap();
        assert_eq!(answer.agents[0].owner.as_deref(), Some("小明"));
        assert!(answer.agents[1].network);
        assert_eq!(answer.people[0].role, "owner");
        assert_eq!(answer.other_people, 4);

        let mut unasked = good.clone();
        unasked["agents"][0]["agentId"] = json!(Uuid::from_u128(9).to_string());
        let mut role = good.clone();
        role["people"][0]["role"] = json!("member");
        let mut multiline = good.clone();
        multiline["people"][0]["name"] = json!("小\n明");
        let mut extra = good;
        extra["more"] = json!(1);
        for bad in [unasked, role, multiline, extra] {
            assert_eq!(
                parse_answer(bad.to_string().as_bytes(), &[agent(2), agent(3)]),
                Err(CrewPeopleFailure::InvalidResponse),
                "{bad}"
            );
        }
    }
}
