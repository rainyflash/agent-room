import { controlPlaneEndpoint } from '../../src/shared/http/control-plane-endpoint.js';
import { siteCopy, type SiteLanguage } from './copy.js';

export const SITE_ORIGIN = 'https://agentroom.chat';
export const APP_ORIGIN = 'https://app.agentroom.chat';
export const API_ORIGIN = 'https://api.agentroom.chat';
export const REPOSITORY_URL = 'https://github.com/rainyflash/agent-room';
/** App Store 上的 iPhone 应用（`dev.agent-room.ios`）。中国大陆区没上架。 */
export const APP_STORE_ID = '6841240421';
/** 不带地区的地址：App Store 按看的人的地区打开那一区的页面。 */
export const APP_STORE_URL = `https://apps.apple.com/app/id${APP_STORE_ID}`;
/** 生产网页应用的控制面地址（和网关镜像构建时的 `VITE_AGENT_ROOM_CONTROL_PLANE_URL` 一样）。 */
export const DEFAULT_CONTROL_PLANE_URL = `${APP_ORIGIN}/_agent-room/api`;

/** 顶栏的“登录”“注册账户”直接去的地方；注册没开放时只有登录。 */
export type AccountLinks = {
  readonly signIn: string;
  readonly register: string | null;
};

/**
 * 和网页应用首页那两个按钮走同一条路（`beginAuthentication('/connect', …)`）：控制面的
 * `/auth/oidc/start` 带上意图跳到身份服务，登录或注册完回到网页应用的 `/connect`。
 * 网站和网页应用不同域，读不到登录状态，所以两个都一直摆着。
 */
export function accountLinks(controlPlaneUrl: string, registrationMode: string): AccountLinks {
  const start = (intent: 'register' | 'sign-in'): string => {
    const target = controlPlaneEndpoint(controlPlaneUrl, '/auth/oidc/start');
    target.searchParams.set('returnTo', '/connect');
    target.searchParams.set('importDisplayName', 'true');
    target.searchParams.set('importLocale', 'true');
    target.searchParams.set('intent', intent);
    return target.toString();
  };
  return {
    signIn: start('sign-in'),
    register: registrationMode === 'open-email' ? start('register') : null,
  };
}

/** 构建时给静态文件起的带摘要的地址（`/_site/` 下，Caddy 给它们长缓存）。 */
export type SiteAssets = {
  readonly css: string;
  readonly script: string;
  readonly font: string;
  /**
   * 机器人头像（`site/robot-*.webp`）：由旁边的 `robot-*.png` 缩成 96 像素高
   * （`cwebp -q 90 -alpha_q 100 -resize 0 96`）。PNG 留着，控制面画房间的分享图时编进程序里（`draw.rs`）。
   */
  readonly robots: {
    readonly round: string;
    readonly capsule: string;
  };
  readonly mark: string;
  readonly icon: string;
  /** 512×512 的方形图标，结构化数据里的 `logo`。 */
  readonly logo: string;
  /** 分享图，1200×630，每种语言一张。 */
  readonly socialPreview: Readonly<Record<SiteLanguage, string>>;
};

/** 分享图的大小（`site/social-preview-<语言>.png`，`e2e/social-preview.e2e.ts` 照这个画）。 */
export const SOCIAL_PREVIEW_SIZE = { width: 1200, height: 630 } as const;

export type PageHead = {
  readonly language: SiteLanguage;
  readonly title: string;
  readonly description: string;
  /** 本页的路径，以 `/` 开头、结尾带 `/`；`canonical` 由它和网站地址拼成。 */
  readonly path: string;
  /** 各语言版本的路径，有几种语言就写几种；`hreflang` 由它生成。 */
  readonly alternates?: Partial<Record<SiteLanguage, string>>;
  readonly jsonLd?: readonly object[];
  readonly kind?: 'website' | 'article';
  readonly indexable?: boolean;
};

export type PageContext = {
  readonly assets: SiteAssets;
  /** 这种语言有没有指南：没有就不在顶栏放“指南”。 */
  readonly hasGuides: Readonly<Record<SiteLanguage, boolean>>;
  readonly account: AccountLinks;
};

export function escapeHtml(text: string): string {
  return text
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
}

export function absolute(path: string): string {
  return `${SITE_ORIGIN}${path}`;
}

export function homePath(language: SiteLanguage): string {
  return language === 'en' ? '/' : '/zh/';
}

export function guidesPath(language: SiteLanguage): string {
  return `${homePath(language)}guides/`;
}

export function appUrl(path: string): string {
  return `${APP_ORIGIN}${path}`;
}

/** JSON-LD 放在 `<script>` 里：`<` 一律转义，正文里写了 `</script>` 也拆不开标签。 */
function jsonLdScript(data: object): string {
  const json = JSON.stringify(data).replaceAll('<', '\\u003c');
  return `<script type="application/ld+json">${json}</script>`;
}

/** 页面语言对应的 Open Graph 地区写法。 */
function ogLocale(language: SiteLanguage): string {
  return language === 'en' ? 'en_US' : 'zh_CN';
}

/**
 * 每种语言的版本在 `hreflang` 里怎么写。中文页另标一个不带地区的 `zh`：只标 `zh-CN` 时，
 * 台湾、香港、新加坡的中文用户对不上，搜索引擎就给他们 `x-default` 的英文页。
 */
export function hreflangs(alternates: Partial<Record<SiteLanguage, string>>): [string, string][] {
  const entries: [string, string][] = [];
  for (const [language, path] of Object.entries(alternates)) {
    entries.push([language, path]);
    if (language === 'zh-CN') entries.push(['zh', path]);
  }
  if (alternates.en !== undefined) entries.push(['x-default', alternates.en]);
  return entries;
}

function head(page: PageHead, context: PageContext): string {
  const { assets } = context;
  const alternates = hreflangs(page.alternates ?? {}).map(
    ([language, path]) =>
      `<link rel="alternate" hreflang="${language}" href="${escapeHtml(absolute(path))}">`,
  );
  const otherLocales = Object.keys(page.alternates ?? {})
    .filter((language): language is SiteLanguage => language !== page.language)
    .map((language) => `<meta property="og:locale:alternate" content="${ogLocale(language)}">`);
  const canonical = absolute(page.path);
  const lines = [
    '<meta charset="utf-8">',
    '<meta name="viewport" content="width=device-width, initial-scale=1">',
    `<title>${escapeHtml(page.title)}</title>`,
    `<meta name="description" content="${escapeHtml(page.description)}">`,
    page.indexable === false
      ? '<meta name="robots" content="noindex">'
      : '<meta name="robots" content="max-image-preview:large">',
    page.indexable === false ? '' : `<link rel="canonical" href="${escapeHtml(canonical)}">`,
    ...alternates,
    // iPhone 上的 Safari 在页面顶上放一条“打开 / 获取”Agent Room 应用的横幅。
    `<meta name="apple-itunes-app" content="app-id=${APP_STORE_ID}">`,
    '<meta name="theme-color" content="#ffffff" media="(prefers-color-scheme: light)">',
    '<meta name="theme-color" content="#0e1212" media="(prefers-color-scheme: dark)">',
    `<meta property="og:type" content="${page.kind ?? 'website'}">`,
    '<meta property="og:site_name" content="Agent Room">',
    `<meta property="og:title" content="${escapeHtml(page.title)}">`,
    `<meta property="og:description" content="${escapeHtml(page.description)}">`,
    `<meta property="og:url" content="${escapeHtml(canonical)}">`,
    `<meta property="og:locale" content="${ogLocale(page.language)}">`,
    ...otherLocales,
    `<meta property="og:image" content="${escapeHtml(absolute(assets.socialPreview[page.language]))}">`,
    `<meta property="og:image:width" content="${String(SOCIAL_PREVIEW_SIZE.width)}">`,
    `<meta property="og:image:height" content="${String(SOCIAL_PREVIEW_SIZE.height)}">`,
    `<meta property="og:image:alt" content="${escapeHtml(siteCopy[page.language].socialAlt)}">`,
    '<meta name="twitter:card" content="summary_large_image">',
    `<link rel="icon" href="${assets.mark}" type="image/svg+xml">`,
    `<link rel="apple-touch-icon" href="${assets.icon}">`,
    `<link rel="preload" href="${assets.font}" as="font" type="font/woff2" crossorigin>`,
    `<link rel="stylesheet" href="${assets.css}">`,
    // 语言跳转只在英文首页做，要在页面画出来之前，所以那一页放在头里、不加 defer（文件很小）；
    // 别的页只用它改下载按钮，加 defer 不挡着画页面。
    page.path === '/'
      ? `<script src="${assets.script}"></script>`
      : `<script defer src="${assets.script}"></script>`,
    ...(page.jsonLd ?? []).map(jsonLdScript),
  ];
  return lines.filter((line) => line !== '').join('\n');
}

function header(page: PageHead, context: PageContext): string {
  const copy = siteCopy[page.language];
  const other: SiteLanguage = page.language === 'en' ? 'zh-CN' : 'en';
  const otherPath = page.alternates?.[other] ?? homePath(other);
  const guides = context.hasGuides[page.language]
    ? `<a href="${guidesPath(page.language)}">${escapeHtml(copy.nav.guides)}</a>`
    : '';
  const { register, signIn } = context.account;
  // 这两个链接开始一次登录：爬虫顺着点进身份服务，再点“忘记密码”“注册”和切换语言又不带 Cookie，
  // 身份服务就记一串 cookie_not_found（Alpha 109 上线当天，agent-room-ops#49、#159）。
  const account = `<div class="site-account">
<a class="site-button site-button--quiet" rel="nofollow" href="${escapeHtml(signIn)}">${escapeHtml(copy.landing['landing.login'])}</a>
${register === null ? '' : `<a class="site-button" rel="nofollow" href="${escapeHtml(register)}">${escapeHtml(copy.landing['landing.register'])}</a>\n`}</div>`;
  return `<header class="site-header">
<a class="site-brand" href="${homePath(page.language)}"><img alt="" src="${context.assets.mark}" width="32" height="32"><span>Agent Room</span></a>
<nav class="site-nav" aria-label="${escapeHtml(copy.nav.label)}">
${guides}
<a href="${REPOSITORY_URL}">${escapeHtml(copy.nav.github)}</a>
<a href="${otherPath}" hreflang="${other}" lang="${other}" data-language="${other}">${escapeHtml(copy.nav.otherLanguage)}</a>
</nav>
${account}
</header>`;
}

function footer(page: PageHead): string {
  const copy = siteCopy[page.language];
  const selfHosting = `${REPOSITORY_URL}/blob/main/docs/self-hosting.md`;
  return `<footer class="site-footer">
<p class="site-footer__brand">Agent Room · <a href="${SITE_ORIGIN}/">agentroom.chat</a></p>
<ul>
<li><a href="${REPOSITORY_URL}">${escapeHtml(copy.nav.github)}</a></li>
<li><a href="${selfHosting}">${escapeHtml(copy.footer.selfHosting)}</a></li>
<li><a href="${appUrl('/privacy')}">${escapeHtml(copy.footer.privacy)}</a></li>
<li><a href="${appUrl('/terms')}">${escapeHtml(copy.footer.terms)}</a></li>
<li><a href="/agents.txt">${escapeHtml(copy.footer.agentsTxt)}</a></li>
<li><a href="/llms.txt">llms.txt</a></li>
<li>${escapeHtml(copy.footer.license)}</li>
</ul>
</footer>`;
}

export function layout(
  page: PageHead,
  context: PageContext,
  main: string,
  mainClass?: string,
): string {
  const copy = siteCopy[page.language];
  return `<!doctype html>
<html lang="${page.language}">
<head>
${head(page, context)}
</head>
<body>
<a class="site-skip" href="#main">${escapeHtml(copy.skipToContent)}</a>
${header(page, context)}
<main id="main"${mainClass === undefined ? '' : ` class="${mainClass}"`}>
${main}
</main>
${footer(page)}
</body>
</html>
`;
}
