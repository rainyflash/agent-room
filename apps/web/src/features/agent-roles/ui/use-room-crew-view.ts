import { useCallback, useEffect, useRef, useState } from 'react';

import { agentRowState } from '@/features/lobby/domain/agent-table';
import type { LobbyRoom } from '@/features/lobby/domain/lobby';

import { emptyRoomCrew, type AgentRolesGateway } from '../domain/agent-roles';
import type { RoomCrewView } from './room-crew-context';

/**
 * 房间页给对话、输入框、Agent 详情的那一份分工。房间每同步一次都重读一遍，内容没变时交回同一份：对话照它换
 * 作者的名字，换一份就整段对话重新算一遍。
 */
export function useRoomCrewView({
  room,
  enabled,
  catalogId,
  owner,
  gateway,
  selfMatrixUserId,
  wakeableAgentIds,
  openAgent,
}: {
  readonly room: LobbyRoom;
  /** 有房间号的房间（私人房间、公开房间、子房间）才有分工；公共大厅没有。 */
  readonly enabled: boolean;
  readonly catalogId: string;
  /** 你是这间房的房主、房间没归档：能改分工。 */
  readonly owner: boolean;
  readonly gateway: AgentRolesGateway | undefined;
  readonly selfMatrixUserId: string | null;
  readonly wakeableAgentIds: ReadonlySet<string>;
  readonly openAgent: (agentId: string) => void;
}): RoomCrewView | null {
  const latestOpen = useRef(openAgent);
  useEffect(() => {
    latestOpen.current = openAgent;
  }, [openAgent]);
  const open = useCallback((agentId: string) => {
    latestOpen.current(agentId);
  }, []);
  const view = enabled
    ? buildView({ room, catalogId, owner, gateway, selfMatrixUserId, wakeableAgentIds, open })
    : null;
  const key = view === null ? '' : viewKey(view);
  const [stable, setStable] = useState<{
    readonly key: string;
    readonly view: RoomCrewView | null;
  }>({ key, view });
  if (stable.key !== key) setStable({ key, view });
  return stable.key === key ? stable.view : view;
}

function buildView({
  room,
  catalogId,
  owner,
  gateway,
  selfMatrixUserId,
  wakeableAgentIds,
  open,
}: {
  readonly room: LobbyRoom;
  readonly catalogId: string;
  readonly owner: boolean;
  readonly gateway: AgentRolesGateway | undefined;
  readonly selfMatrixUserId: string | null;
  readonly wakeableAgentIds: ReadonlySet<string>;
  readonly open: (agentId: string) => void;
}): RoomCrewView {
  const crew = room.crew ?? emptyRoomCrew;
  const leadAgent =
    crew.lead === null ? undefined : room.agents.find((agent) => agent.matrixUserId === crew.lead);
  return {
    roomId: room.roomId,
    crew,
    originalNames: new Map(
      room.agents.map((agent) => [agent.matrixUserId, agent.originalName ?? agent.displayName]),
    ),
    names: new Map([
      ...(room.memberNames ?? []).map(
        (member) => [member.matrixUserId, member.displayName] as const,
      ),
      ...room.agents.map((agent) => [agent.matrixUserId, agent.displayName] as const),
    ]),
    lead:
      leadAgent === undefined
        ? null
        : {
            matrixUserId: leadAgent.matrixUserId,
            agentId: leadAgent.agentId,
            name: leadAgent.displayName,
            offline:
              agentRowState(
                leadAgent,
                room.observedAtUnixMs,
                wakeableAgentIds.has(leadAgent.agentId),
              ) === 'offline',
          },
    openAgent: open,
    editor: owner && gateway !== undefined ? { catalogId, gateway } : null,
    selfMatrixUserId,
  };
}

/** 内容一样就是同一份：分工、名字、负责人在不在线、能不能改。 */
function viewKey(view: RoomCrewView): string {
  return JSON.stringify([
    view.roomId,
    [...view.crew.members.values()].map((member) => [
      member.matrixUserId,
      member.role,
      member.name ?? null,
      member.focus?.text ?? null,
      member.focus?.updatedAtUnixMs ?? null,
      member.focus?.recent.length ?? 0,
    ]),
    view.crew.lead,
    [...view.originalNames],
    [...view.names],
    view.lead,
    view.editor?.catalogId ?? null,
    view.editor === null ? null : 'editor',
    view.selfMatrixUserId,
  ]);
}
