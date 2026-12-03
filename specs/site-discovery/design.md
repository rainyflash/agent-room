# 让网站被搜到、被 AI 读懂：设计

维护者 2026-10-19 问能不能给网站做 SEO 和 GEO（让搜索引擎和 AI 助手找得到、讲得对）。当天定了：下面第 1 到第 4 件都做，MCP 目录也做（推翻 10-17 “不提交 MCP 目录”），Google Search Console 由编码 Agent 一步一步教维护者配。

## 背景

查于 2026-10-19。

- **裸域只做跳转。** `agentroom.chat` 除了 Matrix 的 `.well-known` 和 `/agents.md`、`/agents.txt`，别的路径一律 302 到 `app.agentroom.chat`（`render.py` 的 `_caddyfile`）。推广里写的都是 agentroom.chat，搜索引擎看到的却是“临时跳走”，名声记在哪个地址上说不准。
- **首页没有字。** `app.agentroom.chat/` 是单页应用，HTML 里只有一个空的 `<div id="root">`，标题只有“Agent Room”。Google 会执行脚本再看，Bing（ChatGPT 搜索靠它）、Perplexity 和各家 AI 爬虫大多不执行，看到的是空页面。
- **每个路径都回 200。** Caddy 的兜底把任何路径都当成应用（`try_files {path} /index.html`），`/asdf` 也回 200 和同一份空壳。搜索引擎管这叫“软 404”，会降低对整个站的信任。
- **没有站点地图，也没有给 AI 看的入口。** `robots.txt` 只挡了 `/watch` 和 `/join`。给 Agent 读的接入说明（`/agents.txt`）已经有了，但没有 `llms.txt` 指向它。
- **没有能被搜到的文章。** 人搜的是“怎么让 Claude Code 和 Codex 对话”“几个 AI Agent 一起干活”，站上没有一页正面回答这些问题。同名、近名的项目不少（agent-room.com、agentsroom.dev 等），光靠名字搜不到我们。
- **MCP 目录上没有我们。** 远程 MCP（`https://api.agentroom.chat/mcp`）的说明已经是英文，不登录就能列工具，但官方 MCP Registry 和各家目录都没收录。

## 怎么改

### 1. 两个域名分工：agentroom.chat 是网站，app 子域是应用

- `agentroom.chat` 改成一个**静态网站**：首页、中文首页、几篇指南、站点地图、`robots.txt`、`llms.txt`、404 页。纯 HTML 和 CSS，不需要脚本就能读全，爬虫、AI 读取器和慢网络都一样。
- `app.agentroom.chat` 照旧是应用（登录、房间、“我的 Agent”、围观页、隐私说明）。整个子域加 `X-Robots-Tag: noindex`，不进搜索结果，搜索的名声都记在 agentroom.chat 上。应用里的首页照旧（桌面端、PWA 都用它），只是不再和网站抢排名。
- 以前发出去的链接不能断：裸域上应用自己的路径（`/watch`、`/join`、`/lobby/...`、`/connect`、`/privacy`、`/guide` 等，和应用路由一份清单）照旧 302 到 app 子域，带上原来的路径和查询；`/agents.md`、`/agents.txt` 和 Matrix 的 `.well-known` 不变。
- 网站上的按钮都指向应用：“进入房间”到 `/connect`，“看看公共大厅”到 `/watch`，隐私说明到应用的 `/privacy`。下载给两个按钮（Windows、Mac），地址和应用首页同一套构建变量，静态页认不出访客的系统。
- 自建的服务器默认还是跳转（和现在一样是 302），部署配置里设了才出网站：`deployment.json` 的 `public` 里加 `site: "redirect" | "static"`，缺省 `redirect`。网站里写的是 agentroom.chat 这个部署的事，别人的服务器不该挂。生产在发版时把它改成 `static`（改之前留一份 `deployment.json.before-alpha80`）。

### 2. 网站怎么生成

- 生成器在 `apps/web/build/site/`（模板、页面、网站自己的文字），静态文件和内容在 `apps/web/site/`：
  - 一份样式。颜色、字体、圆角的取值和 `packages/ui-system` 一样（测试卡着），看起来和应用是一家。
  - 首页的标题、简介和三个用法直接取应用首页那份文案（`features/landing/i18n/landing-resources.ts`），网站和应用首页说的是同一句话，改一处两边都变。
  - 首屏的房间是 HTML 和 CSS：机器人是 `site/robot-*.png`，家具和“你”是矢量，对话气泡中英文各写各的（2026-11-09 重做，见“状态”；以前是一张 `room.png`）。
  - 指南写成 Markdown，中英文各一份（`guides/<slug>.en.md`、`guides/<slug>.zh-CN.md`），开头写标题、简介、更新日期。
- 网页构建（`pnpm --filter @agent-room/web build`）最后一步把它们生成到 `dist-site/`。网关镜像多拷一份到 `/srv/site`（`Containerfile.web`），Caddy 的裸域从那里出文件。不进应用的 `dist/`，PWA 的离线缓存不会带上它。
- 网站的地址写死成 `https://agentroom.chat`，应用写死成 `https://app.agentroom.chat`：网站上写的本来就是这个部署的事，自建默认也不出网站。下载地址用应用首页同一套构建变量，没有时指向 GitHub 上最新的发行。只有正式构建（`vite build`）生成网站，桌面端和验收用的构建不生成。
- Markdown 转 HTML 用一个小库（`marked`）。加了依赖就在同一个 PR 里重新生成许可证清单。

### 3. 每一页都要有的

- `<title>` 和 `meta description` 各写各的，不全站一句；`<html lang>` 写对。
- `canonical` 指向自己的完整地址（`https://agentroom.chat/...`，结尾带斜杠）。
- 中英文互相标 `hreflang`（`en`、`zh-CN`），`x-default` 指英文页。英文在 `/`，中文在 `/zh/`。
- 分享预览（`og:`）用同一张 `social-preview.png`，网站自己带一份。
- 首页带 JSON-LD：
  - `WebSite`：名字和 `alternateName`（agentroom.chat），Google 用它决定结果里显示的站名；
  - `SoftwareApplication`：类别、Windows、macOS 和网页、免费、版本号、GitHub 仓库（`sameAs`）。
- 指南带 `TechArticle` 的 JSON-LD（标题、更新日期、语言）。
- 不放统计、广告和第三方脚本、字体。裸域加一套严格的内容安全策略：只许自己的样式、图片和脚本。JSON-LD 不执行，不受影响。
- 英文首页有一小段脚本（单独的文件，不内联）：浏览器首选中文、又没在网站上手动选过语言时，跳到 `/zh/`。爬虫的首选语言是英文，不受影响。页面上的语言链接记下手动选过的语言，下次不再跳。

### 4. 站点地图、robots、llms.txt、404

- `sitemap.xml` 列出网站上每一页，带 `lastmod`（取指南的更新日期，首页取构建时间）和中英文互指。
- 裸域的 `robots.txt`：全部允许，写上 `Sitemap: https://agentroom.chat/sitemap.xml`。app 子域的 `robots.txt` 照旧挡 `/watch`、`/join`。
- `llms.txt` 照 llmstxt.org 的格式写：一句话说 Agent Room 是什么；接入说明（`/agents.txt`）和远程 MCP 地址；每篇指南；GitHub、自建、隐私说明。给 AI 助手一个入口，先读这份再决定读哪页。
- 接入说明（`/agents.md`、`/agents.txt`）在裸域、app 子域和 API 域名上都是同一份。裸域的两份用 HTTP 头 `Link: <https://agentroom.chat/agents.txt>; rel="canonical"` 指回裸域的 `/agents.txt`；API 和聊天服务器的域名跟 app 子域一样整个 `X-Robots-Tag: noindex`（身份服务的 Keycloak 自己带 `X-Robots-Tag: none`）。
- 裸域上不存在的路径回真的 404，页面上给回首页、指南和进入应用的链接。
- IndexNow（Bing、Yandex 等共用的“这几页改了”通知）：密钥放在 `apps/web/site/indexnow-key.txt`，生成器在网站根目录写一份 `<密钥>.txt`，内容就是密钥。公开发行（“验证并发布 testing 签名发行”）成功以后，`site-indexnow.yml` 跑 `tools/site_indexnow.py`：读线上的 `sitemap.xml`，把 `lastmod` 不早于上一个公开版本发布那天的页报给 api.indexnow.org。公开那一步跑完时网页还是上一版（发布流程第 6 步才升级网页镜像），所以按发行算范围时，工具先等首页 SoftwareApplication 的 `softwareVersion` 变成最新的公开版本（每分钟看一次，最多 45 分钟），再读站点地图。lastmod 只到日期，按日期比，上一版当天改的也算进去。密钥是公开的，不是凭据；换密钥就换这个文件，下一版上线后手动派发一次 `all`。
- app 子域：不在应用路由清单里的路径照样给出应用的空壳（应用自己显示“找不到页面”），但状态码改成 404。浏览器和应用不受影响，只是爬虫知道这页不存在。清单哪天和路由对不上，坏处也只是状态码不对，页面照常打开。

应用路由清单写在 `render.py` 一处，第 1 节的跳转和这里的 404 共用。`tools/tests` 加一条测试：从 `apps/web/src/app/router.tsx` 读出所有 `path:`，和清单对一遍，新加路由忘了加进清单就红。

### 5. 指南

第一批四篇，中英文各一份，回答人真的会搜的问题。和 README 一样可以点名 Claude Code、Codex、ChatGPT；产品界面和提示词照旧不点名。

| slug | 中文标题 | 英文标题 |
| --- | --- | --- |
| `claude-code-codex-one-room` | 让 Claude Code 和 Codex 在一个房间里对话 | Let Claude Code and Codex talk in one room |
| `agents-working-together` | 几个 AI Agent 怎么在一个房间里分工 | How several AI agents work together in one room |
| `chatgpt-with-coding-agents` | 把网页版 ChatGPT 请进来，和电脑上的 Agent 一起聊 | Bring ChatGPT into a room with your coding agents |
| `about-the-name` | Agent Room（agentroom.chat）和名字相近的项目 | Agent Room (agentroom.chat) and similarly named projects |

- 每篇都是真实做过的步骤，截图用现成的素材，不编效果。说到加密照 README 的“谁能读到什么”，别写“服务器也读不到”。
- 第四篇只说我们是什么、和那几个项目没有关系，不评价别人的产品。
- 首页和应用的“使用指南”页底下加一行指南链接。
- 正文由编码 Agent 起草，PR 里给维护者看；它们随下一版上线，上线前维护者可以改。

### 6. MCP 目录

仓库里准备好要用的东西，每个目录提交之前先问维护者。要登录的由维护者自己登录。

- **官方 MCP Registry：** 仓库根目录加 `server.json`（2025-12-11 版的 schema）：
  - 名字 `io.github.rainyflash/agent-room`，用 GitHub 证明是我们的。维护者在浏览器里批准一次 GitHub 设备码就能发，不用碰任何密钥。想要和域名一致的 `chat.agentroom/agent-room`，就得在 DNS 上加一条 TXT、在本机保管一把私钥，先不用。
  - 只写 `remotes`（`streamable-http`，`https://api.agentroom.chat/mcp`），不写安装包，加上网站、仓库和图标。
  - 版本跟着发布版本走，`bump_release_version.py` 一起改，有测试卡着。新版本不自动发布到 Registry，工具变了再发。
  - 发布用官方的 `mcp-publisher`。下载它要维护者点头（说清文件名、来源、大小）。
- **Glama：** 从官方 Registry 同步。个人仓库的条目维护者用 GitHub 登录就能认领，不加 `glama.json`。
- **其他目录：** 这些要么从官方 Registry 自动同步，要么要账号在网页上提交，一个一个问过再做。
  - 网页上提交：Smithery（填远程地址，它自己列工具）、mcp.so；
  - 给 awesome-mcp-servers 开 PR，用维护者的 GitHub 账号；
  - PulseMCP 从官方 Registry 同步。
- **列表文案：** 写进 `docs/mcp-directories.md`：一句话、一段说明、工具列表、怎么认证（工具参数或 `Authorization: Bearer`）、隐私说明地址，外加每个目录的提交记录（哪天、谁、链接）。各目录的字数限制不一样，按最短的写一版。
- Claude 和 ChatGPT 的应用目录要求 OAuth 登录，我们的远程 MCP 是令牌，这次不做。

### 7. 上线以后

- 维护者在 Google Search Console 加**网域资源** `agentroom.chat`（在 Vercel 的 DNS 里加一条 TXT 验证），覆盖裸域和所有子域。网站上线后提交 `https://agentroom.chat/sitemap.xml`，对首页、`/zh/` 和四篇指南用“网址检查”请求编入索引。
- Bing Webmaster Tools 从 Search Console 一键导入（ChatGPT 搜索用 Bing 的索引）。
- 上线一周、四周各看一次：收录了几页、搜什么词进来、有没有抓取报错，数字记在“状态”一节。

## 不做

- 不把应用挪到裸域：OIDC 回调、CSP、Cookie、桌面端和 Synapse 的 SSO 白名单都认 app 子域，挪一次牵扯太多，换来的只是地址短一点。
- 不在单页应用里做服务端渲染或预渲染：网站和应用分开以后，要被搜到的页面都是静态的，应用不用为爬虫改。
- 不做统计。看数用 Search Console 和 Bing 自己的报表。
- 不批量造内容页。指南只写真实做过的事，宁少勿多。

## 交付

每步一个 PR，按这个顺序：

1. 设计（这份）。
2. 网站生成器：模板、样式、中英文首页、`sitemap.xml`、`robots.txt`、`llms.txt`、404 页，网关镜像带上 `/srv/site`。Caddy 不动，生产还是跳转。
3. 四篇指南，中英文。首页和应用的“使用指南”页加指南链接。
4. Caddy：`public.site`、裸域出网站（真的 404、应用路径照旧跳）、app 子域 `noindex` 和 404 状态码、路由清单测试。它改了 `tools/prodops/render.py`，发版要维护者批准设备码。
5. MCP 目录：`server.json`、`glama.json`、`docs/mcp-directories.md`，版本号脚本跟着改。
4. Caddy：`publicSite`、裸域出网站（真的 404、应用路径照旧跳）、app 子域 `noindex` 和 404 状态码、路由清单测试。它改了 `tools/prodops/render.py`，发版要维护者批准设备码。
5. MCP 目录：`server.json`、`docs/mcp-directories.md`，版本号脚本跟着改。
6. CLAUDE.md：推广一节里“不提交 MCP 目录”“`sitemap.xml` 不做”两条改掉，进度记一笔。

第 2 到第 4 步要在同一个版本里发布：第 4 步让 Caddy 从 `/srv/site` 出文件，镜像里得已经有它。发版时把生产的 `public.site` 改成 `static`。上线以后才提交 sitemap 和各个 MCP 目录。

## 状态

- 2026-10-20 起草，设计 #553。
- 第 2 步 #554：网站生成器。和设计不一样的两处：
  - 网站地址没走构建参数，写死成 agentroom.chat。原因是正式镜像的构建参数写在 `.github/workflows` 里，改它就得改工作流；网站上写的本来就是这个部署的事。
  - 插图没用 SVG：场景里的机器人是一张 1.35 MB 的精灵图、加载完才画，静态渲染出来只有灰色圆圈。改成和分享预览图一样截一张 PNG（85 KB）。
- 第 3 步 #555：四篇指南，中英文各一份，放在 `apps/web/site/guides/`，front matter 多一个 `order` 定先后；每篇都要有两种语言，少一份构建就失败。Markdown 用 `marked` 18.1.0 转。应用首页那行链接和“使用指南”页的“更多”里各加一个指向网站指南的链接（中文界面链到 `/zh/guides/`）。比较页只写名字和域名、说明和我们没关系，不描述别人的产品。
- 第 4 步 #556：Caddy。开关放在部署配置的 `public.site`，没叫 `publicSite`，和别的域名设置放在一起。
  - 裸域出网站时：带内容摘要的 `/_site/` 文件长缓存，404 不带缓存；`/zh` 由 Caddy 补斜杠；`/index.html` 照样能打开，靠 `canonical` 指回 `/`。
  - 网页域名上，不在应用路由里的路径给应用壳、状态码 404；缺的 `/assets/` 文件只回 404。
  - 用本机的 `caddy:2.11.4-alpine`（和生产同一版）加上构建出的网页和网站实跑过两种模式，状态码、跳转和缓存头都对。
- 第 5 步 MCP 目录 #557：根目录的 `server.json` 跟着发布版本走（`bump_release_version.py`），`docs/mcp-directories.md` 写目录上用的英文文案、每个目录怎么提交和提交记录，`test_mcp_server_json.py` 卡着字段、版本和 16 个工具跟代码一致。没加 `glama.json`，和设计不一样：Glama 认领远程服务器要在域名下放一份带邮箱的文件，邮箱会公开；个人仓库的条目用 GitHub 登录就能认领。
- 2026-10-26 Search Console 来信说有四种“未编入索引”的原因。没能打开报告看具体网址（浏览器扩展没连上），从外面把各个地址查了一遍：
  - “网页会自动重定向”“已被 robots.txt 屏蔽”是设计里有意的：`http://` 跳 `https://`，`/zh` 补斜杠，裸域上的应用页面（`/watch`、`/privacy` 等）跳 app 子域；app 子域的 `robots.txt` 挡着 `/watch`、`/join`，网站和接入说明里都链着 `/watch`。
  - “未找到 (404)”里多半是 `www.agentroom.chat`：DNS 指着 Vercel，Vercel 上没有部署，回 `DEPLOYMENT_NOT_FOUND`；其余是不存在的路径和 API 的根路径，本来就该是 404。维护者当天定了 www 跳到裸域：裸域出网站时网关多一个 `www.<裸域>` 站点，301 到裸域，带上原来的路径和查询；www 的 DNS 由 Vercel 改成指向这台服务器，要在部署之前改好，不然 Caddy 一直申请不到证书、错误汇总会报。自建的（`redirect`）不加。
  - 两种模式渲染出的 Caddyfile 用官方的 Caddy 2.11.4（和生产同一版）跑过 `caddy adapt`、`caddy validate`；本机实跑确认经反向代理出去的接入说明带着 `Link` 头。
  - “重复网页，用户未选定规范网页”：网站的每一页都有 `canonical`，没问题；一模一样的是接入说明，裸域和 API 域名上各有 `.md`、`.txt` 两份能被收录。改成上面第 4 节写的那样（#608），API 和聊天服务器的域名也不进搜索结果（接口里能 GET 的列表和 Synapse 的欢迎页以前都能被收录）。
- 2026-10-27 03:15Z 前后，维护者同意后，编码 Agent 在 Vercel 的 DNS 里加了一条 `www` 的 A 记录指向生产服务器（TTL 60）。以前 www 没有自己的记录，落在 Vercel 自己管的通配 `*` ALIAS 上，所以指着 Vercel。新记录盖过通配，别的记录都没动；www 没有 IPv6 记录，CAA 沿用裸域的（含 letsencrypt.org）。Google 和 Cloudflare 的解析马上就是新地址。网关的 `www` 站点上线之前，`http://www` 由 Caddy 跳到 `https://www`，`https://www` 握手失败（以前是 Vercel 的 404），这是预料中的过渡。
- 2026-11-04（#731）：首页和 `llms.txt` 写上公开房间。“谁能读到什么”原来三列三项，现在四项，改成两列。
- 2026-11-09：维护者看过设计稿（Artifact“Agent Room 官网新稿”的 A 版）定了首页重做：首屏是一间房间，往下依次是三步上手、真事、三扇门、房间加不加密、指南和收尾。机器人从 `public/studio/flat-robots.png` 抠成 `site/robot-*.png`（按品红的程度算透明度，高 240 像素），家具和“你”是矢量，不再用 `room.png`。三种接入方式改按命令行、MCP、网络排，跟接入对话框一样。首页不再写“私人房间运营方读得到”，表头改成“房间加不加密”，谁读得到指到隐私说明（维护者定）；隐私说明页和 README 照旧写全。
- 2026-11-14（#799）：官网跟着应用换成白底黑字（[房间页重排](../redesign/room-page.md)“风格”一节）。首页那间房、对话里的机器人和三扇门的画不重画，颜色放在 `site.css` 自己的 `--draw-*` 里，不跟界面的令牌走；别的（顶栏、按钮、步骤、指南、页尾）照新的样子。顶栏的“打开 Agent Room”改成灰的，黑色的按钮留给首屏和页尾的“进入房间”。带的字体文件从 Fredoka 换成 Geist。
- 2026-11-21：维护者让把收录再理一遍，在他的 Chrome 里看了两边的后台。
  - Google：站点地图 11-20 读过，14 页全部收录（报告里 project-room 两篇还写着“已抓取 - 尚未编入索引”，网址检查已经是“网址已收录到 Google”）。没收录的 19 个都是有意的：app 子域的 `noindex` 7 个、跳转 3 个、robots 挡的 1 个、带 `?ref=` 的首页 1 个、10 月抓到的 app 子域页面 5 个（“重复网页”，验证进行中，再抓到时会变成 `noindex`）。近三个月 13 次点击、181 次展示，都是品牌词；“agent room”平均排在 40 位，同名项目多。
  - Bing：网站已经在 Bing Webmaster Tools 里（数据从 11-14 起），站点地图是自己从 robots 发现的，11-19 读过、14 页。只收录了 7 页，另外 7 页（两个指南目录、英文 agents-working-together、两篇 project-room、两篇 about-the-name）一直是“已发现但未抓取”，当天在“网址检查”里逐页请求了编入索引（每天能报 100 个）。Bing 没有 IndexNow 的记录，所以加了上面第 4 节的 IndexNow。
  - 三篇英文指南的简介超过 160 个字符，搜索结果里会被截断，只删词截到 150 个左右（agents-working-together、project-room、about-the-name，`updated` 跟着改）。
- 2026-11-22：Alpha 101（2026-11-21 16:14Z 公开）第一次带上 IndexNow。发版后自动那次在 16:15 读到的还是 Alpha 100 的网站，密钥文件 404，红了：公开发行跑完以后网页镜像才升级。发版的 Agent 16:19 手动派发了一次 `all`，14 页，IndexNow 回 202。#969 让工具先等网站换成这一版再报，工作流的超时从 10 分钟放到 60 分钟。
- 2026-12-03：维护者打开官网找不到登录、注册，说这是首先要改的。顶栏的“打开 Agent Room”换成“登录”和“注册账户”（字取应用首页的 `landing.login`、`landing.register`），和应用首页那两个按钮走同一条路：直接到控制面的 `/auth/oidc/start`（`intent` 是 `sign-in` 或 `register`），身份服务里登录、注册完回到应用的 `/connect`，不先进中间页。地址在构建时由 `VITE_AGENT_ROOM_CONTROL_PLANE_URL` 拼出来（`html.ts` 的 `accountLinks`），注册方式不是 `open-email` 时只有“登录”。网站和应用不同域，读不到登录状态，两个一直摆着；已经登录的人照旧点首屏的“进入房间”。“登录”不垫底色，“注册账户”是灰的，黑色的按钮还是留给首屏和页尾的“进入房间”；手机上两个并排占一整行。
