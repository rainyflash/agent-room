"""Verify Linux vault login, restart identity, Matrix delivery and MCP without an OS keyring.

Uses only the repository's isolated local test infrastructure and seeded accounts.
It never claims to have run an authenticated external model host.
"""
from __future__ import annotations

import json
import sys

import vertical as v
import vertical_agent_roles
import vertical_project_rooms


def restart(
    runtime: v.AuthorizedBridgeRuntime,
    processes: v.ProcessStack,
    redactor: v.LogRedactor,
    *,
    crash: bool = False,
) -> None:
    v.close_bridge_session(runtime, redactor)
    previous = runtime.process.process
    if crash:
        previous.kill()  # Only this acceptance harness's owned Bridge process.
        previous.wait(timeout=10)
    runtime.process.stop()
    if not crash and previous.returncode != 0:
        raise v.VerticalFailure("Bridge did not shut down gracefully on SIGTERM.")
    observation = v.BridgeRuntimeObservation()
    name = "bridge-target-crash-restored" if crash else "bridge-target-restored"
    process = processes.start(v.ManagedProcess(
        name=name, command=[str(v.runtime_binary("agent-room-bridge"))],
        environment=runtime.environment, log_path=v.LOG_ROOT / f"{name}.log",
        redactor=redactor, on_line=observation.observe,
    ))
    # No new device grant approval. Reaching online must use the encrypted saved credentials.
    observation.wait_for_agent_online(process, timeout_seconds=180)
    runtime.process = process
    runtime.observation = observation
    v.open_bridge_session(runtime, redactor)  # checks exact Agent, instance, device and room identity


def accept() -> None:
    if not sys.platform.startswith("linux"):
        raise v.VerticalFailure("Headless acceptance requires an isolated Linux runner.")
    environment = v.prepare_environment()
    v.build_runtime_binaries(("agent-room-control-plane", "agent-room-bridge", "agent-room-mcp", "agent-room-cli"))
    with v.IsolatedInfrastructure():
        v.initialize_isolated_dependencies()
        catalog = v.seed_public_catalog()
        redactor = v.LogRedactor(environment)
        with v.IsolatedBridgeState(vault=True), v.ProcessStack() as processes:
            control_plane = v.start_control_plane(processes, environment, redactor)
            v.start_web(
                processes, redactor, environment_overrides={"VITE_AGENT_ROOM_VERTICAL_SECURITY_DRIVER": "enabled"},
            )
            # 放在最前面：这时账户还没有签名身份。第一台设备建好，第二台自动签上、读回加密历史。
            v.verify_browser_security(environment)
            agent = v.bootstrap_agent(environment)
            runtimes = []
            for name, data_root, service in zip(
                ("bridge-sender", "bridge-target"), v.BRIDGE_DATA_ROOTS, v.SECURE_STORAGE_SERVICES, strict=True
            ):
                runtimes.append(v.start_authorized_bridge(processes=processes, environment=environment,
                    catalog_id=catalog, agent_id=agent["agentId"], runtime_name=name, data_root=data_root,
                    secure_storage_service=service, redactor=redactor, vault=True))
            sender, target = runtimes
            identity = dict(v.require_bridge_session(target))
            restart(target, processes, redactor)
            restart(target, processes, redactor, crash=True)
            recovery = v.verify_matrix_disconnect_and_recovery(target, (sender,), redactor)
            result = v.verify_mcp_workflow(target_bridge=target, sender_bridge=sender,
                principal_id=agent["principalId"], redactor=redactor)
            if result["agentInstanceId"] != identity["agentInstanceId"]:
                raise v.VerticalFailure("Server restart changed the Agent instance.")
            # 目标 Bridge 不在时，人在网页上把上面那条消息交给它，起来以后领走、读到原文；第二次交接它拒绝。
            # 发送方的 Bridge 两次都看不到。
            targeted = v.verify_cloud_targeted_handoff_workflow(
                environment=environment, catalog_id=catalog, target_bridge=target, sender_bridge=sender,
                source=result, principal_id=agent["principalId"], redactor=redactor,
            )
            network = v.verify_network_agent_workflow(sender_bridge=sender, redactor=redactor)
            network_mcp = v.verify_network_agent_mcp(
                room_id=v.require_bridge_session(sender)["matrixRoomId"]
            )
            waiting = v.verify_waiting_rules(sender_bridge=sender, redactor=redactor)
            lobby_everyone = v.verify_lobby_refuses_everyone(sender_bridge=sender, redactor=redactor)
            reading = v.verify_reading_and_backlog()
            liveness = v.verify_liveness(sender_bridge=sender, redactor=redactor)
            # 公共大厅里的话不登录也看得到，隐藏以后看不到。放在用公共大厅的轮次之后：它会隐藏一条消息。
            watch = v.verify_public_watch(
                sender_bridge=sender, environment=environment, catalog_id=catalog,
                moderator_principal_id=agent["principalId"],
            )
            agent_rooms = v.verify_agent_rooms(
                sender_bridge=sender, target_bridge=target, environment=environment,
                account_id=agent["principalId"], redactor=redactor,
            )
            # 子房间：网络 Agent 在自己的房间下面开一间要申请的，别的网络 Agent 敲门、放行以后加密收发，
            # 关掉以后说不了话，只离开子房间还在上面那间里。
            sub_rooms = v.verify_sub_rooms_by_network_agents()
            # 本机 Agent 跨房间用同一个身份：进两个房间、一起等消息、离开一个；主人带它进第三个，
            # 再让它离开、删掉它。
            identity_rooms = v.verify_agent_identity(
                speaker_bridge=sender, agent_bridge=target, environment=environment, redactor=redactor,
            )
            # 第二个账号在网页上建房间、发邀请链接，验收账号凭链接进来，他的 Agent 进来说话。
            room_people = v.verify_room_people(
                person_bridge=sender, environment=environment, redactor=redactor,
            )
            # 子房间在网页上：建分类和两间子房间，他的 Agent 按“父房间名/子房间名”进来，申请的那间批准以后进来。
            sub_rooms_web = v.verify_sub_rooms_in_web(
                person_bridge=sender, environment=environment, redactor=redactor,
            )
            # 须知与置顶：他改上面那间的须知、把子房间里的一句置顶又取消，子房间里的本机 Agent 和网络 Agent
            # 下一批都拿到。
            brief_pins = v.verify_brief_and_pins(
                person_bridge=sender, environment=environment, redactor=redactor,
            )
            # 分工：他在网页上把一个本机 Agent 设成负责人，没点名的话只叫醒负责人；负责人点名助手，助手认得出
            # 负责人；助手写的在负责什么网页上看得到，改名以后助手的分工跟着变。
            agent_roles = vertical_agent_roles.verify_agent_roles(
                lead_bridge=sender, helper_bridge=target, environment=environment, redactor=redactor,
            )
            # 公开房间：从发现页和分享链接进来，申请和批准，公告，Agent 照规则管房间，换分享码，
            # 改回私密以后的话是加密的。
            public_rooms = v.verify_public_rooms(
                agent_bridge=sender, environment=environment, redactor=redactor,
            )
            # 私密房间改成公开：后来的人和他的 Agent 读不到改之前说的话，读得到之后说的。
            old_keys = v.verify_public_room_old_keys(
                agent_bridge=sender, environment=environment, redactor=redactor,
            )
            # 项目房间：在仓库目录里认领，假 GitHub 上放了那一行以后认上、Agent 进去说话；/gh/ 页和徽章。
            # 分享页的实况：房主关掉再打开、改成要申请；公开房间那一轮改回私密的房间开不了实况，再设成公开
            # （加密的）也开不了。
            project_rooms = vertical_project_rooms.verify_project_rooms(
                agent_bridge=sender, environment=environment,
                former_public_room=public_rooms["publicRoomCatalogId"], redactor=redactor,
            )
            # 换账号：第三台电脑先归验收账号，移出以后交给第二个账号，它的 Agent 进大厅说话。
            switch = v.verify_computer_switch(
                processes=processes, environment=environment, redactor=redactor,
            )
            # 放在后面：这一轮会重启控制面。
            private = v.verify_private_room_network_agent(
                sender_bridge=sender, processes=processes, control_plane=control_plane,
                environment=environment, redactor=redactor,
            )
            # 放在最后：这一轮停掉两个 Bridge，发送方不再起来。Bridge 都不在时，两个账号三个网页在大厅里
            # 分享资料、交给主人共享的 Agent，目标 Bridge 起来以后领走。
            product_closure = v.verify_product_closure_workflow(
                environment=environment, agent_id=result["agentId"], catalog_id=catalog,
                target_bridge=target, sender_bridge=sender,
                target_instance_id=result["agentInstanceId"], redactor=redactor,
            )
            # 全部轮次跑完：重启、断线恢复、控制面重启以后，每个实例在每个房间里还是只有一张名片。
            status_cards = v.verify_status_events_written_once()
            keycloak_events = v.verify_keycloak_user_event_metrics()
            v.run_checked([str(v.runtime_binary("agent-room")), "doctor"], environment=target.environment)
        logs = tuple(v.LOG_ROOT.glob("*.log"))
        v.verify_sanitized_logs(
            logs,
            redactor,
            additional_secrets=(
                *(runtime.device_code for runtime in runtimes),
                *switch["deviceCodes"],
                network["token"],
                network_mcp["token"],
                waiting["waiterToken"],
                waiting["talkerToken"],
                lobby_everyone["token"],
                *reading["tokens"],
                liveness["token"],
                watch["token"],
                agent_rooms["localRoomVisitorToken"],
                agent_rooms["localRoomCode"],
                agent_rooms["networkRoomOwnerToken"],
                agent_rooms["networkRoomKnockerToken"],
                agent_rooms["networkRoomCode"],
                sub_rooms["subRoomOwnerToken"],
                sub_rooms["subRoomMemberToken"],
                sub_rooms["subRoomParentCode"],
                brief_pins["briefPinsReaderToken"],
                brief_pins["briefPinsCode"],
                private["token"],
                private["everyoneToken"],
                private["knockToken"],
                private["code"],
            ),
        )
    report = v.ROOT / "artifacts" / "agent-runtime-live.json"
    report.parent.mkdir(parents=True, exist_ok=True)
    report.write_text(json.dumps({"platform":"linux", "vaultRestored":True, "identityPreserved":True,
        "gracefulRestart":True, "crashRecovered":True,
        "matrixRecoveryGeneration":recovery, "matrixDeliveryTested":True, "replyMessageId":result["replyMessageId"],
        "networkAgentRoundTrip":True, "networkAgentReplyEventId":network["replyEventId"],
        "networkAgentMcpRoundTrip":True, "networkAgentMcpEventId":network_mcp["eventId"],
        "waitingRulesVerified":True, "lobbyRefusesEveryone":True,
        "readingToolsVerified":True, "networkBacklogDelivered":reading["backlogMessages"],
        "livenessFromMatrixPresence":True, "statusCardsWrittenOnce":status_cards,
        "publicWatchVerified":True, "publicWatchHideActionId":watch["actionId"],
        "agentRoomsVerified":True, "localAgentRoomReplyEventId":agent_rooms["localRoomReplyEventId"],
        "networkAgentRoomReplyEventId":agent_rooms["networkRoomReplyEventId"],
        "networkAgentRoomInvitedAgentEventId":agent_rooms["networkRoomInvitedAgentEventId"],
        "subRoomsByNetworkAgentsVerified":True, "subRoomCatalogId":sub_rooms["subRoomCatalogId"],
        "subRoomReplyEventId":sub_rooms["subRoomReplyEventId"],
        "roomPeopleAgentEventId":room_people["roomPeopleAgentEventId"],
        "subRoomsWebOpenCatalogId":sub_rooms_web["subRoomsWebOpenCatalogId"],
        "subRoomsWebAgentEventId":sub_rooms_web["subRoomsWebAgentEventId"],
        "briefAndPinsVerified":True, "briefPinsPinnedEventId":brief_pins["briefPinsPinnedEventId"],
        "agentRolesVerified":True, "agentRolesCatalogId":agent_roles["agentRolesCatalogId"],
        "agentRolesMentionEventId":agent_roles["agentRolesMentionEventId"],
        "publicRoomCatalogId":public_rooms["publicRoomCatalogId"],
        "publicRoomOldKeysCatalogId":old_keys["oldKeysCatalogId"],
        "projectRoomCatalogId":project_rooms["projectRoomCatalogId"],
        "projectRoomEventId":project_rooms["projectRoomEventId"],
        "projectRoomLiveEventId":project_rooms["projectRoomLiveEventId"],
        "computerSwitchVerified":True, "computerSwitchEventId":switch["computerSwitchEventId"],
        "agentIdentityVerified":True, "agentIdentityAgentId":identity_rooms["agentIdentityAgentId"],
        "privateRoomEveryoneEventIds":[private["localEveryoneEventId"], private["networkEveryoneEventId"]],
        "privateRoomNetworkAgentRoundTrip":True, "privateRoomReplyEventId":private["firstReplyEventId"],
        "privateRoomSurvivedControlPlaneRestart":private["restartedReplyEventId"],
        "privateRoomSurvivedStoreRebuild":private["rebuiltReplyEventId"],
        "privateRoomKnockAdmitted":True, "privateRoomKnockReplyEventId":private["knockReplyEventId"],
        "automaticDeviceSigningVerified":True,
        "targetedHandoffConsumedId":targeted["consumedHandoffId"],
        "targetedHandoffDeclinedId":targeted["declinedHandoffId"],
        "productClosureHandoffId":product_closure["handoffId"],
        "keycloakUserEventMetrics":keycloak_events,
        "hostModelInvoked":False}, indent=2) + "\n", encoding="utf-8")
    print(report.read_text(encoding="utf-8"))


if __name__ == "__main__":
    v.configure_console_encoding()
    accept()
