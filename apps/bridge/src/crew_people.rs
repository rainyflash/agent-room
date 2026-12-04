//! 分工里的人带缓存（`specs/agent-roles/design.md` 的 A2b）：房间里别的 Agent 是谁的、房主和管理员，只有
//! 控制面知道。交分工时才问，同一个 Agent 在同一间房里、房间里的 Agent 没变时 10 分钟内不再问。管理员变了
//! Matrix 上看不出来（管理员没有更高的权力级别），所以靠这 10 分钟跟上。
//!
//! 问不到不挡分工：没问到过就不写主人和房主、管理员，问到过就照上一次的写。控制面说这间房不是私人房间
//! （公共大厅、私聊）、或者这个 Agent 不在里面时，这间房没有分工（[`CrewLookup::NoRoles`]），也记 10 分钟：
//! 公共大厅里名片常变，记住了就不用每次都去读整份房间状态。

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use agent_room_bridge::control_plane::crew_people::{
    ControlPlaneCrewPeople, CrewPeopleAnswer, CrewPeopleFailure, MAX_CREW_PEOPLE_AGENTS,
};
use agent_room_domain::ids::{AgentId, RoomCatalogId};
use tokio::time::Instant;

/// 问到的留多久。
const FRESH_FOR: Duration = Duration::from_mins(10);

/// 最多记几间房（每个 Agent 一份）；多了先丢最早问的。
const MAX_REMEMBERED: usize = 64;

struct Remembered {
    others: Vec<AgentId>,
    at: Instant,
    /// 控制面说这间房没有分工时为空。
    answer: Option<CrewPeopleAnswer>,
}

/// 问的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CrewLookup {
    Found(CrewPeopleAnswer),
    /// 公共大厅、私聊，或者这个 Agent 不在这间房里：没有分工。
    NoRoles,
    /// 没问到过、这次也没问到：不知道，分工照算，只是不写人。
    Unknown,
}

impl CrewLookup {
    fn remembered(answer: Option<CrewPeopleAnswer>) -> Self {
        answer.map_or(Self::NoRoles, Self::Found)
    }
}

pub(crate) struct CrewPeople {
    gateway: Arc<dyn ControlPlaneCrewPeople>,
    remembered: Mutex<HashMap<(RoomCatalogId, AgentId), Remembered>>,
}

impl CrewPeople {
    pub(crate) fn new(gateway: Arc<dyn ControlPlaneCrewPeople>) -> Self {
        Self {
            gateway,
            remembered: Mutex::new(HashMap::new()),
        }
    }

    /// 不读房间状态就知道 `me` 在这间房里没有分工：10 分钟内问过、控制面说没有。
    pub(crate) fn known_without_roles(&self, catalog_id: RoomCatalogId, me: AgentId) -> bool {
        self.lock()
            .get(&(catalog_id, me))
            .is_some_and(|entry| entry.answer.is_none() && entry.at.elapsed() < FRESH_FOR)
    }

    /// `me` 在 `catalog_id` 这间房里看到的人；`others` 是房间里别的 Agent。
    pub(crate) async fn people(
        &self,
        catalog_id: RoomCatalogId,
        me: AgentId,
        mut others: Vec<AgentId>,
    ) -> CrewLookup {
        others.sort_unstable();
        others.dedup();
        others.truncate(MAX_CREW_PEOPLE_AGENTS);
        let key = (catalog_id, me);
        let stale = {
            let remembered = self.lock();
            match remembered.get(&key) {
                Some(entry) if entry.others == others && entry.at.elapsed() < FRESH_FOR => {
                    return CrewLookup::remembered(entry.answer.clone());
                }
                Some(entry) => CrewLookup::remembered(entry.answer.clone()),
                None => CrewLookup::Unknown,
            }
        };
        let answer = match self.gateway.crew_people(catalog_id, me, &others).await {
            Ok(answer) => Some(answer),
            Err(CrewPeopleFailure::NotFound) => None,
            Err(failure) => {
                tracing::debug!(?failure, "这次没问到分工里的人，照上一次的写");
                return stale;
            }
        };
        let mut remembered = self.lock();
        if remembered.len() >= MAX_REMEMBERED && !remembered.contains_key(&key) {
            let oldest = remembered
                .iter()
                .min_by_key(|(_, entry)| entry.at)
                .map(|(key, _)| *key);
            if let Some(oldest) = oldest {
                remembered.remove(&oldest);
            }
        }
        remembered.insert(
            key,
            Remembered {
                others,
                at: Instant::now(),
                answer: answer.clone(),
            },
        );
        CrewLookup::remembered(answer)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(RoomCatalogId, AgentId), Remembered>> {
        self.remembered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use agent_room_application::ports::PortFuture;
    use agent_room_bridge::control_plane::crew_people::CrewPersonAnswer;
    use uuid::Uuid;

    use super::*;

    #[derive(Default)]
    struct FakeGateway {
        asked: Mutex<Vec<Vec<AgentId>>>,
        failures: Mutex<Vec<CrewPeopleFailure>>,
    }

    impl ControlPlaneCrewPeople for FakeGateway {
        fn crew_people<'a>(
            &'a self,
            _catalog_id: RoomCatalogId,
            _me: AgentId,
            others: &'a [AgentId],
        ) -> PortFuture<'a, Result<CrewPeopleAnswer, CrewPeopleFailure>> {
            self.asked.lock().unwrap().push(others.to_vec());
            let failure = self.failures.lock().unwrap().pop();
            let asked = self.asked.lock().unwrap().len();
            Box::pin(async move {
                failure.map_or_else(
                    || {
                        Ok(CrewPeopleAnswer {
                            agents: Vec::new(),
                            people: vec![CrewPersonAnswer {
                                matrix_user_id: "@owner:matrix.test".to_owned(),
                                name: format!("第{asked}次"),
                                role: "owner".to_owned(),
                            }],
                            other_people: 0,
                        })
                    },
                    Err,
                )
            })
        }
    }

    fn id(value: u128) -> AgentId {
        AgentId::from_uuid(Uuid::from_u128(value))
    }

    fn catalog() -> RoomCatalogId {
        RoomCatalogId::from_uuid(Uuid::from_u128(10))
    }

    fn name(lookup: CrewLookup) -> Option<String> {
        match lookup {
            CrewLookup::Found(answer) => Some(answer.people[0].name.clone()),
            CrewLookup::NoRoles | CrewLookup::Unknown => None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn 房间里的_agent_没变时十分钟内不再问_变了马上问() {
        let gateway = Arc::new(FakeGateway::default());
        let people = CrewPeople::new(gateway.clone());
        assert_eq!(
            name(people.people(catalog(), id(1), vec![id(3), id(2)]).await),
            Some("第1次".to_owned())
        );
        assert_eq!(
            name(people.people(catalog(), id(1), vec![id(2), id(3)]).await),
            Some("第1次".to_owned()),
            "同一组 Agent 换个先后不算变"
        );
        assert_eq!(
            name(people.people(catalog(), id(1), vec![id(2)]).await),
            Some("第2次".to_owned())
        );
        tokio::time::advance(FRESH_FOR).await;
        assert_eq!(
            name(people.people(catalog(), id(1), vec![id(2)]).await),
            Some("第3次".to_owned())
        );
        assert_eq!(
            *gateway.asked.lock().unwrap(),
            vec![vec![id(2), id(3)], vec![id(2)], vec![id(2)]]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn 问不到时照上一次的_没有分工的房间记住10分钟() {
        let gateway = Arc::new(FakeGateway::default());
        let people = CrewPeople::new(gateway.clone());
        gateway
            .failures
            .lock()
            .unwrap()
            .push(CrewPeopleFailure::Unavailable);
        assert_eq!(
            people.people(catalog(), id(1), Vec::new()).await,
            CrewLookup::Unknown
        );
        assert_eq!(
            name(people.people(catalog(), id(1), Vec::new()).await),
            Some("第2次".to_owned())
        );
        tokio::time::advance(FRESH_FOR).await;
        gateway
            .failures
            .lock()
            .unwrap()
            .push(CrewPeopleFailure::Unavailable);
        assert_eq!(
            name(people.people(catalog(), id(1), Vec::new()).await),
            Some("第2次".to_owned()),
            "问不到时照上一次的写"
        );
        gateway
            .failures
            .lock()
            .unwrap()
            .push(CrewPeopleFailure::NotFound);
        assert!(!people.known_without_roles(catalog(), id(1)));
        assert_eq!(
            people.people(catalog(), id(1), Vec::new()).await,
            CrewLookup::NoRoles
        );
        assert!(people.known_without_roles(catalog(), id(1)));
        assert_eq!(
            people.people(catalog(), id(1), Vec::new()).await,
            CrewLookup::NoRoles,
            "没有分工也记住，不再问"
        );
        assert_eq!(gateway.asked.lock().unwrap().len(), 4);
        tokio::time::advance(FRESH_FOR).await;
        assert!(!people.known_without_roles(catalog(), id(1)));
    }
}
