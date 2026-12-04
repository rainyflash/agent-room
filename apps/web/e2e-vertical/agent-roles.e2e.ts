import { writeFile } from 'node:fs/promises';
import { isAbsolute } from 'node:path';

import { expect, test, type BrowserContext, type Locator, type Page } from '@playwright/test';

import {
  apiOrigin,
  collectUnhandledFailures,
  connectLiveSession,
} from '../e2e-live/support/live-session';
import {
  conversationLog,
  inRoom,
  openConversation,
  openIsolatedPage,
  say,
  waitForStep,
  waitUntilDeviceReady,
} from './support/room-pages';

// 房间里 Agent 的角色、房间里的名字和在负责什么（specs/agent-roles/design.md 的 A6）：房主在真实网页上建一间
// 私人房间，纵向验收让他的两个本机 Agent 按房间名进来。房主在 Agent 详情里把一个设成负责人，说一句没点名的
// （输入框上写着只有负责人会收到）；助手写了在负责什么以后，房主在它的详情里看到，再给它起房间里的名字。谁被
// 叫醒、Agent 拿到的分工由纵向验收那边查（tools/vertical_agent_roles.py），两边靠几个文件对步子。
const username = process.env.AGENT_ROOM_E2E_USERNAME;
const password = process.env.AGENT_ROOM_E2E_PASSWORD;
const roomName = process.env.AGENT_ROOM_VERTICAL_ROLES_ROOM;
const roomId = process.env.AGENT_ROOM_VERTICAL_ROLES_ROOM_ID;
const leadName = process.env.AGENT_ROOM_VERTICAL_ROLES_LEAD;
const helperName = process.env.AGENT_ROOM_VERTICAL_ROLES_HELPER;
const helperRoomName = process.env.AGENT_ROOM_VERTICAL_ROLES_HELPER_ROOM_NAME;
const ownerText = process.env.AGENT_ROOM_VERTICAL_ROLES_OWNER_TEXT;
const focusText = process.env.AGENT_ROOM_VERTICAL_ROLES_FOCUS;
const readyPath = process.env.AGENT_ROOM_VERTICAL_ROLES_READY;
const agentsInPath = process.env.AGENT_ROOM_VERTICAL_ROLES_AGENTS_IN;
const leadSetPath = process.env.AGENT_ROOM_VERTICAL_ROLES_LEAD_SET;
const listeningPath = process.env.AGENT_ROOM_VERTICAL_ROLES_LISTENING;
const ownerSpokePath = process.env.AGENT_ROOM_VERTICAL_ROLES_OWNER_SPOKE;
const focusSetPath = process.env.AGENT_ROOM_VERTICAL_ROLES_FOCUS_SET;
const renamedPath = process.env.AGENT_ROOM_VERTICAL_ROLES_RENAMED;

const stepPaths = [
  readyPath,
  agentsInPath,
  leadSetPath,
  listeningPath,
  ownerSpokePath,
  focusSetPath,
  renamedPath,
];

function escaped(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/gu, '\\$&');
}

// 房间用控制面的接口建（这一轮看的是分工，建房的界面别的验收看过了），再打开它：网页替房主在聊天服务器上
// 加入，Agent 说话时房间钥匙才发得到这台设备。
async function createAndEnter(owner: Page): Promise<void> {
  const status = await owner.evaluate(
    async ({ apiBase, catalogId, name }) => {
      const answer = await fetch(`${apiBase}/private-rooms`, {
        body: JSON.stringify({ name }),
        cache: 'no-store',
        credentials: 'include',
        headers: {
          Accept: 'application/json',
          'Content-Type': 'application/json',
          'Idempotency-Key': catalogId,
        },
        method: 'POST',
      });
      return answer.status;
    },
    { apiBase: apiOrigin, catalogId: roomId ?? '', name: roomName ?? '' },
  );
  expect(status).toBe(201);
  await owner.goto(`/lobby/${roomId ?? ''}`);
  await expect(owner).toHaveURL(inRoom(roomId ?? ''), { timeout: 90_000 });
  await openConversation(owner);
}

function agentList(owner: Page): Locator {
  return owner.getByRole('complementary', { name: 'Agents in this room', exact: true });
}

// 名单上点开一个 Agent 的详情，回答详情里的“分工”一节。
async function openRoles(owner: Page, name: string): Promise<Locator> {
  const agent = agentList(owner).getByRole('button', {
    name: new RegExp(`^${escaped(name)}`, 'u'),
  });
  await expect(agent).toBeVisible({ timeout: 120_000 });
  await agent.click();
  const details = owner.locator('.agent-inspector');
  await expect(details).toHaveCSS('opacity', '1');
  return details.getByRole('region', { name: 'Roles' });
}

async function backToList(owner: Page): Promise<void> {
  await owner
    .locator('.agent-inspector')
    .getByRole('button', { name: 'Back to the list', exact: true })
    .click();
}

test.use({ actionTimeout: 90_000 });

test('分工：房主设负责人、没点名的话只给负责人，助手写的在负责什么看得到，改名字', async ({
  browser,
}) => {
  test.skip(
    [
      username,
      password,
      roomName,
      roomId,
      leadName,
      helperName,
      helperRoomName,
      ownerText,
      focusText,
      ...stepPaths,
    ].some((value) => value === undefined),
    '缺少分工纵向验收变量。',
  );
  test.setTimeout(1_800_000);
  for (const path of stepPaths) expect(isAbsolute(path ?? '')).toBe(true);

  const contexts: BrowserContext[] = [];
  try {
    const owner = await openIsolatedPage(browser, contexts);
    const failures = collectUnhandledFailures(owner);
    await connectLiveSession(owner, {
      expectedDisplayName: 'Local Developer',
      password: password ?? '',
      username: username ?? '',
    });
    await waitUntilDeviceReady(owner);
    await createAndEnter(owner);
    await writeFile(readyPath ?? '', '{}\n', 'utf8');

    // 两个 Agent 都进来了：都没有标签（都是助手）。房主把一个设成负责人，对话里多一行。
    await waitForStep(agentsInPath ?? '');
    await expect(
      agentList(owner).getByRole('button', {
        name: new RegExp(`^${escaped(helperName ?? '')}`, 'u'),
      }),
    ).toBeVisible({ timeout: 120_000 });
    await expect(agentList(owner).locator('.agent-role-tag')).toHaveCount(0);
    const lead = await openRoles(owner, leadName ?? '');
    await lead.getByRole('combobox', { name: 'Role' }).selectOption('lead');
    await lead.getByRole('button', { name: 'Save' }).click();
    await expect(lead.getByText('Saved')).toBeVisible({ timeout: 60_000 });
    await backToList(owner);
    await expect(
      agentList(owner)
        .getByRole('button', { name: new RegExp(`^${escaped(leadName ?? '')}`, 'u') })
        .locator('.agent-role-tag'),
    ).toHaveText('Lead', { timeout: 60_000 });
    await expect(conversationLog(owner).locator('.room-notice-change').last()).toContainText(
      'the lead',
      { timeout: 60_000 },
    );
    await writeFile(leadSetPath ?? '', '{}\n', 'utf8');

    // 两个 Agent 都在等了：房主说一句没点名的，输入框上写着只有负责人会收到。
    await waitForStep(listeningPath ?? '');
    await expect(
      owner.getByText(
        new RegExp(
          `^Without an @mention, only the lead, ${escaped(leadName ?? '')}.*, gets this`,
          'u',
        ),
      ),
    ).toBeVisible({ timeout: 60_000 });
    await say(owner, ownerText ?? '');
    await writeFile(ownerSpokePath ?? '', '{}\n', 'utf8');

    // 助手用 MCP 写了在负责什么：房主在它的详情里看到，再给它起房间里的名字。
    await waitForStep(focusSetPath ?? '');
    const helper = await openRoles(owner, helperName ?? '');
    await expect(helper.getByRole('textbox', { name: 'Working on' })).toHaveValue(focusText ?? '', {
      timeout: 120_000,
    });
    await helper.getByRole('textbox', { name: 'Name in this room' }).fill(helperRoomName ?? '');
    await helper.getByRole('button', { name: 'Save' }).click();
    await expect(helper.getByText('Saved')).toBeVisible({ timeout: 60_000 });
    await backToList(owner);
    await expect(
      agentList(owner).getByRole('button', {
        name: new RegExp(`^${escaped(helperRoomName ?? '')} #\\d{4}`, 'u'),
      }),
    ).toBeVisible({ timeout: 60_000 });
    expect(failures).toEqual([]);
    await writeFile(renamedPath ?? '', '{}\n', 'utf8');
  } finally {
    await Promise.all(
      contexts.map(async (context) => {
        await context.close();
      }),
    );
  }
});
