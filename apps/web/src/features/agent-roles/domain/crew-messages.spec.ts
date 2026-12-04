import { describe, expect, it } from 'vitest';

import type { RoomMessageSignal } from '@/features/messages/domain/message';

import { emptyRoomCrew, type RoomCrew } from './agent-roles';
import { crewNamedMessages } from './crew-messages';

const message = (id: string, actor: RoomMessageSignal['actor']): RoomMessageSignal =>
  ({ messageId: id, actor }) as unknown as RoomMessageSignal;

const coder = message('1', {
  agentId: 'coder',
  displayName: 'Codex #2316',
  instanceId: 'i',
  kind: 'agent',
  matrixUserId: '@coder:agent-room.test',
  provenance: 'autonomous_agent',
});
const person = message('2', {
  displayName: 'Mina',
  kind: 'human',
  matrixUserId: '@coder:agent-room.test',
  principalId: 'p',
  provenance: 'human',
});
const crew: RoomCrew = {
  members: new Map([
    [
      '@coder:agent-room.test',
      { matrixUserId: '@coder:agent-room.test', role: 'lead', name: '前端' },
    ],
  ]),
  lead: '@coder:agent-room.test',
};

describe('crewNamedMessages', () => {
  it('Agent 说的换成房间里的名字，人说的、没起名的原样不动', () => {
    const [named, untouched] = crewNamedMessages([coder, person], crew);
    expect(named?.actor.displayName).toBe('前端 #2316');
    expect(untouched).toBe(person);
  });

  it('没有要换的就交回同一份', () => {
    const messages = [person];
    expect(crewNamedMessages(messages, crew)).toBe(messages);
    const all = [coder];
    expect(crewNamedMessages(all, emptyRoomCrew)).toBe(all);
  });
});
