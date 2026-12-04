//! 房间里 Agent 的角色和在负责什么，在真实 Synapse 上（`specs/agent-roles/design.md` 的 A1）：
//!
//! - 以应用服务读一个成员此刻的成员事件，`format=event` 带着事件 ID：两条状态都绑着它；
//! - 应用服务写得进角色和在负责什么（`state_key` 是 Agent ID：以 `@` 开头的只有那个用户自己写得了，应用服务
//!   也不行），房间里的人读得到；
//! - 房间里的人自己写不进这两类状态（私人房间的 `state_default` 只有应用服务够得着），所以读的一边只认
//!   应用服务写的，Agent 自己封不了自己当负责人；
//! - 被移出以后读不到他的成员事件，原来那几条也不算了。

use agent_room_application::ports::{RoomAgentFocusChange, RoomAgentRolesGateway};
use agent_room_domain::room_agent_roles::{
    AgentFocusText, AgentRoomName, RoomAgentFocusEntry, RoomAgentRole, RoomAgentRoleChange,
    RoomAgentRoleState,
};

use super::{sub_rooms::room_creation, *};

const ROLE_EVENT_TYPE: &str = "io.github.rainyflash.agentroom.room.agent_role.v1";

#[tokio::test]
#[ignore = "需要由 tools/matrix.py 提供真实 Synapse 私人房间配置"]
async fn 真实_synapse_应用服务写得进角色和在负责什么_房间里的人写不进_移出以后不算() {
    let base_url = required_environment("AGENT_ROOM_MATRIX_TEST_BASE_URL");
    let provisioner = application_service_provisioner(
        &base_url,
        required_environment("AGENT_ROOM_MATRIX_TEST_APPSERVICE_TOKEN"),
    );
    let factory = factory(&base_url, TEST_REQUEST_TIMEOUT, 5);
    let owner = managed_user(&provisioner, &factory).await;
    let agent = managed_user(&provisioner, &factory).await;
    let owner_id = owner.session().metadata().user_id().clone();
    let agent_id = agent.session().metadata().user_id().clone();
    let room =
        PrivateRoomMatrixProvisioner::create(&provisioner, &room_creation(&owner_id, &agent_id))
            .await
            .expect("应用服务能建受管的私人房间");
    join_with_retry(agent.gateway(), &room).await;
    provisioner
        .set_speaking(&room, &agent_id, true)
        .await
        .expect("能给它发言级别");

    let joined = provisioner
        .joined_member_event(&room, &agent_id)
        .await
        .expect("能读成员事件")
        .expect("已加入时有成员事件 ID");
    assert!(joined.starts_with('$'), "{joined}");
    let stranger = MatrixUserId::new("@nobody-here:localhost".to_owned()).expect("用户 ID 有效");
    assert_eq!(
        provisioner
            .joined_member_event(&room, &stranger)
            .await
            .expect("没有的也回答"),
        None
    );

    let agent_uuid = AgentId::from_uuid(Uuid::now_v7());
    write_lead_and_focus(
        &provisioner,
        &room,
        &owner_id,
        &agent_id,
        agent_uuid,
        &joined,
    )
    .await;
    let role_type = MatrixEventType::new(ROLE_EVENT_TYPE).expect("事件类型有效");
    let own_key = MatrixStateKey::new(agent_uuid.to_string()).expect("状态键有效");
    let written = agent
        .gateway()
        .state_event(&room, &role_type, &own_key)
        .await
        .expect("房间里的人读得到")
        .expect("写下了");
    assert_eq!(written["role"], "lead");
    assert_eq!(written["matrixUserId"], agent_id.as_str());
    assert_eq!(written["memberEventId"], joined.as_str());

    let forged = MatrixStateEvent::new(
        role_type,
        own_key,
        json!({
            "schemaVersion": "1.0",
            "eventType": ROLE_EVENT_TYPE,
            "agentId": agent_uuid.to_string(),
            "matrixUserId": agent_id.as_str(),
            "memberEventId": joined,
            "role": "lead",
            "updatedBy": agent_id.as_str(),
            "updatedAtUnixMs": 1,
        }),
    )
    .expect("状态事件有效");
    let refused = agent
        .gateway()
        .send_state_event(&room, &forged)
        .await
        .expect_err("房间里的人自己写不进");
    assert_eq!(refused.kind(), MatrixFailureKind::Forbidden);

    PrivateRoomMatrixGateway::kick(&provisioner, &room, &agent_id)
        .await
        .expect("建房的应用服务能移出它");
    assert_eq!(
        provisioner
            .joined_member_event(&room, &agent_id)
            .await
            .expect("移出以后也回答"),
        None
    );
    let gone = provisioner.crew(&room).await.expect("能读整份房间状态");
    assert!(gone.roles.is_empty() && gone.focuses.is_empty());
}

/// 以应用服务把它设成负责人、写一句在负责什么，读回来两条都在。
async fn write_lead_and_focus(
    provisioner: &MatrixApplicationServiceProvisioner,
    room: &MatrixRoomId,
    owner_id: &MatrixUserId,
    agent_id: &MatrixUserId,
    agent_uuid: AgentId,
    joined: &str,
) {
    let at = UtcMillis::new(1_764_720_000_000).expect("时间有效");
    provisioner
        .change_role(
            room,
            &RoomAgentRoleChange {
                state: RoomAgentRoleState {
                    agent_id: agent_uuid,
                    matrix_user_id: agent_id.as_str().to_owned(),
                    member_event_id: joined.to_owned(),
                    role: RoomAgentRole::Lead,
                    name: AgentRoomName::parse("前端").expect("名字有效"),
                    updated_by: owner_id.as_str().to_owned(),
                    updated_at: at,
                },
            },
        )
        .await
        .expect("应用服务写得进角色");
    assert!(
        provisioner
            .change_focus(
                room,
                &RoomAgentFocusChange {
                    matrix_user_id: agent_id.clone(),
                    agent_id: agent_uuid,
                    member_event_id: joined.to_owned(),
                    entry: RoomAgentFocusEntry {
                        text: AgentFocusText::parse("写登录页的测试").expect("一句话有效"),
                        updated_by: agent_id.as_str().to_owned(),
                        updated_at: at,
                    },
                },
            )
            .await
            .expect("应用服务写得进在负责什么")
    );
    let crew = provisioner.crew(room).await.expect("能读整份房间状态");
    assert_eq!(crew.roles.len(), 1);
    assert_eq!(crew.roles[0].1.role, RoomAgentRole::Lead);
    assert_eq!(crew.focuses.len(), 1);
}
