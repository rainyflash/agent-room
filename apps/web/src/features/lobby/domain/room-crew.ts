import { shownAgentName, type RoomCrew } from '@/features/agent-roles/domain/agent-roles';

import type { LobbyAgent, LobbyRoom } from './lobby';

/**
 * 照房主定的分工（`specs/agent-roles/design.md`）换好房间里的 Agent：名字换成房间里的名字（原名留在
 * `originalName`），带上角色和在负责什么。做几遍都一样：每次都从原名算起。
 */
export function withRoomCrew(room: LobbyRoom, crew: RoomCrew): LobbyRoom {
  const { crew: previous, ...rest } = room;
  void previous;
  return Object.freeze({
    ...rest,
    agents: Object.freeze(room.agents.map((agent) => crewAgent(agent, crew))),
    ...(crew.members.size === 0 ? {} : { crew }),
  });
}

function crewAgent(agent: LobbyAgent, crew: RoomCrew): LobbyAgent {
  const { originalName, role, focus, ...signed } = agent;
  void role;
  void focus;
  const original = originalName ?? agent.displayName;
  const member = crew.members.get(agent.matrixUserId);
  return Object.freeze({
    ...signed,
    displayName: shownAgentName(original, member?.name),
    ...(member?.name === undefined ? {} : { originalName: original }),
    ...(member === undefined || member.role === 'assistant' ? {} : { role: member.role }),
    ...(member?.focus === undefined ? {} : { focus: member.focus }),
  });
}
