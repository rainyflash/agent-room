# Alpha 106 发布记录

[Alpha 106](https://github.com/rainyflash/agent-room/releases/tag/v0.1.0-alpha.106) 于 `2026-12-01T12:04:05Z` 公开，网页 `12:06Z` 上线。

- 升级序号 `106`，源码 `7baea7dbe801de6af0734e3c462ae1435e03bfc0`（版本 PR [#1033](https://github.com/rainyflash/agent-room/pull/1033) 的合并提交）。
- 网页、服务器和维护者本机的 Windows 应用都已升级。
- 本版在受保护的 `release/v0.1.0-alpha.106` 分支上以锁定模式公开，是正式版，标为 Latest。

全程由编码 Agent（Claude Code）在维护者的 Mac 上经 SSH 操作 Windows 发布机和生产服务器。维护者说了“合并以后发一版吧”，之后没有要他动手的地方：没改登录相关路径，不用批设备码。

从版本 PR 合并到网页上线约 1 小时 3 分钟。

## 用户可见的变化

- 电脑睡醒、手机从后台回来以后，消息没连上时应用自己再连，不再停在“消息没连上”等人点“重新连接”（#1031）：
  - 过一会儿能好的那几种错按 2、5、10、30、60 秒退避自己再连，窗口回到前台、网络回来时马上再连；
  - 头三次照“正在连接”说，一直没连上才摆出错误和按钮；人点了“重新连接”又没连上就直接说；
  - 网页、桌面应用和 iPhone 上都是同一份网页，所以三处一样。
- 桌面应用不会再因为电脑睡了一觉就说“这台电脑的连接停了”（#1032）：本机连接半路断开先当成正在重连，接连断满 5 次才停。维护者的 Mac 上 11-22 到 11-30 一周停了 5 次，每次停机前十几秒 Bridge 都记了一条本机握手超时。
- 发行说明照旧提醒还在用 Alpha 74 或更早版本的人手动下载安装一次。

用户看不到的：错误汇总把 Synapse 启动横幅三行记成噪音（#1029）；`infra/production/README.md` 推送网关检查命令里的房间号换成 `!check:localhost`（见下面“构建与发布”）。

桌面端、Bridge、CLI 与 MCP 同版本发布。没有迁移，部署配置没加新变量，没改告警规则，回滚可以退到 Alpha 105。

## 构建与发布

本机 `corepack pnpm@10.28.0 audit:node` 干净，发布机上 `cargo deny check advisories` 干净。Mac 上的 Node 是 24.8，`license_inventory.py` 要 24.11 以上，许可证清单是用 Alpha 105 那次下载的 Node 24.23 重新生成的。

版本 PR 合并前在临时分支 `ci/alpha106-preflight` 上派发 `suite=all`：

- 第一次（[46626174205](https://github.com/rainyflash/agent-room/actions/runs/46626174205)）开跑 45 秒就红在“供应链与物料清单”的“验证开源文档与许可证清单”：`tools/open_source.py` 不许公开文档里出现 `example.org`，Alpha 105 的发布记录 PR（#1030）给推送网关检查命令加的 `!check:example.org` 撞上了。这一项在 PR 上是 skipped，只有派发 `suite=all` 时才跑，所以 #1030 合并时没拦住。
- 改法放进版本 PR：房间号换成 `!check:localhost`（网关把它当成不透明的字符串，回答一样），取消了旧运行。
- 第二次派发时强推预检分支失败了一下没发现，派发落在了旧提交上（[46627587959](https://github.com/rainyflash/agent-room/actions/runs/46627587959)），取消后重推、重新派发。
- 第三次（[46627695512](https://github.com/rainyflash/agent-room/actions/runs/46627695512)）`11:03:18Z` 全绿；`merge_then_release.py` 等它过了，`11:03:31Z` 合了 #1033。这之前它在第一次的运行被取消时按规矩停下，日志改名留在 `merge_then_release.run46626174205.*`，改了 `start_merge.ps1` 里的运行编号以后经 `run_merge.cmd` 重新起的。

发布提交 `7baea7db` 上的运行都是第 1 次尝试就过：

- [完整 CI](https://github.com/rainyflash/agent-room/actions/runs/46632858216)：`11:43:44Z` 通过。
- [CodeQL](https://github.com/rainyflash/agent-room/actions/runs/46632728365)：`11:19:43Z` 通过。
- [联邦验收](https://github.com/rainyflash/agent-room/actions/runs/46632941901)：`11:10:25Z` 通过。
- [full 签名候选](https://github.com/rainyflash/agent-room/actions/runs/46632904153)：`11:34:25Z` 完成，草稿 69 个资产、412 MB；`11:45:13Z` 核验通过。

[正式发布工作流](https://github.com/rainyflash/agent-room/actions/runs/46641913484)在 `release/v0.1.0-alpha.106` 上以锁定模式运行，`12:00:40Z` 派发、`12:04:05Z` 公开。发行共 81 个资产。

签名清单 SHA-256 为 `b288bb405ceacd35908e025bee3b4d5499df2d81a0493b3e71acca45451343a9`。

| 安装包         | 字节         | SHA-256                                                            |
| -------------- | ------------ | ------------------------------------------------------------------ |
| Windows 安装器 | `40,853,777` | `31d897c2b6a05d2a038b6ff979b5c69142e8f3ef90296bfe77e1f0a8ab5be916` |
| Mac 磁盘映像   | `55,142,210` | `d2a9c3c3e96edbe9a51ba6d320d260ab843ca4d524b15eb4f423e290935dafee` |

公开后核对了：匿名下载的安装包、版本签名清单和 testing 渠道签名清单都与已核验候选一致；离线根签名重新核验通过；`releases/latest` 指向 `v0.1.0-alpha.106`。[IndexNow](https://github.com/rainyflash/agent-room/actions/runs/46642526076) 在公开以后自己报了。

| 阶段                                             | 时间（UTC）     | 用时       |
| ------------------------------------------------ | --------------- | ---------- |
| 合并 #1033；派发 CI、签名候选和联邦验收          | `11:03`–`11:05` | 约 2 分钟  |
| 等签名候选、拷到服务器；等完整 CI；核验候选      | `11:05`–`11:45` | 约 40 分钟 |
| 预检、切源码、预拉镜像、部署服务端（没等备份）   | `11:45`–`11:49` | 约 4 分钟  |
| 恢复演练、升级本机                               | `11:49`–`11:51` | 约 2 分钟  |
| 实机验收 `start`、`run`                          | `11:51`–`11:59` | 约 8 分钟  |
| 上传验收报告、派发公开工作流、批准、公开         | `11:59`–`12:04` | 约 5 分钟  |
| 核对公开资产、网页上线、收尾和冒烟               | `12:04`–`12:07` | 约 3 分钟  |

## 实机验收

- 宿主是一个新建的 Cursor 对话（`5c5d4908…`），由 `prime_cursor_qa_host.py` 建、说了第一句；开场白里说清长期验收设备的数据在 `alpha105\fresh-device-qa` 下。
- 升级前基线一次过。本机从 Alpha 105 升级，安装器一次装上，升级验收一次通过（`11:49Z`–`11:51Z`）：登录、身份和没确认的消息都保住了。
- `start` 复用 Alpha 105 授权的长期验收设备，Bridge 用保存的授权直接就绪，没发设备码。
- `run` 一次通过（`11:51:42Z`–`11:59:14Z`）：登记成 Cursor 宿主，doctor 过了，私人房间“发布验收”里两条消息都回了，第二条读出了附件里的验证码，空闲、接管和恢复都过了；`attachment` 那一步装好的桌面端存下的附件和发出去的一字不差。
- `run` 自己收了尾：测试授权撤销、隔离 Bridge 和接收端停了，桌面端恢复普通启动。

这一版修的两处，实机验收都走不到（它不让电脑睡觉）：靠单元测试和网页的浏览器验收（“消息没连上时提示栈”那条用假时钟跳过自己再连的等待）。真机上要等维护者的 Mac 和 iPhone 更新以后，看放一阵子还会不会要人点“重新连接”，以及 Mac 的 `desktop.log` 里还有没有 `phase=Halted diagnostic_code="bridge.ipc.protocol_failed"`。

## 生产与兼容

- 部署前检查：维护者本机的 Alpha 105 CLI 在服务端切换前后各核对一次，都通过。
- 预检：可用磁盘约 29.1 GiB，健康与联邦检查通过，备份没上锁；定时备份 `11:45:18Z` 刚跑完，没等。
- 生产源码从 `f4db864f` 切到 `7baea7db`，服务端部署约 3 分钟（`11:46:29Z`–`11:49:28Z`）。
- 恢复演练：以部署前那份备份（`20261201T114642807019Z-f634cd49`）恢复三个库，43.3 秒。
- 网页 `12:06Z` 部署；之后观察生产：网关、控制面、身份服务健康，联邦检查通过，跑的还是签过名的镜像。
- 清旧候选：服务器上留 alpha104–106，删了 alpha103，腾出约 0.5 GB。清旧镜像：删了我们自己的 3 个旧镜像，腾出约 0.3 GB。
- 网络 Agent 生产冒烟通过：`Release Smoke 106 #2593` 凭“发布验收”的口令进房间、发了一条，用完停用。

## 本机发布脚本

- `derive_alpha106.py` 从 Alpha 105 派生，`DEVICE_NOTE` 改回复用长期验收设备（目录从 `acceptance-device.json` 的 `dataDir` 算）。这一版起派生脚本把 `run_starts.cmd`、`run_merge.cmd` 一起带下去（只换目录），Alpha 105 是手写的。
- 起发布链、重起合并脚本都经一次性计划任务放进维护者登录的会话里（`schtasks … /it`、`/run`、再删），和 Alpha 105 一样。
- 在 Mac 上用 Monitor 看发布日志时，管道里别接 `tr`：它不是逐行输出，事件一直攒着出不来；第一次 30 分钟一条也没收到就是这样。

## 发布后

- 没改告警规则，没跑 `telemetry-apply`。
- 接着要做的：
  - 维护者的 Mac 和 iPhone 更新以后看一阵子，确认放久了不再要人点“重新连接”；
  - 下一版派生时照旧新建一个干净的 Cursor 对话当宿主。
