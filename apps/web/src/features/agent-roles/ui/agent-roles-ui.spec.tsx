// @vitest-environment jsdom

import '@testing-library/jest-dom/vitest';

import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import type { ReactNode } from 'react';
import { I18nextProvider } from 'react-i18next';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

import type { LobbyAgent } from '@/features/lobby/domain/lobby';
import type { RoomAgentRoleChange } from '@/features/messages/domain/message';
import { MessageSafetyContext, type MessageSafety } from '@/features/moderation/ui/message-safety';
import { i18n, initializeI18n } from '@/shared/i18n/i18n';
import { err, ok } from '@/shared/result';

import type {
  AgentFocus,
  AgentRolesGateway,
  AgentRolesView,
  RoomCrew,
} from '../domain/agent-roles';
import { AgentCrewSection } from './agent-crew-section';
import { AgentRoleChangeLine } from './agent-role-change-line';
import { LeadHint } from './lead-hint';
import { RoomCrewContext, type RoomCrewView } from './room-crew-context';

const ROOM_ID = '!room:agent-room.test';
const SELF = '@owner:agent-room.test';
const CODER = '@coder:agent-room.test';
const LEAD = '@lead:agent-room.test';
const EMPTY_VIEW: AgentRolesView = { canChange: true, roles: [], focuses: [] };

const CODER_FOCUS: AgentFocus = {
  text: 'Login page tests',
  updatedBy: CODER,
  updatedAtUnixMs: Date.parse('2026-12-03T08:00:00Z'),
  recent: [
    {
      text: 'Reading logs',
      updatedBy: SELF,
      updatedAtUnixMs: Date.parse('2026-12-03T07:00:00Z'),
    },
    { text: '', updatedBy: CODER, updatedAtUnixMs: Date.parse('2026-12-03T06:00:00Z') },
  ],
};

const coder: LobbyAgent = {
  agentId: '0198b601-77a1-7bb8-83eb-a8fe68c97e50',
  displayName: '前端 #2316',
  originalName: 'Codex #2316',
  focus: CODER_FOCUS,
  instanceIds: [],
  matrixUserId: CODER,
  status: 'idle',
  statusExpiresAtUnixMs: 0,
  trust: 'unknown',
  visibility: 'coarse',
};

const crew: RoomCrew = {
  members: new Map([
    [CODER, { matrixUserId: CODER, role: 'assistant', name: '前端', focus: CODER_FOCUS }],
    [LEAD, { matrixUserId: LEAD, role: 'lead' }],
  ]),
  lead: LEAD,
};

function crewView(overrides: Partial<RoomCrewView> = {}): RoomCrewView {
  return {
    roomId: ROOM_ID,
    crew,
    originalNames: new Map([
      [CODER, 'Codex #2316'],
      [LEAD, 'Claude #0042'],
    ]),
    names: new Map([
      [CODER, '前端 #2316'],
      [LEAD, 'Claude #0042'],
    ]),
    lead: { matrixUserId: LEAD, agentId: 'lead', name: 'Claude #0042', offline: false },
    openAgent: null,
    editor: null,
    selfMatrixUserId: SELF,
    ...overrides,
  };
}

/** 改分工的口子和两个记着调用的替身（单独拿出来，免得解绑方法）。 */
function gateway(overrides: Partial<AgentRolesGateway> = {}) {
  const changeAgentRole = vi.fn<AgentRolesGateway['changeAgentRole']>(() =>
    Promise.resolve(ok(EMPTY_VIEW)),
  );
  const changeAgentFocus = vi.fn<AgentRolesGateway['changeAgentFocus']>(() =>
    Promise.resolve(ok(EMPTY_VIEW)),
  );
  const roles: AgentRolesGateway = { changeAgentRole, changeAgentFocus, ...overrides };
  return { roles, changeAgentRole, changeAgentFocus };
}

function renderWith(view: RoomCrewView, children: ReactNode, safety: MessageSafety | null = null) {
  return render(
    <I18nextProvider i18n={i18n}>
      <MessageSafetyContext.Provider value={safety}>
        <RoomCrewContext.Provider value={view}>{children}</RoomCrewContext.Provider>
      </MessageSafetyContext.Provider>
    </I18nextProvider>,
  );
}

beforeAll(async () => {
  await initializeI18n(window.localStorage, ['en']);
});

beforeEach(async () => {
  await i18n.changeLanguage('en');
});

afterEach(cleanup);

describe('AgentCrewSection', () => {
  it('别人看到原名、角色、房间里的名字、在负责什么和之前几次，没有可改的', () => {
    renderWith(crewView(), <AgentCrewSection agent={coder} />);

    const section = screen.getByRole('region', { name: 'Roles' });
    expect(section).toHaveTextContent('RoleAssistant');
    expect(section).toHaveTextContent('Original nameCodex #2316');
    expect(section).toHaveTextContent('Name in this room前端');
    expect(section).toHaveTextContent('Working onLogin page tests');
    expect(screen.getAllByRole('listitem').map((item) => item.textContent)).toEqual([
      expect.stringContaining('Reading logs') as string,
      expect.stringContaining('Cleared') as string,
    ]);
    expect(screen.getAllByRole('listitem')[0]).toHaveTextContent('You ·');
    expect(screen.queryByRole('combobox')).toBeNull();
  });

  it('助手、原名、没写过在负责什么的，别人看不到这一节', () => {
    const plain: LobbyAgent = { ...coder, displayName: 'Codex #2316' };
    delete (plain as { originalName?: string }).originalName;
    delete (plain as { focus?: unknown }).focus;
    renderWith(
      crewView({ crew: { members: new Map(), lead: null } }),
      <AgentCrewSection agent={plain} />,
    );
    expect(screen.queryByRole('region', { name: 'Roles' })).toBeNull();
  });

  it('房主设新的负责人时先在这一行确认原来的负责人会变成助手，确认了才发', async () => {
    const { roles, changeAgentRole, changeAgentFocus } = gateway();
    renderWith(
      crewView({ editor: { catalogId: 'room-1', gateway: roles } }),
      <AgentCrewSection agent={coder} />,
    );

    expect(screen.getByText(/aren’t encrypted, even in an encrypted room/u)).toBeInTheDocument();
    fireEvent.change(screen.getByRole('combobox', { name: 'Role' }), {
      target: { value: 'lead' },
    });
    fireEvent.change(screen.getByRole('textbox', { name: 'Name in this room' }), {
      target: { value: ' 前端组 #9999 ' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The current lead, Claude #0042, will become an assistant.',
    );
    expect(changeAgentRole).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Make it the lead' }));

    expect(await screen.findByText('Saved')).toBeInTheDocument();
    expect(changeAgentRole).toHaveBeenCalledWith('room-1', coder.agentId, {
      role: 'lead',
      name: '前端组',
    });
    expect(changeAgentFocus).not.toHaveBeenCalled();
    // 房间状态还没同步过来时，照存进去的显示。
    expect(screen.getByRole('combobox', { name: 'Role' })).toHaveValue('lead');
    expect(screen.getByRole('textbox', { name: 'Name in this room' })).toHaveValue('前端组');
  });

  it('只改在负责什么就只发那一个；太长的先在网页上说，不去问控制面', async () => {
    const { roles, changeAgentRole, changeAgentFocus } = gateway();
    renderWith(
      crewView({ editor: { catalogId: 'room-1', gateway: roles } }),
      <AgentCrewSection agent={coder} />,
    );
    const focus = screen.getByRole('textbox', { name: 'Working on' });
    fireEvent.change(focus, { target: { value: 'x'.repeat(41) } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText('Working on can be up to 40 characters.')).toBeInTheDocument();
    expect(focus).toHaveAttribute('aria-invalid', 'true');

    fireEvent.change(focus, { target: { value: '  ' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText('Saved')).toBeInTheDocument();
    expect(changeAgentFocus).toHaveBeenCalledWith('room-1', coder.agentId, '');
    expect(changeAgentRole).not.toHaveBeenCalled();
  });

  it('改得太勤时照 Retry-After 说几分钟后再试', async () => {
    const { roles } = gateway({
      changeAgentFocus: () =>
        Promise.resolve(
          err({ code: 'agent_roles.rate_limited', retryable: true, retryAfterSeconds: 1_200 }),
        ),
    });
    renderWith(
      crewView({ editor: { catalogId: 'room-1', gateway: roles } }),
      <AgentCrewSection agent={coder} />,
    );
    fireEvent.change(screen.getByRole('textbox', { name: 'Working on' }), {
      target: { value: 'Reviewing' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'These were changed too often in the last hour. Try again in 20 min.',
    );
  });
});

describe('LeadHint', () => {
  it('有负责人、没点名时说只有负责人会收到；点了名就不说', () => {
    const { rerender } = renderWith(
      crewView(),
      <LeadHint addressed={false} id="hint" roomId={ROOM_ID} />,
    );
    expect(
      screen.getByText('Without an @mention, only the lead, Claude #0042, gets this.'),
    ).toBeInTheDocument();
    rerender(
      <I18nextProvider i18n={i18n}>
        <RoomCrewContext.Provider value={crewView()}>
          <LeadHint addressed id="hint" roomId={ROOM_ID} />
        </RoomCrewContext.Provider>
      </I18nextProvider>,
    );
    expect(screen.queryByText(/only the lead/u)).toBeNull();
  });

  it('负责人叫不醒、被你屏蔽时照实说；别的房间的对话不说', () => {
    renderWith(
      crewView({
        lead: { matrixUserId: LEAD, agentId: 'lead', name: 'Claude #0042', offline: true },
      }),
      <LeadHint addressed={false} id="hint" roomId={ROOM_ID} />,
    );
    expect(screen.getByText(/it’s offline right now/u)).toBeInTheDocument();
    cleanup();
    renderWith(crewView(), <LeadHint addressed={false} id="hint" roomId={ROOM_ID} />, {
      blocked: (user: string) => user === LEAD,
      roomId: ROOM_ID,
    } as unknown as MessageSafety);
    expect(screen.getByText(/You’ve blocked the lead, Claude #0042/u)).toBeInTheDocument();
    cleanup();
    renderWith(
      crewView(),
      <LeadHint addressed={false} id="hint" roomId="!other:agent-room.test" />,
    );
    expect(screen.queryByText(/only the lead/u)).toBeNull();
  });
});

describe('AgentRoleChangeLine', () => {
  const time = new Intl.DateTimeFormat('en', { hour: '2-digit', minute: '2-digit' });
  const change = (overrides: Partial<RoomAgentRoleChange>): RoomAgentRoleChange => ({
    kind: 'agent_role',
    matrixEventId: '$e',
    serverTimestamp: Date.parse('2026-12-03T08:00:00Z'),
    agentMatrixUserId: CODER,
    from: { role: 'assistant' },
    to: { role: 'assistant' },
    updatedBy: '@someone:agent-room.test',
    ...overrides,
  });

  it('改名和设负责人各写一句，名字接着原名的编号；你自己改的写“你”', () => {
    renderWith(
      crewView(),
      <AgentRoleChangeLine
        change={change({ to: { role: 'lead', name: '前端' } })}
        names={new Map()}
        selfMatrixUserId={SELF}
        time={time}
      />,
    );
    expect(screen.getByText('The owner renamed Codex #2316 to 前端 #2316')).toBeInTheDocument();
    expect(screen.getByText('The owner made 前端 #2316 the lead')).toBeInTheDocument();
    cleanup();
    renderWith(
      crewView(),
      <AgentRoleChangeLine
        change={change({
          from: { role: 'lead', name: '前端' },
          to: { role: 'lead' },
          updatedBy: SELF,
        })}
        names={new Map()}
        selfMatrixUserId={SELF}
        time={time}
      />,
    );
    expect(
      screen.getByText('You changed 前端 #2316 back to its own name, Codex #2316'),
    ).toBeInTheDocument();
  });
});
