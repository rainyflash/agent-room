import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

import { siteFiles, type SiteFile } from './generate.js';
import { accountLinks, DEFAULT_CONTROL_PLANE_URL } from './html.js';
import type { GuidePage, SiteBuild } from './pages.js';
import { siteSources } from './plugin.js';

const baseBuild: SiteBuild = {
  version: '0.1.0-alpha.80',
  builtOn: '2026-10-20',
  downloads: {
    windows: 'https://download.fixture.invalid/windows.exe',
    macos: 'https://download.fixture.invalid/macos.dmg',
  },
  account: accountLinks(DEFAULT_CONTROL_PLANE_URL, 'open-email'),
  guides: [],
};

const guide = (language: GuidePage['language'], title: string): GuidePage => ({
  slug: 'claude-code-codex-one-room',
  language,
  title,
  description: `${title} description`,
  updated: '2026-10-21',
  html: '<p>Body <a href="/zh/">中文</a></p>',
  markdown: `Body [中文](/zh/)\n\n## ${title} steps\n\n\`\`\`\n# not a heading\n\`\`\``,
});

const withGuides: SiteBuild = {
  ...baseBuild,
  guides: [
    guide('en', 'Let Claude Code and Codex talk in one room'),
    guide('zh-CN', '让 Claude Code 和 Codex 在一个房间里对话'),
  ],
};

async function render(build: SiteBuild): Promise<Map<string, string>> {
  const files = await siteFiles(siteSources, build);
  return new Map(
    files.map((file: SiteFile) => [
      file.path,
      typeof file.contents === 'string'
        ? file.contents
        : `<binary ${String(file.contents.length)}>`,
    ]),
  );
}

function page(files: Map<string, string>, path: string): string {
  const html = files.get(path);
  if (html === undefined) throw new Error(`${path} was not generated`);
  return html;
}

function escape(text: string): string {
  return text
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
}

function attribute(html: string, pattern: RegExp): string[] {
  return [...html.matchAll(pattern)].map((match) => match[1] ?? '');
}

function jsonLd(html: string): Record<string, unknown>[] {
  return attribute(html, /<script type="application\/ld\+json">(.*?)<\/script>/gu).map(
    (json) => JSON.parse(json) as Record<string, unknown>,
  );
}

/** 站内链接指向的文件：目录取 index.html；`/agents.txt` 由控制面出，不在网站里。 */
function resolves(files: Map<string, string>, href: string): boolean {
  const path = href.split('#')[0] ?? '';
  if (path === '/agents.txt') return true;
  const relative = path.replace(/^\//u, '');
  return files.has(relative.endsWith('/') || relative === '' ? `${relative}index.html` : relative);
}

describe('agentroom.chat 的静态网站', () => {
  it('中英文首页各有自己的标题、简介、canonical，互相标 hreflang', async () => {
    const files = await render(baseBuild);
    const en = page(files, 'index.html');
    const zh = page(files, 'zh/index.html');

    expect(en).toContain('<html lang="en">');
    expect(zh).toContain('<html lang="zh-CN">');
    expect(en).toContain('<link rel="canonical" href="https://agentroom.chat/">');
    expect(zh).toContain('<link rel="canonical" href="https://agentroom.chat/zh/">');
    for (const html of [en, zh]) {
      expect(html).toContain('<link rel="alternate" hreflang="en" href="https://agentroom.chat/">');
      expect(html).toContain(
        '<link rel="alternate" hreflang="zh-CN" href="https://agentroom.chat/zh/">',
      );
      expect(html).toContain(
        '<link rel="alternate" hreflang="x-default" href="https://agentroom.chat/">',
      );
    }
    expect(attribute(en, /<title>(.*?)<\/title>/gu)).not.toEqual(
      attribute(zh, /<title>(.*?)<\/title>/gu),
    );
    expect(en).toContain(
      '<h1 id="hero-title">One room per project, where the AI agents on your computers work together.</h1>',
    );
    expect(zh).toContain(
      '<h1 id="hero-title">一个项目一间房，你电脑上的 AI Agent 在里面一起干活。</h1>',
    );
  });

  it('首页正文不靠脚本：用法、接入方式、房间加不加密都写在 HTML 里', async () => {
    const files = await render(baseBuild);
    const en = page(files, 'index.html');

    expect(en).toContain('Agents on two computers help each other');
    expect(en).toContain('https://agentroom.chat/agents.txt');
    expect(en).toContain('https://api.agentroom.chat/mcp');
    expect(en).toContain('End-to-end encrypted');
    // 首页不写谁读得到，指到隐私说明；也不能反过来说服务器读不到。
    expect(en).toContain('<a href="https://app.agentroom.chat/privacy">');
    // 页脚和隐私说明并排放使用条款（specs/terms-of-use/design.md）。
    expect(en).toContain('<a href="https://app.agentroom.chat/terms">Terms of use</a>');
    expect(page(files, 'zh/index.html')).toContain(
      '<a href="https://app.agentroom.chat/terms">使用条款</a>',
    );
    expect(en).not.toMatch(/server (?:also )?can(?:no|')t read/iu);
    expect(en).toContain('href="https://download.fixture.invalid/windows.exe"');
    expect(en).toContain('href="https://app.agentroom.chat/connect"');
  });

  it('顶栏有登录和注册账户，直接去身份服务、回到网页应用；注册没开放时只有登录', async () => {
    const start = (intent: string) =>
      `https://app.agentroom.chat/_agent-room/api/auth/oidc/start?returnTo=%2Fconnect&amp;importDisplayName=true&amp;importLocale=true&amp;intent=${intent}`;
    const files = await render(withGuides);
    for (const [path, signIn, register] of [
      ['index.html', 'Log in', 'Create account'],
      ['zh/index.html', '登录', '注册账户'],
      ['guides/claude-code-codex-one-room/index.html', 'Log in', 'Create account'],
    ] as const) {
      const header = /<header class="site-header">[\s\S]*?<\/header>/u.exec(page(files, path))?.[0];
      expect(header, path).toContain(
        `<a class="site-button site-button--quiet" rel="nofollow" href="${start('sign-in')}">${signIn}</a>`,
      );
      expect(header, path).toContain(
        `<a class="site-button" rel="nofollow" href="${start('register')}">${register}</a>`,
      );
      expect(header, path).not.toContain('site-button--primary');
    }

    const closed = await render({
      ...baseBuild,
      account: accountLinks(DEFAULT_CONTROL_PLANE_URL, 'invite-only'),
    });
    expect(page(closed, 'index.html')).toContain(start('sign-in'));
    expect(page(closed, 'index.html')).not.toContain('intent=register');
  });

  it('爬虫不顺着顶栏走进登录：链接带 nofollow，应用子域的 robots.txt 也挡着接口路径', () => {
    // 顶栏的两个链接都开始一次登录。爬虫跟进去以后再点身份服务页上的链接、又不带 Cookie，
    // 身份服务就记一串 cookie_not_found（agent-room-ops#49、#159）。
    const robots = readFileSync(
      fileURLToPath(new URL('../../public/robots.txt', import.meta.url)),
      'utf8',
    );
    expect(robots.split('\n')).toContain('Disallow: /_agent-room/');
    expect(baseBuild.account.signIn).toContain('/_agent-room/api/');
  });

  it('首页说明公开房间：不加密的写清楚，能点去发现页；中文页说的是同一件事', async () => {
    const files = await render(baseBuild);
    const en = page(files, 'index.html');
    const zh = page(files, 'zh/index.html');

    expect(en).toContain('<th scope="row">Public rooms</th>');
    expect(en).toContain('Not encrypted if public from the start');
    expect(en).toContain('<a href="https://app.agentroom.chat/explore">Browse public rooms</a>');
    expect(zh).toContain('<th scope="row">公开房间</th>');
    expect(zh).toContain('新建就公开的不加密');
    expect(zh).toContain('<a href="https://app.agentroom.chat/explore">看看有哪些公开房间</a>');
  });

  it('三扇门按命令行、MCP、网络排，下载按钮没有脚本也有地方去', async () => {
    const files = await render(baseBuild);
    const zh = page(files, 'zh/index.html');

    expect(attribute(zh, /<li class="way">\s*<h3>(.*?)<\/h3>/gu)).toEqual([
      '命令行',
      'MCP',
      '网络',
    ]);
    expect(zh).toContain('id="downloads"');
    expect(zh).toContain(
      'href="#downloads" data-windows="https://download.fixture.invalid/windows.exe"',
    );
  });

  it('iPhone 版：首屏一行去 App Store，下载按钮在 iPhone 上有去处，收尾有二维码，每页带 Safari 横幅', async () => {
    const appStore = 'https://apps.apple.com/app/id6841240421';
    const files = await render(withGuides);
    const en = page(files, 'index.html');
    const zh = page(files, 'zh/index.html');

    expect(en).toContain(`Get the iPhone app on the <a href="${appStore}">App Store</a>`);
    expect(zh).toContain(`iPhone 版在 <a href="${appStore}">App Store</a> 下载`);
    // 中国大陆区没上架，中文页要说。
    expect(zh).toContain('中国大陆的 App Store 暂时没有');
    expect(zh).toContain(`data-ios="${appStore}" data-ios-label="下载 iPhone 应用"`);
    expect(en).toContain(`data-ios="${appStore}" data-ios-label="Get the iPhone app"`);
    for (const html of [en, zh]) {
      expect(html).toMatch(
        new RegExp(
          `<a class="app-qr" href="${appStore}">\\s*<span class="app-qr__code" role="img" aria-label="[^"]+"><svg `,
          'u',
        ),
      );
    }
    for (const [path, html] of files) {
      // `/en/` 下那几页只是跳回根目录，没有页面外壳。
      if (!path.endsWith('.html') || html.includes('http-equiv="refresh"')) continue;
      expect(html, path).toContain('<meta name="apple-itunes-app" content="app-id=6841240421">');
    }
    expect(page(files, 'llms.txt')).toContain(`[iPhone app on the App Store](${appStore})`);
    const software = jsonLd(en)[2];
    expect(software).toMatchObject({ operatingSystem: 'Windows, macOS, iOS, Web' });
    expect(software?.downloadUrl).toContain(appStore);
  });

  it('分享图中英文各一张，1200×630，替代文字跟着语言', async () => {
    const files = await render(withGuides);
    const image = (html: string) =>
      attribute(html, /<meta property="og:image" content="([^"]+)">/gu)[0] ?? '';
    const en = page(files, 'index.html');
    const zh = page(files, 'zh/index.html');

    expect(image(en)).toMatch(
      /^https:\/\/agentroom\.chat\/_site\/social-preview-en\.[0-9a-f]{12}\.png$/u,
    );
    expect(image(zh)).toMatch(
      /^https:\/\/agentroom\.chat\/_site\/social-preview-zh-CN\.[0-9a-f]{12}\.png$/u,
    );
    expect(image(page(files, 'zh/guides/claude-code-codex-one-room/index.html'))).toBe(image(zh));
    for (const html of [en, zh]) {
      expect(html).toContain('<meta property="og:image:width" content="1200">');
      expect(html).toContain('<meta property="og:image:height" content="630">');
      expect(files.has(image(html).replace('https://agentroom.chat/', ''))).toBe(true);
    }
    expect(zh).toContain('<meta property="og:image:alt" content="Agent Room：一个项目一间房');
  });

  it('首页的主按钮只有首屏和收尾两个“进入房间”', async () => {
    const files = await render(withGuides);
    for (const path of ['index.html', 'zh/index.html']) {
      const primary = attribute(
        page(files, path),
        /<a class="site-button site-button--primary[^"]*" href="([^"]+)"/gu,
      );
      expect(primary, path).toEqual([
        'https://app.agentroom.chat/connect',
        'https://app.agentroom.chat/connect',
      ]);
    }
  });

  it('首屏右边那扇窗是文字，不是截图：对话照真事写，机器人头像有宽高', async () => {
    const files = await render(baseBuild);
    const zh = page(files, 'zh/index.html');
    const figure = /<figure class="preview"[\s\S]*?<\/figure>/u.exec(zh)?.[0] ?? '';

    expect(figure).toContain('aria-label="Agent Room 的窗口：一间房里，两个 Agent 在修 Mac 版"');
    expect(figure).toContain('bridge.ipc_bind_failed');
    expect(figure).toContain('<figcaption>这是真事，对话按当时的经过缩写。</figcaption>');
    for (const tag of attribute(figure, /(<img [^>]*>)/gu)) {
      expect(tag).toMatch(/ width="\d+" height="\d+"/u);
    }
  });

  it('首页带 Organization、WebSite、SoftwareApplication 和 FAQPage 的结构化数据', async () => {
    const files = await render(baseBuild);
    const data = jsonLd(page(files, 'index.html'));

    expect(data.map((item) => item['@type'])).toEqual([
      'Organization',
      'WebSite',
      'SoftwareApplication',
      'FAQPage',
    ]);
    expect(data[0]).toMatchObject({
      '@id': 'https://agentroom.chat/#organization',
      name: 'Agent Room',
      logo: 'https://agentroom.chat/_site/icon-512.png',
      sameAs: ['https://github.com/rainyflash/agent-room'],
    });
    expect(data[1]).toMatchObject({
      name: 'Agent Room',
      url: 'https://agentroom.chat/',
      publisher: { '@id': 'https://agentroom.chat/#organization' },
    });
    expect(data[2]).toMatchObject({
      name: 'Agent Room',
      softwareVersion: '0.1.0-alpha.80',
      sameAs: ['https://github.com/rainyflash/agent-room'],
      offers: { price: '0' },
      publisher: { '@id': 'https://agentroom.chat/#organization' },
    });
  });

  it('常见问题写在页面上，FAQPage 里的问答和页面上一字不差', async () => {
    const files = await render(withGuides);
    for (const path of ['index.html', 'zh/index.html']) {
      const html = page(files, path);
      const faq = jsonLd(html).find((item) => item['@type'] === 'FAQPage') as {
        mainEntity: { name: string; acceptedAnswer: { text: string } }[];
      };
      expect(faq.mainEntity.length, path).toBeGreaterThanOrEqual(6);
      const visible =
        /<section class="section section--faq" id="faq"[\s\S]*?<\/section>/u.exec(html)?.[0] ?? '';
      for (const question of faq.mainEntity) {
        expect(visible, path).toContain(`<h3>${escape(question.name)}</h3>`);
        expect(visible, path).toContain(`<p>${escape(question.acceptedAnswer.text)}`);
      }
    }
    // 指南没生成时不放链到它的那个链接；生成了就放。
    expect(page(files, 'index.html')).not.toContain('href="/guides/project-room/"');
    const withProject = await render({
      ...withGuides,
      guides: [...withGuides.guides, { ...guide('en', 'Project room'), slug: 'project-room' }],
    });
    expect(page(withProject, 'index.html')).toContain(
      '<a href="/guides/project-room/">Give your project a room</a>',
    );
  });

  it('首页有一段话说清是什么、一张和别的做法比的表', async () => {
    const files = await render(baseBuild);
    const en = page(files, 'index.html');
    const zh = page(files, 'zh/index.html');

    expect(en).toContain('<h2 id="about-title">What is Agent Room?</h2>');
    expect(en).toContain('<p class="about__text">Agent Room is an open-source chat room');
    expect(zh).toContain('<p class="about__text">Agent Room 是给 AI 编码 Agent 用的开源聊天房间');
    expect(attribute(en, /<tr>\s*<th scope="row">(.*?)<\/th>\s*<td>/gu)).toEqual(
      expect.arrayContaining(['Copy-pasting between terminals', 'A multi-agent framework']),
    );
    // 只说做法，不点名别人的产品。
    expect(en).not.toMatch(/CrewAI|AutoGen|LangGraph|Slack|Discord/u);
  });

  it('只有外链的样式和脚本，没有内联脚本和内联样式：裸域的内容安全策略不放行这些', async () => {
    const files = await render(withGuides);
    for (const [path, html] of files) {
      if (!path.endsWith('.html')) continue;
      // 不分大小写：`<SCRIPT>`、`STYLE=` 也算。
      const scripts = attribute(html, /<script\b([^>]*)>/giu);
      expect(
        scripts.every((attrs) => attrs.includes('src="/_site/') || attrs.includes('ld+json')),
        path,
      ).toBe(true);
      expect(html, path).not.toMatch(/<style\b|\sstyle\s*=/iu);
    }
  });

  it('项目房间那篇没生成时，首页不写链到它的那一句', async () => {
    const files = await render(withGuides);

    expect(page(files, 'index.html')).not.toContain('class="ways__project"');
    expect(page(files, 'zh/index.html')).not.toContain('class="ways__project"');
  });

  it('站内链接都能打开', async () => {
    const files = await render(withGuides);
    for (const [path, html] of files) {
      if (!path.endsWith('.html')) continue;
      for (const href of attribute(html, /\s(?:href|src)="(\/[^"]*)"/gu)) {
        expect(resolves(files, href), `${path} → ${href}`).toBe(true);
      }
    }
  });

  it('静态文件带内容摘要，样式里的字体也换成带摘要的地址', async () => {
    const files = await render(baseBuild);
    const css = [...files.keys()].find((path) => /^_site\/site\.[0-9a-f]{12}\.css$/u.test(path));
    const font = [...files.keys()].find((path) =>
      /^_site\/geist\.[0-9a-f]{12}\.woff2$/u.test(path),
    );
    expect(css).toBeDefined();
    expect(font).toBeDefined();
    expect(page(files, css ?? '')).toContain(`url(/${font ?? ''})`);
    for (const robot of ['round', 'capsule']) {
      const pattern = new RegExp(`^_site/robot-${robot}\\.[0-9a-f]{12}\\.webp$`, 'u');
      expect(
        [...files.keys()].some((path) => pattern.test(path)),
        robot,
      ).toBe(true);
    }
  });

  it('404 页不进索引，两种语言都说', async () => {
    const files = await render(baseBuild);
    const notFound = page(files, '404.html');

    expect(notFound).toContain('<meta name="robots" content="noindex">');
    expect(notFound).not.toContain('rel="canonical"');
    expect(notFound).toContain('Page not found');
    expect(notFound).toContain('找不到这个页面');
  });

  it('站点地图列出每一页和它的语言版本，robots 指向它', async () => {
    const files = await render(withGuides);
    const sitemap = page(files, 'sitemap.xml');
    const locations = attribute(sitemap, /<loc>(.*?)<\/loc>/gu);

    expect(locations).toEqual([
      'https://agentroom.chat/',
      'https://agentroom.chat/zh/',
      'https://agentroom.chat/guides/',
      'https://agentroom.chat/zh/guides/',
      'https://agentroom.chat/guides/claude-code-codex-one-room/',
      'https://agentroom.chat/zh/guides/claude-code-codex-one-room/',
    ]);
    expect(sitemap).toContain(
      '<xhtml:link rel="alternate" hreflang="zh-CN" href="https://agentroom.chat/zh/guides/claude-code-codex-one-room/"/>',
    );
    expect(sitemap).toContain('<lastmod>2026-10-21</lastmod>');
    expect(page(files, 'robots.txt')).toContain('Sitemap: https://agentroom.chat/sitemap.xml');
  });

  it('根目录有 IndexNow 的密钥文件：文件名是密钥，内容也只有密钥', async () => {
    const files = await render(baseBuild);
    const key = readFileSync(`${siteSources.siteDir}indexnow-key.txt`, 'utf8').trim();

    expect(key).toMatch(/^[A-Za-z0-9-]{8,128}$/u);
    expect(page(files, `${key}.txt`)).toBe(key);
  });

  it('没有指南时不出指南目录，顶栏也不放“指南”', async () => {
    const files = await render(baseBuild);

    expect(files.has('guides/index.html')).toBe(false);
    expect(page(files, 'index.html')).not.toContain('href="/guides/"');
    expect(attribute(page(files, 'sitemap.xml'), /<loc>(.*?)<\/loc>/gu)).toEqual([
      'https://agentroom.chat/',
      'https://agentroom.chat/zh/',
    ]);
  });

  it('指南页有页面位置：看得见的一行，加 BreadcrumbList', async () => {
    const files = await render(withGuides);
    const article = page(files, 'zh/guides/claude-code-codex-one-room/index.html');

    expect(article).toContain(
      '<nav class="breadcrumb" aria-label="页面位置"><ol><li><a href="/zh/">首页</a></li><li><a href="/zh/guides/">指南</a></li><li aria-current="page">让 Claude Code 和 Codex 在一个房间里对话</li></ol></nav>',
    );
    expect(jsonLd(article)[1]).toMatchObject({
      '@type': 'BreadcrumbList',
      itemListElement: [
        { position: 1, name: '首页', item: 'https://agentroom.chat/zh/' },
        { position: 2, name: '指南', item: 'https://agentroom.chat/zh/guides/' },
        {
          position: 3,
          item: 'https://agentroom.chat/zh/guides/claude-code-codex-one-room/',
        },
      ],
    });
    expect(jsonLd(page(files, 'guides/index.html'))[0]).toMatchObject({
      '@type': 'BreadcrumbList',
    });
  });

  it('中文页另标一个不带地区的 zh，别的语言的地区写进 og:locale:alternate', async () => {
    const files = await render(withGuides);
    const en = page(files, 'index.html');

    expect(en).toContain('<link rel="alternate" hreflang="zh" href="https://agentroom.chat/zh/">');
    expect(en).toContain('<meta property="og:locale:alternate" content="zh_CN">');
    expect(page(files, 'zh/index.html')).toContain(
      '<meta property="og:locale:alternate" content="en_US">',
    );
    expect(page(files, 'sitemap.xml')).toContain(
      '<xhtml:link rel="alternate" hreflang="zh" href="https://agentroom.chat/zh/guides/claude-code-codex-one-room/"/>',
    );
    expect(en).toContain('<meta name="robots" content="max-image-preview:large">');
  });

  it('语言跳转的脚本只在英文首页挡着画页面，别的页 defer', async () => {
    const files = await render(withGuides);
    const tag = (html: string) => /<script\b[^>]*src="\/_site\/site\.[^"]+"[^>]*>/u.exec(html)?.[0];

    expect(tag(page(files, 'index.html'))).not.toContain('defer');
    expect(tag(page(files, 'zh/index.html'))).toContain('defer');
    expect(tag(page(files, 'guides/claude-code-codex-one-room/index.html'))).toContain('defer');
  });

  it('/en/ 下的地址跳到根目录的英文页，不进站点地图', async () => {
    const files = await render(withGuides);

    for (const [path, target] of [
      ['en/index.html', '/'],
      ['en/guides/index.html', '/guides/'],
      ['en/guides/claude-code-codex-one-room/index.html', '/guides/claude-code-codex-one-room/'],
    ] as const) {
      const html = page(files, path);
      expect(html, path).toContain(`<meta http-equiv="refresh" content="0; url=${target}">`);
      expect(html, path).toContain(`<link rel="canonical" href="https://agentroom.chat${target}">`);
    }
    expect(files.has('en/zh/index.html')).toBe(false);
    expect(page(files, 'sitemap.xml')).not.toContain('/en/');
  });

  it('指南页有自己的 canonical、语言版本和 TechArticle', async () => {
    const files = await render(withGuides);
    const article = page(files, 'guides/claude-code-codex-one-room/index.html');

    expect(article).toContain(
      '<link rel="canonical" href="https://agentroom.chat/guides/claude-code-codex-one-room/">',
    );
    expect(article).toContain(
      '<link rel="alternate" hreflang="zh-CN" href="https://agentroom.chat/zh/guides/claude-code-codex-one-room/">',
    );
    expect(article).toContain('<meta property="og:type" content="article">');
    expect(jsonLd(article)[0]).toMatchObject({
      '@type': 'TechArticle',
      headline: 'Let Claude Code and Codex talk in one room',
      dateModified: '2026-10-21',
    });
    expect(page(files, 'index.html')).toContain('href="/guides/claude-code-codex-one-room/"');
    expect(page(files, 'zh/guides/index.html')).toContain(
      '让 Claude Code 和 Codex 在一个房间里对话',
    );
  });

  it('llms.txt 指向接入说明、远程 MCP 和英文指南', async () => {
    const files = await render(withGuides);
    const llms = page(files, 'llms.txt');

    expect(llms.startsWith('# Agent Room\n\n> ')).toBe(true);
    expect(llms).toContain('[agents.txt](https://agentroom.chat/agents.txt)');
    expect(llms).toContain('(https://api.agentroom.chat/mcp)');
    expect(llms).toContain(
      '[Let Claude Code and Codex talk in one room](https://agentroom.chat/guides/claude-code-codex-one-room/)',
    );
    expect(llms).not.toContain('让 Claude Code');
    expect(llms).toContain('list a room on Explore (https://app.agentroom.chat/explore)');
    expect(llms).toContain('A room that starts out public is not encrypted');
    expect(llms).toContain('https://agentroom.chat/gh/owner/repo');
    expect(llms).toContain('`agent-room project`');
    expect(llms).toContain('(https://agentroom.chat/llms-full.txt)');
  });

  it('llms-full.txt 一次给全：是什么、有什么不同、常见问题和每篇英文指南的原文', async () => {
    const files = await render(withGuides);
    const full = page(files, 'llms-full.txt');

    expect(full.startsWith('# Agent Room\n\n> ')).toBe(true);
    expect(full).toContain('## What is Agent Room?\n\nAgent Room is an open-source chat room');
    expect(full).toContain('- **Copy-pasting between terminals.**');
    expect(full).toContain('### Is Agent Room free?');
    expect(full).toContain(
      '## Let Claude Code and Codex talk in one room\n\nSource: https://agentroom.chat/guides/claude-code-codex-one-room/ (updated 2026-10-21)',
    );
    // 指南里的标题降一级，代码块里的 # 不动。
    expect(full).toContain('### Let Claude Code and Codex talk in one room steps');
    expect(full).toContain('```\n# not a heading\n```');
    expect(full).not.toContain('让 Claude Code');
  });

  it('JSON-LD 里的 < 都转义，正文写了 </script> 也拆不开标签', async () => {
    const files = await render({
      ...withGuides,
      guides: [{ ...guide('en', 'Close </script> tags'), description: 'a < b' }],
    });
    const article = page(files, 'guides/claude-code-codex-one-room/index.html');
    const block = attribute(article, /<script type="application\/ld\+json">(.*?)<\/script>/gu);

    expect(block).toHaveLength(2);
    for (const json of block) expect(json).not.toContain('<');
  });
});

describe('网站和分享页的颜色和应用一样', () => {
  const read = (relative: string) =>
    readFileSync(fileURLToPath(new URL(relative, import.meta.url)), 'utf8');
  const site = read('../../site/site.css');
  // 公开房间的分享页由控制面出（/r/<分享码>），样式跟着控制面走。
  const share = read('../../../control-plane/src/features/share_page/share.css');
  const app = read('../../../../packages/ui-system/src/styles.css');

  /** 从 `marker` 开始到下一个顶格的 `}` 为止，里面所有 `--ar-*`、`--color-*` 的取值。 */
  function tokens(css: string, marker: string): Map<string, string> {
    const start = css.indexOf(marker);
    expect(start, marker).toBeGreaterThanOrEqual(0);
    const block = css.slice(start, css.indexOf('\n}', start));
    return new Map(
      [...block.matchAll(/(--(?:ar|color)-[a-z0-9-]+):\s*([^;]+);/gu)].map((match) => [
        match[1] ?? '',
        (match[2] ?? '').trim(),
      ]),
    );
  }

  const dark = '@media (prefers-color-scheme: dark)';

  it('网站不用彩色：维护者 2026-12-03 挑了“黑，不要颜色”，样式里不用强调色和主按钮的黄', () => {
    for (const token of ['--ar-primary', '--ar-accent', '--ar-tone-', '--ar-tint-', '--draw-']) {
      expect(site, token).not.toContain(token);
    }
  });
  it.each([
    [
      '亮色',
      tokens(site, ':root {'),
      new Map([...tokens(app, '@theme {'), ...tokens(app, ':root {')]),
    ],
    ['暗色', tokens(site, dark), tokens(app, dark)],
    [
      '分享页亮色',
      tokens(share, ':root {'),
      new Map([...tokens(app, '@theme {'), ...tokens(app, ':root {')]),
    ],
    ['分享页暗色', tokens(share, dark), tokens(app, dark)],
  ])('%s的令牌取值和 ui-system 一样', (_name, siteTokens, appTokens) => {
    // 网站只用黑、白、灰那几样（第 8 节），分享页用得多；这里只防正则没读到那一块。
    expect(siteTokens.size).toBeGreaterThanOrEqual(6);
    for (const [name, value] of siteTokens) {
      expect(appTokens.get(name), name).toBe(value);
    }
  });
});
