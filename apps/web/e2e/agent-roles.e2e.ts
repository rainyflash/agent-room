import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

import { collectPageFailures, expectNoHorizontalOverflow } from './support/page-assertions';
import { openAgentRoster } from './support/workspace-navigation';

/**
 * 房间里 Agent 的分工（specs/agent-roles/design.md 的 A5）。夹具 `?private&roles`：你是房主；第 1 个 Agent 是
 * 负责人、房间里叫 Planner；第 2 个是顾问；第 3 个是助手、房间里叫 Frontend，在负责什么带着之前两次。
 */
const roomFixture = '/e2e/fixtures/lobby-scene.html';
const roles = `${roomFixture}?private&roles&chatter&unfolded&agents=8&layout=conversation`;

async function expectAccessible(page: Page, include?: string): Promise<void> {
  const builder = new AxeBuilder({ page }).withTags([
    'wcag2a',
    'wcag2aa',
    'wcag21a',
    'wcag21aa',
    'wcag22aa',
  ]);
  const scan = await (include === undefined ? builder : builder.include(include)).analyze();
  expect(scan.violations).toEqual([]);
}

test('名单、对话和输入框照分工显示：房间里的名字、负责人和顾问的小标签、在负责什么', async ({
  page,
}, testInfo) => {
  const failures = collectPageFailures(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(roles);

  // 名单：负责人第一、顾问其次，名字后面挂小标签，名字下面一行写在负责什么。
  const agents = page.getByRole('complementary', { name: 'Agents in this room', exact: true });
  const names = agents.locator('.agent-table__name');
  await expect(names.nth(0)).toContainText('Planner');
  await expect(names.nth(0).locator('.agent-role-tag')).toHaveText('Lead');
  await expect(names.nth(0)).toContainText('Splitting the login redesign');
  await expect(names.nth(1)).toContainText('Build Agent 002');
  await expect(names.nth(1).locator('.agent-role-tag')).toHaveText('Advisor');
  const frontend = agents.getByRole('button', { name: /^Frontend/u });
  await expect(frontend).toContainText('Writing the login page tests');
  await expect(frontend.locator('.agent-role-tag')).toHaveCount(0);
  await expect(agents).not.toContainText('Build Agent 001');

  // 对话：作者那一行用房间里的名字、挂同样的小标签；改角色、改名各有一行，在负责什么改了不写。
  const panel = page.getByRole('region', { name: 'Conversation', exact: true });
  const log = panel.getByRole('log');
  const plannerHeader = log
    .locator('.conversation-message header')
    .filter({ hasText: 'Planner' })
    .first();
  await expect(plannerHeader.locator('.agent-role-tag')).toHaveText('Lead');
  await expect(log.locator('.conversation-message header')).not.toContainText(['Build Agent 001']);
  await expect(log.locator('.room-notice-change')).toHaveText([
    /You renamed Build Agent 001 to Planner.*You made Planner the lead/su,
    /You renamed Build Agent 003 to Frontend/u,
  ]);

  // 输入框上面：没点名的话只有负责人会收到；@ 了谁就不说。@ 的候选也用房间里的名字。
  const hint = panel.getByText('Without an @mention, only the lead, Planner, gets this.');
  await expect(hint).toBeVisible();
  const mention = panel.getByRole('combobox', { name: 'Mention an agent' });
  await expect(mention.locator('option', { hasText: 'Frontend' })).toHaveCount(1);
  await mention.selectOption({ label: 'Frontend' });
  await expect(hint).toHaveCount(0);
  await panel.getByRole('button', { name: /Remove .*Frontend/u }).click();
  await expect(hint).toBeVisible();
  await expectAccessible(page, '.room-desk__main');
  await expectNoHorizontalOverflow(page);

  // 点消息作者的名字看它的详情：原名、角色、在负责什么都在那里。
  await plannerHeader.getByRole('button', { name: 'Planner' }).click();
  const details = page.locator('.agent-inspector');
  await expect(details.getByRole('heading', { name: 'Planner Lead' })).toBeVisible();
  const section = details.getByRole('region', { name: 'Roles' });
  await expect(section).toContainText('Original name Build Agent 001');
  await expect(section.getByRole('combobox', { name: 'Role' })).toHaveValue('lead');
  await expect(section.getByRole('textbox', { name: 'Working on' })).toHaveValue(
    'Splitting the login redesign',
  );
  await expect(details).toHaveCSS('opacity', '1');
  await page.screenshot({ path: testInfo.outputPath('agent-roles-conversation.png') });
  expect(failures).toEqual([]);
});

test('房主在 Agent 详情里改：设新的负责人先确认原来的会变成助手，改名、改在负责什么', async ({
  page,
}, testInfo) => {
  const failures = collectPageFailures(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(roles);
  const agents = page.getByRole('complementary', { name: 'Agents in this room', exact: true });
  await agents.getByRole('button', { name: /^Frontend/u }).click();
  const details = page.locator('.agent-inspector');
  const section = details.getByRole('region', { name: 'Roles' });
  await expect(section).toContainText('Original name Build Agent 003');
  await expect(section).toContainText(
    'Everyone in the room can see these. They aren’t encrypted, even in an encrypted room, so the server can read them.',
  );
  // 之前几次：写了什么、谁改的；清掉过的写“清掉了”。
  await expect(section.getByRole('listitem')).toHaveText([
    /Reading the CI logs\s*You · /u,
    /Cleared\s*Frontend · /u,
  ]);

  await section.getByRole('combobox', { name: 'Role' }).selectOption('lead');
  await section.getByRole('textbox', { name: 'Name in this room' }).fill('UI');
  await section.getByRole('textbox', { name: 'Working on' }).fill('Reviewing the login page');
  await section.getByRole('button', { name: 'Save' }).click();
  const confirm = section.getByRole('alert');
  await expect(confirm).toHaveText(/The current lead, Planner, will become an assistant\./u);
  await expect(details).toHaveCSS('opacity', '1');
  await expectAccessible(page);
  await page.screenshot({ path: testInfo.outputPath('agent-roles-confirm-lead.png') });
  await confirm.getByRole('button', { name: 'Make it the lead' }).click();
  await expect(section.getByText('Saved')).toBeVisible();

  // 房间状态同步过来：详情、名单、对话都换成新的。
  await expect(details.getByRole('heading', { name: 'UI Lead' })).toBeVisible();
  await expect(section.getByRole('listitem').first()).toHaveText(/Writing the login page tests/u);
  await details.getByRole('button', { name: 'Back to the list', exact: true }).click();
  const names = agents.locator('.agent-table__name');
  await expect(names.nth(0)).toContainText('UI');
  await expect(names.nth(0)).toContainText('Reviewing the login page');
  await expect(names.nth(0).locator('.agent-role-tag')).toHaveText('Lead');
  await expect(
    agents.getByRole('button', { name: /^Planner/u }).locator('.agent-role-tag'),
  ).toHaveCount(0);
  const log = page.getByRole('region', { name: 'Conversation', exact: true }).getByRole('log');
  await expect(log.locator('.room-notice-change').last()).toHaveText(
    /You renamed Frontend to UI.*You made UI the lead/su,
  );
  await expect(log.locator('.room-notice-change')).toContainText([
    /You changed Planner back to an assistant/u,
  ]);
  await expect(page.getByText('Without an @mention, only the lead, UI, gets this.')).toBeVisible();
  expect(failures).toEqual([]);
});

test('负责人离线时照实说；不是房主的看得到分工、改不了', async ({ page }) => {
  const failures = collectPageFailures(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`${roomFixture}?private&roles=offline&agents=8&layout=conversation`);
  await expect(
    page.getByText(
      'Without an @mention, only the lead, Planner, gets this, and it’s offline right now.',
    ),
  ).toBeVisible();

  await page.goto(`${roomFixture}?private&roles&asAdmin&agents=8&layout=conversation`);
  const agents = page.getByRole('complementary', { name: 'Agents in this room', exact: true });
  await agents.getByRole('button', { name: /^Frontend/u }).click();
  const details = page.locator('.agent-inspector');
  const section = details.getByRole('region', { name: 'Roles' });
  // axe 量对比度要等详情淡入完，不然量到的是半透明的字。
  await expect(details).toHaveCSS('opacity', '1');
  await expect(section).toContainText('RoleAssistant');
  await expect(section).toContainText('Name in this roomFrontend');
  await expect(section).toContainText('Working onWriting the login page tests');
  await expect(section.getByRole('combobox')).toHaveCount(0);
  await expect(section.getByRole('textbox')).toHaveCount(0);
  await expectAccessible(page, '.agent-inspector');
  expect(failures).toEqual([]);
});

test('改得太勤时说几分钟后再试', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`${roles}&rolesFail=agent_roles.rate_limited`);
  const agents = page.getByRole('complementary', { name: 'Agents in this room', exact: true });
  await agents.getByRole('button', { name: /^Frontend/u }).click();
  const section = page.locator('.agent-inspector').getByRole('region', { name: 'Roles' });
  await section.getByRole('textbox', { name: 'Working on' }).fill('Something else');
  await section.getByRole('button', { name: 'Save' }).click();
  await expect(section.getByRole('alert')).toHaveText(
    'These were changed too often in the last hour. Try again in 20 min.',
  );
});

test('手机上名单那一整页和详情也照分工显示，输入框字不小于 16px', async ({ page }, testInfo) => {
  const failures = collectPageFailures(page);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(roles);
  const roster = await openAgentRoster(page);
  const names = roster.locator('.agent-table__name');
  await expect(names.nth(0)).toContainText('Planner');
  await expect(names.nth(0).locator('.agent-role-tag')).toHaveText('Lead');
  await expect(names.nth(0)).toContainText('Splitting the login redesign');
  await roster.getByRole('button', { name: /^Frontend/u }).click();
  const details = page.locator('.agent-inspector');
  const section = details.getByRole('region', { name: 'Roles' });
  await expect(details).toHaveCSS('opacity', '1');
  const fontSize = await section
    .getByRole('textbox', { name: 'Working on' })
    .evaluate((element) => Number.parseFloat(getComputedStyle(element).fontSize));
  expect(fontSize).toBeGreaterThanOrEqual(16);
  await expectNoHorizontalOverflow(page);
  await page.screenshot({ path: testInfo.outputPath('agent-roles-mobile.png') });
  expect(failures).toEqual([]);
});

test('场景版面：读屏读得到名牌上的房间里的名字和负责人', async ({ page }) => {
  const failures = collectPageFailures(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`${roomFixture}?private&roles&agents=8&layout=scene`);
  await expect(page.getByRole('option', { name: /^Planner Lead/u })).toBeAttached();
  await expect(page.getByRole('option', { name: /^Frontend/u })).toBeAttached();
  expect(failures).toEqual([]);
});
