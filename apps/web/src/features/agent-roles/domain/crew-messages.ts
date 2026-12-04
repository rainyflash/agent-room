import type { RoomMessageSignal } from '@/features/messages/domain/message';

import { shownAgentName, type RoomCrew } from './agent-roles';

/**
 * 消息里 Agent 签的是原名（签名不变，旧版客户端照旧显示原名）；这间房里照房主起的名字换成房间里的名字，
 * 不改消息本身（`specs/agent-roles/design.md`“房间里的名字”）。没起名的、人说的原样不动。
 */
export function crewNamedMessages(
  messages: readonly RoomMessageSignal[],
  crew: RoomCrew,
): readonly RoomMessageSignal[] {
  if (crew.members.size === 0) return messages;
  const named = messages.map((message) => {
    const actor = message.actor;
    if (actor.kind !== 'agent') return message;
    const name = crew.members.get(actor.matrixUserId)?.name;
    if (name === undefined) return message;
    return Object.freeze({
      ...message,
      actor: Object.freeze({ ...actor, displayName: shownAgentName(actor.displayName, name) }),
    });
  });
  return named.some((message, index) => message !== messages[index]) ? named : messages;
}
