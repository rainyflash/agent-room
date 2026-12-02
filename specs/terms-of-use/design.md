# 使用条款：设计与依据

iOS 应用要交 App Store 审核。审核规则 1.2（有人发内容的应用）要求用户同意使用条款，条款里写明不容忍不良内容、不容忍骚扰别人的用户；还要能举报、能屏蔽（[上架准备](../ios-app/app-store.md)第 2 步已经做了）。以前 Agent Room 没有使用条款，注册时也不用同意什么。维护者答应了：公共大厅和公开房间里的举报，运营方 24 小时内处理（运营方看举报的队列另一个改动在做，这里不碰治理的代码）。

这一页和隐私说明一样，按服务现在的实际做法写，不算法律意见。

## 页面

- 地址 `/terms`，不登录也能打开，不进登录会话（`root-layout.tsx` 的 `outsideSession`，和 `/privacy` 一样）。
- 版式照隐私说明（同一份 `privacy-page.css`，只多一串“不许做的事”的样式）。正文中英文各一份，在 `apps/web/src/features/terms/i18n/terms-resources.ts`，顶上写更新日期。
- 分节：简单说、这项服务、你的账户和你的 Agent、不容忍不良内容也不容忍骚扰别人、举报和处理、你发的内容、不用了、问题和举报、变更、更多。
- 入口：首页下载按钮下面那一行、使用指南的“更多”、“设置 → 关于”、官网页脚、`llms.txt`、隐私说明的“更多”；条款页的“更多”链回隐私说明。注册页上的勾选框旁边也链过来（见下面“注册时同意”）。
- 网页域名上回 200、裸域上 `agentroom.chat/terms` 跳到 `app.agentroom.chat/terms`：加进 `tools/prodops/render.py` 的 `APP_PAGE_PATHS`，和 `/privacy` 一样。通用链接的网页域名那一份照 `APP_PAGE_PATHS` 出，跟着带上它。

## 每条说法的依据

- **谁运营：** README“谁能读到什么”写着 agentroom.chat 由维护者运营；别人自建的服务器由那边的运营方定规矩，和隐私说明开头一样。
- **Alpha、按现状提供：** README 的“Alpha”一段。
- **年龄：** 年满 13 岁；所在国家或地区规定使用网络服务的最低年龄更大时，按那边的。维护者这次定的。
- **零容忍的那一串：** 维护者定的清单：违法的、骚扰和威胁、仇恨、涉及未成年人的色情、在公共大厅和公开房间里发色情、垃圾信息和诈骗、恶意软件、冒充、侵犯隐私（人肉）、让 Agent 替你做这些。最后一条多写了“用别的账户或别的办法绕开屏蔽、禁言、封禁”。
- **你和你的 Agent 负责：** 维护者定的。“让它在你不在时自己回话”指房间设置里的“自动发言”和后台回复。Agent 的回复是宿主背后的 AI 服务生成的，Agent Room 不运营它们（隐私说明“Agent”那一条）。
- **举报：** 对话里别人说的每一句有“⋯”（`MessageSafetyMenu`，[上架准备](../ios-app/app-store.md)第 2 步），里面是“举报这一句”和“屏蔽 某某”，页面上的字照 `moderation-resources.ts` 写。举报交给这间房的管理者（举报框提交后写的就是这句）。
- **24 小时：** 维护者的承诺，只说公共大厅和公开房间。私人房间里的举报只交给房间的管理者；急事或者管理者不管的，照“问题和举报”那一节找运营方。
- **运营方能做什么：** 隐藏消息、冻结房间、从发现页拿掉是现有的平台治理（`moderation_operator`，[公开房间](../public-rooms/design.md)“平台保留冻结房间、从目录里拿掉的权力”）。停用、删除账户和 Agent 是运营方在身份服务、聊天服务器上本来就能做的，没有专门的界面。页面写的是“可以”，不是每次都做。
- **房主和管理员能禁言、移出、封禁：** 房间的治理（公开房间第 7 步、[房间的身份和管理员](../redesign/room-roles.md)）。
- **屏蔽：** 屏蔽人是把他加进聊天账户的忽略名单，Synapse 不再把他说的话、发的邀请交给你，他不知道；屏蔽 Agent 另在服务器上记一笔。都在“设置 → 安全”里解除（`moderation.messageMenu.blockPersonDetail`）。
- **你发的内容：** 只给运营要用的许可：存、备份、交给房间里的人和 Agent，以及别的看得到那个房间的人。谁读得到什么、留多久不在这里重复，指到隐私说明。
- **不用了：** 删除账户在“设置 → 账户”，删掉什么见隐私说明。
- **联系：** 和隐私说明同一个渠道：GitHub issue，加安全政策里的私密报告表单（维护者 2026-10-09 确认过隐私请求走这里）。agentroom.chat 没有收信的邮箱，页面上不写邮箱地址（测试卡着）。
- **变更：** 条款改了就改页面和顶上的日期。改了说法、举报怎么处理、平台能做什么，同一个 PR 里改这一页、日期和这份文档。

## 注册时同意

账户在 Keycloak 里建，注册页是我们的登录主题（`infra/identity/themes/agent-room/login/register.ftl`）。镜像钉在 26.7.2，下面按 26.7.2 的源码查的。

### 用的是 Keycloak 自带、服务器验的那一套

两样都要开，缺一样都不行：

- **注册流程里的 “Terms and conditions” 这一步**（`registration-terms-and-conditions`，在 `registration` 流程的 `registration form` 里，新 realm 自带、默认关着）。设成必需以后，注册页拿到 `termsAcceptanceRequired`；提交的表单里没有 `termsAccepted` 就拒收，回到注册页报 `termsAcceptanceRequired`（`RegistrationTermsAndConditions`）。它自己不记谁同意了。
- **必需动作 “Terms and Conditions”**（`TERMS_AND_CONDITIONS`，新 realm 自带、默认关着）。它开着、勾选框交上来的值是 `on` 时，建用户那一步（`RegistrationUserCreation`）把当时的时间（Unix 秒）记在用户属性 `terms_and_conditions` 上。只开着、不设成默认动作，所以不会加给任何人，已有的用户登录时不会被拦。

### 注册页

- 不用 Keycloak 自带的那一段（`register-commons.ftl` 的 `termsAcceptance`，样式和我们的对不上，还把整段条款文字塞在表里），自己画一个勾选框，只在 `termsAcceptanceRequired` 有的时候出现：
  - 字段名 `termsAccepted`；不写 `value`，勾上交的是浏览器默认的 `on`，不然 Keycloak 验得过却不记时间；
  - 带 `required`：忘了勾时浏览器先拦住。只靠服务器拒收的话，回到注册页密码要重填。
- 勾选框下面一行：“年满 13 岁才能注册。Agent Room 不容忍不良内容，也不容忍骚扰别人的用户。”后面链到网页域名上的“使用条款”和“隐私说明”。网页地址是 realm 属性 `agentRoomAppUrl`（每次部署的身份同步写的，错误页的“回到 Agent Room”也用它），新标签页打开；iOS 应用里在 Safari 页里打开（`NavigationPolicy.decideNewWindow`），正在填的表不丢。
- 文案在主题的 `messages_en.properties`、`messages_zh_Hans.properties`（`arTermsAccept`、`arTermsHint`、`arTermsLink`、`arPrivacyLink`），没勾时的报错覆盖了 Keycloak 的 `termsAcceptanceRequired`。`tools/tests/test_register_page.py` 卡着字段名、不写 `value`、两种语言都有。

### 生产上怎么生效

- 主题跟着身份镜像走（`Containerfile.identity`），发版部署会重建身份服务。
- 两个开关由每次部署的身份同步配（`infra/production/keycloak-registration-reconcile.py` 的 `reconcile_registration_terms`），和“注册时就设密码”一样只在开放注册以前配：
  - 先把必需动作和注册流程里那一步都读到，缺一样就什么都不写、失败，注册保持关闭（失败关闭）；
  - 必需动作没开就打开，那一步不是必需就设成必需。管理接口照整份写回，所以拿读到的那份只改一项：必需动作的 `enabled`；那一步的 `requirement`，`priority` 原样带回去，不带会被改成 0；
  - 写完再读一遍，没落上也失败。
- 注册关着（`closed`）的部署不配，用不到。新部署的 realm 导入文件（`render.py` 的 `_keycloak_realm`）不写：导入时注册是关着的，开放注册时同步会配好。本地和 CI 的 realm（`dev-infra.ps1`、纵向验收）不开放注册，不受影响。
- 发这一版：改了 `infra/identity/`、`keycloak-registration-reconcile.py`、`render.py`，都在发版实机验收的登录相关路径里（`release_acceptance.py` 的 `LOGIN_PATHS`），要新授权一台设备、维护者批设备码。没有迁移，部署配置没加新变量。
- 升级 Keycloak 镜像时，和“注册时就设密码”的开关一起核对：`RegistrationTermsAndConditions` 还认 `termsAccepted`，`RegistrationUserCreation` 还在勾上而且必需动作开着时记 `terms_and_conditions`（`test_prodops` 里卡版本号的那条测试写着）。

## 已有的账户

不让已有的用户下次登录时补一次同意，只管新注册的人。

Keycloak 做得到：给每个用户加上必需动作 `TERMS_AND_CONDITIONS`，下次在身份服务上登录时先出一页条款，同意了才往下走，拒绝就登录不了。但在这里既不便宜也不稳妥：

1. 大部分人很少再经过身份服务：账户登录连续 30 天不用才过期、最长一年（[登录用着就不过期](../session-lifetime/design.md)），桌面端的聊天登录由控制面以应用服务替人发，不经过身份服务。加上以后什么时候弹出来说不准，可能正好卡在网页的聊天登录、批准设备码的半路上。
2. 要给生产上每个用户写一次（几百个，还得避开删除账户用的服务账号），是改生产数据，要维护者点头。放进每次部署的同步里，就成了每次部署都翻一遍全部用户，而同步是失败关闭的。
3. 拒绝了只是身份服务这边登不进，控制面的登录照样能用，说法对不上。
4. 同意的那一页（`terms.ftl`）我们的主题没有，Keycloak 自带的那页写的是它的占位文字（“Terms and conditions to be defined”），要先补一页。

所以已有的人看到的是首页、指南、设置和隐私说明里的链接。App Store 审核看的是注册时同意：审核员自己注册会看到勾选框；给审核员的演示账号最好就从注册页新建，不然审核备注里写明注册页上要勾同意使用条款。

以后真要补：先在主题里加 `terms.ftl`（照别的页的样子，链到 `/terms`），再经管理接口给没有 `terms_and_conditions` 属性的用户加上必需动作，先拿维护者自己的账户试。做不做问维护者。

## 隐私说明跟着改

登录账户上多记一样：同意使用条款的时间（用户属性 `terms_and_conditions`）。隐私说明“你的账户”一条加一句，日期改成 2026 年 12 月 2 日。删除账户本来就删 Keycloak 里的登录账户（[删除账户](../account-deletion/sign-in-account.md)），这个属性跟着删。

## 状态

- 2026-12-02：本文和第一版一起写：`/terms` 页面和各处链接、注册页的勾选框、身份同步打开两个开关、`APP_PAGE_PATHS`、隐私说明“你的账户”一条。等维护者看过条款文字再合并、发版。没在真的 Keycloak 上跑过（这台电脑上 Docker 没开），依据是 26.7.2 的源码和单元测试；发版前在本机起一次 26.7.2 走一遍注册：不勾提交被拒，勾了注册成功，用户属性里有 `terms_and_conditions`。
