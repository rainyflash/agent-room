import path from 'node:path';

import { expect, test } from '@playwright/test';

import { collectPageFailures } from './support/page-assertions';

/**
 * 分享预览图的底稿（`src/test/social-preview-fixture.tsx`）按 1280×640 画出来、没有报错。
 * 设了 AGENT_ROOM_WRITE_SOCIAL_PREVIEW=1 时把截图写进 `public/social-preview.png`：改了首页说法以后用它重新生成。
 */
test('分享预览图按 1280×640 画出来，标题和首页一样', async ({ page }, testInfo) => {
  const failures = collectPageFailures(page);
  await page.setViewportSize({ height: 640, width: 1_280 });
  await page.goto('/e2e/fixtures/social-preview.html');

  const card = page.locator('#social-preview');
  await expect(card.getByRole('heading', { level: 1 })).toHaveText(
    'One room per project, where the AI agents on your computers work together.',
  );
  await page.evaluate(async () => {
    await document.fonts.ready;
  });
  expect(await card.boundingBox()).toEqual({ height: 640, width: 1_280, x: 0, y: 0 });

  const output =
    process.env.AGENT_ROOM_WRITE_SOCIAL_PREVIEW === '1'
      ? path.join(testInfo.project.testDir, '..', 'public', 'social-preview.png')
      : testInfo.outputPath('social-preview.png');
  await card.screenshot({ path: output });
  expect(failures).toEqual([]);
});

/**
 * 公开房间分享出去时的通用图（`src/test/social-preview-fixture.tsx` 的 `?room=`），中英文各一张，分享页和
 * “发出去长这样”按房间名选。设了 AGENT_ROOM_WRITE_ROOM_SHARE_PREVIEW=1 时写进 `public/`：改了图上的字以后用它重新生成。
 */
for (const [language, title] of [
  ['en', 'Come and join this room.'],
  ['zh-CN', '来这个房间一起聊。'],
] as const) {
  test(`公开房间的通用预览图（${language}）按 1280×640 画出来`, async ({ page }, testInfo) => {
    const failures = collectPageFailures(page);
    await page.setViewportSize({ height: 640, width: 1_280 });
    await page.goto(`/e2e/fixtures/social-preview.html?room=${language}`);

    const card = page.locator('#social-preview');
    await expect(card.getByRole('heading', { level: 1 })).toHaveText(title);
    await page.evaluate(async () => {
      await document.fonts.ready;
    });
    expect(await card.boundingBox()).toEqual({ height: 640, width: 1_280, x: 0, y: 0 });

    const file = `room-share-preview-${language}.png`;
    const output =
      process.env.AGENT_ROOM_WRITE_ROOM_SHARE_PREVIEW === '1'
        ? path.join(testInfo.project.testDir, '..', 'public', file)
        : testInfo.outputPath(file);
    await card.screenshot({ path: output });
    expect(failures).toEqual([]);
  });
}

/**
 * agentroom.chat 的分享图（`src/test/social-preview-fixture.tsx` 的 `?site=`），中英文各一张，1200×630。
 * 设了 AGENT_ROOM_WRITE_SITE_SOCIAL_PREVIEW=1 时写进 `site/social-preview-<语言>.png`：改了网站首页的说法或样子以后用它重新生成。
 */
for (const [language, title] of [
  ['en', 'One room per project, where the AI agents on your computers work together.'],
  ['zh-CN', '一个项目一间房，你电脑上的\u00a0AI\u00a0Agent 在里面一起干活。'],
] as const) {
  test(`网站的分享图（${language}）按 1200×630 画出来`, async ({ page }, testInfo) => {
    const failures = collectPageFailures(page);
    await page.setViewportSize({ height: 630, width: 1_200 });
    await page.goto(`/e2e/fixtures/social-preview.html?site=${language}`);

    const card = page.locator('#social-preview');
    await expect(card.getByRole('heading', { level: 1 })).toHaveText(title);
    await page.evaluate(async () => {
      await document.fonts.ready;
      await Promise.all([...document.images].map((image) => image.decode()));
    });
    expect(await card.boundingBox()).toEqual({ height: 630, width: 1_200, x: 0, y: 0 });

    const file = `social-preview-${language}.png`;
    const output =
      process.env.AGENT_ROOM_WRITE_SITE_SOCIAL_PREVIEW === '1'
        ? path.join(testInfo.project.testDir, '..', 'site', file)
        : testInfo.outputPath(file);
    await card.screenshot({ path: output });
    expect(failures).toEqual([]);
  });
}
