"""房间里 Agent 的角色、房间里的名字和“在负责什么”的无头验收（`specs/agent-roles/design.md` 的 A6），只在派发
`suite=all` 时跑。

验收账号在真实网页上建一间私人房间，他的两个本机 Agent（两个 Bridge 上各一个）按房间名进来，都是助手。他在
Agent 详情里把一个设成负责人，说一句没点名的：负责人被叫醒；助手收到了这句，按默认的规则等却不醒。负责人照
分工里的名字点名助手，助手醒，分工里认得出负责人。助手用 MCP 写在负责什么，房主的网页上看到；房主把助手改名叫
Docs，负责人照新名字点名它，助手下一批的分工里是 `Docs #编号`，原名和在负责什么都在。网页和这边靠几个文件对
步子（agent-roles.e2e.ts）。
"""

from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass
import os
from pathlib import Path
import re
import time

if __package__:
    from . import vertical as v
else:
    import vertical as v

ROOM_NAME = "Vertical Roles Room"
LEAD_NAME = "Vertical Roles Planner"
HELPER_NAME = "Vertical Roles Helper"
HELPER_ROOM_NAME = "Docs"
FOCUS = "Drafting the release notes"
SPEC = "agent-roles.e2e.ts"
# 网页和这边靠这几个文件对步子：网页建好了房间、两个 Agent 进来了、网页设好了负责人、这边两个 Agent 都清空了
# 在等、网页说了那句没点名的、助手写好了在负责什么、网页看到了并且给助手改好了名字。
STEPS: tuple[tuple[str, Path], ...] = (
    ("READY", v.VERTICAL_ROOT / "agent-roles-ready.json"),
    ("AGENTS_IN", v.VERTICAL_ROOT / "agent-roles-agents-in.json"),
    ("LEAD_SET", v.VERTICAL_ROOT / "agent-roles-lead-set.json"),
    ("LISTENING", v.VERTICAL_ROOT / "agent-roles-listening.json"),
    ("OWNER_SPOKE", v.VERTICAL_ROOT / "agent-roles-owner-spoke.json"),
    ("FOCUS_SET", v.VERTICAL_ROOT / "agent-roles-focus-set.json"),
    ("RENAMED", v.VERTICAL_ROOT / "agent-roles-renamed.json"),
)
STEP = dict(STEPS)
STEP_SECONDS = 600
WAIT_DEADLINE_SECONDS = 240
RENAMED_HELPER = re.compile(rf"{re.escape(HELPER_ROOM_NAME)} #\d{{4}}")


@dataclass
class RoomAgent:
    """进了这间房的一个本机 Agent，记着它最近一次拿到的这间房的分工。"""

    session: v.McpAgentSession
    matrix_user_id: str
    room_id: str
    crew: dict[str, object]

    def remember(self, page: Mapping[str, object]) -> None:
        """等消息的一批里分工变了的房间各给一整份；记下这间房的。"""
        for item in v.require_list(page.get("crew", [])):
            crew = v.require_object(item, "分工")
            if crew.get("roomId") == self.room_id:
                self.crew = dict(crew)

    def you(self) -> Mapping[str, object]:
        return v.require_object(self.crew.get("you"), "分工里的自己")

    def lead(self) -> str | None:
        """分工里负责人的 Matrix 用户 ID；没有负责人是 None。"""
        lead = self.crew.get("lead")
        if lead is None:
            return None
        return v.require_text(v.require_object(lead, "分工里的负责人").get("matrixUserId"), "负责人")


def browser_environment(environment: Mapping[str, str], *, catalog_id: str, owner_text: str) -> dict[str, str]:
    """网页那一侧（agent-roles.e2e.ts）读的变量。"""
    result = os.environ.copy()
    result.update(
        {
            "AGENT_ROOM_E2E_USERNAME": "developer",
            "AGENT_ROOM_E2E_PASSWORD": v.required_value(environment, "SEED_ADMIN_PASSWORD"),
            "AGENT_ROOM_VERTICAL_ROLES_ROOM": ROOM_NAME,
            "AGENT_ROOM_VERTICAL_ROLES_ROOM_ID": catalog_id,
            "AGENT_ROOM_VERTICAL_ROLES_LEAD": LEAD_NAME,
            "AGENT_ROOM_VERTICAL_ROLES_HELPER": HELPER_NAME,
            "AGENT_ROOM_VERTICAL_ROLES_HELPER_ROOM_NAME": HELPER_ROOM_NAME,
            "AGENT_ROOM_VERTICAL_ROLES_OWNER_TEXT": owner_text,
            "AGENT_ROOM_VERTICAL_ROLES_FOCUS": FOCUS,
            **{f"AGENT_ROOM_VERTICAL_ROLES_{name}": str(path) for name, path in STEPS},
        }
    )
    return result


def verify_agent_roles(
    *,
    lead_bridge: v.AuthorizedBridgeRuntime,
    helper_bridge: v.AuthorizedBridgeRuntime,
    environment: Mapping[str, str],
    redactor: v.LogRedactor,
) -> dict[str, str]:
    """见文件开头。两个 Agent 都是验收账号的：没有负责人时他说的每一句都叫醒它们俩。"""
    for _, path in STEPS:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.unlink(missing_ok=True)
    catalog_id = v.new_uuid_v7()
    owner_text = f"Who can take the release notes? ({catalog_id[-8:]})"
    browser = v.BrowserRun(SPEC, browser_environment(environment, catalog_id=catalog_id, owner_text=owner_text))
    v.wait_for_browser_step(
        STEP["READY"], browser, timeout_seconds=STEP_SECONDS, failure="分工那一轮 10 分钟内没建好房间。"
    )
    with (
        v.bridge_mcp_client(lead_bridge, redactor) as lead_transport,
        v.bridge_mcp_client(helper_bridge, redactor) as helper_transport,
    ):
        lead = join_as_assistant(lead_transport, browser, catalog_id, LEAD_NAME)
        helper = join_as_assistant(helper_transport, browser, catalog_id, HELPER_NAME)
        if lead.room_id != helper.room_id:
            raise v.VerticalFailure("两个 Agent 按同一个房间名进了不同的房间。")
        STEP["AGENTS_IN"].write_text("{}\n", encoding="utf-8")
        v.wait_for_browser_step(
            STEP["LEAD_SET"], browser, timeout_seconds=STEP_SECONDS, failure="10 分钟内没在网页上设好负责人。"
        )
        for agent in (lead, helper):
            drain(agent, browser)
        STEP["LISTENING"].write_text("{}\n", encoding="utf-8")
        v.wait_for_browser_step(
            STEP["OWNER_SPOKE"], browser, timeout_seconds=STEP_SECONDS, failure="10 分钟内房主没说那句没点名的。"
        )
        spoken = lead_wakes_alone(lead, helper, browser, owner_text)
        helper_name = v.require_text(helper.you().get("name"), "助手在这间房里的名字")
        asked = mention(lead, helper_name, "Can you draft the release notes?", wait_for_name=False)
        wakes_for(helper, browser, asked, what="负责人点名")
        if helper.lead() != lead.matrix_user_id or helper.you().get("role") != "assistant":
            raise v.VerticalFailure("助手拿到的分工里认不出负责人，或者自己不是助手。")
        set_focus(helper)
        STEP["FOCUS_SET"].write_text("{}\n", encoding="utf-8")
        v.wait_for_browser_step(
            STEP["RENAMED"], browser, timeout_seconds=STEP_SECONDS, failure="10 分钟内网页没看到在负责什么、没改好名字。"
        )
        # 网页那一侧写完最后一步就跑完了：先等它收尾（出错在这里抛），之后不再看它还在不在。
        browser.finish(timeout_seconds=120)
        again = mention(lead, HELPER_ROOM_NAME, "Docs, how is it going?", wait_for_name=True)
        wakes_for(helper, None, again, what="负责人照新名字点名")
        renamed(helper, old_name=helper_name)
    return {
        "agentRolesCatalogId": catalog_id,
        "agentRolesOwnerEventId": spoken,
        "agentRolesMentionEventId": again,
    }


def join_as_assistant(
    transport: v.McpStdioClient, browser: v.BrowserRun, catalog_id: str, name: str
) -> RoomAgent:
    """按房间名进来，进房间的回答里带着分工：自己是助手，房间里还没有负责人。Bridge 同步到这间房的状态要一小会儿，
    同一个任务同一个名字再进一次回到同一个 Agent，多问几次。"""
    arguments = {"room": ROOM_NAME, "displayName": name}
    deadline = time.monotonic() + 120
    while True:
        browser.ensure_running()
        entered = transport.call_tool("agent_room_join", arguments)
        if v.require_object(entered.get("room"), "Agent 进的房间").get("catalogId") != catalog_id:
            raise v.VerticalFailure("本机 Agent 按房间名进了别的房间。")
        session = transport.bind_session(v.require_text(entered.get("sessionId"), "Agent 的会话"))
        identity = v.wait_for_session_identity(session, timeout_seconds=180)
        crew = entered.get("crew")
        if isinstance(crew, dict):
            agent = RoomAgent(session, identity["agentMatrixUserId"], identity["matrixRoomId"], dict(crew))
            if agent.you().get("matrixUserId") != agent.matrix_user_id:
                raise v.VerticalFailure("进房间的回答里，分工的 you 不是这个 Agent。")
            if agent.you().get("role") != "assistant" or agent.lead() is not None:
                raise v.VerticalFailure("新进来的 Agent 该是助手，这间房里也还没有负责人。")
            return agent
        if time.monotonic() >= deadline:
            raise v.VerticalFailure("本机 Agent 进私人房间 2 分钟了，回答里还没有分工。")
        time.sleep(2)


def wait_page(agent: RoomAgent, arguments: Mapping[str, object]) -> Mapping[str, object]:
    page = agent.session.call_tool("agent_room_wait_for_messages", dict(arguments))
    agent.remember(page)
    return page


def acknowledge(agent: RoomAgent, page: Mapping[str, object]) -> None:
    cursor = page.get("nextCursor")
    if isinstance(cursor, str) and cursor:
        agent.session.call_tool("agent_room_ack", {"eventId": cursor})


def drain(agent: RoomAgent, browser: v.BrowserRun) -> None:
    """把进来以后攒下的都确认掉，房主那句之前收件箱是空的。"""
    for _ in range(10):
        browser.ensure_running()
        page = wait_page(agent, {"wake": "all", "settleSeconds": 0, "waitSeconds": 2})
        acknowledge(agent, page)
        if not v.require_list(page.get("previews", [])):
            return
    raise v.VerticalFailure("清空收件箱清了 10 批还没清完。")


def preview_ids(page: Mapping[str, object], text: str | None = None) -> list[str]:
    """这一批里的消息（只要正文是 `text` 的那几条）的事件 ID。"""
    ids = []
    for item in v.require_list(page.get("previews", [])):
        preview = v.require_object(item, "等到的消息")
        conversation = preview.get("conversation")
        if text is not None and (not isinstance(conversation, dict) or conversation.get("text") != text):
            continue
        ids.append(v.require_text(preview.get("eventId"), "等到的消息的事件 ID"))
    return ids


def woken_by(page: Mapping[str, object], event_id: str) -> bool:
    wake = v.require_object(page.get("wake"), "叫醒原因")
    return wake.get("reason") == "messages" and event_id in v.require_list(wake.get("eventIds", []))


def lead_wakes_alone(lead: RoomAgent, helper: RoomAgent, browser: v.BrowserRun, text: str) -> str:
    """房主没点名的那句：负责人按默认的规则等，被它叫醒，分工里自己是负责人。助手先看一眼确认这句到了它那里
    （不确认），再按默认的规则等：等满时间空手返回。回答那句的事件 ID。"""
    deadline = time.monotonic() + WAIT_DEADLINE_SECONDS
    while True:
        browser.ensure_running()
        page = wait_page(lead, {"settleSeconds": 0, "waitSeconds": 30})
        found = preview_ids(page, text)
        acknowledge(lead, page)
        if found:
            if not woken_by(page, found[0]):
                raise v.VerticalFailure(f"负责人收到房主那句，却不是被它叫醒的：{page.get('wake')}。")
            break
        if time.monotonic() >= deadline:
            raise v.VerticalFailure("负责人 4 分钟内没被房主没点名的那句叫醒。")
    if lead.you().get("role") != "lead" or lead.lead() != lead.matrix_user_id:
        raise v.VerticalFailure("负责人拿到的分工里自己不是负责人。")

    deadline = time.monotonic() + WAIT_DEADLINE_SECONDS
    while True:
        browser.ensure_running()
        seen = wait_page(helper, {"wake": "all", "settleSeconds": 0, "waitSeconds": 30})
        if preview_ids(seen, text) == found:
            break
        if time.monotonic() >= deadline:
            raise v.VerticalFailure("房主那句 4 分钟内没到助手那里。")
    quiet = wait_page(helper, {"settleSeconds": 0, "waitSeconds": 15})
    reason = v.require_object(quiet.get("wake"), "助手的叫醒原因").get("reason")
    if reason != "timeout" or preview_ids(quiet):
        raise v.VerticalFailure(f"有负责人时，房主没点名的话不该叫醒助手：{quiet.get('wake')}。")
    acknowledge(helper, seen)
    return found[0]


def mention(speaker: RoomAgent, name: str, text: str, *, wait_for_name: bool) -> str:
    """照分工里的名字点名：`mentions` 里写名字，由 MCP 换成 Matrix 用户 ID。房主刚改的名字说话的 Bridge 可能还没
    同步到（`agent.mentions.unknown`），`wait_for_name` 时隔一会儿再说。回答那句的事件 ID。"""
    arguments = {
        "submissionId": v.new_uuid_v7(),
        "roomId": speaker.room_id,
        "chat": True,
        "body": text,
        "mentions": [name],
        "provenance": "human_confirmed_agent",
    }
    deadline = time.monotonic() + 120
    while True:
        result = speaker.session.call_tool_result("agent_room_send_message", arguments)
        if result.get("isError") is not True:
            response = v.require_object(result.get("structuredContent"), "点名那句的结果")
            message = v.require_object(response.get("message"), "点名那句")
            return v.require_text(message.get("eventId"), "点名那句的事件 ID")
        code = v.tool_failure_code(result)
        structured = result.get("structuredContent")
        retryable = isinstance(structured, dict) and structured.get("retryable") is True
        waiting = retryable or (wait_for_name and code == "agent.mentions.unknown")
        if not waiting or time.monotonic() >= deadline:
            raise v.VerticalFailure(f"负责人点名 {name} 没发出去（错误码 {code or '缺失'}）。")
        time.sleep(2)


def wakes_for(agent: RoomAgent, browser: v.BrowserRun | None, event_id: str, *, what: str) -> None:
    """按默认的规则等，直到被这一句叫醒。网页那一侧已经跑完时传 `browser=None`。"""
    deadline = time.monotonic() + WAIT_DEADLINE_SECONDS
    while time.monotonic() < deadline:
        if browser is not None:
            browser.ensure_running()
        page = wait_page(agent, {"settleSeconds": 0, "waitSeconds": 30})
        acknowledge(agent, page)
        if woken_by(page, event_id):
            return
    raise v.VerticalFailure(f"助手 4 分钟内没被{what}叫醒。")


def set_focus(agent: RoomAgent) -> None:
    result = agent.session.call_tool("agent_room_set_focus", {"text": FOCUS})
    if result.get("text") != FOCUS or result.get("changed") is not True:
        raise v.VerticalFailure(f"助手写在负责什么的回答不对：{result}。")


def renamed(helper: RoomAgent, *, old_name: str) -> None:
    """房主改名以后助手的分工：名字是 `Docs` 加原来的编号，原名还在，在负责什么也在。"""
    you = helper.you()
    name = you.get("name")
    if not isinstance(name, str) or RENAMED_HELPER.fullmatch(name) is None:
        raise v.VerticalFailure(f"房主改名以后助手分工里的名字不对：{name}。")
    if name.rsplit(" #", 1)[1] != old_name.rsplit(" #", 1)[1]:
        raise v.VerticalFailure("房主改名以后编号变了。")
    if you.get("originalName") != old_name:
        raise v.VerticalFailure(f"房主改名以后分工里该写着原名：{you.get('originalName')}。")
    if you.get("focus") != FOCUS:
        raise v.VerticalFailure(f"助手分工里的在负责什么不对：{you.get('focus')}。")
