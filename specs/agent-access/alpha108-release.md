# Alpha 108 发布记录

[Alpha 108](https://github.com/rainyflash/agent-room/releases/tag/v0.1.0-alpha.108) 于 `2026-12-03T02:37:55Z` 公开，网页 `02:41Z` 上线。

- 升级序号 `108`，源码 `d84754959a5c2e868a8383037becfd7062c91ad9`（版本 [PR 1048](https://github.com/rainyflash/agent-room/pull/1048) 的合并提交）。
- 网页、服务器和维护者本机的 Windows 应用都已升级。
- 本版在受保护的 `release/v0.1.0-alpha.108` 分支上以锁定模式公开，是正式版，标为 Latest。

全程由编码 Agent（Claude Code）在维护者的 Mac 上经 SSH 操作 Windows 发布机和生产服务器。维护者说了“Release after merge”；候选 `2026-12-02T17:11Z` 准备好，他 `2026-12-03T01:54Z` 说“现在部署”。这一版改了登录主题、身份同步和 `render.py`，要新授权验收设备，他三分钟内批了设备码。

从版本 PR 合并到网页上线约 11 小时 20 分钟，其中约 8 小时 43 分钟是候选准备好以后等维护者放行；GitHub 托管的 macOS 机器排不上、CodeQL 作业被取消、接口一再断开，又多花了两个多小时。

## 用户可见的变化

- 加了使用条款页（`/terms`，中英文）：写明不容忍不良内容和骚扰别人，怎么举报、屏蔽，公共大厅和公开房间里的举报运营方 24 小时内处理。注册页上多了一个“我同意使用条款”的勾，由 Keycloak 的 “Terms and conditions” 那一步验，同意的时间记在账户上；已有的账户不用补（#1046，App Store 上架准备第 5 步，[设计](../terms-of-use/design.md)）。
- 公共空间的举报给平台治理的人一个队列：网页“设置 → 举报”里列出公共大厅和公开房间里还没结的举报，最早的在前，能去那间房找到那一句，处理完点“已处理”，不用动的点“不用处理”；有没结的，每小时的错误汇总开一条 `agent-room-ops` 的 issue（#1047，上架准备第 6 步，[设计](../moderation/public-report-queue.md)）。
- 发行说明照旧提醒还在用 Alpha 74 或更早版本的人手动下载安装一次。

用户看不到的：错误汇总把登录地址缺 `response_type`、设备码批准页点“换一个账户”时的同一种报错记成噪音（#1044、#1045）；测试夹具零点刚过时也折得起来（#1041）。

桌面端、Bridge、CLI 与 MCP 同版本发布。没有迁移，部署配置没加新变量；加了告警 `AgentRoomPublicReportOpen`，发完跑了 `telemetry-apply`。回滚可以退到 Alpha 107。

## 构建与发布

本机 `corepack pnpm@10.28.0 audit:node` 干净，发布机上 `cargo deny check advisories` 干净。

版本 PR 合并前在临时分支 `ci/alpha108-preflight` 上派发 `suite=all`，那个分支带着 #1047 的提交和升版本，`merge_then_release.py` 先合 #1047、再合版本 PR。预检跑了三轮：

- [46887296647](https://github.com/rainyflash/agent-room/actions/runs/46887296647)：分支换了提交，被取消。
- [46888498432](https://github.com/rainyflash/agent-room/actions/runs/46888498432)：“Web 真实浏览器验收”红在 `ERR_NAME_NOT_RESOLVED`。#1047 在设置里加了“举报”那一栏，它一打开就问平台的举报队列，`my-agents` 夹具里用的是真的审核客户端，去连一个不存在的控制面。在 #1047 上补了一个提交（`f000d10`），夹具里的 `publicReports` 回空队列、不是治理的人；本机那几条浏览器用例过了，#1047 `14:04Z` 合并。
- [46895005968](https://github.com/rainyflash/agent-room/actions/runs/46895005968)：前三次都只有“macOS 客户端运行时原生检查”被取消（`The job was not acquired by Runner of type hosted even after multiple attempts`，GitHub 托管的 macOS arm64 机器当天排不上），重跑三次、合并脚本挪开旧日志重起三次，第 4 次 `15:17:41Z` 全绿。版本 PR `15:21:02Z` 合并。

发布提交 `d8475495` 上的运行：

- [完整 CI](https://github.com/rainyflash/agent-room/actions/runs/46919949639)：第 1 次又是 macOS 原生检查没排上机器（`16:35Z` 被取消，别的作业都过了）。一次性的 `rerun_macos_ci.py` 等这一轮跑完、只重跑它，再把 `after_candidate`、`publish_chain` 的旧日志改名重起；第 2 次 `17:03:32Z` 通过。那时 GitHub 正在出“Incident with Webhooks and Actions”的事故。
- [CodeQL](https://github.com/rainyflash/agent-room/actions/runs/46913499453)：`Analyze (swift)` 也是 macOS 机器排不上被取消，别的语言都过了。仓库默认配置的 CodeQL 运行不能重跑（接口回“cannot be retried”），只能等下一次推送。没为它再推一个提交，而是在发布目录里写了一份豁免（`codeql-waiver.json`）：替代的是 #1047 合并提交 `2b79cd42` 上的 [CodeQL](https://github.com/rainyflash/agent-room/actions/runs/46898402613)，那一次全部作业都过了，Swift 也在内；`verify_ci.py` 核对那一次的结论、作业里有这一项、`2b79cd42` 是发布提交的祖先、两者之间没有改 `*.swift` 和 `apps/ios`（只差升版本），才认这一项，`release_watch.py` 也只放过这一个作业的这一种结论。核验报告里写着豁免（`waivers`）。
- [联邦验收](https://github.com/rainyflash/agent-room/actions/runs/46920343236)：`15:58Z` 通过。
- [full 签名候选](https://github.com/rainyflash/agent-room/actions/runs/46920257723)：`16:23Z` 完成，草稿 69 个资产；`17:11:01Z` 核验通过，服务器上的副本和核验过的候选一致（69 个文件）。

途中接口和网络断过好几次，每次都停在只读的那一步，补上重试以后从那一步接着跑（脚本见下面“本机发布脚本”）：合并以后 `git fetch` 经代理被断开；派发完整 CI 那一下失败了一次（先核对过没有带那次操作号的运行，再派发）；`verify_ci.py` 问作业时回 `EOF`；草稿资产里的发布元数据下不下来（在 Mac 上下好拷过去）；公开那一段又碰上三次，见下一节。

[正式发布工作流](https://github.com/rainyflash/agent-room/actions/runs/47019789450)在 `release/v0.1.0-alpha.108` 上以锁定模式运行。发行共 81 个资产。

签名清单 SHA-256 为 `e737fae06bcadfbe73ffa9951307000309d92f3aae1667d78b02bed0adc3bcd1`。

| 安装包         | 字节         | SHA-256                                                            |
| -------------- | ------------ | ------------------------------------------------------------------ |
| Windows 安装器 | `40,895,754` | `4262af782c6ac45e52951e04770e5ef1c0b922ea9a85dc3b1178952eab89560f` |
| Mac 磁盘映像   | `55,177,836` | `e3f0fb6c548dcaf8bec17bfa3c939c268a24ca421c7a352bc5586265513b1489` |

公开后核对了：匿名下载的安装包、版本签名清单和 testing 渠道签名清单都与已核验候选一致；离线根签名重新核验通过；`releases/latest` 指向 `v0.1.0-alpha.108`；官网首页结构化数据的 `softwareVersion` 是 `0.1.0-alpha.108`。

| 阶段                                                         | 时间（UTC）              | 用时         |
| ------------------------------------------------------------ | ------------------------ | ------------ |
| 预检（三轮，macOS 机器排不上重跑三次）、合并 #1047 和版本 PR | `12-02 13:02`–`15:21`    | 约 2 小时 19 分钟 |
| 发布提交的 CI（重跑 macOS）、CodeQL 豁免、候选、核验、基线   | `15:21`–`17:11`          | 约 1 小时 50 分钟 |
| 等维护者放行                                                 | `17:11`–`12-03 01:54`    | 约 8 小时 43 分钟 |
| 等 02:00 的定时备份、部署服务端                              | `01:54`–`02:05`          | 约 11 分钟   |
| 恢复演练、升级本机                                           | `02:05`–`02:07`          | 约 2 分钟    |
| 设备码、批准                                                 | `02:07`–`02:10`          | 约 3 分钟    |
| 实机验收 `run`                                               | `02:10`–`02:22`          | 约 12 分钟   |
| 上传验收报告、派发、批准、重跑失败的作业、公开               | `02:22`–`02:38`          | 约 16 分钟   |
| 核对公开资产、网页上线、收尾和冒烟                           | `02:38`–`02:43`          | 约 5 分钟    |

## 公开那一段停了三次

都是网络或 GitHub 接口的一下，都没有动到一半的东西：

1. `02:23Z` 上传验收报告之前，`upload_and_dispatch_public.py` 读发布分支的保护状态时回 `EOF`。这时 `release/v0.1.0-alpha.108` 已经建好、指向 `d8475495`，还没写派发记录（`public-dispatch.json`）、没上传、没派发。给它只读的 `gh` 调用加了重试（建分支、上传、派发照旧只做一次），挪开旧日志重起 `publish_chain`，`02:27Z` 派发；后台批准时又回了一次 `EOF`，下一轮批上了。
2. `02:30Z` 公开工作流红在“公开版本并原子推进渠道入口”：`release_surface.py publish` 把草稿改成公开的那一下 GitHub 回 504。马上看了：发行还是草稿、没有标签，渠道指针没动（那一步在后面）。一次性的 `resume_public.py` 核对过这些以后 `gh run rerun --failed` 只重跑那个作业（同一个运行、同一个操作号，派发记录不用动），再起批准和 `publish_rollout.sh`；`02:37:55Z` 公开。
3. `02:39Z` `verify_public.py` 读 `releases/latest` 时 TLS 握手超时。公开已经成了，这一步只读，给它的两处 `gh` 调用加了重试，从 `publish_rollout.sh` 开头再跑（等运行那一步马上过），之后一路到底。

## 实机验收

- 宿主是一个新建的 Cursor 对话，由 `prime_cursor_qa_host.py` 建、说了第一句（维护者的 Codex 额度用完、本机 Claude Code 没登录，Alpha 104 起都用 Cursor）。
- 升级前基线一次过。本机从 Alpha 107 升级，安装器一次装上，升级验收通过：登录、身份和没确认的消息都保住了。
- 改了登录相关路径，`start` 新授权一台验收设备，`02:07:56Z` 发码，维护者 `02:10:46Z` 批准。新的长期验收设备是 Alpha 108 这台，`acceptance-device.json` 已经指到它；上一台（`agent-room.alpha107.acceptance.fresh-device`）的 8 条凭据清掉了。
- `run` 一次通过（`02:10:46Z`–`02:22:35Z`）：登记成 Cursor 宿主，doctor 过了，私人房间“发布验收”里两条消息都回了，第二条读出了附件里的验证码，空闲、接管和恢复都过了；`attachment` 那一步装好的桌面端存下的附件和发出去的一字不差。
- `run` 自己收了尾：测试授权撤销、隔离 Bridge 和接收端停了，桌面端恢复普通启动。

## 生产与兼容

- 部署前检查：维护者本机的 Alpha 107 CLI 在服务端切换前后各核对一次，通过。
- 预检：可用磁盘约 27 GiB，健康与联邦检查通过，备份没上锁；等 02:00 的定时备份跑完才部署。
- 生产源码从 `82c38219` 切到 `d8475495`，服务端部署约 3.5 分钟（`02:02:04Z`–`02:05:30Z`），登录主题和身份同步跟着部署换上。注册页上那个勾还没在生产上亲眼看过，维护者建演示账号时会走到。
- 恢复演练：以部署前那份备份（`20261203T020210575554Z-e2860230`）恢复三个库，约 110 秒，通过。
- 网页 `02:41Z` 部署；之后观察生产：网关、控制面、身份服务、Synapse 健康，联邦检查通过，跑的还是签过名的镜像。
- 清旧候选：服务器上留 alpha106–108，删了 alpha105，腾出约 0.5 GB。清旧镜像：删了我们自己的 4 个旧镜像，腾出约 0.1 GB。
- 网络 Agent 生产冒烟通过：`Release Smoke 108 #8594` 凭“发布验收”的口令进房间、发了一条，用完停用。
- `02:44Z` 跑了 `telemetry-apply`（监控容器没变，控制面重建，健康），Prometheus 里有了 `AgentRoomPublicReportOpen`。

## 本机发布脚本

- `derive_alpha108.py` 从 Alpha 107 派生，`DEVICE_NOTE` 照旧是新授权（`fresh-device-qa`）。下一版不改登录相关路径时，照 `derive_alpha106.py` 把 `device_dir` 和 `DEVICE_NOTE` 改回复用长期验收设备（Alpha 108 这台）。
- 这一版补的重试，派生时都带下去：
  - `after_merge_dispatch.py` 的 `git fetch` 失败了隔 20 秒再来，最多 8 次；
  - `server_fetch.py` 读草稿资产列表、`verify_ci.py` 问运行和作业，失败了再问几次，问不到才报 `FAILED`；
  - `upload_and_dispatch_public.py`、`verify_public.py` 里只读的 `gh` 调用失败了再来；建分支、上传、派发这类写的照旧只做一次（回 `EOF` 时可能其实已经做了）。
- CodeQL 豁免的写法（`release_watch.py` 的 `waived_jobs`、`verify_ci.py` 的 `codeql_waiver`）留在脚本里不碍事：没有 `codeql-waiver.json` 就什么都不放过。这一版的 `codeql-waiver.json` 别带。
- 一次性的脚本别带：`rerun_macos_ci.py`、`rerun_macos_then_restart.py`、`resume_public.py`、`resume_rollout.py`、`patch_*.py`。

## 发布后

- 删了临时分支 `ci/alpha108-preflight`。
- 跑了 `telemetry-apply`，见上面。
- App Store 上架还差维护者的几样，见[上架准备](../ios-app/app-store.md)的“状态”。
