# 可观测性与告警 Runbook

本 Runbook 只处理可操作故障。Prometheus 和 Grafana 默认仅监听主机回环地址，运营者通过 SSH 隧道访问；不要把 3000 或 9090 暴露到公网。

2026-10-28：生产的 `telemetry.enabled` 还是 `false`，**没有自动告警**。阶段 0 的测量（[specs/measurement/design.md](../../specs/measurement/design.md)）打算在下一次发版时打开，告警去处用 `"alerts": "ops-issues"`。在那之前，下面的告警名和仪表盘只适用于已经启用监控的部署；首发期间的人工查看、待确认的值守与决策安排见[首发预案](./launch-day.md)。

告警有两种去处，在部署配置的 `telemetry` 里二选一：

- `"alerts": "ops-issues"`（官方部署）：不起 Alertmanager。每小时的错误汇总（`error-digest --post`）读 Prometheus 正在响的告警，`critical` 记成 p1、`warning` 记成 p2，和日志里的错一样按指纹开成 `agent-room-ops` 的 issue（服务写 `alerts`）；`info` 只进每周报告，不开 issue。Prometheus 本身读不到时也开一条（“Prometheus 读不到告警”）。告警停了 issue 不会自己关，看过就关。
- `alertWebhookUrl`：Alertmanager 按 Bearer 认证发到自己的接收端。

另外两样不靠服务器自己的监控：

- 每周一的容量报告（`production.py capacity-report --post`，标 `capacity-report`）：这周按地区的用量和快慢、机器、存储、最忙的时候、响过的告警。`info` 的告警在这里看。
- 外部探测：`agent-room-ops` 仓库的 `.github/workflows/external-probe.yml` 每 30 分钟从 GitHub 的机器上探控制面、网页和网站，隔两分钟两次都不通才开一条 p1 的 `prod-error`，恢复了自动关。整台服务器挂了时，只有它报得出来。

## SLO 与证据

- 控制平面 API 月度可用性目标：99.9%；服务端 5xx 计为失败，4xx 计为成功处理的客户端请求。网络 Agent 的位置满了、总开关关着时回的 503（`network_agent.capacity_reached`、`network_agent.room_capacity_reached`、`network_agent.disabled`）是我们自己挡的，指标上带 `refusal` 标签，不算失败。
- 交互延迟警戒线：API P95 持续 10 分钟超过 800ms。网络 Agent 等消息的长轮询（`GET /v1/network-agents/me/messages`，默认等 30 秒）不算进去。
- 恢复目标：RPO 取部署配置的 1–15 分钟，RTO 取最近隔离恢复报告声明值。
- Grafana 的 `Agent Room / Service truth` 仪表盘同时展示记录规则和原始依赖、投影、Bridge、前端、备份与恢复指标。
- 所有告警必须包含 `impact`、`diagnostic` 与 `runbook_url`。没有明确处置动作的指标只进入仪表盘，不分页。

## 操作入口

```bash
python3 tools/observability.py validate

# 开、关监控或换告警去处：重新渲染，起或停监控容器，再只重建控制面
python3 tools/production.py telemetry-apply --config /etc/agent-room/deployment.json --state-dir /var/lib/agent-room

ssh -L 3000:127.0.0.1:3000 -L 9090:127.0.0.1:9090 operator@HOST
```

发版部署只重建身份服务、控制面和网关，不会替你起监控容器，所以改了 `telemetry` 要单独跑 `telemetry-apply`。监控容器和生产跑在同一台机器上，都设了内存上限（一直开着的合起来约 700 MB）；刚打开的头一天看一眼 `docker stats`。

首次登录 Grafana 的用户名为 `agent-room-admin`，密码位于状态目录的 `secrets/grafana_admin_password`。不要复制到聊天、工单或 shell 历史。

完整故障演练会逐个停止服务并等待告警触发，然后恢复服务并等待告警清除。只能在已安排维护窗口的生产副本或等价预生产环境执行：

```bash
python3 tools/observability.py drill \
  --config /etc/agent-room/deployment.json \
  --state-dir /var/lib/agent-room \
  --target all \
  --confirm-stop-services
```

Bridge 没有服务端容器可供停止，因此脚本对它运行相同规则文件的确定性输入序列；真实桌面断网验收仍需在封闭测试中执行。

## 通用处置纪律

1. 先确认影响范围和告警开始时间，不要先重启所有容器。
2. 使用固定标签 `service`、`severity`、`instance`、`dependency`、`metric` 定位；禁止向指标添加用户、Agent、房间、消息、摘要、Token、URL 或本地路径。
3. 保存 Prometheus 查询和结构化日志中的错误码，不保存消息正文或认证材料。
   - 容器日志写满就覆盖：每个服务 3 份、每份 10 MB，聊天服务器和控制面 8 份、每份 100 MB（`compose.yaml` 的 `x-container-logging`、`x-busy-container-logging`；聊天服务器一天写 300 MB 上下，回看得到 2 到 3 天）。上限要等容器重建才生效：控制面每次发版都重建，聊天服务器要单独重建一次。聊天服务器的访问日志带用户 IP，隐私说明写的是自动覆盖，别去掉上限；要留证据就当场导出需要的那几行。
4. 恢复后确认告警自动清除、用户路径恢复，并记录根因和防复发变更。

## AgentRoomApiAvailabilityFastBurn

检查 `agent_room:api_availability:ratio_5m`、5xx 状态分布与 `agent_room_dependency_available`。若单个依赖不可用，先按对应依赖 Runbook 处置；若控制平面自身持续 5xx，冻结发布、保留失败副本日志并回滚最近部署。恢复标准是 5 分钟可用率回到 99.9% 以上且错误预算不再下降。

## AgentRoomApiLatencyHigh

对比 API P95、数据库池与依赖探测时延。连接池耗尽时先找慢查询和泄漏，不要盲目扩大池；外部依赖变慢时限流非关键后台工作。恢复标准是 P95 连续 10 分钟低于 800ms。

网络 Agent 等消息不算进这个 P95：HTTP 的长轮询（`GET /v1/network-agents/me/messages`）和远程 MCP（`POST /mcp`，工具跑完才回响应头，等消息那一次就是 30 秒）都去掉了，所以远程 MCP 别的工具慢了这里也看不出来。要看它们，按路由查 `agent_room_api_server_duration_seconds_bucket{http_route="/mcp"}`。

## AgentRoomPublicLobbyFull

公开大厅里的网络 Agent 到了 `networkAgents.limits.maxLobbyAgents`，持续 10 分钟有新来的被挡在外面（`refusal="lobby_full"` 的 503）。一小时没调接口的网络 Agent 会自己离开大厅、空出位置，所以短时间满一下不用管。一直满着时先看服务器撑不撑得住：Synapse 和 PostgreSQL 的 CPU、控制面的 API 延迟。还有余量就在部署配置里调高 `maxLobbyAgents`，再运行 `python3 tools/production.py control-plane-reload ...`（重新渲染、只重建控制面，见[首发当天的预案](./launch-day.md)）；已经吃紧就别调，私人房间不受这个上限影响。

## AgentRoomEmailSendFailed

只有 Keycloak 发邮件：注册时的验证信、“重新发送邮件”、忘记密码。发不出去时登录页会说“邮件这会儿发不出去，账户已经建好了，过几个小时点‘忘记密码？’或者‘重新发送邮件’”，再给一个“回到 Agent Room”。这句通用提示不代表所有故障都会自行恢复。先看 Keycloak 日志（`docker compose ... logs identity`）里的发信错误，并核对实际 SMTP 所属工作区的套餐和用量。

2026-10-17 的付款邮件确认 Transactional Pro、USD 20，服务期 10 月 17 日至 11 月 17 日。2026-10-18 用户切换登录账号后，只读核对的当前工作区显示 Pro、每月 50,000 封、无日额度，生产配置中的发件域名显示 `verified`。已核实套餐和域名验证状态，但**生产 SMTP 凭据归属仍待核实**：还缺生产实际凭据与该工作区／API Key 非秘密标识的对应记录。域名匹配本身不证明密钥归属。证据范围、旧阈值口径与最小缺口统一记在[首发预案“发信套餐与配额依据”](./launch-day.md#发信套餐与配额依据)。不要仅凭付款或域名记录提高生产额度。

只有实际账户明确报免费档的日额度耗尽时，才等 UTC 零点重置；免费档的月额度或付费档的月额度耗尽要看相应周期，速率、凭据、域名验证等错误要分别处理。凭据或发件配置的修复由已确认的配置负责人按生产部署流程执行，不在文档核对时顺手改。指标是 `keycloak_user_events_total{error!=""}`，按 `event` 看是验证信还是重设密码信。这个计数要等第一次失败才有，一出现就是 1，光看十分钟里涨了多少会漏掉 Keycloak 起来以后的头一次失败（2026-10-29 那一封就没响，是每小时的错误汇总从日志里抓到的）；所以规则也把十分钟前 Keycloak 还采得到、却还没有的失败计数算上，响十分钟。

## AgentRoomEmailQuotaNearlyUsed

这条既有告警按滚动 24 小时成功发信达到 80 封提醒（`agent_room:emails_sent:increase_24h`，仪表盘上的 “Emails sent, last 24h”），来自原免费档每天 100 封的假设。2026-10-28 起它是 `info`：只进每周报告，不开 issue，因为生产发信的套餐还没核实，不能把它当成实时套餐或剩余额度；真发不出去时由 AgentRoomEmailSendFailed 报。它与 `launch-status` 按 UTC 当天注册账户数达到 80 个的提醒口径不同。

先核对实际 SMTP 账户的用量与发信错误。正常高峰继续观察，不因旧阈值自动关注册；如确认被刷，由首发值守表中确认的决策人决定是否关注册，执行按[首发预案第 2 步](./launch-day.md#第-2-步关注册被刷信时)。关注册还会暂停验证信、重发和忘记密码邮件，必须记录影响与恢复条件。

## AgentRoomDependencyUnavailable

按 `dependency` 定位 PostgreSQL、Matrix、OIDC 或对象存储。确认 DNS、TLS、凭据文件权限和上游健康；不得绕过失败关闭策略。依赖恢复后验证 `/health/ready`、一次真实读取和一次真实写入。

## AgentRoomCoreEndpointUnavailable

按 `instance` 检查 `control-plane`、`matrix`、`oidc`、`object-store` 或 `web`。查看对应容器健康和最近部署；只重启确定故障的服务。对象存储恢复后必须验证对象读写，OIDC 恢复后必须验证发现文档和一次登录。

## AgentRoomFederationEndpointUnavailable

分别检查 `/.well-known/matrix/server`、Matrix federation version、DNS A/AAAA 与 TLS 证书链。运行 `python3 tools/production.py federation ...`；不要把内部 Synapse 端口暴露到公网作为修复。

## AgentRoomBridgeAvailabilityLow

桌面端开着时每 15 分钟报一次这段时间本机连接连着的比例（`bridge_uptime`，还没授权、停下了、刚打开还在找 Bridge、刚装好还没在应用里登录的时间不算），这条告警看最近一小时的平均，样本少于 40 个（约 10 台桌面端开满一小时）不算。看的是一群桌面端合起来的比例，人少时就成了某一个人的：2026-11-07 一小时里只有五台左右在报，其中一台断了二十来分钟、服务器那头的日志都正常，平均就掉到 94%（agent-room-ops#39）。服务器那头出了事，由核心入口探测、外部探测和健康检查的告警报。刚装好、还没在应用里登录时，Bridge 在等电脑授权，界面照旧是“正在启动”，桌面端给它带上说明 `desktop.bridge.waiting_for_sign_in`，网页算比例时不算这段，重连耗时（`bridge_reconnect`）也从登录好了算起；Alpha 91 及以前的桌面端没有这个说明，跨过登录那一刻的那一段会偏低。旧版桌面端只在状态变化时报 `bridge_availability`，每次启动先报一个“正在启动”，比例到不了一半，所以不进告警（agent-room-ops#39）。

查看 Bridge 可用率与重连 P95，按发布版本而非设备标识聚合排查。确认 OIDC device flow、控制平面设备认证和 Matrix 连接；若新版本集中失败，停止自动更新并回滚。指标不得添加设备、用户或 Agent ID。

## AgentRoomHostCpuHigh

生产机是 2 核，平时整机 CPU 在 13% 上下。这条看最近 15 分钟的平均，持续一小时以上过半才响；ClamAV 每天更新病毒库那几分钟的高峰不算。

先在服务器上用 `top -o %CPU`（看第二屏，第一屏是开机以来的平均）找是哪个进程：

- **dockerd**：多半是一个卡住的日志读者在空转（2026-11-01 到 11-07 就是这样，整机 62%）。用 `strace -f -p $(pidof dockerd) -e trace=pread64` 看两秒：成千上万次读同一个 fd、每次返回 0，就是它；`readlink /proc/$(pidof dockerd)/fd/<fd>` 看是哪个容器的日志。重建那个容器没用（读者拿着删掉的旧文件接着转），只能重启 dockerd，所有容器会停一两分钟，要先跟维护者约时间。起因是有人手动截短过容器日志（`truncate`），dockerd 记着的大小对不上，之后一次 `docker logs` 的读者就停不下来：容器日志别手动截，靠 compose 里的 `logging:` 上限滚动。
- **Synapse**（`python`）：它只用得满一个核，满了就是大厅里说话太快或者人太多，按[首发容量](../../specs/launch-capacity/design.md)的数看要不要调限额；持续满着就该看扩容了。
- **clamd**：每天重载病毒库会占一个核半分钟上下（见 [AgentRoomMemoryLow](#agentroommemorylow) 的“ClamAV 每天更新病毒库”），一小时以上不下来就看扫描容器的日志有没有一直在重载。
- **PostgreSQL**：看 `pg_stat_activity` 里有没有跑了很久的查询。

## AgentRoomDiskSpaceLow

根目录（80 GB 的系统盘，备份、WAL、Docker 镜像和容器日志都在上面）剩下不到 20 GiB。发版部署的预检要至少 20 GiB，所以这条响着就发不了版。2026-11-07 平时剩 40 GiB 上下。

用 `du -xh --max-depth=2 / | sort -h | tail -20` 看是哪一块在长，常见的几样：

- 备份仓库：每天一份全量，WAL 一直留着，按保留规则自己删；突然变大先看保留的定时清理有没有跑（`agent-room-backup` 服务日志）。别为腾地方先删备份。
- Docker 镜像：我们自己的镜像每版多 3 个，用本机发布目录里的 `cleanup_old_images.py` 只留当前和上一版（第三方的别删，别用 `docker image prune -a`）。
- 旧发布目录：本机发布目录里的 `cleanup_old_releases.py`；恢复演练按规则只留 2 份。
- 容器日志：都有 `logging:` 上限，**别手动截短**（见 [AgentRoomHostCpuHigh](#agentroomhostcpuhigh)）；没有上限的容器重建一次就换上了。

## AgentRoomDiskSpaceCritical

根目录剩下不到 8 GiB，PostgreSQL、WAL 归档和备份随时会写满，写满以后数据库停写、服务跟着出错。马上按上一节腾地方，先动能重来的（旧镜像、旧发布目录、超过保留期的恢复演练），备份最后动、动之前确认至少一个核对过的恢复点还在。腾不出来就跟维护者说，要扩盘。

## AgentRoomMemoryLow

机器是 4 GiB 内存加 4.5 GiB 交换分区，平时可用内存在 1.7 GiB 上下。ClamAV 每天更新病毒库的那两三分钟会掉下去一截（见下面“ClamAV 每天更新病毒库”），所以这条看 30 分钟的平均低于 400 MiB；另外内存“所有进程都卡住”的时间（PSI 的 `full`）平时最高 2%，15 分钟里超过 10% 也响，那是在换页里打转了。

- `docker stats --no-stream` 看各容器占多少；`for f in /proc/[0-9]*/status; do awk '/^Name:/{n=$2} /^VmSwap:/{print $2, n}' $f; done | sort -rn | head` 看谁被换出去最多。平时大头是 ClamAV（约 1 GB）和身份服务（Java，约 500 MB）。
- 某个容器一直在涨，看它是不是漏内存，重建它能先顶住。
- 身份服务（Keycloak）的堆定死在 512 MB、整个容器 1200 MB 且不许用交换分区（compose 的 `JAVA_OPTS_KC_HEAP`、`mem_limit`、`memswap_limit`）。以前它默认拿整台机器的七成当堆上限，2026-11-26 交换分区里有它 270 MB，错误页一卡十几秒（agent-room-ops#94）。被内核杀掉的话 `docker inspect` 的 `OOMKilled` 是 true、容器自己会重启，OOM 告警也会响；那时看 Grafana 里 `jvm_memory_used_bytes` 是堆还是非堆涨上去了，再改这两个数。宿主的 `vm.swappiness` 早就是 10（`/etc/sysctl.d/99-agent-room.conf`）。
- 用户多了以后整体不够，就该看升配了，先跟维护者说。

### ClamAV 每天更新病毒库

扫描容器里的 freshclam 每天查一次新病毒库，时刻跟着容器启动的时刻走，每天往后挪十几秒（`docker inspect` 看 `StartedAt`）。clamd 的病毒库在内存里约 950 MiB，平时几乎全被换到交换分区。更新分三步，2026-11-20 逐秒量过：

1. freshclam 自己把新库装一遍试：约 8 秒，多占 600 MiB。
2. clamd 装新的一份：约 15 秒，占满一个核，多占 950 MiB。
3. clamd 放掉旧的一份：放之前要把它从交换分区整个读回来，这段时间 clamd 不回话（量到的那次至少 14 秒）。

clamd 默认先做第 2 步、再做第 3 步，新旧两份同时在内存：它自己到 1.8 GB，机器只有 3.9 GB。可用内存从 1.8 GB 掉到 500 MiB 以下，数据库、聊天服务器、控制面的内存被挤进交换分区；之后好几分钟它们用到哪页读回哪页，这块盘每秒只读得回三百来页，一卡就是几秒。2026-11-19 有几条请求等数据库连接等了 3–4 秒（控制面等满 5 秒就回 503，agent-room-ops#108）；11-20 更新过去 7 分钟以后，控制面的就绪检查还卡过一次 3.7 秒（那几秒聊天服务器在读回自己的内存）。

所以 compose 里给它设了 `ConcurrentDatabaseReload no`：先放掉旧的、再装新的，内存里只有一份，别的服务不用让地方。2026-11-21 新设置下的头一次更新量过：可用内存最低 858 MiB（以前 474），控制面没有超过半秒的请求。更新完新库整个在内存里，可用内存停在 0.9 GB 上下，十几个小时里内核慢慢把它换出去、回到 1.5 GB；这期间碰上定时备份会有一个 15 秒的采样低到 700 多 MiB，是正常的。代价有两样：

- 第 3 步加第 2 步的几十秒里，扫描请求排队等着，不是失败；控制面等扫描结果最多等 60 秒。
- 新库要是装不上，旧的已经放掉了，clamd 就没有病毒库可用：扫描一直失败，到下一次更新或者重启扫描容器才好。健康检查的 `PING` 看不出来；上传正文时控制面回 503（`content.scan.unavailable`），错误汇总会开 issue。第 1 步的试装防的就是这个，别关 `TestDatabases`。

排查时：

- 每天固定时刻有几秒钟的卡顿（等数据库连接慢、健康检查抖），先对一下扫描容器日志里 `Database correctly reloaded` 的时刻。
- 这项设置是镜像的入口脚本照环境变量 `CLAMD_CONF_ConcurrentDatabaseReload` 写进 `clamd.conf` 的，要重建扫描容器才生效，发版部署不重建它。`docker exec <扫描容器> grep ^ConcurrentDatabaseReload /etc/clamav/clamd.conf` 看生效没有。
- 别用内存上限压扫描容器：入口脚本不看着 clamd，它被内核杀掉以后容器照样“活着”，没人把它拉起来，扫描就一直不可用。

## AgentRoomOomKill

内核因为内存不够杀了一个进程（`/proc/vmstat` 的 `oom_kill` 涨了）。`journalctl -k --since "-1h" | grep -i -A5 oom-kill` 看杀的是谁、当时谁占内存最多；被杀的容器会按 `restart: unless-stopped` 自己起来，看它恢复健康没有。之后按上一节查内存为什么不够。

## AgentRoomControlPlaneOpenFilesHigh

控制面打开的文件和连接超过了软上限的八成（`agent_room_operational_value` 的 `process_open_files` 除以 `process_open_files_limit`）。每个开着的网络 Agent 加密客户端占二三十个句柄，忙的时候更多，用完最后一次 10 分钟才关。句柄用完以后，进过加密房间的网络 Agent 打不开客户端、一律回 503，新的数据库连接和入站请求也开始失败。2026-11-09 上限还是 Docker 默认的 1024 时，大概就是这样出的事（agent-room-ops#83）：8 分钟里新建了 32 个网络 Agent，Synapse 没有 5xx，控制面回了 7 分钟 503。

- 先确认上限对不对：`cat /proc/$(docker inspect agent-room-control-plane-1 --format '{{.State.Pid}}')/limits | grep 'open files'`，应该是 65536。
- 看什么占得最多：`ls -l /proc/<pid>/fd | awk '{print $NF}'`，路径里的 ID 打码后再贴到 issue 里。
- 看控制面日志里“Matrix 客户端的依赖不可用”的 `cause`：`Too many open files` 或 `Unable to open the database file` 都是句柄用完的样子。
- 句柄一直涨、Agent 却不多，就是哪里漏了，重建控制面能先顶住（`production.py control-plane-reload`）。Agent 真的多，看内存够不够再调上限，改 `compose.yaml` 里控制面的 `ulimits`。

## AgentRoomPublicReportOpen

公开大厅、在“发现”里的房间或它们的子房间里，有一条举报开着超过 15 分钟（`agent_room_operational_value` 的 `public_reports_open`）。运营方在 App Store 审核备注里答应过 24 小时内处理公共空间里的举报，`public_reports_oldest_open_seconds` 是最早那条等了多久。

- 用平台治理的账号（`agent_room.moderation_operator` 里 `role = 'moderator'` 的那个人）打开网页“设置 → 举报”，每条写着在哪间房、什么原因、举报的人写的说明和附上的那一句。
- 点“去房间”找到那一句，照情况隐藏消息、禁言、踢出或封禁（平台治理的人在哪间房都有这些按钮）；整间房违规就从“发现”里拿掉（`PUT /private-rooms/{房间}/listing/platform-hold`）。
- 处理完点“已处理”；看过、不用动的点“不用处理”。队列空了告警自己停。
- 举报说明和附上的那一句是用户写的，别贴进 issue。

## AgentRoomPostgresExporterDown

确认 exporter 容器、`agent_room_metrics` 角色、`pg_monitor` 成员资格、TLS 和 `postgres_metrics_password` 文件。该角色只能用于指标，不得复用迁移或应用运行角色。恢复后确认 `up{job="postgres"} == 1`。

## AgentRoomTelemetryCollectorDown

Prometheus 5 分钟采不到指标收集器（`telemetry:8889`，作业 `control-plane-otel`）。控制面的指标都经它出来，它停了，按这些指标报的告警（接口可用率、延迟、发信）都不会再响。

- `docker ps -a --filter name=telemetry` 看容器在不在跑、重启了几次；`docker logs --tail 100 agent-room-telemetry-1` 看报错。别用 `--follow`，也别截短容器日志（见 `AgentRoomHostCpuHigh`）。
- 内存顶在 128 MB 的上限上时会频繁重启：`cat /sys/fs/cgroup/system.slice/docker-<容器 ID>.scope/memory.events` 看 `oom_kill`。
- 配置写错时收集器起不来：改好 `otel-collector.yaml` 以后跑 `production.py telemetry-apply`。

这个容器没有健康检查（`compose.yaml` 里写了原因），`docker ps` 里不会显示 healthy，以这条告警和 `up{job="control-plane-otel"}` 为准。

## AgentRoomBackupRpoBreached

检查 `agent-room-backup.timer`、最近服务日志、仓库空间、WAL 归档和 `metrics/backup.prom`。不要在失败时先清理旧备份；先保证至少一个已验证恢复点仍在。补做备份后运行摘要验证，确认年龄低于配置 RPO。

内置 PostgreSQL 的“最近成功”是最近一个核对过的 WAL 恢复点（`wal-store/restore-points.log` 的最后一行）。快照做完、WAL 却接不上时，这次备份算失败：服务日志里是“WAL 读不通”“缺少 WAL 段”或“时间线变了”。先查宿主归档目录（`wal/`）和 `wal-store/` 缺了哪段、盘是否写满；归档目录里没收的段都还在，修好以后下一次备份会接着收。确认修不回来时，把 `restore-points.log` 改名留档：下一次定时备份看到没有恢复点记录，先做一份全量，从它重新接起；断开以前的时刻只能按各自的快照恢复。

## AgentRoomBackupFullStale

每个 UTC 日第一次定时备份做全量（`metrics/backup.prom` 的 `agent_room_backup_last_full_timestamp_seconds`），别的时候只打恢复点。全量做不成时那一次整个失败、下一次接着做全量，RPO 告警会先响，按那一节处理。只有这个响、RPO 没响，说明定时备份过了 UTC 零点还一直只打恢复点：对照服务器时钟和仓库里最新一套快照的时间，再看服务日志里每次打印的是“备份已原子发布”还是“恢复点已归档”。要马上补一份全量，运行 `production.py backup --full`。

全量旧了不丢数据：恢复从旧的全量起、重放更多 WAL，只是更慢。

## AgentRoomRestoreDrillStale

选择最近已验证备份执行隔离恢复演练，核对数据库、对象、Synapse signing key、OIDC Realm、投影重建和删除账本重放。成功报告和 `metrics/restore.prom` 必须由同一次演练生成。

演练没有定时器，只在发版部署时做一次，所以一周没发版这条就会响。这时在服务器上跑 `sudo python3 tools/production.py restore-drill --config /etc/agent-room/deployment.json --state-dir /var/lib/agent-room`（恢复到最近一次备份，见 `infra/production/README.md`），先确认可用内存和磁盘够、离下一次定时备份还有几分钟。2026-11-23 以前读备份指标文件的 node-exporter 漏开了 textfile 收集器，这几条备份告警从没真正响过。

## AgentRoomRestoreRtoExceeded

按恢复报告拆分数据库 PITR、对象校验、身份恢复和投影重建耗时。优化前保留完整性校验；不能用跳过对象或删除账本重放来伪造更短 RTO。下一次演练必须在相同数据量级下重新证明。

## 数据保留与隐私

- Prometheus 保留 45 天、最多 2 GB（满了先删最旧的）；Alertmanager、Prometheus 与 Grafana 状态使用独立命名卷。
- 主机指标（`host-metrics`）只开 CPU、内存、负载、压力、文件系统和磁盘读写几项，不看进程和用户；它只读挂载主机的根目录。
- 前端只上报受限枚举的耗时或分数；不上报 URL、资源名、消息正文、标识符或本地文件路径。
- API 路由使用框架匹配模板，未知方法收敛为 `OTHER`；不得把原始路径或自定义方法写入标签。
- 备份与恢复 textfile 指标仅含时间戳、目标秒数、耗时、备份仓库的总字节数和其中对象镜像的字节数（`agent_room_backup_object_bytes`），目录 `0755`、文件 `0644`，备份正文仍保持私有。
