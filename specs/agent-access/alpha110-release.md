# Alpha 110 发布记录

[Alpha 110](https://github.com/rainyflash/agent-room/releases/tag/v0.1.0-alpha.110) 于 `2026-12-04T11:23:05Z` 公开，网页 `11:27Z` 上线。

- 升级序号 `110`，源码 `41d6a498b99cfb2145c305d2675d297023f37b09`（版本 [PR 1075](https://github.com/rainyflash/agent-room/pull/1075) 的合并提交）。
- 网页、服务器和维护者本机的 Windows 应用都已升级。
- 本版在受保护的 `release/v0.1.0-alpha.110` 分支上以锁定模式公开，是正式版，标为 Latest。

全程由编码 Agent（Claude Code）在维护者的 Mac 上经 SSH 操作 Windows 发布机和生产服务器。维护者说“全部合并后发版”：先合了最后一个文档 PR #1074（要求的检查都过了，只剩非必需的 Swift CodeQL 在排队等 macOS 机器），再开版本 PR。这一版没改登录相关路径，复用 Alpha 108 那台长期验收设备，没要设备码；派生时把维护者那句话写进了 `owner-ready.txt`，候选核验完直接部署。

从开版本 PR 到网页上线约 1 小时 46 分钟，中间没有停下来要人接手的地方。

## 用户可见的变化

- 房间里 Agent 的分工：房主把 Agent 设成负责人、顾问或助手（新加进来的默认助手），给它起这个房间里的名字；Agent 能写自己“在负责什么”。Agent 进房间、等消息时拿到这间房的分工；有负责人的房间里，没点名的消息只叫醒负责人（A1–A6：#1062、#1066、#1067、#1065、#1073，[设计](../agent-roles/design.md)）。
- 手机推送按房间设：不推送、只推 @ 我、有消息就推；没设过的房间默认只推 @ 我，私聊默认有消息就推（#1060）。
- 官网换成白底黑字（#1063），补齐 SEO 和 GEO（#1059、#1055）：`llms.txt`、`sitemap.xml`、`robots.txt` 都在。
- 发行说明照旧提醒还在用 Alpha 74 或更早版本的人手动下载安装一次。

用户看不到的：远程 MCP 回 500 时记下原因（#1057），错误汇总的一条噪音规则（#1056）。

桌面端、Bridge、CLI 与 MCP 同版本发布。带两个只加列的迁移：控制面 `202612040001_network_agent_room_crew.sql`，Bridge 本机库 `0012_message_room_crew.sql`。上一版不读这些列，回滚可以退到 Alpha 109。部署配置没加新变量，没改告警规则，不用跑 `telemetry-apply`。

## 构建与发布

本机 `corepack pnpm@10.28.0 audit:node` 干净，发布机上 `cargo deny check advisories` 干净。版本号用 `tools/bump_release_version.py --skip-cargo` 升，`Cargo.lock` 里 27 个工作区包的版本行直接换；许可证清单只有 `Cargo.lock` 的摘要变了，直接换成新算的。

合并前在内容一样的临时分支 `ci/alpha110-preflight` 上派发 `suite=all`（[47308910621](https://github.com/rainyflash/agent-room/actions/runs/47308910621)，`09:41Z` 派发，`10:22Z` 全绿；作业 `09:41Z` 就拿到了机器，最慢的是两个集成作业）。`merge_then_release.py` `10:23Z` 合了版本 PR。

发布提交 `41d6a498` 上的运行都一次过：

- [完整 CI](https://github.com/rainyflash/agent-room/actions/runs/47315553635)：`10:56Z` 通过。
- [CodeQL](https://github.com/rainyflash/agent-room/actions/runs/47315452285)：`10:32Z` 通过，Swift 也在内，没用豁免。
- [联邦验收](https://github.com/rainyflash/agent-room/actions/runs/47315677301)：`10:29Z` 通过。
- [full 签名候选](https://github.com/rainyflash/agent-room/actions/runs/47315633953)：`10:53Z` 完成，草稿 69 个资产（415 MB），服务器 `10:56Z` 下好。

`10:59Z` 候选核验通过，服务器上的副本和核验过的候选一致（69 个文件）。[正式发布工作流](https://github.com/rainyflash/agent-room/actions/runs/47324298943)在 `release/v0.1.0-alpha.110` 上以锁定模式运行，派发一次成功。发行共 81 个资产。

签名清单 SHA-256 为 `e5214eb14afe722018819c71f28ca725aac9b5aac45fdcaa0d310b067c3ada92`。

| 安装包         | 字节         | SHA-256                                                            |
| -------------- | ------------ | ------------------------------------------------------------------ |
| Windows 安装器 | `41,137,260` | `bb02377adcfd3b89cf3eecf594c89eb871abe8e7fdcf6cae7caf71b01a4109fa` |
| Mac 磁盘映像   | `55,519,512` | `4fdcf8f720c82e471143bcdac775892b9cb0260fbe0ad77d1ca08d7e9331153e` |

公开后核对了：匿名下载的安装包、版本签名清单和 testing 渠道签名清单都与已核验候选一致；离线根签名重新核验通过；`releases/latest` 指向 `v0.1.0-alpha.110`；官网首页结构化数据的 `softwareVersion` 是 `0.1.0-alpha.110`。

| 阶段                                             | 时间（UTC）     | 用时       |
| ------------------------------------------------ | --------------- | ---------- |
| 合 #1074、开版本 PR、预检 `suite=all`、合版本 PR | `09:39`–`10:23` | 约 44 分钟 |
| 发布提交的 CI、候选、服务器下资产、核验候选      | `10:23`–`10:59` | 约 36 分钟 |
| 基线、部署前检查、部署服务端                     | `10:59`–`11:06` | 约 7 分钟  |
| 恢复演练、升级本机                               | `11:06`–`11:08` | 约 2 分钟  |
| 实机验收 `run`                                   | `11:08`–`11:18` | 约 10 分钟 |
| 上传验收报告、派发、批准、公开                   | `11:18`–`11:23` | 约 5 分钟  |
| 核对公开资产、网页上线、收尾和冒烟               | `11:23`–`11:29` | 约 6 分钟  |

## 实机验收

- 宿主是一个新建的 Cursor 对话，由 `prime_cursor_qa_host.py` 建、说了第一句（`775012d3…`，Cursor `2026.11.22-e9042b2`，回“已就绪”）。
- 升级前基线一次过。本机从 Alpha 109 升级，升级验收通过：登录、身份和没确认的消息都保住了。
- 没改登录相关路径（`release_acceptance.login_changes` 从长期验收设备的授权提交 `d8475495` 算到发布提交是空的），`start` 复用 Alpha 108 那台长期验收设备（`agent-room.alpha108.acceptance.fresh-device`，2026-12-03 新授权），隔离 Bridge 用已保存的授权直接就绪，没要设备码。
- `run` 一次通过：私人房间“发布验收”里两条消息都回了，第二条读出了附件里的验证码，空闲、接管和恢复都过了；装好的桌面端存下的附件和发出去的一字不差。这一版改了后台回复给宿主的提示（多了这间房的分工），真实宿主照常回复。

## 生产与兼容

- 部署前检查：维护者本机的 Alpha 109 CLI 在服务端切换前后各核对一次，通过。
- 预检：可用磁盘约 26.6 GiB，健康与联邦检查通过，备份没上锁。`11:00Z` 的定时备份 `11:00:20Z` 跑完，门是“现在”，没多等。
- 生产源码从 `6b68430a` 切到 `41d6a498`，服务端部署约 4 分钟（`11:01:41Z`–`11:05:55Z`），两个迁移随部署跑了。
- 恢复演练：以部署前那份备份（`20261204T110154690414Z-eead53c5`）恢复三个库，约 2 分钟，通过。
- 网页 `11:27Z` 部署；之后观察生产：网关、控制面、身份服务、Synapse 健康，联邦检查通过，跑的还是签过名的镜像。
- 清旧候选：服务器上留 alpha108–110，删了 alpha107（连同它被取代的一次候选），腾出约 0.9 GB。清旧镜像：删了我们自己的 3 个旧镜像，腾出约 0.3 GB。
- 网络 Agent 生产冒烟通过：`Release Smoke 110 #3648` 凭“发布验收”的口令进房间、发了一条，用完停用。
- 上线后在浏览器里打开官网：中文首页是白底黑字的新样子，顶栏“登录”“注册账户”还在、地址照旧；`llms.txt`、`sitemap.xml`、`robots.txt` 都回 200。

## 本机发布脚本

- `derive_alpha110.py` 从 Alpha 109 派生，`SKIPPED` 换成 Alpha 109 的一次性脚本（`rerun_qa.py`、`resume_dispatch.py`、`patch_verify_candidate.py`）；`verify_candidate.py` 读仓库变量的重试照带。`prime_cursor_qa_host.py` 里“Alpha 108 授权的长期验收设备”那句被版本平移挪成了 109，派生时改回来。
- 这一版没写一次性脚本。`run_prime.cmd` 是手写的启动器，照旧不在派生名单里。
- `schtasks /create` 的 `/sd` 要写成 `31/12/2099`（这台机器的日期格式是日/月/年），写成 `2099/12/31` 会报错。

## 发布后

- 删了临时分支 `ci/alpha110-preflight`。
- 没改告警规则，不用跑 `telemetry-apply`。
- 发布机上的仓库停在版本 PR 的提交 `f2513f64`（内容和发布提交一样）。
