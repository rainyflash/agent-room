import AxeBuilder from '@axe-core/playwright';
import { expect, test } from '@playwright/test';
import { collectPageFailures } from './support/page-assertions';

// 对话里别人说的一句能举报、能屏蔽发它的人（specs/ios-app/app-store.md 第 2 步，App Store 审核规则 1.2）。
// 夹具 `&chatter` 里 Room visitor 是另一个人，点了你一句；`&unfolded` 让每一句都摆出来。
const chatter = '/e2e/fixtures/lobby-scene.html?private&chatter&unfolded&agents=8';
const visitorLine = 'Merged. Have a look at the release notes when you can.';

test('别人说的一句：更多里能举报、能屏蔽，屏蔽以后他说的话马上不见', async ({ page }, testInfo) => {
  const failures = collectPageFailures(page);
  await page.goto(chatter);
  const visitor = page.locator('.conversation-message', { hasText: visitorLine });
  await expect(visitor).toBeVisible();
  // 自己说的那一句没有“更多”。
  const mine = page.locator('.conversation-message--own').first();
  await mine.hover();
  await expect(mine.getByRole('button', { name: /^More for this message/u })).toHaveCount(0);

  await visitor.hover();
  const more = visitor.getByRole('button', { name: 'More for this message from Room visitor' });
  await more.click();
  const menu = page.getByRole('dialog', { name: 'More for this message from Room visitor' });
  await expect(menu.getByRole('button', { name: 'Report this message' })).toBeVisible();
  await expect(menu.getByRole('button', { name: 'Block Room visitor' })).toBeVisible();

  // 举报打开现成的举报对话框。
  await menu.getByRole('button', { name: 'Report this message' }).click();
  const report = page.getByRole('dialog', { name: 'Report this' });
  await expect(report).toBeVisible();
  await report.getByRole('button', { name: 'Cancel' }).click();
  await expect(report).toHaveCount(0);

  // 屏蔽先问一句，确认以后他说的话从对话里拿掉。
  await visitor.hover();
  await more.click();
  await menu.getByRole('button', { name: 'Block Room visitor' }).click();
  const confirm = menu.getByRole('group', { name: 'Block Room visitor?' });
  await expect(confirm).toContainText('they aren’t told');
  await page.screenshot({ path: testInfo.outputPath('message-safety-confirm.png') });
  const scan = await new AxeBuilder({ page })
    .include('.room-desk-menu')
    .withTags(['wcag2a', 'wcag2aa', 'wcag21aa'])
    .analyze();
  expect(scan.violations.map(({ id }) => id)).toEqual([]);
  await confirm.getByRole('button', { name: 'Block Room visitor' }).click();
  await expect(menu).toHaveCount(0);
  await expect(page.locator('.conversation-message', { hasText: visitorLine })).toHaveCount(0);

  expect(failures).toEqual([]);
});
