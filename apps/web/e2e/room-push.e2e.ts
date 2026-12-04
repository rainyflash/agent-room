import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

import type { LobbyFixtureWindow } from '../src/test/lobby-fixture-controls';
import { collectPageFailures, expectNoHorizontalOverflow } from './support/page-assertions';
import { openRoomSettings } from './support/workspace-navigation';

/**
 * 房间设置的“推送”一节（specs/ios-app/push.md“每个房间推什么”）：这间房在手机上推什么，三档单选，点了马上存。
 * 夹具 `?push=on|fail` 是部署开着推送（`fail` 时存不成），`&pushMuted` 是这间房开着免打扰；不带 `push` 时部署
 * 没开推送，没有这一节。
 */
const roomFixture = '/e2e/fixtures/lobby-scene.html?private';
const mentionsOnly = 'Only when someone asks for me(default)';

async function expectAccessible(page: Page): Promise<void> {
  const scan = await new AxeBuilder({ page })
    .include('.room-push')
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(
    scan.violations.map(({ id, nodes }) => ({ id, targets: nodes.map(({ target }) => target) })),
  ).toEqual([]);
}

async function openPushSection(page: Page) {
  const dialog = await openRoomSettings(page, 'Notifications');
  const section = dialog.getByRole('region', { name: 'Phone notifications' });
  await expect(section).toBeVisible();
  return { dialog, section };
}

function savedLevels(page: Page) {
  return page.evaluate(() =>
    (window as LobbyFixtureWindow).__agentRoomFixtureControls.pushLevels(),
  );
}

for (const width of [1440, 390]) {
  test.describe(`房间的手机推送：${String(width)}`, () => {
    test.beforeEach(async ({ page }) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
    });

    test('默认只推 @ 我；换一档马上存，关掉再打开还是它', async ({ page }, testInfo) => {
      const failures = collectPageFailures(page);
      await page.goto(`${roomFixture}&push=on`);
      await expect(page.getByRole('heading', { level: 1 }).first()).toBeVisible();

      const { dialog, section } = await openPushSection(page);
      await expect(section.getByRole('radio', { name: mentionsOnly })).toBeChecked();
      await expect(section.getByRole('radio', { name: /^Off/u })).not.toBeChecked();
      await expectAccessible(page);
      await expectNoHorizontalOverflow(page);
      await page.screenshot({
        path: testInfo.outputPath(`room-push-${String(width)}.png`),
        fullPage: true,
      });

      const every = section.getByRole('radio', { name: /^Every new message/u });
      await every.click();
      await expect(every).toBeChecked();
      await expect(section.getByText('Saved. It applies from the next message.')).toBeVisible();
      const saved = await savedLevels(page);
      expect(saved.map(({ level }) => level)).toEqual(['all']);
      expect(saved[0]?.roomId).toMatch(/^!/u);

      await dialog.getByRole('button', { name: 'Close room settings' }).click();
      await expect(dialog).toBeHidden();
      const reopened = await openPushSection(page);
      await expect(
        reopened.section.getByRole('radio', { name: /^Every new message/u }),
      ).toBeChecked();
      expect(failures).toEqual([]);
    });
  });
}

test('存不成就退回原来那一档，说一声', async ({ page }) => {
  await page.goto(`${roomFixture}&push=fail`);
  await expect(page.getByRole('heading', { level: 1 }).first()).toBeVisible();
  const { section } = await openPushSection(page);
  await section.getByRole('radio', { name: /^Off/u }).click();
  await expect(
    section.getByText('Couldn’t save it, so nothing changed. Try again in a moment.'),
  ).toBeVisible();
  await expect(section.getByRole('radio', { name: mentionsOnly })).toBeChecked();
  expect(await savedLevels(page)).toEqual([]);
});

test('开着免打扰时说一声，在这里就能取消', async ({ page }) => {
  await page.goto(`${roomFixture}&push=on&pushMuted`);
  await expect(page.getByRole('heading', { level: 1 }).first()).toBeVisible();
  const { section } = await openPushSection(page);
  const notice = section.getByText('This room is muted');
  await expect(notice).toBeVisible();
  await expectAccessible(page);
  await section.getByRole('button', { name: 'Unmute' }).click();
  await expect(notice).toBeHidden();
});

test('部署没开推送时没有这一节', async ({ page }) => {
  await page.goto(roomFixture);
  await expect(page.getByRole('heading', { level: 1 }).first()).toBeVisible();
  const dialog = await openRoomSettings(page);
  await expect(dialog.getByRole('radio', { name: 'Automation' })).toBeVisible();
  await expect(dialog.getByRole('radio', { name: 'Notifications' })).toHaveCount(0);
});
