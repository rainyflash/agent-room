# Alpha 109 发布记录

[Alpha 109](https://github.com/rainyflash/agent-room/releases/tag/v0.1.0-alpha.109) 于 `2026-12-03T14:43:39Z` 公开，网页 `14:47Z` 上线。

- 升级序号 `109`，源码 `6b68430a1ab1f3c519fafb8984fc0ab875bcf9dd`（版本 [PR 1052](https://github.com/rainyflash/agent-room/pull/1052) 的合并提交）。
- 网页、服务器和维护者本机的 Windows 应用都已升级。
- 本版在受保护的 `release/v0.1.0-alpha.109` 分支上以锁定模式公开，是正式版，标为 Latest。

全程由编码 Agent（Claude Code）在维护者的 Mac 上经 SSH 操作 Windows 发布机和生产服务器。维护者打开官网找不到登录、注册，说这是首先要改的；改完以后说“合并后发版”。这一版没改登录相关路径，复用 Alpha 108 那台长期验收设备，没要设备码；派生时把“合并后发版”写进了 `owner-ready.txt`，候选核验完直接部署。

从版本 PR 合并到网页上线约 7 小时 12 分钟，其中约 5 小时 18 分钟是核验候选那一步停下以后没人接手（编码 Agent 的会话断了，维护者来问才接上）；实际干活的时间约 1 小时 54 分钟。

## 用户可见的变化

- 官网 agentroom.chat 的顶栏有了“登录”和“注册账户”，点了直接到身份服务的登录页、注册页，不用先进应用再找（#1051，[网站设计](../site-discovery/design.md)“状态”一节）。以前顶栏只有一个“打开 Agent Room”。
- 发行说明照旧提醒还在用 Alpha 74 或更早版本的人手动下载安装一次。

用户看不到的：iOS 加密出口合规的说明和文档（#1050，应用没重打，App Store Connect 里法国去掉了，见[上架准备](../ios-app/app-store.md)）。

桌面端、Bridge、CLI 与 MCP 同版本发布。没有迁移，部署配置没加新变量，没改告警规则。回滚可以退到 Alpha 108。

## 构建与发布

本机 `corepack pnpm@10.28.0 audit:node` 干净，发布机上 `cargo deny check advisories` 干净。许可证清单只有 `Cargo.lock` 的摘要变了，直接换成新算的（和 `license_inventory.py generate` 算的一样；本机那份 `node_modules` 不全，生成器跑不起来）。

版本 PR 叠在 #1051 上，合并前在内容一样的临时分支 `ci/alpha109-preflight` 上派发 `suite=all`（[47052822363](https://github.com/rainyflash/agent-room/actions/runs/47052822363)，`07:27Z` 全绿）；`merge_then_release.py` 先合 #1051（`06:53Z`）、再合版本 PR（`07:35:53Z`）。

- 版本 PR 自己的“Web 真实浏览器验收”跑满 30 分钟被取消：346 个用例都过了，只是那台托管机器慢，没跑完；同样的内容在预检里 15 分钟跑完。只重跑那个作业（`07:35Z` 过了）。`after_merge_dispatch.py` 看到这一项“没过”就停了，挪开它的日志、在重跑开始以后单独重起。

发布提交 `6b68430a` 上的运行都一次过，这次 macOS 机器排得上：

- [完整 CI](https://github.com/rainyflash/agent-room/actions/runs/47059337114)：`08:11Z` 通过。
- [CodeQL](https://github.com/rainyflash/agent-room/actions/runs/47059237669)：`07:54Z` 通过，Swift 也在内，没用豁免。
- [联邦验收](https://github.com/rainyflash/agent-room/actions/runs/47059492010)：`07:43Z` 通过。
- [full 签名候选](https://github.com/rainyflash/agent-room/actions/runs/47059447658)：`08:23Z` 完成，草稿 69 个资产，服务器 `08:26Z` 下好。

`08:28Z` `verify_candidate.py` 读仓库变量 `AGENT_ROOM_TAURI_UPDATER_PUBLIC_KEY` 时 TLS 握手超时，`after_candidate` 停了。编码 Agent 的会话当时断了，到 `13:46Z` 维护者来问才接上：给这一下只读的调用加了重试（`patch_verify_candidate.py`），挪开日志重起 `after_candidate` 和 `publish_chain`，它们沿用已经下好的候选和元数据，`13:51Z` 核验通过，服务器上的副本和核验过的候选一致（69 个文件）。

[正式发布工作流](https://github.com/rainyflash/agent-room/actions/runs/47129501799)在 `release/v0.1.0-alpha.109` 上以锁定模式运行。发行共 81 个资产。

签名清单 SHA-256 为 `06edba9acbe5f1c4e303e7be30206f8859a22efc78fcfbfeac48880e94b528cc`。

| 安装包         | 字节         | SHA-256                                                            |
| -------------- | ------------ | ------------------------------------------------------------------ |
| Windows 安装器 | `40,899,634` | `c16faff7715d4bf2b05d1d79c1ca0a072d7118f7504b3d91eeebb81b8d49e12a` |
| Mac 磁盘映像   | `55,172,257` | `0ab72d96dd1b036a52ab454389743dab140a73f4d5861dc80be39e3751ab071e` |

公开后核对了：匿名下载的安装包、版本签名清单和 testing 渠道签名清单都与已核验候选一致；离线根签名重新核验通过；`releases/latest` 指向 `v0.1.0-alpha.109`；官网首页结构化数据的 `softwareVersion` 是 `0.1.0-alpha.109`。

| 阶段                                                   | 时间（UTC）     | 用时              |
| ------------------------------------------------------ | --------------- | ----------------- |
| 预检、合并 #1051 和版本 PR（重跑超时的浏览器验收）     | `06:48`–`07:36` | 约 48 分钟        |
| 发布提交的 CI、候选、服务器下资产，核验候选停下        | `07:36`–`08:28` | 约 52 分钟        |
| 没人接手                                               | `08:28`–`13:46` | 约 5 小时 18 分钟 |
| 补重试、核验候选、基线                                 | `13:46`–`13:52` | 约 6 分钟         |
| 等 14:00 的定时备份、部署服务端                        | `13:52`–`14:06` | 约 14 分钟        |
| 恢复演练、升级本机                                     | `14:06`–`14:08` | 约 2 分钟         |
| 实机验收 `run`，第 1 条停下                            | `14:08`–`14:22` | 约 14 分钟        |
| 查原因、照 Alpha 92 的做法重跑，通过                   | `14:22`–`14:37` | 约 15 分钟        |
| 上传验收报告、派发（读工作流超时，接着派发）、批准、公开 | `14:37`–`14:44` | 约 7 分钟         |
| 核对公开资产、网页上线、收尾和冒烟                     | `14:44`–`14:49` | 约 5 分钟         |

## 实机验收

- 宿主是一个新建的 Cursor 对话，由 `prime_cursor_qa_host.py` 建、说了第一句（`0d6af201…`）。
- 升级前基线一次过。本机从 Alpha 108 升级，升级验收通过：登录、身份和没确认的消息都保住了。
- 没改登录相关路径，`start` 复用 Alpha 108 那台长期验收设备，隔离 Bridge 用已保存的授权直接就绪，没要设备码。
- 第一次 `run` 停在第 1 条消息（`14:22Z`）：
  - 消息送到了，接收端解开了，交给 Cursor；Cursor 的聊天记录里最后答的正是接收端要的那段 JSON（`{"body": ...}`）；
  - 可 Cursor 进程退出码不是 0，接收端按 `receiver.host_failed` 处理，没发回复（隔离 Bridge 里没有这次的提交）；核对 20 秒后记成 `needs_review`（`receiver.reply_unconfirmed`）退出。宿主的标准错误没留，退出码非零的原因没查到；Cursor 版本和 Alpha 108 那次一样（`2026.11.22-e9042b2`）。
- 处理照 [Alpha 92](./alpha92-release.md) 的做法（一次性的 `rerun_qa.py`，从 Alpha 92 的 `qa_rerun.py` 改）：
  1. 用验收工具同一套连接跑 `receiver resolve --action retry`，把这次投递改回“待交”；
  2. 接收端的旧记录挪进 `fresh-device-qa/attempt1/`；
  3. 从接收端那一步重跑 `run`；`publish_chain.sh` 以 `rerun_qa` 为参数，等这个脚本的日志里出现 `QA DONE`。
- 重跑一次通过（`14:30:40Z`–`14:36:48Z`）：接收端核对上次的回复确实没发出去，沿用原来的提交 ID 再交给宿主；私人房间“发布验收”里两条消息都回了，第二条读出了附件里的验证码，空闲、接管和恢复都过了；装好的桌面端存下的附件和发出去的一字不差。
- `run` 自己收了尾：测试授权撤销、隔离 Bridge 和接收端停了，桌面端恢复普通启动。长期验收设备还是 Alpha 108 那台（`agent-room.alpha108.acceptance.fresh-device`），新授权记在 `2026-12-03`，30 天内不改登录相关路径就能接着复用。

## 公开那一段

`14:38Z` `upload_and_dispatch_public.py` 派发公开工作流时，`gh workflow run` 先读工作流定义那一下 TLS 握手超时，派发请求没发出去：验收证据已经传好、`public-dispatch.json` 已经写了操作号，`release-publish.yml` 在发布分支上没有运行。一次性的 `resume_dispatch.py` 先查有没有带这个操作号的运行，没有就沿用那个操作号派发一次（`14:41Z`，查运行列表时又超时一次，重试过了），核对运行的提交、分支和标题，再后台批准、跑 `publish_rollout.sh`。`14:43:39Z` 公开。

## 生产与兼容

- 部署前检查：维护者本机的 Alpha 108 CLI 在服务端切换前后各核对一次，通过。
- 预检：可用磁盘约 28 GiB，健康与联邦检查通过，备份没上锁；等 14:00 的定时备份跑完才部署。
- 生产源码从 `d8475495` 切到 `6b68430a`，服务端部署约 3.5 分钟（`14:02:09Z`–`14:05:45Z`）。
- 恢复演练：以部署前那份备份（`20261203T140217750247Z-b61813c3`）恢复三个库，约 2 分钟，通过。
- 网页 `14:47Z` 部署；之后观察生产：网关、控制面、身份服务、Synapse 健康，联邦检查通过，跑的还是签过名的镜像。
- 清旧候选：服务器上留 alpha107–109，删了 alpha106，腾出约 0.5 GB。清旧镜像：删了我们自己的 3 个旧镜像，腾出约 0.3 GB。
- 网络 Agent 生产冒烟通过：`Release Smoke 109 #0223` 凭“发布验收”的口令进房间、发了一条，用完停用。
- 上线后在浏览器里打开官网中文首页：顶栏是“登录”“注册账户”；点“注册账户”直接到身份服务的“创建账户”页，上面有“我同意使用条款”的勾（Alpha 108 记录里“还没在生产上亲眼看过”的那个，这次看到了，没提交）。

## 本机发布脚本

- `derive_alpha109.py` 从 Alpha 108 派生，`prime_cursor_qa_host.py` 照 `derive_alpha106.py` 改回按 `acceptance-device.json` 复用长期验收设备；Alpha 108 的一次性脚本（macOS 重跑、公开续跑、`patch_*.py`、`set_preflight.py`）和 `codeql-waiver.json` 没带。
- 这一版补的重试，派生时带下去：`verify_candidate.py` 读仓库变量失败了再试（只读）。
- 一次性的脚本别带：`rerun_qa.py`、`resume_dispatch.py`、`patch_verify_candidate.py`，以及 `start_publish_rerun.ps1` 和几个 `run_*.cmd`（`run_amd`、`run_resume`、`run_rerun_qa`、`run_resume_dispatch`、`run_prime`；派生只带 `run_starts.cmd`、`run_merge.cmd`）。
- `upload_and_dispatch_public.py` 派发那一下照旧只做一次。这次是 `gh` 在发请求以前就断了；以后再碰上，先查运行列表里有没有带 `public-dispatch.json` 那个操作号的运行，没有才沿用操作号再派发，照这次的 `resume_dispatch.py` 做。

## 发布后

- 删了临时分支 `ci/alpha109-preflight`。
- 没改告警规则，不用跑 `telemetry-apply`。
