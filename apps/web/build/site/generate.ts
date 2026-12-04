import { createHash } from 'node:crypto';
import { mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';

import { siteLanguages, type SiteLanguage } from './copy.js';
import type { PageContext, SiteAssets } from './html.js';
import {
  guideArticlePage,
  guidePath,
  guidesIndexPage,
  landingPage,
  llmsFullTxt,
  llmsTxt,
  movedPage,
  notFoundPage,
  robots,
  sitemap,
  type SiteBuild,
} from './pages.js';

export type SiteSources = {
  /** `apps/web/site`：样式、脚本、插图。 */
  readonly siteDir: string;
  /** `apps/web/public`：标志、图标、分享预览图，和应用用同一份。 */
  readonly publicDir: string;
  /** Geist 的拉丁字符子集（woff2，可变字体）。 */
  readonly fontFile: string;
};

/** 要写出的一个文件：相对网站根目录的路径和内容。 */
export type SiteFile = { readonly path: string; readonly contents: string | Buffer };

function digest(contents: string | Buffer): string {
  return createHash('sha256').update(contents).digest('hex').slice(0, 12);
}

function hashed(name: string, extension: string, contents: string | Buffer): SiteFile {
  return { path: `_site/${name}.${digest(contents)}.${extension}`, contents };
}

async function assetFiles(
  sources: SiteSources,
): Promise<{ assets: SiteAssets; files: SiteFile[] }> {
  const font = hashed('geist', 'woff2', await readFile(sources.fontFile));
  const stylesheet = (await readFile(path.join(sources.siteDir, 'site.css'), 'utf8')).replace(
    'url(geist.woff2)',
    `url(/${font.path})`,
  );
  const css = hashed('site', 'css', stylesheet);
  const script = hashed(
    'site',
    'js',
    await readFile(path.join(sources.siteDir, 'site.js'), 'utf8'),
  );
  const robot = async (name: string) =>
    hashed(
      `robot-${name}`,
      'webp',
      await readFile(path.join(sources.siteDir, `robot-${name}.webp`)),
    );
  // 首屏那扇窗里两台电脑上的 Agent：Windows 上的是胶囊，Mac 上的是圆的。
  const [round, capsule] = await Promise.all(['round', 'capsule'].map(robot));
  // 分享图中英文各一张（`e2e/social-preview.e2e.ts` 生成），带摘要：换了图，社交平台按新地址重新抓。
  const preview = async (language: SiteLanguage) =>
    hashed(
      `social-preview-${language}`,
      'png',
      await readFile(path.join(sources.siteDir, `social-preview-${language}.png`)),
    );
  const [previewEn, previewZh] = await Promise.all(siteLanguages.map(preview));
  if (
    round === undefined ||
    capsule === undefined ||
    previewEn === undefined ||
    previewZh === undefined
  ) {
    throw new Error('Static site assets are incomplete.');
  }
  const fixed: SiteFile[] = [
    {
      path: '_site/mark.svg',
      contents: await readFile(path.join(sources.publicDir, 'agent-room-mark.svg')),
    },
    {
      path: '_site/icon-180.png',
      contents: await readFile(path.join(sources.publicDir, 'icons', '180x180.png')),
    },
    {
      path: '_site/icon-512.png',
      contents: await readFile(path.join(sources.publicDir, 'icons', '512x512.png')),
    },
  ];
  const [mark, icon, logo] = fixed.map((file) => `/${file.path}`);
  if (mark === undefined || icon === undefined || logo === undefined) {
    throw new Error('Static site assets are incomplete.');
  }
  return {
    assets: {
      css: `/${css.path}`,
      script: `/${script.path}`,
      font: `/${font.path}`,
      robots: {
        round: `/${round.path}`,
        capsule: `/${capsule.path}`,
      },
      mark,
      icon,
      logo,
      socialPreview: { en: `/${previewEn.path}`, 'zh-CN': `/${previewZh.path}` },
    },
    files: [font, css, script, round, capsule, previewEn, previewZh, ...fixed],
  };
}

function pagePath(urlPath: string): string {
  return `${urlPath.replace(/^\//u, '')}index.html`;
}

/** IndexNow 的密钥只许字母、数字和连字符，8 到 128 个（www.indexnow.org/documentation）。 */
const INDEXNOW_KEY_PATTERN = /^[A-Za-z0-9-]{8,128}$/u;

/**
 * IndexNow 的密钥文件（`site/indexnow-key.txt`）：网站根目录放一份 `<密钥>.txt`，内容就是密钥。
 * 发版以后 `tools/site_indexnow.py` 把改过的页报给 IndexNow，搜索引擎拿这份文件核对报信的是不是我们。
 * 密钥本来就是公开的，不是凭据。
 */
async function indexNowKeyFile(sources: SiteSources): Promise<SiteFile> {
  const key = (await readFile(path.join(sources.siteDir, 'indexnow-key.txt'), 'utf8')).trim();
  if (!INDEXNOW_KEY_PATTERN.test(key)) {
    throw new Error(
      'site/indexnow-key.txt must hold one IndexNow key: 8-128 letters, digits or -.',
    );
  }
  return { path: `${key}.txt`, contents: key };
}

/** `/en/…` 下每个英文页一份跳转页（见 `movedPage`）。 */
function movedPages(build: SiteBuild, hasEnglishGuides: boolean): SiteFile[] {
  const targets = ['/'];
  if (hasEnglishGuides) targets.push('/guides/');
  for (const guide of build.guides.filter((candidate) => candidate.language === 'en')) {
    targets.push(guidePath('en', guide.slug));
  }
  return targets.map((target) => ({ path: pagePath(`/en${target}`), contents: movedPage(target) }));
}

/** 整个网站要写出的文件，不碰磁盘以外的东西，测试直接看它。 */
export async function siteFiles(sources: SiteSources, build: SiteBuild): Promise<SiteFile[]> {
  const { assets, files } = await assetFiles(sources);
  const hasGuides = Object.fromEntries(
    siteLanguages.map((language) => [
      language,
      build.guides.some((guide) => guide.language === language),
    ]),
  ) as Record<SiteLanguage, boolean>;
  const context: PageContext = { assets, hasGuides, account: build.account };
  const pages: SiteFile[] = siteLanguages.map((language) => ({
    path: pagePath(language === 'en' ? '/' : '/zh/'),
    contents: landingPage(language, context, build),
  }));
  for (const language of siteLanguages.filter((candidate) => hasGuides[candidate])) {
    pages.push({
      path: pagePath(language === 'en' ? '/guides/' : '/zh/guides/'),
      contents: guidesIndexPage(language, context, build),
    });
  }
  for (const guide of build.guides) {
    pages.push({
      path: pagePath(guidePath(guide.language, guide.slug)),
      contents: guideArticlePage(guide, context, build),
    });
  }
  return [
    ...files,
    ...pages,
    ...movedPages(build, hasGuides.en),
    { path: '404.html', contents: notFoundPage(context) },
    { path: 'sitemap.xml', contents: sitemap(build) },
    { path: 'robots.txt', contents: robots() },
    { path: 'llms.txt', contents: llmsTxt(build) },
    { path: 'llms-full.txt', contents: llmsFullTxt(build) },
    await indexNowKeyFile(sources),
  ];
}

export async function writeSite(outDir: string, files: readonly SiteFile[]): Promise<void> {
  await rm(outDir, { force: true, recursive: true });
  for (const file of files) {
    const target = path.join(outDir, file.path);
    await mkdir(path.dirname(target), { recursive: true });
    await writeFile(target, file.contents);
  }
}
