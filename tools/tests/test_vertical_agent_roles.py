from __future__ import annotations

from collections.abc import Iterator, Mapping
from pathlib import Path
import re
import unittest
from unittest.mock import patch

from tools import vertical
from tools.vertical import VerticalFailure
from tools.vertical_agent_roles import (
    FOCUS,
    SPEC,
    STEPS,
    RoomAgent,
    browser_environment,
    lead_wakes_alone,
    mention,
    renamed,
)

ROOM = "!roles:test"
LEAD = "@lead:test"
HELPER = "@helper:test"


class FakeBrowser:
    def ensure_running(self) -> None:
        return None


class FakeSession:
    """照顺序回答等消息；发消息先回几次错误再成。记下每次调了什么。"""

    def __init__(
        self,
        pages: list[Mapping[str, object]] | None = None,
        sends: list[Mapping[str, object]] | None = None,
    ) -> None:
        self.pages: Iterator[Mapping[str, object]] = iter(pages or [])
        self.sends: Iterator[Mapping[str, object]] = iter(sends or [])
        self.calls: list[tuple[str, dict[str, object]]] = []

    def call_tool(self, name: str, arguments: Mapping[str, object]) -> Mapping[str, object]:
        self.calls.append((name, dict(arguments)))
        if name == "agent_room_wait_for_messages":
            return next(self.pages)
        return {}

    def call_tool_result(self, name: str, arguments: Mapping[str, object]) -> Mapping[str, object]:
        self.calls.append((name, dict(arguments)))
        return next(self.sends)


def crew(you: str, role: str, *, lead: str | None, name: str = "Helper #0042", **extra: object) -> dict[str, object]:
    return {
        "roomId": ROOM,
        "you": {"matrixUserId": you, "name": name, "role": role, **extra},
        **({"lead": {"matrixUserId": lead, "name": "Planner #0007", "role": "lead"}} if lead else {}),
        "agents": [],
        "guide": "",
    }


def agent(session: FakeSession, you: str, role: str = "assistant", lead: str | None = None) -> RoomAgent:
    return RoomAgent(session, you, ROOM, crew(you, role, lead=lead))  # type: ignore[arg-type]


def page(
    *texts: tuple[str, str],
    reason: str = "messages",
    woken: list[str] | None = None,
    crews: list[dict[str, object]] | None = None,
) -> dict[str, object]:
    return {
        "previews": [{"eventId": event, "conversation": {"text": text}} for event, text in texts],
        "wake": {"reason": reason, "eventIds": woken if woken is not None else [event for event, _ in texts]},
        "nextCursor": texts[-1][0] if texts else None,
        **({"crew": crews} if crews else {}),
    }


def acks(session: FakeSession) -> list[object]:
    return [arguments["eventId"] for name, arguments in session.calls if name == "agent_room_ack"]


class BrowserEnvironmentTests(unittest.TestCase):
    def test_网页用例读的变量都给了_对步子的文件是绝对路径(self) -> None:
        environment = browser_environment({"SEED_ADMIN_PASSWORD": "seed"}, catalog_id="room", owner_text="hi")
        spec = (vertical.ROOT / "apps" / "web" / "e2e-vertical" / SPEC).read_text(encoding="utf-8")
        wanted = set(re.findall(r"process\.env\.(AGENT_ROOM_[A-Z0-9_]+)", spec))
        self.assertEqual(
            {name for name in wanted if name.startswith("AGENT_ROOM_VERTICAL_ROLES_")},
            {
                "AGENT_ROOM_VERTICAL_ROLES_ROOM",
                "AGENT_ROOM_VERTICAL_ROLES_ROOM_ID",
                "AGENT_ROOM_VERTICAL_ROLES_LEAD",
                "AGENT_ROOM_VERTICAL_ROLES_HELPER",
                "AGENT_ROOM_VERTICAL_ROLES_HELPER_ROOM_NAME",
                "AGENT_ROOM_VERTICAL_ROLES_OWNER_TEXT",
                "AGENT_ROOM_VERTICAL_ROLES_FOCUS",
                *(f"AGENT_ROOM_VERTICAL_ROLES_{name}" for name, _ in STEPS),
            },
        )
        self.assertTrue(wanted <= environment.keys())
        self.assertEqual(environment["AGENT_ROOM_E2E_USERNAME"], "developer")
        self.assertEqual(environment["AGENT_ROOM_VERTICAL_ROLES_ROOM_ID"], "room")
        for name, path in STEPS:
            self.assertTrue(Path(environment[f"AGENT_ROOM_VERTICAL_ROLES_{name}"]).is_absolute())
            self.assertEqual(path.parent, vertical.VERTICAL_ROOT)


class RoomAgentTests(unittest.TestCase):
    def test_只记这间房的分工_负责人认_matrix_用户_id(self) -> None:
        helper = agent(FakeSession(), HELPER)
        self.assertIsNone(helper.lead())
        other = {**crew(HELPER, "assistant", lead="@else:test"), "roomId": "!other:test"}
        helper.remember({"crew": [other]})
        self.assertIsNone(helper.lead())
        helper.remember({"crew": [crew(HELPER, "assistant", lead=LEAD)]})
        self.assertEqual(helper.lead(), LEAD)
        helper.remember({"previews": []})
        self.assertEqual(helper.lead(), LEAD, "没带分工的一批不动记着的")


class LeadWakesAloneTests(unittest.TestCase):
    def run_round(self, lead_pages: list[dict[str, object]], helper_pages: list[dict[str, object]]) -> str:
        lead = agent(FakeSession(lead_pages), LEAD)
        helper = agent(FakeSession(helper_pages), HELPER)
        with patch("tools.vertical_agent_roles.time.sleep"):
            return lead_wakes_alone(lead, helper, FakeBrowser(), "hello")  # type: ignore[arg-type]

    def test_负责人被叫醒_助手收到了却不醒(self) -> None:
        lead_crew = crew(LEAD, "lead", lead=LEAD)
        found = self.run_round(
            [page(reason="timeout", woken=[]), page(("$owner", "hello"), crews=[lead_crew])],
            [page(("$owner", "hello"), reason="messages"), page(reason="timeout", woken=[])],
        )
        self.assertEqual(found, "$owner")

    def test_助手被叫醒就失败(self) -> None:
        with self.assertRaisesRegex(VerticalFailure, "不该叫醒助手"):
            self.run_round(
                [page(("$owner", "hello"), crews=[crew(LEAD, "lead", lead=LEAD)])],
                [page(("$owner", "hello")), page(("$owner", "hello"))],
            )

    def test_负责人分工里自己不是负责人就失败(self) -> None:
        with self.assertRaisesRegex(VerticalFailure, "自己不是负责人"):
            self.run_round([page(("$owner", "hello"))], [])

    def test_助手确认的是看一眼那一批(self) -> None:
        lead = agent(FakeSession([page(("$owner", "hello"), crews=[crew(LEAD, "lead", lead=LEAD)])]), LEAD)
        session = FakeSession([page(("$owner", "hello")), page(reason="timeout", woken=[])])
        helper = agent(session, HELPER)
        lead_wakes_alone(lead, helper, FakeBrowser(), "hello")  # type: ignore[arg-type]
        self.assertEqual(acks(session), ["$owner"])
        waits = [arguments for name, arguments in session.calls if name == "agent_room_wait_for_messages"]
        self.assertEqual(waits[0].get("wake"), "all")
        self.assertNotIn("wake", waits[1], "第二次按默认的规则等")


class MentionTests(unittest.TestCase):
    @staticmethod
    def sent() -> dict[str, object]:
        return {"structuredContent": {"message": {"eventId": "$asked", "state": "submitted"}}}

    @staticmethod
    def unknown() -> dict[str, object]:
        return {
            "isError": True,
            "structuredContent": {"code": "agent.mentions.unknown", "retryable": False},
        }

    def test_刚改的名字认不出时等一会儿再说(self) -> None:
        session = FakeSession(sends=[self.unknown(), self.sent()])
        with patch("tools.vertical_agent_roles.time.sleep"):
            event = mention(agent(session, LEAD), "Docs", "hi", wait_for_name=True)
        self.assertEqual(event, "$asked")
        mentions = [arguments["mentions"] for name, arguments in session.calls]
        self.assertEqual(mentions, [["Docs"], ["Docs"]])

    def test_不等名字时认不出就失败(self) -> None:
        session = FakeSession(sends=[self.unknown()])
        with self.assertRaisesRegex(VerticalFailure, "agent.mentions.unknown"):
            mention(agent(session, LEAD), "Docs", "hi", wait_for_name=False)


class RenamedTests(unittest.TestCase):
    def test_改名以后是新名字加原来的编号_原名和在负责什么都在(self) -> None:
        helper = agent(FakeSession(), HELPER)
        helper.crew = crew(HELPER, "assistant", lead=LEAD, name="Docs #0042", originalName="Helper #0042", focus=FOCUS)
        renamed(helper, old_name="Helper #0042")
        helper.crew = crew(HELPER, "assistant", lead=LEAD, name="Docs #0043", originalName="Helper #0042", focus=FOCUS)
        with self.assertRaisesRegex(VerticalFailure, "编号变了"):
            renamed(helper, old_name="Helper #0042")
        helper.crew = crew(HELPER, "assistant", lead=LEAD, name="Docs #0042", focus=FOCUS)
        with self.assertRaisesRegex(VerticalFailure, "原名"):
            renamed(helper, old_name="Helper #0042")


if __name__ == "__main__":
    unittest.main()
