#!/usr/bin/env python3
"""以失败关闭策略同步 Agent Room 的 Keycloak 登录与注册配置。"""

from __future__ import annotations

import copy
import json
import os
import re
from pathlib import Path
import smtplib
import ssl
import sys
from typing import Final
from urllib.error import HTTPError, URLError
from urllib.parse import quote, urlencode, urlsplit
from urllib.request import Request, urlopen


REALM: Final = "agent-room"
WEB_CLIENT_ID: Final = "agent-room-web"
# 删除账户时控制面用它删 Keycloak 里的登录账户：只开服务账号，只给 realm-management 的 manage-users。
ACCOUNT_ADMIN_CLIENT_ID: Final = "agent-room-account-admin"
REALM_MANAGEMENT_CLIENT_ID: Final = "realm-management"
ACCOUNT_ADMIN_ROLE: Final = "manage-users"
ADMIN_USERNAME: Final = "agent-room-admin"
REQUEST_TIMEOUT_SECONDS: Final = 20
USER_IDENTITY_ACTION_LIFESPAN_SECONDS: Final = 60 * 60
# 验证邮件的链接单独放到一天：注册完隔几个小时才去看信的人，点开时链接已经过期（生产错误汇总里
# 常见的 expired_code）。注册时已经设了密码，验证链接只确认地址；重设密码的链接照旧一小时。
VERIFY_EMAIL_LINK_LIFESPAN_SECONDS: Final = 24 * 60 * 60
VERIFY_EMAIL_LINK_ATTRIBUTE: Final = "actionTokenGeneratedByUserLifespan.verify-email"
# 身份镜像自带的登录与邮件主题；提供简体中文和英文，按浏览器语言选择。
# 默认语言只在浏览器语言不是这两种时兜底，与网页端一致用英文。
THEME: Final = "agent-room"
SUPPORTED_LOCALES: Final = ("zh-Hans", "en")
DEFAULT_LOCALE: Final = "en"
MINIMUM_PASSWORD_LENGTH: Final = 8
# 登录主题在没有客户端的错误页（邮件里过期的链接）上，用它给“回到 Agent Room”。
APP_URL_ATTRIBUTE: Final = "agentRoomAppUrl"
# Keycloak 26 开着邮箱验证时，注册页不收密码，验证完才让人设（RegistrationPassword.isVerifyEmail）。
# 在另一台设备上点验证链接、或者邮箱的链接扫描先点了的人，就停在“验证了却没有密码”上，登录不了。
# 维护者 2026-11-07 定了注册时就设密码：给注册流程里密码那一步配上它认的开关。Keycloak 把这个开关
# 标成了以后要去掉，所以同步时先问它还认不认，不认就失败（注册保持关闭）；升级镜像时先核对。
REGISTRATION_PASSWORD_PROVIDER: Final = "registration-password-action"
ALWAYS_SET_PASSWORD_ON_REGISTER_FORM: Final = "always_set_password_on_register_form"
REGISTRATION_PASSWORD_CONFIG_ALIAS: Final = "agent-room-password-on-register-form"
# 注册时要勾同意使用条款（specs/terms-of-use/design.md，App Store 审核规则 1.2）。注册流程里自带一步
# “Terms and conditions”，默认关着：设成必需以后注册页才有勾选框（模板里的 termsAcceptanceRequired），
# 没勾的由服务器拒收。必需动作“Terms and Conditions”也要开着，注册那一步才把同意的时间记在用户属性
# terms_and_conditions 上。它只是开着，不设成默认动作，也不加给已有的用户：已有的用户下次登录不会被拦下来。
REGISTRATION_TERMS_PROVIDER: Final = "registration-terms-and-conditions"
TERMS_REQUIRED_ACTION: Final = "TERMS_AND_CONDITIONS"


class ReconcileError(RuntimeError):
    """表示身份配置无法安全同步。"""


def require_environment(name: str) -> str:
    value = os.environ.get(name, "").strip()
    if not value or any(character in value for character in "\r\n\0"):
        raise ReconcileError(f"缺少或无效环境变量：{name}。")
    return value


def require_https_url(name: str, *, origin_only: bool) -> str:
    value = require_environment(name)
    parsed = urlsplit(value)
    invalid_path = origin_only and parsed.path not in {"", "/"}
    if (
        parsed.scheme != "https"
        or parsed.hostname is None
        or parsed.username is not None
        or parsed.password is not None
        or parsed.query
        or parsed.fragment
        or invalid_path
    ):
        expected_kind = "Origin" if origin_only else "URL"
        raise ReconcileError(f"{name} 必须是有效的 HTTPS {expected_kind}。")
    return value.rstrip("/") if origin_only else value


def read_secret(path: str, label: str) -> str:
    try:
        raw = Path(path).read_bytes()
    except OSError as error:
        raise ReconcileError(f"无法读取 {label} Secret。") from error
    if not raw or len(raw) > 4_096 or b"\0" in raw:
        raise ReconcileError(f"{label} Secret 无效。")
    try:
        value = raw.decode("utf-8").rstrip("\r\n")
    except UnicodeDecodeError as error:
        raise ReconcileError(f"{label} Secret 不是 UTF-8。") from error
    if not value or "\n" in value or "\r" in value:
        raise ReconcileError(f"{label} Secret 必须只有一行。")
    return value


def request(
    url: str,
    *,
    method: str = "GET",
    token: str | None = None,
    body: bytes | None = None,
    content_type: str | None = None,
) -> bytes:
    headers = {"Accept": "application/json"}
    if token is not None:
        headers["Authorization"] = f"Bearer {token}"
    if content_type is not None:
        headers["Content-Type"] = content_type
    operation = Request(url, data=body, headers=headers, method=method)
    try:
        with urlopen(operation, timeout=REQUEST_TIMEOUT_SECONDS) as response:
            return response.read()
    except HTTPError as error:
        raise ReconcileError(
            f"Keycloak 管理接口返回 HTTP {error.code}（{method}）。"
        ) from error
    except (URLError, TimeoutError, OSError) as error:
        raise ReconcileError(f"无法连接 Keycloak 管理接口（{method}）。") from error


def admin_token(base_url: str, password: str) -> str:
    payload = urlencode(
        {
            "grant_type": "password",
            "client_id": "admin-cli",
            "username": ADMIN_USERNAME,
            "password": password,
        }
    ).encode("ascii")
    raw = request(
        f"{base_url}/realms/master/protocol/openid-connect/token",
        method="POST",
        body=payload,
        content_type="application/x-www-form-urlencoded",
    )
    try:
        response = json.loads(raw)
    except json.JSONDecodeError as error:
        raise ReconcileError("Keycloak 管理令牌响应不是有效 JSON。") from error
    if not isinstance(response, dict) or not isinstance(response.get("access_token"), str):
        raise ReconcileError("Keycloak 管理令牌响应缺少 access_token。")
    return response["access_token"]


def load_realm(base_url: str, token: str) -> dict[str, object]:
    raw = request(
        f"{base_url}/admin/realms/{quote(REALM, safe='')}",
        token=token,
    )
    try:
        realm = json.loads(raw)
    except json.JSONDecodeError as error:
        raise ReconcileError("Keycloak Realm 响应不是有效 JSON。") from error
    if not isinstance(realm, dict):
        raise ReconcileError("Keycloak Realm 响应结构无效。")
    return realm


def realm_admin_url(base_url: str, *segments: str) -> str:
    path = "/".join(quote(segment, safe="") for segment in (REALM, *segments))
    return f"{base_url}/admin/realms/{path}"


def load_json(raw: bytes, label: str) -> object:
    try:
        return json.loads(raw)
    except json.JSONDecodeError as error:
        raise ReconcileError(f"Keycloak {label}响应不是有效 JSON。") from error


def find_client(base_url: str, token: str, client_id: str, label: str) -> dict[str, object] | None:
    """按 clientId 找客户端详情；没有返回 None，不唯一时报错。"""
    clients = load_json(
        request(
            f"{realm_admin_url(base_url, 'clients')}?clientId={quote(client_id, safe='')}",
            token=token,
        ),
        label,
    )
    if not isinstance(clients, list) or not all(isinstance(item, dict) for item in clients):
        raise ReconcileError(f"Keycloak {label}响应结构无效。")
    if not clients:
        return None
    if len(clients) != 1:
        raise ReconcileError(f"Keycloak {label}不唯一。")
    internal_id = clients[0].get("id")
    if not isinstance(internal_id, str) or not internal_id:
        raise ReconcileError(f"Keycloak {label}缺少内部 ID。")
    client = load_json(
        request(realm_admin_url(base_url, "clients", internal_id), token=token),
        f"{label}详情",
    )
    if not isinstance(client, dict) or client.get("id") != internal_id:
        raise ReconcileError(f"Keycloak {label}详情结构无效。")
    return client


def load_web_client(base_url: str, token: str) -> dict[str, object]:
    client = find_client(base_url, token, WEB_CLIENT_ID, "Web Client ")
    if client is None:
        raise ReconcileError("Keycloak Web Client 不存在或不唯一。")
    return client


def apply_account_admin_client_policy(
    client: dict[str, object], *, secret: str
) -> dict[str, object]:
    """删除账户用的客户端只能拿服务账号令牌：不能登录、不能用密码换令牌、没有回调地址。"""
    updated = copy.deepcopy(client)
    updated.update(
        {
            "clientId": ACCOUNT_ADMIN_CLIENT_ID,
            "name": "Agent Room account deletion",
            "enabled": True,
            "protocol": "openid-connect",
            "publicClient": False,
            "bearerOnly": False,
            "clientAuthenticatorType": "client-secret",
            "secret": secret,
            "serviceAccountsEnabled": True,
            "standardFlowEnabled": False,
            "implicitFlowEnabled": False,
            "directAccessGrantsEnabled": False,
            "redirectUris": [],
            "webOrigins": [],
        }
    )
    attributes = updated.get("attributes")
    attributes = dict(attributes) if isinstance(attributes, dict) else {}
    attributes["oauth2.device.authorization.grant.enabled"] = "false"
    updated["attributes"] = attributes
    return updated


def reconcile_account_admin_client(base_url: str, token: str, secret: str) -> None:
    """建好删除账户用的客户端，同步密钥，给它的服务账号 manage-users。"""
    label = "删除账户客户端"
    existing = find_client(base_url, token, ACCOUNT_ADMIN_CLIENT_ID, label)
    if existing is None:
        request(
            realm_admin_url(base_url, "clients"),
            method="POST",
            token=token,
            body=json.dumps(apply_account_admin_client_policy({}, secret=secret)).encode("utf-8"),
            content_type="application/json",
        )
        existing = find_client(base_url, token, ACCOUNT_ADMIN_CLIENT_ID, label)
        if existing is None:
            raise ReconcileError("Keycloak 删除账户客户端创建后仍找不到。")
    else:
        request(
            realm_admin_url(base_url, "clients", str(existing["id"])),
            method="PUT",
            token=token,
            body=json.dumps(apply_account_admin_client_policy(existing, secret=secret)).encode(
                "utf-8"
            ),
            content_type="application/json",
        )
    service_user = load_json(
        request(
            realm_admin_url(base_url, "clients", str(existing["id"]), "service-account-user"),
            token=token,
        ),
        "删除账户客户端的服务账号",
    )
    if not isinstance(service_user, dict) or not isinstance(service_user.get("id"), str):
        raise ReconcileError("Keycloak 删除账户客户端没有服务账号。")
    management = find_client(base_url, token, REALM_MANAGEMENT_CLIENT_ID, "realm-management ")
    if management is None:
        raise ReconcileError("Keycloak 领域里没有 realm-management 客户端。")
    mappings_url = realm_admin_url(
        base_url,
        "users",
        service_user["id"],
        "role-mappings",
        "clients",
        str(management["id"]),
    )
    mapped = load_json(request(mappings_url, token=token), "服务账号角色")
    if not isinstance(mapped, list):
        raise ReconcileError("Keycloak 服务账号角色响应结构无效。")
    if any(isinstance(role, dict) and role.get("name") == ACCOUNT_ADMIN_ROLE for role in mapped):
        return
    role = load_json(
        request(
            realm_admin_url(base_url, "clients", str(management["id"]), "roles", ACCOUNT_ADMIN_ROLE),
            token=token,
        ),
        f"{ACCOUNT_ADMIN_ROLE} 角色",
    )
    if not isinstance(role, dict) or role.get("name") != ACCOUNT_ADMIN_ROLE:
        raise ReconcileError(f"Keycloak 找不到 {ACCOUNT_ADMIN_ROLE} 角色。")
    request(
        mappings_url,
        method="POST",
        token=token,
        body=json.dumps([role]).encode("utf-8"),
        content_type="application/json",
    )


def apply_web_client_policy(
    client: dict[str, object],
    *,
    redirect_url: str,
    frontend_origin: str,
) -> dict[str, object]:
    updated = dict(client)
    updated.update(
        {
            "redirectUris": [redirect_url],
            "webOrigins": [frontend_origin],
            # 登录页出错时（比如邮件发不出去）给“回到 Agent Room”。
            "baseUrl": f"{frontend_origin}/",
            "standardFlowEnabled": True,
            "directAccessGrantsEnabled": False,
        }
    )
    return updated


def apply_registration_policy(
    realm: dict[str, object],
    *,
    enabled: bool,
    smtp: dict[str, str] | None,
) -> dict[str, object]:
    updated = dict(realm)
    updated.update(
        {
            "registrationAllowed": enabled,
            "registrationEmailAsUsername": True,
            "editUsernameAllowed": False,
            "duplicateEmailsAllowed": False,
            "loginWithEmailAllowed": True,
            "verifyEmail": True,
            "resetPasswordAllowed": True,
            "actionTokenGeneratedByUserLifespan": USER_IDENTITY_ACTION_LIFESPAN_SECONDS,
            "accessCodeLifespanUserAction": USER_IDENTITY_ACTION_LIFESPAN_SECONDS,
            "rememberMe": True,
            "bruteForceProtected": True,
        }
    )
    attributes = updated.get("attributes")
    attributes = dict(attributes) if isinstance(attributes, dict) else {}
    attributes[VERIFY_EMAIL_LINK_ATTRIBUTE] = str(VERIFY_EMAIL_LINK_LIFESPAN_SECONDS)
    updated["attributes"] = attributes
    if smtp is None:
        updated.pop("smtpServer", None)
    else:
        updated["smtpServer"] = smtp
    return updated


def password_policy(current: object) -> str:
    """保留运营者的其他密码规则；最短长度不低于 Agent Room 的要求。"""
    terms = [term.strip() for term in current.split(" and ")] if isinstance(current, str) else []
    kept = [term for term in terms if term and not term.startswith("length(")]
    lengths = [
        int(match.group(1))
        for term in terms
        if (match := re.fullmatch(r"length\((\d+)\)", term))
    ]
    length = max([MINIMUM_PASSWORD_LENGTH, *lengths])
    return " and ".join([f"length({length})", *kept])


def apply_presentation_policy(realm: dict[str, object]) -> dict[str, object]:
    updated = dict(realm)
    updated.update(
        {
            "loginTheme": THEME,
            "emailTheme": THEME,
            "internationalizationEnabled": True,
            "supportedLocales": list(SUPPORTED_LOCALES),
            "defaultLocale": DEFAULT_LOCALE,
            "passwordPolicy": password_policy(realm.get("passwordPolicy")),
        }
    )
    return updated


def apply_app_url(realm: dict[str, object], *, frontend_origin: str) -> dict[str, object]:
    """realm 的其他属性原样留着，只写上网页的地址。"""
    updated = dict(realm)
    attributes = realm.get("attributes")
    attributes = dict(attributes) if isinstance(attributes, dict) else {}
    attributes[APP_URL_ATTRIBUTE] = f"{frontend_origin}/"
    updated["attributes"] = attributes
    return updated


def apply_user_profile_policy(profile: dict[str, object]) -> dict[str, object]:
    """注册只要昵称：昵称存在 firstName，姓氏不再必填，也不向用户展示。"""
    updated = copy.deepcopy(profile)
    attributes = updated.get("attributes")
    if not isinstance(attributes, list):
        raise ReconcileError("Keycloak 用户资料结构无效。")
    by_name = {
        attribute.get("name"): attribute for attribute in attributes if isinstance(attribute, dict)
    }
    nickname = by_name.get("firstName")
    if nickname is None:
        raise ReconcileError("Keycloak 用户资料缺少 firstName。")
    nickname.setdefault("required", {"roles": ["admin", "user"]})
    surname = by_name.get("lastName")
    if surname is not None:
        surname.pop("required", None)
        surname["permissions"] = {"view": ["admin"], "edit": ["admin"]}
    return updated


def reconcile_user_profile(base_url: str, token: str) -> None:
    url = f"{base_url}/admin/realms/{quote(REALM, safe='')}/users/profile"
    try:
        profile = json.loads(request(url, token=token))
    except json.JSONDecodeError as error:
        raise ReconcileError("Keycloak 用户资料响应不是有效 JSON。") from error
    if not isinstance(profile, dict):
        raise ReconcileError("Keycloak 用户资料结构无效。")
    updated = apply_user_profile_policy(profile)
    if updated != profile:
        request(
            url,
            method="PUT",
            token=token,
            body=json.dumps(updated, ensure_ascii=False).encode("utf-8"),
            content_type="application/json",
        )


def load_admin_json(base_url: str, token: str, label: str, *segments: str) -> object:
    return load_json(request(realm_admin_url(base_url, *segments), token=token), label)


def registration_password_execution(executions: object) -> dict[str, object]:
    """注册流程里收密码的那一步：只能有一个，而且是必需的，不然注册页根本不收密码。"""
    matches = (
        [
            execution
            for execution in executions
            if isinstance(execution, dict)
            and execution.get("providerId") == REGISTRATION_PASSWORD_PROVIDER
        ]
        if isinstance(executions, list)
        else []
    )
    if len(matches) != 1:
        raise ReconcileError("Keycloak 注册流程里找不到唯一的密码那一步。")
    execution = matches[0]
    if execution.get("requirement") != "REQUIRED":
        raise ReconcileError("Keycloak 注册流程里密码那一步没有设成必需。")
    if not isinstance(execution.get("id"), str) or not execution["id"]:
        raise ReconcileError("Keycloak 注册流程里密码那一步缺少 ID。")
    return execution


def password_on_register_form(config: dict[str, object]) -> dict[str, object]:
    """开关打开，配置里别的项原样留着。"""
    updated = copy.deepcopy(config)
    values = updated.get("config")
    values = dict(values) if isinstance(values, dict) else {}
    values[ALWAYS_SET_PASSWORD_ON_REGISTER_FORM] = "true"
    updated["config"] = values
    updated.setdefault("alias", REGISTRATION_PASSWORD_CONFIG_ALIAS)
    return updated


def require_password_switch(base_url: str, token: str) -> None:
    description = load_admin_json(
        base_url,
        token,
        "注册密码配置说明",
        "authentication",
        "config-description",
        REGISTRATION_PASSWORD_PROVIDER,
    )
    properties = description.get("properties") if isinstance(description, dict) else None
    names = {item.get("name") for item in properties or [] if isinstance(item, dict)}
    if ALWAYS_SET_PASSWORD_ON_REGISTER_FORM not in names:
        raise ReconcileError("这个版本的 Keycloak 不再认“注册时就设密码”的开关，注册保持关闭。")


def reconcile_registration_password(base_url: str, token: str, realm: dict[str, object]) -> None:
    require_password_switch(base_url, token)
    flow = realm.get("registrationFlow")
    flow = flow if isinstance(flow, str) and flow else "registration"
    executions = ("authentication", "flows", flow, "executions")
    execution = registration_password_execution(
        load_admin_json(base_url, token, "注册流程", *executions)
    )
    config_id = execution.get("authenticationConfig")
    if isinstance(config_id, str) and config_id:
        current = load_admin_json(base_url, token, "注册密码配置", "authentication", "config", config_id)
        if not isinstance(current, dict):
            raise ReconcileError("Keycloak 注册密码配置结构无效。")
        updated = password_on_register_form(current)
        if updated != current:
            request(
                realm_admin_url(base_url, "authentication", "config", config_id),
                method="PUT",
                token=token,
                body=json.dumps(updated, ensure_ascii=False).encode("utf-8"),
                content_type="application/json",
            )
    else:
        request(
            realm_admin_url(base_url, "authentication", "executions", str(execution["id"]), "config"),
            method="POST",
            token=token,
            body=json.dumps(password_on_register_form({})).encode("utf-8"),
            content_type="application/json",
        )
    # 写完再读一遍：开关没落到这一步上就不开放注册。
    config_id = registration_password_execution(
        load_admin_json(base_url, token, "注册流程", *executions)
    ).get("authenticationConfig")
    saved = (
        load_admin_json(base_url, token, "注册密码配置", "authentication", "config", config_id)
        if isinstance(config_id, str) and config_id
        else None
    )
    values = saved.get("config") if isinstance(saved, dict) else None
    if not isinstance(values, dict) or values.get(ALWAYS_SET_PASSWORD_ON_REGISTER_FORM) != "true":
        raise ReconcileError("Keycloak 注册流程里密码那一步没配上开关。")


def registration_terms_execution(executions: object) -> dict[str, object]:
    """注册流程里同意使用条款的那一步：只能有一个。"""
    matches = (
        [
            execution
            for execution in executions
            if isinstance(execution, dict)
            and execution.get("providerId") == REGISTRATION_TERMS_PROVIDER
        ]
        if isinstance(executions, list)
        else []
    )
    if len(matches) != 1:
        raise ReconcileError("Keycloak 注册流程里找不到唯一的使用条款那一步，注册保持关闭。")
    execution = matches[0]
    if not isinstance(execution.get("id"), str) or not execution["id"]:
        raise ReconcileError("Keycloak 注册流程里使用条款那一步缺少 ID。")
    return execution


def terms_required_action(base_url: str, token: str) -> dict[str, object]:
    action = load_admin_json(
        base_url, token, "使用条款必需动作", "authentication", "required-actions", TERMS_REQUIRED_ACTION
    )
    if not isinstance(action, dict) or action.get("alias") != TERMS_REQUIRED_ACTION:
        raise ReconcileError("Keycloak 没有“Terms and Conditions”必需动作，注册保持关闭。")
    return action


def reconcile_registration_terms(base_url: str, token: str, realm: dict[str, object]) -> None:
    """注册页要勾同意使用条款，服务器验；同意的时间记在用户上。写完再读一遍，没落上就不开放注册。"""
    flow = realm.get("registrationFlow")
    flow = flow if isinstance(flow, str) and flow else "registration"
    executions = ("authentication", "flows", flow, "executions")
    # 两样都先读到再写：缺一样就什么都不动。
    action = terms_required_action(base_url, token)
    execution = registration_terms_execution(
        load_admin_json(base_url, token, "注册流程", *executions)
    )
    if action.get("enabled") is not True:
        # 管理接口照整份写回（名字、默认动作、先后、配置），所以拿读到的那份只改 enabled。
        request(
            realm_admin_url(base_url, "authentication", "required-actions", TERMS_REQUIRED_ACTION),
            method="PUT",
            token=token,
            body=json.dumps({**action, "enabled": True}, ensure_ascii=False).encode("utf-8"),
            content_type="application/json",
        )
    if execution.get("requirement") != "REQUIRED":
        # 同上：管理接口拿回答里的 priority 覆盖这一步的先后，所以原样带回去，只改 requirement。
        request(
            realm_admin_url(base_url, *executions),
            method="PUT",
            token=token,
            body=json.dumps({**execution, "requirement": "REQUIRED"}, ensure_ascii=False).encode(
                "utf-8"
            ),
            content_type="application/json",
        )
    if terms_required_action(base_url, token).get("enabled") is not True:
        raise ReconcileError("Keycloak 的“Terms and Conditions”必需动作没打开。")
    saved = registration_terms_execution(load_admin_json(base_url, token, "注册流程", *executions))
    if saved.get("requirement") != "REQUIRED":
        raise ReconcileError("Keycloak 注册流程里使用条款那一步没设成必需。")


def update_realm(base_url: str, token: str, realm: dict[str, object]) -> None:
    request(
        f"{base_url}/admin/realms/{quote(REALM, safe='')}",
        method="PUT",
        token=token,
        body=json.dumps(realm, ensure_ascii=False).encode("utf-8"),
        content_type="application/json",
    )


def update_web_client(base_url: str, token: str, client: dict[str, object]) -> None:
    client_id = client.get("id")
    if not isinstance(client_id, str) or not client_id:
        raise ReconcileError("Keycloak Web Client 缺少内部 ID。")
    request(
        f"{base_url}/admin/realms/{quote(REALM, safe='')}/clients/"
        f"{quote(client_id, safe='')}",
        method="PUT",
        token=token,
        body=json.dumps(client, ensure_ascii=False).encode("utf-8"),
        content_type="application/json",
    )


def smtp_settings(password: str) -> dict[str, str]:
    encryption = require_environment("AGENT_ROOM_SMTP_ENCRYPTION")
    if encryption not in {"starttls", "ssl"}:
        raise ReconcileError("SMTP 加密方式只允许 starttls 或 ssl。")
    return {
        "host": require_environment("AGENT_ROOM_SMTP_HOST"),
        "port": require_environment("AGENT_ROOM_SMTP_PORT"),
        "from": require_environment("AGENT_ROOM_SMTP_FROM_ADDRESS"),
        "fromDisplayName": require_environment("AGENT_ROOM_SMTP_FROM_DISPLAY_NAME"),
        "auth": "true",
        "user": require_environment("AGENT_ROOM_SMTP_USERNAME"),
        "password": password,
        "starttls": "true" if encryption == "starttls" else "false",
        "ssl": "true" if encryption == "ssl" else "false",
    }


def verify_smtp_transport(settings: dict[str, str]) -> None:
    try:
        port = int(settings["port"])
    except (KeyError, ValueError) as error:
        raise ReconcileError("SMTP 端口无效。") from error
    context = ssl.create_default_context()
    try:
        if settings["ssl"] == "true":
            with smtplib.SMTP_SSL(
                settings["host"],
                port,
                timeout=REQUEST_TIMEOUT_SECONDS,
                context=context,
            ) as client:
                client.login(settings["user"], settings["password"])
                client.noop()
        else:
            with smtplib.SMTP(
                settings["host"], port, timeout=REQUEST_TIMEOUT_SECONDS
            ) as client:
                client.ehlo()
                client.starttls(context=context)
                client.ehlo()
                client.login(settings["user"], settings["password"])
                client.noop()
    except (OSError, smtplib.SMTPException, ssl.SSLError) as error:
        raise ReconcileError("SMTP TLS 连接或身份验证失败，注册保持关闭。") from error


def reconcile() -> None:
    mode = require_environment("AGENT_ROOM_IDENTITY_REGISTRATION_MODE")
    if mode not in {"closed", "open-email"}:
        raise ReconcileError("身份注册模式无效。")
    base_url = require_environment("AGENT_ROOM_KEYCLOAK_INTERNAL_URL").rstrip("/")
    admin_password = read_secret(
        require_environment("AGENT_ROOM_KEYCLOAK_ADMIN_PASSWORD_FILE"),
        "Keycloak 管理员密码",
    )
    token = admin_token(base_url, admin_password)
    realm = load_realm(base_url, token)

    # 每次同步先关闭注册，后续任一步失败都不会留下半可用的注册入口。
    closed_realm = apply_presentation_policy(
        apply_registration_policy(realm, enabled=False, smtp=None)
    )
    update_realm(base_url, token, closed_realm)
    reconcile_user_profile(base_url, token)
    redirect_url = require_https_url("AGENT_ROOM_OIDC_REDIRECT_URL", origin_only=False)
    frontend_origin = require_https_url("AGENT_ROOM_FRONTEND_ORIGIN", origin_only=True)
    closed_realm = apply_app_url(closed_realm, frontend_origin=frontend_origin)
    update_realm(base_url, token, closed_realm)
    web_client = load_web_client(base_url, token)
    update_web_client(
        base_url,
        token,
        apply_web_client_policy(
            web_client,
            redirect_url=redirect_url,
            frontend_origin=frontend_origin,
        ),
    )
    reconcile_account_admin_client(
        base_url,
        token,
        read_secret(
            require_environment("AGENT_ROOM_KEYCLOAK_ACCOUNT_ADMIN_CLIENT_SECRET_FILE"),
            "删除账户客户端",
        ),
    )
    if mode == "closed":
        print("Keycloak 公开注册已关闭。")
        return

    smtp_password = read_secret(
        require_environment("AGENT_ROOM_SMTP_PASSWORD_FILE"),
        "SMTP 密码",
    )
    smtp = smtp_settings(smtp_password)
    verify_smtp_transport(smtp)
    # 注册关着时用不到它，只在开放前配上；Keycloak 不认了就停在这里，注册保持关闭。
    reconcile_registration_password(base_url, token, closed_realm)
    # 使用条款也一样：注册页上没有勾选框就不开放注册。
    reconcile_registration_terms(base_url, token, closed_realm)
    open_realm = apply_registration_policy(closed_realm, enabled=True, smtp=smtp)
    update_realm(base_url, token, open_realm)
    print("Keycloak 邮箱验证注册已开放。")


def main() -> int:
    try:
        reconcile()
    except ReconcileError as error:
        print(str(error), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
