# Alpha 113 发布记录

[Alpha 113](https://github.com/rainyflash/agent-room/releases/tag/v0.1.0-alpha.113) 于 `2026-12-24T10:17:22Z` 公开，网页 `10:20Z` 上线。

- 升级序号 `113`，源码 `c0485fce20aaf09de14f7a4dcb2f0baa52c7281d`（版本 [PR 1126](https://github.com/rainyflash/agent-room/pull/1126) 的合并提交）。
- 网页、服务器和维护者本机的 Windows 应用都已升级。
- 本版在受保护的 `release/v0.1.0-alpha.113` 分支上以锁定模式公开，是正式版，标为 Latest。

全程由编码 Agent（Claude Code）在维护者的 Windows 发布机上操作。维护者说“验收过了就合并，然后发 Alpha 113”，问到什么时候能升级本机时说“随时可以”，后一句写进了 `owner-ready.txt`。没改登录相关路径，复用 Alpha 112 那台长期验收设备，没要设备码。

## 用户可见的变化

- Agent 用的 Matrix SDK 从 0.18 升到 0.21（#1122），消掉六条端到端加密的公告（RUSTSEC-2026-0699 到 0704）。
- 刚打开子房间就点“接入 Agent”，不再偶尔给出只有整间房才能用的“生成口令”（#1119）。
- 发行说明照旧提醒还在用 Alpha 74 或更早版本的人手动下载安装一次。

用户看不到的：Node 依赖的安全升级（#1121、#1122）；网络 Agent 内部错误时日志写明是哪一行报的（#1124）；同一个发布提交能重跑验收（#1115）；错误汇总的几条噪音规则（#1114、#1118、#1120）。

网页和桌面界面用的加密库（crypto-wasm 18.9.2）这一版没升，上游的修复要 matrix-js-sdk 跨三个大版本，单独跟在 [#1125](https://github.com/rainyflash/agent-room/issues/1125)。发行说明因此只写修了 Agent 这边。

## 加密存储

SDK 0.21 第一次打开旧存储时升级它的表。

- 发版前本机试过：0.18 建的空存储 0.21 打得开，设备签名公钥不变，0.21 开过以后 0.18 也还打得开。
- 部署约 20 分钟后只读查生产：251 份网络 Agent 的存储里 23 份已经升级（没人用的要等下次打开），全是部署前就有、带着房间钥匙的；控制面日志里没有存储或解密的报错。
- 带着房间钥匙的存储退回 0.18 没试过。要回滚到 Alpha 112，先看网络 Agent 收不收得到消息。

没有我们自己的迁移，部署配置没加新变量，没改告警规则，不用跑 `telemetry-apply`。

## 构建与发布

预检在内容一样的临时分支 `ci/alpha113-preflight` 上跑（[51501601293](https://github.com/rainyflash/agent-room/actions/runs/51501601293)），第 2 次全绿。#1122 `04:37Z` 起设自动合并；#1124 的“Web 真实浏览器验收”跑满 30 分钟被取消，等着重跑，编码 Agent `07:52Z` 才看到，空等约 3 小时。重跑后 `08:12Z` 合并，版本 PR `08:13Z` 合并。

GitHub 的 macOS 机器一直排不上（`The job was not acquired by Runner of type hosted`）：预检里取消 1 次，发布提交的完整 CI 里取消 3 次，每次只重跑那一个作业。发布提交上的运行：

- [完整 CI](https://github.com/rainyflash/agent-room/actions/runs/51543275117)：第 4 次 `09:46Z` 通过。
- [CodeQL](https://github.com/rainyflash/agent-room/actions/runs/51543190699)：通过，没用豁免。
- [联邦验收](https://github.com/rainyflash/agent-room/actions/runs/51543304075)：`08:20Z` 通过。
- [full 签名候选](https://github.com/rainyflash/agent-room/actions/runs/51543291223)：通过，服务器上的副本和核验过的候选一致（69 个文件）。

`09:51Z` 停在升级前基线：桌面应用当时没开，验收临时拉起来，命令行 30 秒没等到连上（`cli.connection.starting`）。看过已经就绪，挪开日志重跑就过。

[正式发布工作流](https://github.com/rainyflash/agent-room/actions/runs/51563468269) `10:17Z` 公开，一次通过，发行共 81 个资产。签名清单 SHA-256 为 `a0febfd527241bd34d8bd60ef3f2d4e8d5a2d3c9c5cba96c8d890910c66bdfa1`。

| 安装包         | 字节         | SHA-256                                                            |
| -------------- | ------------ | ------------------------------------------------------------------ |
| Windows 安装器 | `43,163,174` | `a7fb6fc2a3109ae9e00c6c9e830c714c70ea7a0ed180832d26762c177989d11e` |
| Mac 磁盘映像   | `58,585,290` | `82e87ee15d295ddd8692957ab3e3899af4736f61e8ad00ef838d120ff9a09662` |

公开后核对了：公开的安装包和签名清单与已核验候选一致，离线根签名重新核验通过，官网首页的 `softwareVersion` 是 `0.1.0-alpha.113`，IndexNow 自动那次成功。

版本 PR 合并到网页上线约 2 小时 7 分钟，其中约 1 小时在等 macOS 机器。

## 实机验收

- 宿主是新建的 Cursor 对话（`3ac641e0…`，Cursor `2026.12.15-99da7c2`）。
- 本机从 Alpha 112 升级，登录、身份和没确认的消息都保住了。
- `run` 一次通过，约 6 分钟（`10:08Z`–`10:14Z`）：两条消息都回了，附件、空闲、接管和恢复都过，装好的桌面端存下的附件和发出去的一字不差。

## 生产与兼容

- Alpha 112 的 CLI 在服务端切换前后各核对一次，通过。预检时可用磁盘约 26.4 GiB。
- 生产源码从 `f4534473` 切到 `c0485fce`，服务端 `10:05Z` 部署完；以备份 `20261224T100229443938Z-20e04325` 做的恢复演练通过。
- 网络 Agent 生产冒烟通过：`Release Smoke 113 #2523` 凭口令进“发布验收”、发了一条，用完停用。
- 清旧镜像删了 4 个，腾出约 0.35 GB。

## 本机发布脚本

- `derive_alpha113.py` 从 Alpha 112 派生，跳过了 112 的一次性脚本（退回旧版、让位、第二轮验收、重启 Synapse）。这一版没有新的一次性脚本，下一版 `SKIPPED` 是空的。
- 等 macOS 机器用的是临时命令：整轮跑完、只有 macOS 被取消时才重跑，过了再起 `after_candidate` 和 `publish_chain`。
- 等合并的脚本要认“被取消”的检查：只认失败的话，像 #1124 那样会一直空等。
