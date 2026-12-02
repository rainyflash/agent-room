"""注册页（Keycloak 主题）不让提交发信服务不收的邮箱地址。"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REGISTER_PAGE = ROOT / "infra/identity/themes/agent-room/login/register.ftl"


class RegisterPageTests(unittest.TestCase):
    def test_email_needs_a_domain_suffix(self) -> None:
        field = re.search(r'<input id="email".*?/>', REGISTER_PAGE.read_text(encoding="utf-8"), re.S)
        assert field is not None
        pattern = re.search(r'pattern="([^"]+)"', field.group(0))
        assert pattern is not None
        # 2026-11-02 生产上发信服务拒收的就是 @ 后面只有数字的地址（agent-room-ops#62）。
        for refused in ("name@1234", "name@example", "name@example.c", "name@example."):
            self.assertIsNone(re.fullmatch(pattern.group(1), refused), refused)
        for accepted in ("name@example.com", "a.b+c@sub.example.co", "developer@agent-room.test"):
            self.assertIsNotNone(re.fullmatch(pattern.group(1), accepted), accepted)
        self.assertIn('msg("invalidEmailMessage")', field.group(0))

    def test_terms_checkbox_is_what_keycloak_validates_and_records(self) -> None:
        # 使用条款（specs/terms-of-use/design.md）：只在注册流程里那一步开着时出现；字段名是
        # RegistrationTermsAndConditions 验的 termsAccepted；不写 value，勾上交的是 on，
        # RegistrationUserCreation 认到 on 才记同意的时间。
        page = REGISTER_PAGE.read_text(encoding="utf-8")
        block = re.search(r"<#if termsAcceptanceRequired\?\?>.*?</#if>\s*</div>\s*</#if>", page, re.S)
        assert block is not None
        checkbox = re.search(r'<input id="termsAccepted".*?/>', block.group(0), re.S)
        assert checkbox is not None
        self.assertIn('name="termsAccepted"', checkbox.group(0))
        self.assertIn('type="checkbox"', checkbox.group(0))
        self.assertIn("required", checkbox.group(0))
        self.assertNotIn("value=", checkbox.group(0))
        self.assertIn("messagesPerField.existsError('termsAccepted')", block.group(0))
        # 链到网页域名上的条款和隐私说明，新标签页打开，不丢正在填的表。
        self.assertIn('href="${appUrl}terms" target="_blank"', block.group(0))
        self.assertIn('href="${appUrl}privacy" target="_blank"', block.group(0))
        self.assertIn("realm.attributes[\"agentRoomAppUrl\"]", block.group(0))
        # 页面在这个块以外不再用 Keycloak 自带的那一段（它的样式和我们的对不上）。
        self.assertNotIn("registerCommons", page)

    def test_terms_copy_exists_in_both_languages(self) -> None:
        messages = ROOT / "infra/identity/themes/agent-room/login/messages"
        keys = ("arTermsAccept", "arTermsHint", "arTermsLink", "arPrivacyLink", "termsAcceptanceRequired")
        for name in ("messages_en.properties", "messages_zh_Hans.properties"):
            defined = {
                line.split("=", 1)[0]
                for line in (messages / name).read_text(encoding="utf-8").splitlines()
                if "=" in line and not line.startswith("#")
            }
            for key in keys:
                self.assertIn(key, defined, f"{name} {key}")
        hint = (messages / "messages_en.properties").read_text(encoding="utf-8")
        self.assertIn("no tolerance for objectionable content or abusive users", hint)


if __name__ == "__main__":
    unittest.main()
