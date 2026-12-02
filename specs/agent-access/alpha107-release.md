# Alpha 107 发布记录

[Alpha 107](https://github.com/rainyflash/agent-room/releases/tag/v0.1.0-alpha.107) 于 `2026-12-02T06:25:18Z` 公开，网页 `06:27Z` 上线。

- 升级序号 `107`，源码 `82c382192436afa817dc9449e57c56f2d965b302`（[#1042](https://github.com/rainyflash/agent-room/pull/1042) 的合并提交）。
- 第一个发布提交是 `487ebb14`（版本 [PR 1040](https://github.com/rainyflash/agent-room/pull/1040) 的合并提交）。它已经部署到生产、装到维护者本机，实机验收两次停在 doctor，被 #1042 取代，见“第一个发布提交为什么让位”。
- 网页、服务器和维护者本机的 Windows 应用都已升级。
- 本版在受保护的 `release/v0.1.0-alpha.107` 分支上以锁定模式公开，是正式版，标为 Latest。

全程由编码 Agent（Claude Code）在维护者的 Mac 上经 SSH 操作 Windows 发布机和生产服务器。维护者说了“Release after merge”，改了 `render.py`、要新授权验收设备，他批了两次设备码（第一个发布提交一次、新的发布提交一次；第一个发布提交的头一个码没人看到就过期了，重发的那个批了）；让位时问过他“Ship fix in 107”。

从版本 PR 合并到网页上线约 4 小时 57 分钟；从 #1042 合并算约 1 小时 26 分钟。

## 用户可见的变化

- 房间里别人说的每一句后面多了一个“更多”：能举报这一句（交给这间房的管理者），能屏蔽说这句的人或 Agent，屏蔽以前先问一句，对方不知道；“设置 → 安全”里“屏蔽的人和 Agent”能解除（#1036，App Store 上架准备第 2 步）。
- 服务器在裸域和应用域名上回 `apple-app-site-association`，iOS 应用认通用链接：装上 TestFlight 第 2 个构建以后，点分享页、项目房间页、邀请链接直接在应用里打开（#1037，上架准备第 3 步；应用还在内测）。
- 用 Cursor 当后台回复宿主时，模型在调用工具前先说一句，那一批不再整条作废（#1042）。
- 发行说明照旧提醒还在用 Alpha 74 或更早版本的人手动下载安装一次。

用户看不到的：minimatch、tar、terser 升级，消掉当天新出的 5 条 Node 公告（#1039）；错误汇总把刷新令牌的证明过期记成噪音（#1038）；iOS 隐私清单、只上 iPhone（#1035，只改 `apps/ios`）。

桌面端、Bridge、CLI 与 MCP 同版本发布。没有迁移，部署配置没加新变量，没改告警规则，回滚可以退到 Alpha 106。

## 第一个发布提交为什么让位

`487ebb14` 的 CI、候选都一次过，`02:16Z` 起等维护者放行，他 `03:13Z` 说“Yes, deploy now”。服务端 `03:20Z` 部署好，本机升到 Alpha 107。第一个设备码 `03:22Z` 发出，没人看到就过期了；`reissue_code.py` 重发的 `03:36Z` 批准。之后实机验收两次停在 doctor（后台回复的契约检查），都是 `receiver.host_reply_invalid`、`details` 是空的：

1. `03:38Z`，宿主是这一版新建的 Cursor 对话（`1db00bf3…`）。从维护者的 Cursor 对话库里只读看了那次对话：它读到了验证文件，最后一段回的是对的 `{"body":"agent-room-contract-…"}`，可在调用读文件之前先说了一句“先只读打开那个附件文件，核对内容后再按约定回 JSON。”。Cursor 的 `--output-format json` 把这一轮说的话全放进 `result`，接收端整段当 JSON 读不出来。
2. 换了一个干净的对话（`42191bd1…`），开场白里另加一句“要你只回一段 JSON 的，那一轮从头到尾只输出那段 JSON”，等验收人物的旧会话闲满 15 分钟，`03:55Z` 再跑：它照样先说了一句“我先只读这个附件文件，然后整轮只返回那段 JSON。”，一样作废。

真实的后台回复里一样：用 Cursor 的人，模型一先说话，那一批就没人回。Alpha 104、106 那两次是模型碰巧没先说。换宿主也不行：发布机上的 Codex 已经卸了，本机 Claude Code 照旧没登录。所以先修再发（同 Alpha 102 的 #986）：#1042 让接收端对 Cursor 只认结尾那段 JSON（`HostReply::parse_trailing`），`05:01:25Z` 合并，它的合并提交成为新的发布提交。新发布提交的验收里，那个对话（`1b942ec2…`，照常的开场白）在 doctor 和第二条消息上都先说了一句，都认了。

让位的做法照 Alpha 101、102（一次性脚本都在 `alpha107/attempt-487ebb14/` 里）：

- 验收 `cleanup`：doctor 没过，`revoke-grant.js` 还没写，照 `release_qa.revoke_grant_js` 先写了再跑（`make_way.py`）。
- 第一轮新授权的验收设备用的是同一个凭据命名空间，`retire_device_credentials` 清掉了它的 8 条凭据，`start` 才再发设备码。
- 本机用核验过的 Alpha 106 安装器装回 106（`downgrade_to_106.py`），核对了版本和三个运行时文件的摘要；升级验收要从 106 升上来。
- 草稿改名为 `v0.1.0-alpha.107-superseded-487ebb14`（没有建过标签）；新版本公开以后删掉了。
- 本机这一次的记录挪进 `alpha107/attempt-487ebb14/`，服务器上的发布目录改名为 `alpha107-attempt-487ebb14`。升级前的两项检查（`legacy-before-server.json`、`public-health-before.json`）留在原处，`after_candidate.py` 照“有报告就沿用”接着用，没改检查的写法。
- 改服务器上的目录名第一次没成：经 SSH 登进发布机再连生产服务器会卡住不动（那个会话拿不到密钥），换成一次性计划任务放进维护者登录的会话里跑；`pgrep -f` 带着目录名又会认出自己那条命令，写成 `alpha10[7]`。

生产在 `03:20Z`–`06:05Z` 跑的是 `487ebb14`，网页和下载还是 Alpha 106，两者兼容。

## 构建与发布

本机 `corepack pnpm@10.28.0 audit:node` 撞上 2026-12-01 当天新出的 5 条公告（minimatch 3 条、tar、terser，其中 2 条高危，都经开发工具 `@cyclonedx/cdxgen` 和 `vite` 带进来），先开 #1039 升级：tar 跨到 8.0.4，本机用它跑 `sbom:node` 照常生成。发布机上 `cargo deny check advisories` 干净。

版本 PR 合并前在临时分支 `ci/alpha107-preflight` 上派发 `suite=all`（[46776039021](https://github.com/rainyflash/agent-room/actions/runs/46776039021)），那个分支带着 #1039 的提交和升版本，`00:47:12Z` 全绿。`merge_then_release.py` 照 `1039 1040:46776039021` 先合 #1039、再合版本 PR，中间两处：

- #1039 的“Web 真实浏览器验收”`00:11Z` 红了，重试也红：“Agent 之间的长串折成一行”只折出 1 处。是 `?chatter` 夹具碰上了零点：#1010 在零点后 12 分钟以内把整段对话挪到前一天，用例接着收到的话在今天，最下面那一串在零点断开。和依赖无关，`00:12Z` 以后重跑失败的作业就过了，合并脚本挪开旧日志重起；夹具另由 #1041 修好（零点刚过时把间隔压短），发完才合。
- #1039 合了以后版本 PR 冲突（`DIRTY`）：许可证清单里 #1039 和升版本改的是挨着的几行。把升版本那个提交直接接到 main 上（`eafe182`），和预检跑过的 `1e1c88e` 内容一字不差，没重跑预检，版本 PR 的 CI 过了合并脚本就合了。

发布提交 `82c38219` 上的运行都是第 1 次尝试就过：

- [完整 CI](https://github.com/rainyflash/agent-room/actions/runs/46814154560)：`05:41:46Z` 通过。
- [CodeQL](https://github.com/rainyflash/agent-room/actions/runs/46814060117)：`05:20:12Z` 通过。
- [联邦验收](https://github.com/rainyflash/agent-room/actions/runs/46814215159)：`05:08:22Z` 通过。
- [full 签名候选](https://github.com/rainyflash/agent-room/actions/runs/46814190753)：`05:32:11Z` 完成，草稿 69 个资产；`05:42:53Z` 核验通过。

第一个发布提交 `487ebb14` 上的 CI、候选也都一次过（[CI](https://github.com/rainyflash/agent-room/actions/runs/46787870015)、[候选](https://github.com/rainyflash/agent-room/actions/runs/46787910569)）。

[正式发布工作流](https://github.com/rainyflash/agent-room/actions/runs/46824165443)在 `release/v0.1.0-alpha.107` 上以锁定模式运行，`06:22:51Z` 派发、`06:25:18Z` 公开。发行共 81 个资产。

签名清单 SHA-256 为 `9a2dedfea226982cdcc65914020bbf5c3198de927601c9fb659e655f81c51922`。

| 安装包         | 字节         | SHA-256                                                            |
| -------------- | ------------ | ------------------------------------------------------------------ |
| Windows 安装器 | `40,877,089` | `ece278e46843717b0f268288dcd5b65dc18512571ee9ea1c6172ed2228867592` |
| Mac 磁盘映像   | `55,158,286` | `71414322daba3fd79c8d38bbfb5231038cb885d60564ac1875fdaf45605a507c` |

公开后核对了：匿名下载的安装包、版本签名清单和 testing 渠道签名清单都与已核验候选一致；离线根签名重新核验通过；`releases/latest` 指向 `v0.1.0-alpha.107`。公开以后从外面看过：`https://agentroom.chat/.well-known/apple-app-site-association` 和 `https://app.agentroom.chat/…` 都回 200、`application/json`、不跳转，写着 `BU45348SS5.dev.agent-room.ios`（裸域 9 条、应用域名 17 条规则）。

| 阶段                                                   | 时间（UTC）     | 用时        |
| ------------------------------------------------------ | --------------- | ----------- |
| 合并 #1040；第一个发布提交的 CI、候选、核验            | `01:30`–`02:16` | 约 46 分钟  |
| 等维护者放行                                           | `02:16`–`03:13` | 约 57 分钟  |
| 部署服务端、升级本机、设备码（头一个过期，重发后批准） | `03:13`–`03:37` | 约 24 分钟  |
| 第一个发布提交的实机验收，两次停在 doctor              | `03:37`–`03:56` | 约 19 分钟  |
| 写 #1042、问维护者、让位、装回 106、#1042 合并         | `03:56`–`05:01` | 约 65 分钟  |
| 新发布提交的 CI、候选、核验、升级前基线                | `05:01`–`05:43` | 约 42 分钟  |
| 等维护者放行                                           | `05:43`–`05:58` | 约 15 分钟  |
| 部署服务端（等了 06:00 的定时备份）、恢复演练、升级本机 | `05:58`–`06:07` | 约 9 分钟   |
| 设备码、批准                                           | `06:07`–`06:13` | 约 6 分钟   |
| 实机验收 `run`                                         | `06:13`–`06:21` | 约 8 分钟   |
| 上传验收报告、派发公开工作流、批准、公开               | `06:21`–`06:25` | 约 4 分钟   |
| 核对公开资产、网页上线、收尾和冒烟                     | `06:25`–`06:28` | 约 3 分钟   |

## 实机验收

- 宿主是一个新建的 Cursor 对话（`1b942ec2…`），由 `prime_cursor_qa_host.py` 建、说了第一句，开场白照常，没加别的。
- 升级前基线一次过（本机已经装回 106）。本机从 Alpha 106 升级，安装器一次装上，升级验收通过：登录、身份和没确认的消息都保住了。
- `start` 新授权一台验收设备（`agent-room.alpha107.acceptance.fresh-device`），维护者 `06:13Z` 批准了设备码。新的长期验收设备是 Alpha 107 这台，`acceptance-device.json` 已经指到它，下一版复用。
- `run` 一次通过（`06:13:51Z`–`06:21:39Z`）：登记成 Cursor 宿主，doctor 过了，私人房间“发布验收”里两条消息都回了，第二条读出了附件里的验证码，空闲、接管和恢复都过了；`attachment` 那一步装好的桌面端存下的附件和发出去的一字不差。
- 那个对话在 doctor 和第二条消息上都先说了一句再调读文件（“我只读取该附件文件，然后按约定只返回 JSON。”“先读取本条消息的附件，再只回复其中的验证码。”），接收端都认了结尾那段 JSON：#1042 在真实宿主上走到了。
- `run` 自己收了尾：测试授权撤销、隔离 Bridge 和接收端停了，桌面端恢复普通启动。

## 生产与兼容

- 部署前检查：维护者本机的 Alpha 106 CLI 在服务端切换前核对过（第一个发布提交那一轮的报告，沿用），切换后再核对一次，通过。
- 预检：可用磁盘约 28.1 GiB，健康与联邦检查通过，备份没上锁；等 06:00 的定时备份跑完才部署。
- 生产源码从 `487ebb14` 切到 `82c38219`，服务端部署约 3.5 分钟（`06:01:45Z`–`06:05:16Z`）。
- 恢复演练：以部署前那份备份（`20261202T060157071317Z-ce45251b`）恢复三个库，通过。
- 网页 `06:27Z` 部署；之后观察生产：网关、控制面、身份服务健康，联邦检查通过，跑的还是签过名的镜像。
- 清旧候选：服务器上留 alpha105–107（还有 `alpha107-attempt-487ebb14`），删了 alpha104，腾出约 0.5 GB。清旧镜像：删了我们自己的 5 个旧镜像（多出来的是第一个发布提交的那几个），腾出约 0.55 GB。
- 网络 Agent 生产冒烟通过：`Release Smoke 107 #1707` 凭“发布验收”的口令进房间、发了一条，用完停用。

## iOS

- TestFlight 第 2 个构建（`0.1.0 (2)`）`2026-12-02T00:14Z` 传上去了，从合了 #1037 的 main（`6db50743`）打的包，授权里有 `associated-domains`（两个域名）。导出时 Xcode 发现 App Store 的描述文件里没有 Associated Domains，用 `-allowProvisioningUpdates` 给这个 App ID 打开了、另生成了一份描述文件，不用去 Apple Developer 里手动开。
- 通用链接在手机上能不能点开，要等 Apple 的 CDN 取到这一版的 `apple-app-site-association`（一般几个小时内）、维护者的 iPhone 装上第 2 个构建以后看。

## 本机发布脚本

- `derive_alpha107.py` 从 Alpha 106 派生，`DEVICE_NOTE` 改成新授权（`fresh-device-qa`），候选和公开批准的说明写“新设备授权，维护者批准了设备码”。
- 让位用到的一次性脚本（`make_way.py`、`downgrade_to_106.py`、`rename_server_attempt.py`、`qa_rerun.py`、`prime_retry.py` 和它们的启动脚本）都挪进了 `attempt-487ebb14/`，派生下一版时不会带；`reissue_code.py` 照旧跟着带。
- 在 Mac 上用 Monitor 看发布日志时，去重别用 zsh 的 `echo`：它认反斜杠转义，带 Windows 路径的行写进记录、读回来对不上，同一行一遍遍报，用 `printf '%s\n'`。`watch_release.py` 不报合并那几行，合并阶段要另看 `merge_then_release.log`。

## 发布后

- 没改告警规则，没跑 `telemetry-apply`。
- 接着要做的：
  - 维护者的 iPhone 装上 TestFlight 第 2 个构建，点一个分享链接看是不是直接在应用里打开；
  - 下一版派生时照 `derive_alpha106.py` 把 `DEVICE_NOTE` 改回复用长期验收设备（Alpha 107 那台），照旧新建一个干净的 Cursor 对话当宿主。
