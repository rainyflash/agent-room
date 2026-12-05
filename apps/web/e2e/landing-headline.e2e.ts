import path from 'node:path';

import { expect, test, type Page } from '@playwright/test';

import { siteFiles, type SiteFile } from '../build/site/generate';
import { accountLinks, DEFAULT_CONTROL_PLANE_URL } from '../build/site/html';
import type { SiteBuild } from '../build/site/pages';
import { siteSources } from '../build/site/plugin';
import { expectNoHorizontalOverflow } from './support/page-assertions';

/**
 * 中文首页的标题（应用首页和 agentroom.chat 的静态网站用同一句）在手机上要整齐地折成和桌面上一样的
 * 三行，不伸出自己那一格、不伸出屏幕。词中间不断行（`keep-all`），“你电脑上的 AI Agent”又用不换行
 * 空格连着，这一行断不开：以前网站上整行伸出屏幕、被切掉一截（官网 12-03 重做以后好了），应用首页
 * 的这一行比标题 9em 的上限还宽，伸出自己那一格。
 */
const apiOrigin = 'https://api.agent-room.localhost:18443';
const siteOrigin = 'https://agentroom.chat';
const phoneWidths = [320, 360, 375, 390, 414, 430] as const;

type Headline = {
  readonly lines: string[];
  /** 字形最右边到标题那一格右边的距离，正数是伸出去了。 */
  readonly textOverflow: number;
  /** 标题那一格右边到它所在那一栏右边的距离。 */
  readonly boxOverflow: number;
};

test.use({ locale: 'zh-CN' });

test('应用首页的中文标题在手机上折成三行、不伸出那一栏', async ({ page }, testInfo) => {
  await page.route(`${apiOrigin}/**`, async (route) => {
    await route.fulfill({ body: '{}', contentType: 'application/json', status: 401 });
  });
  await expectHeadlineWraps(page, '/', testInfo.outputPath('app'));
});

test('agentroom.chat 的中文首页标题在手机上折成三行、不伸出屏幕', async ({ page }, testInfo) => {
  await serveSite(page, await siteFiles(siteSources, siteBuild));
  await expectHeadlineWraps(page, `${siteOrigin}/zh/`, testInfo.outputPath('site'));
});

async function expectHeadlineWraps(page: Page, url: string, screenshots: string) {
  await page.setViewportSize({ height: 900, width: 1_440 });
  await page.goto(url);
  await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN');
  const desktop = await measureHeadline(page);
  // 桌面上的样子不变：三行，在逗号后面和“Agent”后面折。
  expect(desktop.lines).toHaveLength(3);

  for (const width of phoneWidths) {
    await page.setViewportSize({ height: 844, width });
    const phone = await measureHeadline(page);
    expect(phone.lines, `${String(width)}px`).toEqual(desktop.lines);
    expect(phone.textOverflow, `${String(width)}px`).toBeLessThanOrEqual(0.5);
    expect(phone.boxOverflow, `${String(width)}px`).toBeLessThanOrEqual(0.5);
    await expectNoHorizontalOverflow(page);
    if (width === 375) {
      await page.screenshot({ path: path.join(screenshots, 'headline-375.png') });
    }
  }
}

/** 一个字一个字量出标题每一行写了什么，和字形、标题那一格各伸出去多少。 */
async function measureHeadline(page: Page): Promise<Headline> {
  await page.evaluate(async () => {
    await document.fonts.ready;
  });
  return page
    .getByRole('heading', { level: 1 })
    .first()
    .evaluate((heading) => {
      const range = document.createRange();
      const lines: { top: number; text: string }[] = [];
      let textRight = Number.NEGATIVE_INFINITY;
      const walker = document.createTreeWalker(heading, NodeFilter.SHOW_TEXT);
      for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
        const text = node.textContent ?? '';
        for (let index = 0; index < text.length; index += 1) {
          range.setStart(node, index);
          range.setEnd(node, index + 1);
          const rect = range.getBoundingClientRect();
          if (rect.width === 0) continue;
          textRight = Math.max(textRight, rect.right);
          const character = text.charAt(index);
          const last = lines.at(-1);
          if (last === undefined || rect.top > last.top + rect.height / 2) {
            lines.push({ text: character, top: rect.top });
          } else {
            last.text += character;
          }
        }
      }
      const box = heading.getBoundingClientRect();
      const column = heading.parentElement;
      if (column === null) throw new Error('标题没有所在的那一栏');
      const columnStyle = getComputedStyle(column);
      const columnRight =
        column.getBoundingClientRect().right -
        Number.parseFloat(columnStyle.borderRightWidth) -
        Number.parseFloat(columnStyle.paddingRight);
      return {
        lines: lines.map((line) => line.text.replaceAll(' ', ' ').trim()),
        textOverflow: textRight - box.right,
        boxOverflow: box.right - columnRight,
      };
    });
}

const siteBuild: SiteBuild = {
  version: '0.1.0-alpha.0',
  builtOn: '2026-11-30',
  downloads: {
    windows: 'https://download.fixture.invalid/windows.exe',
    macos: 'https://download.fixture.invalid/macos.dmg',
  },
  account: accountLinks(DEFAULT_CONTROL_PLANE_URL, 'open-email'),
  guides: [],
};

/** 把生成好的网站挂在 agentroom.chat 上，请求都不出这台电脑。 */
async function serveSite(page: Page, files: readonly SiteFile[]) {
  const byPath = new Map(files.map((file) => [file.path, file.contents]));
  await page.route(`${siteOrigin}/**`, async (route) => {
    const pathname = new URL(route.request().url()).pathname.replace(/^\//u, '');
    const filePath = pathname === '' || pathname.endsWith('/') ? `${pathname}index.html` : pathname;
    const contents = byPath.get(filePath);
    if (contents === undefined) {
      await route.fulfill({ body: '', status: 404 });
      return;
    }
    await route.fulfill({ body: contents, contentType: contentType(filePath) });
  });
}

function contentType(filePath: string): string {
  const types: Record<string, string> = {
    css: 'text/css',
    html: 'text/html; charset=utf-8',
    js: 'text/javascript',
    png: 'image/png',
    svg: 'image/svg+xml',
    woff2: 'font/woff2',
  };
  return types[path.extname(filePath).slice(1)] ?? 'application/octet-stream';
}
