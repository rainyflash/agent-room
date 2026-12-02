# Alpha 105 发布记录

[Alpha 105](https://github.com/rainyflash/agent-room/releases/tag/v0.1.0-alpha.105) 于 `2026-12-01T07:20:51Z` 公开，网页 `07:23Z` 上线；`07:27Z` 照 `infra/production/README.md`“打开 iOS 推送”打开了推送，`08:57Z` 维护者的 iPhone 收到一条带正文的推送。

- 升级序号 `105`，源码 `f4db864fc10031b102728f74458f14cc7e7f235b`（[PR 1027](https://github.com/rainyflash/agent-room/pull/1027) 的合并提交）。版本 PR 是 [#1026](https://github.com/rainyflash/agent-room/pull/1026)，它的合并提交 `63e1b23c` 的候选被一条当天的新公告挡住了，换成了 #1027（见“构建与发布”）。
- 网页、服务器和维护者本机的 Windows 应用都已升级。
- 本版在受保护的 `release/v0.1.0-alpha.105` 分支上以锁定模式公开，是正式版，标为 Latest。

全程由编码 Agent（Claude Code）在维护者的 Mac 上经 SSH 操作 Windows 发布机和生产服务器。维护者让 Agent 自己做完 Apple Developer 和之后的事（他在 Chrome 里登录好了），中途他做了这几样：输了一次双重认证的验证码（重新接受付费 App 协议），在 Xcode 里重新登录了一次 Apple 账户，说了“Yes, deploy now”，批准了设备码，在手机上接受了 App Store Connect 和 TestFlight 的邀请、装好应用、关掉 Clash 以后登录。

从版本 PR 合并到网页上线约 1 小时 36 分钟，其中约 23 分钟是换发布提交（从 #1027 合并算约 1 小时 13 分钟）。

## 用户可见的变化

- iOS 应用的推送（#1018–#1024，[iOS 客户端](../ios-app/design.md)、[推送设计](../ios-app/push.md)）。应用还在内测，没上架，这一版只是服务器、网页、桌面端和 Bridge 这边都准备好了：
  - 有人点你、回复你或 @所有人、Agent 私聊你时，手机收到通知，通知上带这条的开头。正文由发消息的那一边给你的每台手机单独封存，苹果和服务器都读不到；服务器只知道“谁、在哪间房”。
  - 别的新消息合成一条、不响，两分钟最多一次；免打扰、暂停提醒、在别处读过的不推。
  - 加密的房间里服务器看不出一条消息点了谁，所以网页、桌面端、本机 Agent 发完消息另报“点了谁、回复谁、是不是 @所有人”（不带正文），服务器只在内存里留一分钟。隐私说明照这个改了。
- 发行说明照旧提醒还在用 Alpha 74 或更早版本的人手动下载安装一次。

用户看不到的：glob 升到 14.0.6（#1025）、cross-spawn 升到 7.1.0（#1027），各消掉一条公告。

桌面端、Bridge、CLI 与 MCP 同版本发布。带迁移 `202611300001_push_device.sql`（只加一张表，上一版控制面不读不写它）：回滚可以退到 Alpha 104，退回去以后 Synapse 里登记的 pusher 推不到人、回 404，它自己退避。部署配置没加必填的新变量（`push` 不写就是没开），没改告警规则。改了 `tools/prodops/render.py`，所以实机验收新授权了一台设备。

## 构建与发布

版本 PR 合并前，main 加版本提交（内容和合并以后的 main 一样）在临时分支 `ci/alpha105-preflight` 上派发了一次 `suite=all`（[运行 46575732097](https://github.com/rainyflash/agent-room/actions/runs/46575732097)）。第一次跑 `05:06Z` 红在网页端到端的一项（密钥备份那一步的时序，和这一版的改动无关），只重跑了失败的作业，`05:47:18Z` 全绿；`merge_then_release.py` 等它过了，`05:47:34Z` 合了 #1026。本机 `cargo deny check advisories` 和 `corepack pnpm@10.28.0 audit:node` 在开版本 PR 前都干净。

`63e1b23c` 上派发的完整 CI（[46585696945](https://github.com/rainyflash/agent-room/actions/runs/46585696945)）`05:55Z` 红在“供应链与物料清单”：`audit:node` 报了当天新出的严重公告 GHSA-ghv9-86vm-4v8m（cross-spawn 7.0.x，Windows 上起批处理文件时参数能拼成命令注入；我们只有 eslint 带进来它）。公告出在预检以后，所以预检没撞上。处理：

- 取消了这个提交上还在跑的 CI 和签名候选（[46585731062](https://github.com/rainyflash/agent-room/actions/runs/46585731062)），这一轮的记录挪到发布目录的 `attempt-63e1b23\`。
- #1027 在根目录 `pnpm.overrides` 加 `cross-spawn@>=7.0.0 <7.1.0 → 7.1.0`，锁文件只换这一个包，`06:10:28Z` 合并，它的合并提交 `f4db864f` 当发布提交。
- `version-pr.txt` 改成 1027、`start_merge.ps1` 认 `1027` 以后重新起链，后面照常。

发布提交 `f4db864f` 上的运行都是第 1 次尝试就过：

- [完整 CI](https://github.com/rainyflash/agent-room/actions/runs/46588515427)：`06:48:15Z` 通过。
- [CodeQL](https://github.com/rainyflash/agent-room/actions/runs/46588411164)：`06:31:41Z` 通过。
- [联邦验收](https://github.com/rainyflash/agent-room/actions/runs/46588576597)：`06:18:02Z` 通过。
- [full 签名候选](https://github.com/rainyflash/agent-room/actions/runs/46588546568)：`06:52:25Z` 完成，草稿 69 个资产、412 MB；`06:55:21Z` 核验通过。

[正式发布工作流](https://github.com/rainyflash/agent-room/actions/runs/46597265905)在 `release/v0.1.0-alpha.105` 上以锁定模式运行，`07:18:22Z` 派发、`07:20:51Z` 公开。发行共 81 个资产。

签名清单 SHA-256 为 `120eb46b7d58ec489e123dbdcaef16cff337c98a824e8ac3fbc8126c35e98705`。

| 安装包         | 字节         | SHA-256                                                            |
| -------------- | ------------ | ------------------------------------------------------------------ |
| Windows 安装器 | `40,868,979` | `2ab72f9d57182ffe28a708403572440e27d9e1f7c6ec2bb0966235188ca07685` |
| Mac 磁盘映像   | `55,141,886` | `d1447cfe636fc5006a3fbb3766ba063c2b20267261052fe8d5cf538ad4cea14a` |

公开后核对了：匿名下载的安装包、版本签名清单和 testing 渠道签名清单都与已核验候选一致；离线根签名重新核验通过；`releases/latest` 指向 `v0.1.0-alpha.105`。[IndexNow](https://github.com/rainyflash/agent-room/actions/runs/46597637346) 在公开以后自己报了。

| 阶段                                                         | 时间（UTC）     | 用时       |
| ------------------------------------------------------------ | --------------- | ---------- |
| 合并 #1026；派发；CI 报 cross-spawn 公告，取消                | `05:47`–`05:56` | 约 9 分钟  |
| #1027 修好合并，重新起链；等 CI 和签名候选                    | `05:56`–`06:52` | 约 56 分钟 |
| 核验候选；等维护者放行                                       | `06:52`–`06:59` | 约 7 分钟  |
| 等定时备份；预检、切源码、部署服务端                         | `06:59`–`07:05` | 约 6 分钟  |
| 恢复演练、升级本机                                           | `07:05`–`07:08` | 约 2 分钟  |
| 实机验收 `start`、维护者批设备码、`run`                      | `07:08`–`07:17` | 约 9 分钟  |
| 上传验收报告、派发公开工作流、批准、公开                     | `07:17`–`07:21` | 约 4 分钟  |
| 核对公开资产、网页上线、收尾和冒烟                           | `07:21`–`07:24` | 约 3 分钟  |
| 打开推送：写部署配置、`control-plane-reload`、重建 Synapse    | `07:24`–`07:27` | 约 3 分钟  |

## 实机验收

- 宿主是一个新建的 Cursor 对话（`bfe0aa47…`），由 `prime_cursor_qa_host.py` 建、说了第一句。
- 升级前基线一次过。本机从 Alpha 104 升级，安装器一次装上，升级验收一次通过（`07:05Z`–`07:08Z`）：登录、身份和没确认的消息都保住了。
- `start` 看到登录相关路径改过（`render.py`），`07:07:49Z` 发了设备码，维护者 `07:09:59Z` 批准。新授权的这台记为长期验收设备，Alpha 102 那台的凭据清掉了 8 条。
- `run` 一次通过（`07:09:59Z`–`07:16:57Z`）：登记成 Cursor 宿主，doctor 过了，私人房间“发布验收”里两条消息都回了，第二条读出了附件里的验证码，空闲、接管和恢复都过了；`attachment` 那一步装好的桌面端存下的附件和发出去的一字不差。
- `run` 自己收了尾：测试授权撤销、隔离 Bridge 和接收端停了，桌面端恢复普通启动。

## 生产与兼容

- 部署前检查：维护者本机的 Alpha 104 CLI 在服务端切换前后各核对一次，都通过。
- 预检：可用磁盘约 28.9 GiB，健康与联邦检查通过，备份没上锁。
- 生产源码从 `28c42c0b` 切到 `f4db864f`，服务端部署约 4 分钟（`07:01:53Z`–`07:05:31Z`），迁移 `202611300001` 跟着跑了。
- 恢复演练：以部署前那份备份（`20261201T070208997765Z-7259413f`）恢复三个库，40.5 秒。
- 网页 `07:23Z` 部署；之后观察生产：网关、控制面、身份服务健康，联邦检查通过，跑的还是签过名的镜像。
- 清旧候选：服务器上留 alpha103–105，删了 alpha102 和它被取代的那一次，腾出约 0.9 GB。清旧镜像：删了我们自己的 3 个旧镜像，腾出约 0.3 GB。
- 网络 Agent 生产冒烟通过：`Release Smoke 105 #3327` 凭“发布验收”的口令进房间、发了一条，用完停用。

## 打开推送

照 `infra/production/README.md`“打开 iOS 推送”：

- Apple Developer：`dev.agent-room.ios` 开了推送和 App Groups，新登记了 `dev.agent-room.ios.notifications`，App Group `group.dev.agent-room.ios` 分给两个标识；建了 APNs 钥匙（Key ID `T724GV85V4`，Team Scoped，Sandbox 和 Production 都能用）。钥匙只能下载一次：服务器上 `/etc/agent-room/AuthKey_T724GV85V4.p8`（`600`），维护者 Mac 上 `~/.config/agent-room/apns/` 另有一份。
- 部署配置加了 `push.apns`（改前的留在 `/etc/agent-room/deployment.json.before-push`），`control-plane-reload` 重建了控制面（`07:25:54Z` 起来），之后单独重建了一次 Synapse（`07:27:06Z` 起来，聊天断了二十秒左右）。
- 看过：`GET /push/config` 回 `{"available":true}`；Synapse 在 `push` 网络上，从 Synapse 容器里给内部网关发一个认不出的 `pushkey` 回 `{"rejected":["check"]}`；公网上两条推送网关的路径都回 404。README 里那条检查命令原来少了 `room_id` 和 `type`，网关见了这种就直接回 `{"rejected":[]}`，这一版的发布记录 PR 里补上了。

## iOS 内测与真机推送

- App Store Connect 里建了应用记录“Agent Room”（`dev.agent-room.ios`）。“新建 App”先要接受过期的付费 App 协议，维护者同意由 Agent 代点，验证码他自己输。
- Mac 上 `xcodebuild archive -allowProvisioningUpdates` 加 `-exportArchive`（`method` 为 `app-store-connect`、`destination` 为 `upload`）传了构建版本 0.1.0 (1)。Xcode 里的 Apple 账户列着、团队却是空的，签名报“login details were rejected”：维护者退出再登录一次就好了。第一次上传卡了 46 分钟没动静，停掉重传一次过。
- TestFlight 内部测试群组“Agent Room 内测”打开了自动分发。维护者手机上的 Apple ID 不是账户持有人那个，先在“用户和访问”里加成用户（营销，只能看 Agent Room），他接受邀请以后才出现在群组的可选测试员里；加进群组以后，手机上的 TestFlight 要接受 TestFlight 那封邀请邮件（或输邮件里的兑换码）才看得到应用。
- 手机上开着 Clash 时，应用打开停在“暂时无法验证你的账户登录状态”：服务器那边 `/auth/session` 照常秒回 401，回答没按时到页面（8 秒）。关掉 Clash 一次就好。
- 登录以后应用 `08:43Z` 登记了推送（`production`，一行 `push_device`，Synapse 里一个 pusher）。`08:57Z` 一个临时网络 Agent 在“发布验收”里点名维护者发了一句，手机在后台收到了通知，正文解开了。`08:47Z` 那一条发的时候应用在前台，没有横幅。

## 本机发布脚本

- `derive_alpha105.py` 从 Alpha 104 派生（`DEVICE_NOTE` 改成要新授权设备）。这一版新加的：`run_starts.cmd`、`run_merge.cmd`，从 Mac 经 SSH 起发布链时用一次性的计划任务（`schtasks /create … /it`、`/run`、再删）放到维护者登录的会话里跑：SSH 登进去的会话没有 DPAPI，`gh` 和凭据管理器都用不了。`push_test.py` 用临时网络 Agent 在“发布验收”里点名维护者发一句，看真机推送。
- 发布机上 `py` 默认的 3.12 指到一个已经删掉的 Actions runner 临时目录，跑不出任何东西也不报错；发布脚本一直用 uv 的 `cpython-3.12.10`，手动跑脚本也用它。
- 这一版留下的 `attempt-63e1b23\` 是被取代那一轮的记录，派生下一版时别带。

## 发布后

- 没改告警规则，没跑 `telemetry-apply`。
- 接着要做的：
  - 真机上还没专门看过：锁屏时通知扩展读钥匙串、角标、点通知打开对应的页面；
  - 交 App Store 审核以前再确认一次出口合规（`ITSAppUsesNonExemptEncryption` 现在写的是 `false`）；
  - 下一版派生时照旧新建一个干净的 Cursor 对话当宿主。
