# 日常开发与可续跑发布

日常开发使用 `corepack pnpm@10.28.0 desktop:dev`。它启动真实桌面壳及开发前端，修改界面无需生成安装包。提交前运行 `desktop:check`；`desktop:package` 复用同一套原生和浏览器检查，检查失败不会继续生成安装器。只需要安装包做本机试装时，可直接运行 `corepack pnpm@10.28.0 build:desktop`，它不重复这些检查；提交前仍以 `desktop:check` 为准。`daily-usability.e2e.ts` 已纳入这两个入口。

## 发布前的宿主契约检查

接待宿主这条路径此前只有签名候选之后的实机验收才会执行，宿主侧缺陷因此连续多个版本都拖到发布流程末尾才暴露，每次代价是一个新版本号和一整轮流水线。合并发布准备 PR 之前，先用真实宿主跑一次契约检查：

```bash
agent-room --data-root <Bridge 数据目录> --connection <凭据命名空间>   receiver doctor --binding <binding.json>
```

它用接待实际使用的同一套命令构造启动宿主，因此参数不会在两条路径之间漂移；检查参数面、Bridge 附件目录的读取授权和回复格式。不连接 Bridge、不经过 Matrix，十几秒返回。会在绑定的宿主任务里追加一轮对话，请使用专用验收任务而不是正在工作的任务。

`attachmentReadable` 为假或返回 `receiver.host_turn_failed`，说明宿主沙箱没有授予附件目录，带附件的消息会整轮失败；这正是 Alpha 36 拖到实机验收才发现的缺陷。

返回 `receiver.attachment_unreadable` 是宿主交回的不是那个文件的内容，它说了什么在 `details.hostReply` 里（最多 400 个字，交回空正文时是空的）。说读不了，是沙箱没给附件目录，后台回复里的附件也会一样读不了；说不肯读，先再跑一次，还是不肯再换一个干净的任务。读不了和不肯读从回复里分不可靠，所以没另起错误码，靠人看这一项。

经 SSH 在 Windows 发布机上手动跑时（2026-12-04 记的）：绑定文件里的 ID 都要是 UUID v7（用 `agent-room id` 拿，不然报 `bridge.ipc.session_id_invalid`）；Windows PowerShell 5.1 的 `Set-Content -Encoding utf8` 会写 BOM，命令行不收（`receiver.config_invalid`），用 `[IO.File]::WriteAllText` 写；Codex 只在受信任的目录里跑，接待不带 `--skip-git-repo-check`，宿主任务的目录要是 git 仓库；Codex 的沙箱在 SSH 的会话里起不来（宿主回“shell runner timed out”），要像发布链那样用一次性计划任务放进维护者登录的会话里跑。

检查让宿主读的那个文件和真实附件在同一个目录、名字一个样，提示里照实说它是接收端为这次检查写的已校验下载、用不着 `agent_room_open_content`：后台回复的提示只认那个工具给的 `attachment.localPath`，以前只说“读这个文件”，做过带附件的后台回复的任务就照那条规矩不读（Alpha 101 实机验收）。

## 安装器钩子的 PR 检查

安装器钩子（`apps/desktop/src-tauri/windows/hooks.nsh`）以前只在签名候选里随真实安装器一起编译和验收，写错了要等到发版才知道。现在改到它时，PR 上的“Windows 安装器钩子”工作流（`tools/windows_installer_hooks.py`）会：

- 用与 Tauri 2.11.1 相同的 NSIS 3.11 和 nsis_tauri_utils 插件（地址和哈希都固定），按模板的顺序编译一个只装四个占位程序的精简安装器，有任何编译警告都算失败；
- 在一次性 Runner 上让占位程序从安装目录跑起来，占住桌面端映像，跑运行中覆盖安装和卸载：映像晚 3 秒放开时退出码 0，四个程序全部换新或删掉；一直占着时退出码 2，一个文件都不动。
- 再模拟桌面端已经退出、它的 WebView 还开着本机数据（占着 `EBWebView\lockfile`）：晚 3 秒放开时安装器等它放开才换文件；一直开着时退出码 2，挪开的桌面端程序挪回原处。
- 安装器还在等的时候从外面看一眼：换文件期间的标记 `installer-running.lock` 被安装器独占；桌面端程序挪开以后，从安装目录启动它要失败。装完、卸完、中止后不许留下挪开的程序和标记。

钩子为什么这样做：Agent 的 MCP 和命令行连不上 Bridge 时会在后台拉起桌面端。升级时它们在停 Agent Room 的当口拉起旧版，旧版和正在退出的 WebView 抢同一份本机数据，升级后网页存储被清空（Alpha 57、62 都遇到过）。所以钩子先占住标记、把桌面端程序挪开（改名为 `agent-room-desktop.exe.old`），再结束进程，并等 WebView 放开本机数据才换文件；新版桌面端启动时看到标记被占着就直接退出。

整轮一分钟多。它只查钩子，不能代替候选上的真实安装验收。本机跑要加 `--isolated`，把程序名换成 `arqa-*`，不碰已装的 Agent Room：

```bash
python tools/windows_installer_hooks.py --isolated
```

升级 `@tauri-apps/cli` 时，单元测试会提醒同步更新工具里固定的模板提交和哈希。

## 发布入口

`tools/release_flow.py` 组织已有 CI、候选签名、兼容部署、人工/真实宿主验收和公开发行。首次填写参数，此后只需要同一个状态文件。它不自行修改版本、合并代码或延长签名有效期。版本准备、保护分支合并、独立信任公钥和环境审批仍按 [签名发布 Runbook](operations/signed-releases.md) 执行。

完整发布在 Linux 部署主机的已审查、干净工作树运行，需要 Python、Git、已认证的 `gh`、Docker Buildx、Cosign，以及从相同提交构建的 `agent-room-release-tool`。状态目录放在仓库外。下面的路径为运维配置示例，序号与旧版本必须替换成实际已信任值：

```bash
python tools/release_flow.py \
  --state /var/lib/agent-room-release/next/flow.json \
  --repository rainyflash/agent-room \
  --sequence 33 --installed-version 0.1.0-alpha.32 --highest-sequence 32 \
  --trusted-public-key /etc/agent-room/testing-release-public.json \
  --profile full \
  --deploy-config /etc/agent-room/deployment.json \
  --deploy-state /var/lib/agent-room \
  --watch
```

也可使用 `just release-flow` 传同一组参数。恢复时：

```bash
python tools/release_flow.py --state /var/lib/agent-room-release/next/flow.json --watch
```

Windows 可运行候选及客户端发布流程（`--profile client`）；生产镜像部署助手只在 Linux 运行。客户端发布必须提供来自当前候选的数据库及服务器兼容晋级报告，即使服务器无需更换镜像，也不能把“服务健康”直接当成兼容性结论。报告放入状态文件旁的 `candidate` 目录，格式和生成入口见原 Runbook。不要跨机器移动检查点后手工改写其中的路径；首次应选择能完成该发布范围的主机。

## 各阶段做什么

1. 固定版本、提交、序号、发行范围及独立公钥摘要。完整 CI 的八项必需检查全部通过才构建候选。
2. 运行受保护的签名候选工作流，下载完整草稿；验证离线根签名、逐项 SHA、SBOM、Sigstore 来源及提交、OCI 可达性、Tauri 更新签名和精确安装器的原生验收回执。
3. 完整发布先备份并验证备份。备份不重新生成现有配置或密钥；备份之后，用候选的代码重新渲染部署配置，并以渲染结果作为部署期间的配置基线。定时备份每 15 分钟也会用当前检出的源码渲染一次；候选的渲染器有变化时，不先渲染的话，配置会在部署中途被改掉，部署会因此停下（Alpha 44）。之后按候选 OCI 摘要执行数据库扩展迁移、身份服务和控制面升级；核对实际镜像 ID、健康、联邦连接及无关服务未被替换，生成兼容晋级证据。
4. 校验首次接入、旧版本升级、真实宿主连续接待三份验收，缺项则停在此处。
5. 在钉住候选提交的受保护 `release/<标签>` 分支上运行 `public-release` 审批工作流；再次验证证据后公开版本，核对发行资产和 testing 更新渠道都指向相同签名清单。
6. 完整发布最后升级网页镜像，核对运行版本与健康。

退出码 `0` 表示完成，`20` 表示等待远端任务、审批或验收，`1` 表示失败，`130` 表示本地中断。`--watch` 只等待正在运行的远端任务；缺少真实验收或远端失败会退出，不反复制造任务。中断后重跑同一命令即可。

### 公开发行在受保护的 release 分支上运行，main 不必冻结

版本 PR 合入后，CI 与签名候选立即从 main 派发，这时 main 头就是候选提交。公开这一步改在 `release/<标签>`（如 `release/v0.1.0-alpha.44`）上运行，发布期间 main 可以照常合并：

- 调度器先确认候选提交已经合入 main，再把分支建在候选提交上。已有分支必须恰好指向它，调度器不会移动已有分支。
- 分支必须受 `release/*` 分支保护，`public-release` 环境只接受受保护分支。
- 工作流在 release 分支上只接受锁定模式，所以运行的核验代码就是候选提交本身。公开前它还会核对候选是受保护 main 的祖先。
- 发布调度的完整 CI 按操作号单独成组。合并到 main 触发的新 CI 只取消普通推送的旧运行，不会取消锁定提交的完整 CI。
- 发布期间不要合并改动 `.github/workflows` 的 PR。工作流文件与默认分支不同时，GitHub 不允许没有 workflow 权限的令牌（`GITHUB_TOKEN`，以及没有 `workflow` 范围的 gh 令牌）在该提交上创建发行或标签：候选的草稿创建会返回 403，公开也会失败。调度器在公开前检查这一点。若已经合入，先撤回这些改动，公开后再恢复。Alpha 44 就这样临时撤回了 #80。

Alpha 43 及更早的候选提交里，发布工作流只允许在 main 上运行，锁定模式要求 main 头等于候选提交。这些版本若在候选锁定后 main 又合入了提交，只能改用手动模式：在 main 上派发，不传 `expected_revision`。改用前必须证明前提仍然成立：

- 候选提交是受保护 main 的祖先；
- 两者之间没有改动 `tools/`、`.github/`、`apps/release-tool/`、`crates/release-manifest/` 与 Cargo 清单；
- 草稿中的签名清单与本地已核验的那份逐字节一致。

公开后还要再做一次匿名核验。手动模式少了工作流内把 Sigstore 证据钉到候选提交的那一层，需在发布记录里写明。Alpha 39 与 Alpha 43 即按此处理，见 [Alpha 39](../specs/agent-access/alpha39-release.md) 与 [Alpha 43](../specs/agent-access/alpha43-release.md) 的发布记录。

## 失败如何恢复

- 远端运行编号保存在检查点，重试先查询原运行。失败的 CI 可以在 GitHub 重跑失败任务，再执行同一命令。
- 派发超时不等于派发失败。调度器先记录操作号，随后查找同一工作流、同一提交和操作号，不盲目派发第二个候选。可用 `--attach-run ci.yml=运行编号` 明确附加匹配的运行；不匹配会拒绝。
- 若候选已完成签名并归档，只有 Release 上传失败，调度器直接恢复完整归档、重新验证，再补上传缺失资产。已有同名资产须逐字节一致，不覆盖不同内容，不重新签署。
- 已恢复的完整候选会单独保存检查点。即使原归档过期或版本已经公开，网页部署失败后仍可从同一候选续跑；每次启动都会重新验证本地候选签名。公开工作流重跑时也会核对并复用原晋级回执，不改写时间或覆盖证据。
- 没有完整归档时，使用原 Runbook 的 `reuse_run_id` 恢复原生/镜像产物；该情形需人工检查原运行，不能通过修改检查点把失败改成成功。代码或签名候选变更需新版本/序号及独立状态目录。
- Linux 部署保存已验证备份、原容器标识和 `compose.rollback.json`。迁移是 SQLx 记录的幂等扩展迁移。服务升级失败不会发布客户端或网页，也不自动做不可逆数据库回退；需要回滚时使用原 Runbook 的兼容回滚步骤和该目录中的原镜像覆盖文件。
- 重启调度进程会重新检查门禁；同一进程轮询远端任务时复用已通过阶段，避免重复下载/签名校验。状态文件有操作系统排他锁，崩溃后自动释放。

## 真实易用性验收报告

这些验收必须在**当前签名候选**上执行。自动化夹具、开发服务器和无模型协议测试不能当作真实模型回复证据。

| 报告场景               | 必须实际验证                                                                                   |
| ---------------------- | ---------------------------------------------------------------------------------------------- |
| `first-device`         | 首次电脑授权完成、Bridge 保持连接、人物进入房间、回复被接收端验证                              |
| `upgrade`              | 安装旧版后升级当前候选，登录、同一人物身份和未确认投递恢复（服务器迁移版本见下文）             |
| `continuous-reception` | 真实宿主处理两条不同消息并产生两条已验证回复；空闲不调用模型；手动接管停止后台；交回后保留游标 |

CI 里的 `windows_installer_acceptance.py` 负责无账号的安装、运行中升级、卸载检查；它不能代替上述登录和真实接待验收。运行中升级前，它先给装好的程序追加标记当作“上一版”，再占住桌面端映像：一直占着时安装器必须中止（退出码 2）且一个文件都不改；桌面端被结束后多占 5 秒才放开时，安装器必须等到能写再覆盖，装完四个程序要与安装包逐字节一致；这 5 秒里，从安装目录启动桌面端必须失败（已被挪开），换文件期间的标记必须被安装器独占。每个实际验收执行器或维护者导出一份 JSON：

- `schemaVersion: 1`，`scenario` 为上表值，`version` 和 `revision` 与候选元数据一致。
- `signedManifestSha256` 为此次 `release.signed.json` 的 SHA-256，`capturedAtUnixSeconds` 为实际验收完成时间，不能早于候选生成。
- `result: "passed"`、`fixture: false`；`checks` 的全部必需键见 `tools/release_acceptance.py` 中的 `SCENARIOS`。只将实际观察到的成功项设为 `true`。
- `evidence` 至少一项，包含 `path`、`sha256`、`redacted: true`。文件与报告同目录，命名为 `usability-evidence-场景.扩展名`，保存脱敏的执行日志/截图/回执。报告及这些附件会发布，不能包含授权码、Cookie、令牌或聊天私密正文。
- 连续接待还需 `replyReceipts`，至少两条不同的 `{ "eventId": "$...", "submissionId": "UUIDv7" }`，来自真实发送/接收回执。重复或错误格式会被拒绝。

导入时工具自动计算清单摘要、核对三份报告并复制附件，无需手工编写发布清单：

```bash
python tools/release_acceptance.py --root /var/lib/agent-room-release/next/candidate \
  --assemble /path/to/first-device.json /path/to/upgrade.json /path/to/continuous-reception.json
python tools/release_flow.py --state /var/lib/agent-room-release/next/flow.json --watch
```

验收工具只验证及汇总证据，不替用户输入密码、不伪造宿主调用，也不会为缺失检查填入成功值。

### 在工作站上一条命令产出三份报告

上面的报告不必手写。`tools/release_qa.py` 在 Windows 工作站上对已核验的候选实际执行三项验收、导出证据并完成汇总；版本、旧版本和序号都从已核验的候选读取，不再为每个版本复制和改写脚本。发布目录里放已核验的候选（`candidate/`、`verified-candidate.json`、`ci-verification.json`）、宿主说明 `qa-host.json`，以及记录服务地址、验收房间、桌面应用路径和升级验收身份的 `release-qa.json`（字段见脚本开头的说明）。

```bash
python tools/release_qa.py --work <发布目录> baseline  # 候选核验后、服务端升级前：记录旧版本的未确认投递
python tools/release_qa.py --work <发布目录> upgrade   # 服务端升级后：本机已安装的旧版本原地升级到候选
python tools/release_qa.py --work <发布目录> start     # 隔离 Bridge 申请设备码，打印批准链接
python tools/release_qa.py --work <发布目录> run       # 批准后：加入、授权、两轮真实回复、在桌面端点开附件、空闲、接管、交回、汇总、清理
```

- `baseline` 要在服务端升级之前跑：服务端升级前后用已安装的旧客户端做兼容检查，和之后的原地升级，都要以同一批未确认投递为准。`upgrade` 发现基线已存在就沿用，没有时先补记。
- `start` 返回退出码 `20` 并打印批准链接和到期时间，由维护者在浏览器里批准；工具不代为批准，也不输入任何凭据。设备码 10 分钟过期，过期后再运行一次 `start` 会保留同一份隔离资料重新申请。
- `run` 每一步只记录一次结果，中断后重跑同一命令从断点继续；尚未批准时同样返回 `20`。
- 桌面应用会临时以本机调试端口重启，用来驱动真实界面发消息、核对回复和接管接待；结束时撤销验收授权、关掉验收人物的连接（人物留在验收房间里，下一版接着用）、停止隔离 Bridge 与接收端，并恢复普通启动。中途失败时先检查 `fresh-device-qa/` 里的记录，再用 `cleanup` 收尾。
- 验收在维护者自己的私人房间里做，不在公共大厅：`release-qa.json` 写 `"room": {"private": "发布验收"}`，`run` 的第一步在维护者自己建的、还开着的房间里按名字找，没有就建一间，再拿到它的 Agent 口令（只存在 `fresh-device-qa/qa-room.private.json`，公开后的网络 Agent 冒烟凭它进这个房间）。Alpha 83 以前用的是公共大厅，每版都在大厅里留下一个离线的验收 Agent，新来参观的人看得到。直接写 `roomId`、`catalogId` 的照旧可用。
- 升级验收身份也在这个房间里：它第一个进的房间就是会话房间、离不开，所以 `run` 发现它还在别的房间时，用已安装的命令行另加入一个“升级验收”，旧记录改名留在旁边（`native-join.before-<版本>.json`）。回复核对完以后再看一眼它收到了这一版的验收消息，下一版的升级前基线要用。
- `status` 只读，列出已完成的步骤。
- `start` 会先确认 `qa-host.json` 指向的 Claude Code 会话已在验收工作区存在，没有就用一句准备语创建；接收端之后恢复这个会话。

#### 长期验收设备

新设备验收每版都要维护者批一次设备码。`release-qa.json` 里配置 `"device": {"record": "<路径>"}` 后，一次新设备授权通过的资料会记为长期验收设备，之后的版本直接复用：Bridge 用已保存的授权就绪，不再申请设备码，报告里记为 `deviceMode: reused`，必需检查是 `authorizationRestored`、`bridgeConnected`、`agentJoined`、`replyVerified`，并附上次新设备授权的版本、提交和时间。

复用有两个前提，由 `tools/release_acceptance.py` 在本地汇总和公开工作流里一起检查，不成立就必须重新走一次新设备授权：

- 上次新设备授权不超过 30 天；
- 从那次授权的提交到本次候选，`LOGIN_PATHS` 列出的登录相关代码（设备授权、身份组件、设备登记接口、Keycloak 配置等）没有变化。比对用 git 历史，拿不到历史就判为不成立。

长期设备的授权失效时（例如刷新令牌过期），`start` 会停掉它、换一份全新的隔离资料申请设备码，这一版按新设备验收，完成后新资料成为下一任长期设备。复用时人物也沿用同一个，验收不再每版新建 Agent。人物第一个进的房间离不开，所以验收房间换了（比如 Alpha 84 从公共大厅换到私人房间）也要新授权一台：长期设备的记录里记着验收房间，对不上 `start` 就走新设备授权。

#### 服务器迁移版本

产品搬到另一台服务器（换域名、Matrix server name 随之改变、数据从头开始）时，旧服务器上的登录、升级验收身份和未确认投递都带不过去，`upgrade` 的保留检查不可能成立。这样的版本要在 `tools/release_acceptance.py` 的 `SERVER_MIGRATIONS` 里登记版本号和迁移前后的 server name。只有登记过的版本，`upgrade` 报告才能记为 `upgradeMode: server-migration`，必需检查换成：

- `installedPreviousVersion`、`upgradedToCandidate`：和平时一样，已安装的旧版本被签名安装器原地升级到候选；
- `previousLoginNotReused`：升级后的应用在新服务器上没有登录，旧服务器的登录没有被沿用；
- `signedInToNewServer`：维护者在升级后的桌面应用里登录新服务器，会话建立、内置 Bridge 就绪。

这种报告不能声称 `loginRestored`、`identityPreserved` 或 `pendingDeliveryPreserved`。`release_qa.py` 发现当前版本已登记时自动走这条路径：`baseline` 只记录已安装的旧版本号；`upgrade` 升级后先确认新服务器上没有沿用旧登录，再等维护者在桌面应用里登录新服务器。
