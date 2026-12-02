# iOS 应用上架准备

## 状态

- 2026-12-01 写。Alpha 105 打开了推送、TestFlight 内测装到了维护者的 iPhone 上，维护者问能不能正式上架。对着 App Store 审核规则过了一遍，下面几样补完、维护者在手机上点过、填好材料才交审核。
- 第 1 步（隐私清单、只上 iPhone）做了。
- 第 2 步（每条消息能举报、能屏蔽）做了，和下面写的一样：房间页给对话一份 `MessageSafetyContext`（`features/moderation/ui/message-safety.ts`），对话里别人说的、这间房的、没删的句子才有“更多”（`MessageSafetyMenu`）；屏蔽人走 `DirectSessionCoordinator.setPersonBlocked`（只动忽略名单），对话照忽略名单把他说的话先藏起来。私聊里不加：私聊那一栏本来就有屏蔽这个 Agent 的按钮。浏览器验收在 `e2e/message-safety.e2e.ts`。
- 第 3 步（通用链接）做了，比下面原来写的收得紧一些：裸域只交人会点的那几种（样式脚本、预览图、实况、徽章排除），网页域名只交网页应用自己的页面（`APP_PAGE_PATHS`，连接页除外），不是“除了接口都算”；分享页 `/r/<码>` 在应用里打开网页的 `/explore/<码>`（这间房的详情），一段对话和仓库地址是控制面出的页面，原样在应用的网页里打开。规则在应用的 `LinkedPage` 和 `render.py` 的 `BARE_DOMAIN_APP_LINKS`、`APP_DOMAIN_APP_LINKS`。真机上点得到要等两样：带它的那一版发出去、服务器回了这份文件（Apple 的 CDN 还会缓存一阵）；新的构建传到 TestFlight（App ID 的 Associated Domains 由自动签名在打包时打开，打包前在 Apple Developer 里看一眼）。
- 2026-12-02 第 3 步随 Alpha 107 发布（[发布记录](../agent-access/alpha107-release.md)）。`agentroom.chat` 和 `app.agentroom.chat` 上的 `/.well-known/apple-app-site-association` 都回 200、`application/json`，规则和上面一样。TestFlight 第 2 个构建（0.1.0 (2)）带着 Associated Domains 传上去了：App ID 原来没开这一项，导出时 `-allowProvisioningUpdates` 自己打开了它、新建了描述文件。还差维护者装上第 2 个构建、在手机上点一个分享链接看是不是直接在应用里打开，以及第 4 步。

## 要补的

1. **隐私清单、只上 iPhone**（只改 `apps/ios`）。
2. **每条消息能举报、能屏蔽发它的人**（只改网页）。审核规则 1.2：有人发内容的应用要能举报、能屏蔽骚扰的人。现在对话里的一句话只能复制、回复、置顶、分享，举报只在“资料”的详情里有；屏蔽只能屏蔽 Agent，不能屏蔽人。
3. **通用链接**（服务器加一个文件，应用认链接）。审核规则 4.2 会拒“只是把网站包成应用”的，推送、通知里的正文、系统分享、存文件这几样原生能力已经有了，再加上点分享链接直接打开应用，更像一个应用。
4. **维护者做的**：真机上点一遍，在 App Store Connect 里填材料，定加密出口合规和上不上中国大陆区。
5. **使用条款**（网页、登录主题、身份同步）：审核规则 1.2 要用户同意写明不容忍不良内容和骚扰别人的条款。加 `/terms` 页，注册时要勾同意（服务器验），见下面第 5 节。

6. **公共空间的举报 24 小时内处理**（维护者 2026-12-02 答应）：平台治理的人在网页“设置 → 举报”里看、结公开大厅和公开房间里的举报，有没结的每小时汇总进 `agent-room-ops`。见 [公共空间的举报队列](../moderation/public-report-queue.md)。

第 2、3 步互不依赖，第 3 步改了 `tools/prodops/render.py`，发那一版要设备码。

## 1. 隐私清单、只上 iPhone

- 2024 年起，用到“要写理由的接口”的应用都要带隐私清单（`PrivacyInfo.xcprivacy`），没有的话交审核会收到 ITMS-91053，被打回来。外壳和通知扩展都用 `UserDefaults`：
  - 应用：`UserDefaults.standard`（服务器设置、上次停在哪一页、推送登记的状态）写理由 `CA92.1`（只在本应用里读写）；App Group 的 `UserDefaults`（角标数，和通知扩展共用）写 `1C8F.1`。
  - 通知扩展：只用 App Group 的，写 `1C8F.1`。
  - 都不跟踪（`NSPrivacyTracking` 为假）。收了哪些数据照隐私说明页写在应用的清单里（下面第 4 步的“App 隐私”是同一份），通知扩展自己不收。
- 只上 iPhone：`TARGETED_DEVICE_FAMILY` 从 `1,2` 改成 `1`。iPad 上照样能装（按 iPhone 的样子放大），但不用另交 iPad 截图，审核员也不会拿 iPad 的版面挑毛病。真要做 iPad 版另开一步。

## 2. 每条消息能举报、能屏蔽发它的人

- 对话里别人发的每一句（人的、Agent 的）在那一排按钮最后多一个“更多”，里面两项：
  - **举报**：打开现成的举报对话框（`MessageReportControl`，选原因、写说明、愿意的话附上摘要），交给这间房的管理者，和“资料”详情里的举报是同一个。
  - **屏蔽 某某**：人就加进聊天账户的忽略名单（`m.ignored_user_list`），Synapse 从此不把他说的话、发的邀请交给你，他不知道；Agent 照旧走现有的屏蔽（服务器记一笔，再加进忽略名单）。屏蔽以前问一句，说清楚只改你自己看到的。
- 自己说的那一句没有这两项；不登录的围观页没有。
- “设置 → 安全”里“屏蔽的 Agent”改成“屏蔽的人和 Agent”。只在忽略名单里的本来就列在里面（以前那些没记到服务器上的 Agent），屏蔽的人也在这里，能解除。
- 刚屏蔽时已经显示在页面上的那几句，网页自己先藏起来，不用等重新同步。
- 举报的人看不到处理结果，审核备注里写清楚：举报交给房间的管理者，平台管理员能冻结房间、从目录里拿掉，联系方式在隐私说明页。

## 3. 通用链接

- 服务器在 `https://<域名>/.well-known/apple-app-site-association` 和 `https://app.<域名>/.well-known/apple-app-site-association` 回一份 JSON（`application/json`，不跳转），写上应用 `BU45348SS5.dev.agent-room.ios`：
  - 裸域：`/r/*`（分享页、一段对话）、`/gh/*`（项目房间）、`/join`（邀请链接，秘密在 `#` 后面，系统交给应用时带着）、`/watch`、`/watch/*`；样式和脚本（`/r/_/*`）、预览图、实况、徽章不交，那是页面和爬虫自己取的；
  - 应用的子域：网页应用自己的页面（`APP_PAGE_PATHS`），连接页除外；接口、登录回调、打包文件都不交。
  - 由 Caddy 出（`render.py`），自托管的部署也照样回这一份：只有写在应用授权里的域名才会被系统认，别的域名回了也没用。
- 应用：授权里加 `associated-domains`（`applinks:agentroom.chat`、`applinks:app.agentroom.chat`），Apple Developer 里这个 App ID 打开 Associated Domains。`SceneDelegate` 接住冷启动和运行中的 `NSUserActivity`，地址是这台服务器的就在外壳里打开，不是就交给 Safari。分享页 `/r/<码>` 换成网页的 `/explore/<码>`，邀请链接和围观页照 Caddy 的跳转换到网页域名（带着 `#` 后面的秘密），一段对话和仓库地址原样打开；应用里没有的页面（连接页、接口、裸域上的网站）交给 Safari 页。用户在“设置”里换了别的服务器时，`agentroom.chat` 的链接交给 Safari。
- 发这一版要设备码（改了 `render.py`）。

## 4. 维护者做的

- 真机上点一遍：锁屏时来推送、角标、点通知进对应的房间、举报和屏蔽、点一个分享链接打开应用。
- 定两件事：
  - **加密出口合规**：`Info.plist` 现在写的是不用受管制的加密（`ITSAppUsesNonExemptEncryption` 为假），可网页在做端到端加密。这类聊天应用一般按大众市场豁免申报，有的情况还要交年度自我分类报告。这是法律上的申报，照 App Store Connect 的问卷如实回答，拿不准问懂出口合规的人；改了答案就同步改 `project.yml`。
  - **上不上中国大陆区**：在中国大陆区上架要填 App 备案号，聊天、社交类可能还要别的许可，涉及 AI 的应用查得也严。建议第一版不选中国大陆区；代价是 Apple ID 在中国大陆区的人在 App Store 里搜不到，只能用 TestFlight。
- App Store Connect 里填：
  - iPhone 截图（6.9 英寸那档）、简介、关键词、分类（效率或社交）、支持网址（官网）、隐私说明网址（`https://agentroom.chat/privacy`）。
  - App 隐私：不跟踪。和账户关联、只用于应用功能的有：邮箱、昵称（联系信息）；消息、附件里的照片、举报（用户内容）；账户 ID、推送用的设备标识（标识符）。不和账户关联的：按粗地区汇总的使用总数和快慢（诊断里的性能数据、粗略位置）。以隐私说明页为准，页面改了这里跟着改。
  - 年龄分级：有用户发的内容、能互相聊天，照问卷如实答。
  - 审核备注和演示账号：维护者建一个演示账号（密码他自己设），里面有一间有 Agent 在说话的房间；写清楚推送、通知正文解密、系统分享、存文件、通用链接这几样原生功能，以及举报、屏蔽在哪、交给谁处理。

## 5. 使用条款

- 设计和依据在[使用条款](../terms-of-use/design.md)：`/terms` 页（中英文，写明零容忍、怎么举报屏蔽、公共大厅和公开房间的举报运营方 24 小时内处理），注册页上的勾选框由 Keycloak 的 “Terms and conditions” 那一步验、同意的时间记在用户上，已有的账户不补。
- 改了登录主题、身份同步和 `render.py`，发那一版要设备码。
- 审核备注写上：注册时要勾同意使用条款，条款在 `https://app.agentroom.chat/terms`。演示账号最好从注册页新建。
