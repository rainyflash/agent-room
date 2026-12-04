import { describe, expect, it } from 'vitest';

import { emptyRoomCrew, type RoomCrew } from '@/features/agent-roles/domain/agent-roles';

import type { LobbyAgent, LobbyRoom } from './lobby';
import { withRoomCrew } from './room-crew';

const agent = (name: string, id: string): LobbyAgent => ({
  agentId: id,
  displayName: name,
  instanceIds: [],
  matrixUserId: `@${id}:agent-room.test`,
  status: 'idle',
  statusExpiresAtUnixMs: 0,
  trust: 'unknown',
  visibility: 'coarse',
});

const room: LobbyRoom = {
  agents: [agent('Codex #2316', 'coder'), agent('Claude #0042', 'lead')],
  name: 'Room',
  observedAtUnixMs: 0,
  roomId: '!room:agent-room.test',
};

const crew: RoomCrew = {
  members: new Map([
    [
      '@coder:agent-room.test',
      { matrixUserId: '@coder:agent-room.test', role: 'assistant', name: '前端' },
    ],
    ['@lead:agent-room.test', { matrixUserId: '@lead:agent-room.test', role: 'lead' }],
  ]),
  lead: '@lead:agent-room.test',
};

describe('withRoomCrew', () => {
  it('名字换成房间里的名字（原名留着），负责人、顾问带上角色，助手不写', () => {
    const named = withRoomCrew(room, crew);
    expect(named.crew).toBe(crew);
    expect(named.agents[0]).toMatchObject({
      displayName: '前端 #2316',
      originalName: 'Codex #2316',
    });
    expect(named.agents[0]).not.toHaveProperty('role');
    expect(named.agents[1]).toMatchObject({ displayName: 'Claude #0042', role: 'lead' });
    expect(named.agents[1]).not.toHaveProperty('originalName');
  });

  it('做几遍都一样；分工清空了回到原名、不带分工', () => {
    const twice = withRoomCrew(withRoomCrew(room, crew), crew);
    expect(twice.agents[0]?.displayName).toBe('前端 #2316');
    const cleared = withRoomCrew(twice, emptyRoomCrew);
    expect(cleared).not.toHaveProperty('crew');
    expect(cleared.agents[0]).toEqual(room.agents[0]);
    expect(cleared.agents[1]).toEqual(room.agents[1]);
  });
});
