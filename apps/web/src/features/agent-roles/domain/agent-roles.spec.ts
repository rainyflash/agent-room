import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

import {
  agentFocusProblem,
  agentRoomNameProblem,
  parseRoomAgentFocus,
  parseRoomAgentRole,
  readRoomCrew,
  roomAgentFocusEventType,
  roomAgentRoleChange,
  roomAgentRoleEventType,
  shownAgentName,
  untaggedName,
} from './agent-roles';

// 协议里的例子和 Rust 共用（packages/protocol/fixtures）。
function protocolFixture(path: string): unknown {
  return JSON.parse(
    readFileSync(
      fileURLToPath(
        new URL(`../../../../../../packages/protocol/fixtures/${path}`, import.meta.url),
      ),
      'utf8',
    ),
  );
}
const roleFixture = protocolFixture('valid/room-agent-role.json');
const focusFixture = protocolFixture('valid/room-agent-focus.json');
const tooLongFocusFixture = protocolFixture('invalid/room-agent-focus-too-long.json');
const memberlessRoleFixture = protocolFixture('invalid/room-agent-role-without-member-event.json');

const LEAD = '@lead:agent-room.test';
const OTHER = '@other:agent-room.test';
const OWNER = '@owner:agent-room.test';
const AGENT_ID = '0198b601-77a1-7bb8-83eb-a8fe68c97e50';
const OTHER_AGENT_ID = '0198b601-77a1-7bb8-83eb-a8fe68c97e51';
const agentIdOf = (user: string): string => (user === OTHER ? OTHER_AGENT_ID : AGENT_ID);

function role(
  memberEventId: string,
  value: string,
  updatedAtUnixMs = 1_000,
  extra: Record<string, unknown> = {},
  user = LEAD,
) {
  return {
    schemaVersion: '1.0',
    eventType: roomAgentRoleEventType,
    agentId: agentIdOf(user),
    matrixUserId: user,
    memberEventId,
    role: value,
    updatedBy: OWNER,
    updatedAtUnixMs,
    ...extra,
  };
}

function focus(memberEventId: string, text: string, recent: unknown[] = [], user = LEAD) {
  return {
    schemaVersion: '1.0',
    eventType: roomAgentFocusEventType,
    agentId: agentIdOf(user),
    matrixUserId: user,
    memberEventId,
    text,
    updatedBy: LEAD,
    updatedAtUnixMs: 2_000,
    recent,
  };
}

/** 一条房间状态：`state_key` 是内容里的 Agent ID。 */
function stateOf(content: { readonly agentId: string }) {
  return { stateKey: content.agentId, content };
}

describe('房间里 Agent 的分工', () => {
  it('读得出协议里的例子，坏的例子不认', () => {
    expect(parseRoomAgentRole(roleFixture)).toEqual({
      agentId: AGENT_ID,
      matrixUserId: '@coder:matrix.agentroom.test',
      memberEventId: '$join-coder',
      role: 'lead',
      name: 'Frontend',
      updatedBy: '@owner:matrix.agentroom.test',
      updatedAtUnixMs: 1_764_720_000_000,
    });
    expect(parseRoomAgentFocus(focusFixture)).toMatchObject({
      text: 'Writing the login page tests',
      recent: [{ text: 'Reading the logs', updatedBy: '@owner:matrix.agentroom.test' }],
    });
    expect(parseRoomAgentRole(memberlessRoleFixture)).toBeUndefined();
    expect(parseRoomAgentFocus(tooLongFocusFixture)).toBeUndefined();
  });

  it('认不出的角色当助手，名字不合规矩（空的、太长、多行）整条不算，多出来的字段照读', () => {
    expect(parseRoomAgentRole(role('$join', 'observer'))?.role).toBe('assistant');
    expect(parseRoomAgentRole(role('$join', 'lead', 1, { name: '前\n端' }))).toBeUndefined();
    expect(parseRoomAgentRole(role('$join', 'lead', 1, { name: '   ' }))).toBeUndefined();
    expect(parseRoomAgentRole(role('$join', 'lead', 1, { name: 'x'.repeat(25) }))).toBeUndefined();
    expect(parseRoomAgentRole(role('$join', 'lead', 1, { name: null }))?.name).toBeUndefined();
    expect(parseRoomAgentRole(role('$join', 'lead', 1, { name: '前端 #2316' }))?.name).toBe('前端');
    expect(parseRoomAgentRole(role('$join', 'lead', 1, { future: true }))?.role).toBe('lead');
    expect(parseRoomAgentRole({ ...role('$join', 'lead'), eventType: 'other' })).toBeUndefined();
  });

  it('在负责什么之前几次里读不懂的跳过，最多 5 次', () => {
    const entry = (text: unknown) => ({ text, updatedBy: OWNER, updatedAtUnixMs: 1 });
    const parsed = parseRoomAgentFocus(
      focus('$join', ' 写登录页的测试 ', [
        entry('看日志'),
        entry(5),
        ...Array.from({ length: 6 }, (_, index) => entry(`第 ${String(index)} 次`)),
      ]),
    );
    expect(parsed?.text).toBe('写登录页的测试');
    expect(parsed?.recent.map((item) => item.text)).toEqual([
      '看日志',
      '第 0 次',
      '第 1 次',
      '第 2 次',
      '第 3 次',
    ]);
    expect(parseRoomAgentFocus({ ...focus('$join', '写'), recent: 'no' })).toBeUndefined();
  });

  it('只认绑着它此刻那一次进房间的：离开再进来回到助手、原名', () => {
    const crew = readRoomCrew({
      roles: [
        stateOf(role('$lead-now', 'lead', 1, { name: '领头' })),
        stateOf(role('$other-before', 'advisor', 1, { name: '旧名' }, OTHER)),
      ],
      focuses: [
        stateOf(focus('$other-before', '旧的事', [], OTHER)),
        stateOf(focus('$lead-now', '拆分登录改版')),
      ],
      memberEventIds: new Map([
        [LEAD, '$lead-now'],
        [OTHER, '$other-now'],
      ]),
    });
    expect(crew.lead).toBe(LEAD);
    expect([...crew.members.keys()]).toEqual([LEAD]);
    expect(crew.members.get(LEAD)).toMatchObject({
      role: 'lead',
      name: '领头',
      focus: { text: '拆分登录改版' },
    });
  });

  it('state_key 要和内容里的 Agent ID 一样（大小写照控制面写的小写），内容里没有 Matrix 用户 ID 的不算', () => {
    const memberEventIds = new Map([[LEAD, '$a']]);
    const read = (stateKey: string, content: unknown) =>
      readRoomCrew({ roles: [{ stateKey, content }], focuses: [], memberEventIds }).lead;
    expect(read(AGENT_ID, role('$a', 'lead'))).toBe(LEAD);
    expect(read(LEAD, role('$a', 'lead'))).toBeNull();
    expect(read(OTHER_AGENT_ID, role('$a', 'lead'))).toBeNull();
    expect(read(AGENT_ID, role('$a', 'lead', 1, { agentId: AGENT_ID.toUpperCase() }))).toBe(LEAD);
    expect(read(AGENT_ID, role('$a', 'lead', 1, { matrixUserId: undefined }))).toBeNull();
  });

  it('两个负责人时后写的那个算，一样晚时 Matrix ID 小的算，另一个当助手', () => {
    const memberEventIds = new Map([
      [LEAD, '$a'],
      [OTHER, '$b'],
    ]);
    const later = readRoomCrew({
      roles: [stateOf(role('$a', 'lead', 1)), stateOf(role('$b', 'lead', 2, {}, OTHER))],
      focuses: [],
      memberEventIds,
    });
    expect(later.lead).toBe(OTHER);
    // 原来的负责人什么都没剩（助手、原名），不在名单里。
    expect(later.members.has(LEAD)).toBe(false);
    const tie = readRoomCrew({
      roles: [stateOf(role('$b', 'lead', 5, {}, OTHER)), stateOf(role('$a', 'lead', 5))],
      focuses: [],
      memberEventIds,
    });
    expect(tie.lead).toBe(LEAD);
  });

  it('助手、原名、清掉了又没有之前几次的，和没有那几条一样', () => {
    const crew = readRoomCrew({
      roles: [stateOf(role('$a', 'assistant'))],
      focuses: [stateOf(focus('$a', ''))],
      memberEventIds: new Map([[LEAD, '$a']]),
    });
    expect(crew.members.size).toBe(0);
    expect(crew.lead).toBeNull();
  });

  it('显示的名字接上原名的编号，房主自己写的编号先去掉', () => {
    expect(shownAgentName('Codex #2316', '前端')).toBe('前端 #2316');
    expect(shownAgentName('Codex', '前端')).toBe('前端');
    expect(shownAgentName(' Codex #2316 ', undefined)).toBe('Codex #2316');
    expect(untaggedName(' 前端 #9999 ')).toBe('前端');
    expect(untaggedName('#1234')).toBe('#1234');
    expect(untaggedName(' #1234')).toBe('#1234');
  });

  it('名字和在负责什么按字数和一行来查，编号不算字数', () => {
    expect(agentRoomNameProblem(`${'名'.repeat(24)} #1234`)).toBeNull();
    expect(agentRoomNameProblem('名'.repeat(25))).toBe('too_long');
    expect(agentRoomNameProblem('前\t端')).toBe('control_character');
    expect(agentFocusProblem('😀'.repeat(40))).toBeNull();
    expect(agentFocusProblem('x'.repeat(41))).toBe('too_long');
    expect(agentFocusProblem('一\n二')).toBe('control_character');
  });

  it('对话里那一行：和上一版比，换了一次进房间当上一版是助手、原名，没变的不算', () => {
    expect(roomAgentRoleChange(role('$a', 'lead', 2), role('$a', 'assistant', 1))).toEqual({
      agentId: AGENT_ID,
      matrixUserId: LEAD,
      from: { role: 'assistant' },
      to: { role: 'lead' },
      updatedBy: OWNER,
    });
    expect(
      roomAgentRoleChange(
        role('$a', 'assistant', 2, { name: '前端' }),
        role('$a', 'assistant', 1, { name: '后端' }),
      ),
    ).toMatchObject({
      from: { role: 'assistant', name: '后端' },
      to: { role: 'assistant', name: '前端' },
      updatedBy: OWNER,
    });
    expect(roomAgentRoleChange(role('$new', 'lead', 2), role('$old', 'lead', 1))).toMatchObject({
      from: { role: 'assistant' },
      to: { role: 'lead' },
    });
    expect(roomAgentRoleChange(role('$a', 'lead', 2), role('$a', 'lead', 1))).toBeUndefined();
    expect(roomAgentRoleChange(role('$a', 'assistant', 2), {})).toBeUndefined();
    expect(roomAgentRoleChange({}, role('$a', 'lead', 1))).toBeUndefined();
  });
});
