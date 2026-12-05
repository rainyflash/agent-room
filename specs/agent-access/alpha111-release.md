# Alpha 111 发布记录

[Alpha 111](https://github.com/rainyflash/agent-room/releases/tag/v0.1.0-alpha.111) 于 `2026-12-05T15:15:57Z` 公开，网页 `15:24Z` 上线。

- 升级序号 `111`，源码 `dd0d12d933a72b43b8db647a4f18e9a462e60dd1`（版本 [PR 1083](https://github.com/rainyflash/agent-room/pull/1083) 的合并提交）。
- 网页、服务器和维护者本机的 Windows 应用都已升级。
- 本版在受保护的 `release/v0.1.0-alpha.111` 分支上以锁定模式公开，是正式版，标为 Latest。

全程由编码 Agent（Claude Code）在维护者的 Windows 发布机上操作。维护者说“发个新版吧”，这句写进了 `owner-ready.txt`，候选核验完直接部署。这一版没改登录相关路径，复用 Alpha 108 那台长期验收设备，没要设备码。

那天本机网络一直不稳：到 GitHub 的请求隔一阵就断（GraphQL 回 `EOF`、TLS 握手超时），SSH 握手也断过。发布链因此停了五次（派发候选、读运行状态、下候选元数据、建发布分支、公开派发），每次都是只读的一下或者没发出去的一下，GitHub 和服务器上什么都没多做；都是先查清那一步做没做成，再从那一步接着跑，顺手给那几处只读的请求加了重试（见下面“本机发布脚本”）。

从开版本 PR 到网页上线约 2 小时 34 分钟，其中约半小时花在等网络、接上停下的那几步，约 10 分钟花在重跑预检里那个偶发的作业上。另有一次停在升级前基线（本机 CLI 还在连接），和网络无关。

## 用户可见的变化

- iPhone 版上了 App Store，官网和 README 放上入口（#1079）：官网首屏一行链接、收尾一个二维码，每页带 Safari 的应用横幅。
- 应用首页的中文标题在手机上不再伸出自己那一格（#1017）。
- 发行说明照旧提醒还在用 Alpha 74 或更早版本的人手动下载安装一次。

用户看不到的：cross-spawn 升到 7.1.2，消掉 GHSA-w3gc-668g-rf8f（#1080）；自动发言授权被拒时日志写明是哪一道关（#1081）；错误汇总的一条噪音规则（#1077）；IP 库换成 DB-IP 12 月那份（#1082）。

桌面端、Bridge、CLI 与 MCP 同版本发布。没有迁移，部署配置没加新变量，没改告警规则，不用跑 `telemetry-apply`，回滚可以退到 Alpha 110。

## 构建与发布

开版本 PR 前，本机 `corepack pnpm@10.28.0 audit:node`、`cargo deny check advisories` 都干净。DB-IP 12 月的国家库那天已经有了，先开 #1082 换上（下载、核对、算摘要，库里 251 个国家代码有 250 个在 `regions.rs` 的表里，剩下的 `ZZ` 是“未知”），`12:46Z` 合并。版本号用 `tools/bump_release_version.py --skip-cargo` 升，`Cargo.lock` 里 27 个工作区包的版本行直接换；许可证清单只有 `Cargo.lock` 的摘要变了。版本 PR `12:50Z` 开出。

合并前在内容一样的临时分支 `ci/alpha111-preflight` 上派发 `suite=all`（[47521385588](https://github.com/rainyflash/agent-room/actions/runs/47521385588)，`12:45Z` 派发）。第一轮“真实网页登录与会话恢复”碰上已知的 `null pointer passed to rust` 偶发，等整轮跑完只重跑它，`13:33Z` 全绿。`merge_then_release.py` 合版本 PR 时 GraphQL 两次断开，第三次 `13:36Z` 合上。

派发签名候选时 `gh workflow run` 两次断在 `EOF`。先按操作号查过没有这次派发的运行，再照记下的同一个操作号手动派发（`13:45Z`），没有派发两次。

发布提交 `dd0d12d9` 上的运行都一次过：

- [完整 CI](https://github.com/rainyflash/agent-room/actions/runs/47526040545)：`14:18Z` 通过。
- [CodeQL](https://github.com/rainyflash/agent-room/actions/runs/47525917443)：`13:52Z` 通过，Swift 也在内，没用豁免。
- [联邦验收](https://github.com/rainyflash/agent-room/actions/runs/47526713849)：`13:50Z` 通过。
- [full 签名候选](https://github.com/rainyflash/agent-room/actions/runs/47526677904)：`14:19Z` 完成，草稿 69 个资产，服务器 `14:34Z` 下好。

等这几个运行的 `after_candidate.py` 停了三次，都没碰服务器：

1. `14:07Z`：`release_watch.py` 读候选运行的状态，连着一分多钟都读不到（6 次重试用完）。这是只读，改成最多试 30 次、隔 10 到 30 秒。
2. `14:34Z`：服务器下好草稿资产以后，本机下候选元数据时到 GitHub 存储的连接断了。改成最多下 8 次，每次先清掉下了一半的目录。
3. `14:43Z`：升级前基线里本机 CLI 的 `resume` 报 `cli.connection.starting`（还在连接，可重试）。`doctor` 看过是就绪的，挪开日志重跑就过。

`14:48Z` 候选核验通过，服务器上的副本和核验过的候选一致（69 个文件）。

公开那一段也停了两次：

1. `15:04Z`：建 `release/v0.1.0-alpha.111` 分支的 `POST` 断在 `EOF`，没建上。改成失败以后先读这个分支，没有才再建，有了就核对它指着发布提交。
2. `15:07Z`：分支建好、验收报告传完、派发意图记下以后，`gh workflow run` 还在读工作流定义时就断了，派发没发出去。先确认没有带这个操作号的运行，再用 `finish_public_dispatch.py` 照同一个操作号发一次 REST 派发：第一次又断在 `EOF`，等了两分钟仍没有这次的运行，第二次发出去了。带这个操作号的运行只有一个。

[正式发布工作流](https://github.com/rainyflash/agent-room/actions/runs/47534947241)在 `release/v0.1.0-alpha.111` 上以锁定模式运行，`15:14Z` 批准，`15:16Z` 公开。发行共 81 个资产。

签名清单 SHA-256 为 `a8828f8d73a4add908b617cd9d347377cd50af2f284736d38555964fea96fa3e`。

| 安装包         | 字节         | SHA-256                                                            |
| -------------- | ------------ | ------------------------------------------------------------------ |
| Windows 安装器 | `41,114,670` | `9048207c9f0c31045fadb7819e402d9a80f47451aae124de5150a0ed99b2264f` |
| Mac 磁盘映像   | `55,522,773` | `a965b778c9dbddbb3c5a273724d1b723b75905ddd430fd47647a17d847a47c9b` |

公开后核对了：匿名下载的安装包、版本签名清单和 testing 渠道签名清单都与已核验候选一致；离线根签名重新核验通过；`releases/latest` 指向 `v0.1.0-alpha.111`；官网首页结构化数据的 `softwareVersion` 是 `0.1.0-alpha.111`。服务器下好公开的两个安装包、拷回本机花了约 7 分钟（网络慢）。

| 阶段                                        | 时间（UTC）     | 用时              |
| ------------------------------------------- | --------------- | ----------------- |
| 换 IP 库、开版本 PR、预检 `suite=all`、合并 | `12:26`–`13:36` | 约 1 小时 10 分钟 |
| 发布提交的 CI、候选、服务器下资产、核验候选 | `13:36`–`14:48` | 约 1 小时 12 分钟 |
| 基线、部署前检查、部署服务端                | `14:48`–`14:53` | 约 5 分钟         |
| 恢复演练、升级本机                          | `14:53`–`14:55` | 约 2 分钟         |
| 实机验收 `run`                              | `14:55`–`15:03` | 约 8 分钟         |
| 上传验收报告、派发、批准、公开              | `15:03`–`15:16` | 约 13 分钟        |
| 核对公开资产、网页上线、收尾和冒烟          | `15:16`–`15:26` | 约 10 分钟        |

## 实机验收

- 宿主是一个新建的 Cursor 对话，由 `prime_cursor_qa_host.py` 建、说了第一句（`59b0662b…`，Cursor `2026.11.22-e9042b2`）。
- 升级前基线第二次跑一次过。本机从 Alpha 110 升级，升级验收通过：登录、身份和没确认的消息都保住了。
- 没改登录相关路径（`release_acceptance.login_changes` 从长期验收设备的授权提交 `d8475495` 算到发布提交是空的），`start` 复用 Alpha 108 那台长期验收设备（`agent-room.alpha108.acceptance.fresh-device`），隔离 Bridge 用已保存的授权直接就绪，没要设备码。
- `run` 一次通过：私人房间“发布验收”里两条消息都回了，第二条读出了附件里的验证码，空闲、接管和恢复都过了；装好的桌面端存下的附件和发出去的一字不差。

## 生产与兼容

- 部署前检查：维护者本机的 Alpha 110 CLI 在服务端切换前后各核对一次，通过。
- 预检：可用磁盘约 25.3 GiB，健康与联邦检查通过，备份没上锁。门是“现在”，没多等定时备份。
- 生产源码从 `41d6a498` 切到 `dd0d12d9`，服务端部署在 `14:49Z`–`14:53Z` 之间做完。
- 恢复演练：以部署前那份备份（`20261205T145010320490Z-8c8f2edf`）恢复三个库，54 秒，通过。
- 网页 `15:24Z` 部署；之后观察生产：网关、控制面、身份服务、Synapse、PostgreSQL、内容扫描健康，联邦检查通过，跑的还是签过名的镜像。公开入口的“部署后”检查通过，桌面端的两个 Origin 都被接受。
- 清旧候选：服务器上留 alpha109–111，删了 alpha108，腾出约 0.5 GB。清旧镜像：删了我们自己的 3 个旧镜像，腾出约 0.3 GB。
- 网络 Agent 生产冒烟通过：`Release Smoke 111 #3814` 凭“发布验收”的口令进房间、发了一条，用完停用。进房间的回答里带着这间房的分工（Alpha 110 加的 `crew`），它是助手。

## 本机发布脚本

- `derive_alpha111.py` 从 Alpha 110 派生，Alpha 110 没有一次性脚本，`SKIPPED` 是空的；`prime_cursor_qa_host.py` 已经按 `acceptance-device.json` 复用，`REWRITES` 也是空的。
- 这一版补的重试，下一版派生时带下去：
  - `release_watch.py` 的 `gh_json` 最多试 30 次（这个文件原样照搬）；
  - `after_candidate.py` 下候选元数据最多下 8 次；
  - `upload_and_dispatch_public.py` 建发布分支失败以后先读分支，没有才再建。
- 一次性脚本，下一版别带：`rerun_preflight.py`、`resume_dispatch.py`、`finish_public_dispatch.py`、`finish_public.sh`。
- 派发类的写请求（`gh workflow run`、REST 派发）还是只发一次。断了以后先按 `release-flow:<操作号>` 的标题查有没有这次的运行，没有才照同一个操作号再发；这一版在候选和公开两处都这样接上，没有重复的运行。

## 发布后

- 删了临时分支 `ci/alpha111-preflight`。
- 没改告警规则，不用跑 `telemetry-apply`。
- 发布机上的仓库停在发布提交 `dd0d12d9`。
