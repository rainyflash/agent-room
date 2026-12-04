import type { MatrixPresenceObservation } from '@agent-room/protocol';
import type { Direction, RoomMember, RoomState } from 'matrix-js-sdk';

import type { AgentPresenceSource } from './matrix-presence-tracker';
import {
  roomAgentFocusEventType,
  roomAgentRoleEventType,
} from '@/features/agent-roles/domain/agent-roles';
import { roomNoticeEventType } from '@/features/room-notice/domain/room-notice';
import { roomPinsEventType } from '@/features/room-pins/domain/room-pins';
import type { MatrixClientSource } from '@/shared/matrix/matrix-client-registry';

export const matrixAgentStatusEventType = 'io.github.rainyflash.agentroom.agent.status.v1';
export const matrixRosterPolicyEventType = 'io.github.rainyflash.agentroom.roster.policy.v1';
const forwardTimelineDirection = 'f' as Direction;

export type MatrixLobbyStateEvent = {
  readonly content: unknown;
  readonly sender: string | undefined;
  readonly stateKey: string | undefined;
};

export type MatrixLobbyMemberName = {
  readonly displayName: string;
  readonly matrixUserId: string;
};

export type MatrixLobbyRoomSnapshot = {
  /**
   * 这台设备上登录的人此刻能不能在这里发消息，按 Matrix 的发言门槛和他的级别算：房间归档、他被禁言
   * 或只能查看时都不能。
   */
  readonly canSpeak: boolean;
  readonly encrypted: boolean;
  readonly joinedMemberIds: readonly string[];
  /**
   * 已加入的成员在 Matrix 上的显示名，按用户 ID 排好；没设名字的，SDK 给的是用户 ID。
   * 只有有房间号的房间读（私人房间、公开房间，加不加密都算）：公共大厅不给成员名字，人多时也省得每次
   * 同步都抄一遍。公共大厅谁都能进（`public` 加入规则），别的房间都要邀请。
   */
  readonly memberNames?: readonly MatrixLobbyMemberName[];
  readonly name: string;
  /**
   * 公共大厅：不加密、谁都能直接进（`public` 加入规则）。只有它不在你的房间列表里、也不会是子房间；
   * 别的房间（还没读到加入规则的也算）不给这一项。
   */
  readonly publicLobby?: true;
  /** 房间状态里的常驻公告（`room.notice.v1`），原样；没有这条状态时不给。 */
  readonly notice?: unknown;
  /** 房间状态里的置顶（`m.room.pinned_events`），原样；没有这条状态时不给。 */
  readonly pins?: unknown;
  /**
   * 房主定的分工（`specs/agent-roles/design.md`）：角色和在负责什么两类状态原样，加上此刻已加入的成员各自
   * 那条 `m.room.member` 事件的 ID（每条状态要绑着它才算）。两类状态一条都没有时不给。
   */
  readonly crew?: {
    readonly roles: readonly MatrixLobbyStateEvent[];
    readonly focuses: readonly MatrixLobbyStateEvent[];
    readonly memberEventIds: ReadonlyMap<string, string>;
  };
  readonly roomId: string;
  readonly statusEvents: readonly MatrixLobbyStateEvent[];
  readonly rosterPolicy?: unknown;
  readonly topic?: string;
  /**
   * 房间里写名片（`liveness: "presence"`）的 Agent 此刻的 Matrix 在线状态，按 Matrix 用户 ID。
   * 还没拿到的不在里面。
   */
  readonly presence?: ReadonlyMap<string, MatrixPresenceObservation>;
};

export type MatrixLobbySourceRead =
  | { readonly kind: 'matrix-unavailable' }
  /** `invited`：Matrix 上你是受邀、还没加入（不是受邀的，比如刚进公共大厅、同步还没带回“已加入”，不给）。 */
  | { readonly kind: 'room-not-joined'; readonly invited?: true }
  | { readonly kind: 'ready'; readonly room: MatrixLobbyRoomSnapshot };

export type MatrixLobbySource = {
  read(roomId: string): MatrixLobbySourceRead;
  subscribe(roomId: string, listener: () => void): () => void;
};

export class MatrixSdkLobbySource implements MatrixLobbySource {
  readonly #clients: MatrixClientSource;
  readonly #presence: AgentPresenceSource | undefined;

  /** 不给 `presence` 就不读在线状态，写名片的 Agent 都算离线。 */
  constructor(clients: MatrixClientSource, presence?: AgentPresenceSource) {
    this.#clients = clients;
    this.#presence = presence;
  }

  read(roomId: string): MatrixLobbySourceRead {
    const client = this.#clients.current();
    if (client === null) {
      return { kind: 'matrix-unavailable' };
    }
    const room = client.getRoom(roomId);
    if (room?.getMyMembership() !== 'join') {
      return room?.getMyMembership() === 'invite'
        ? { invited: true, kind: 'room-not-joined' }
        : { kind: 'room-not-joined' };
    }
    const state = room.getLiveTimeline().getState(forwardTimelineDirection);
    if (state === undefined) {
      return { kind: 'room-not-joined' };
    }
    const topic = readRoomTopic(state);
    const rosterPolicy = state.getStateEvents(matrixRosterPolicyEventType, '');
    const notice = state.getStateEvents(roomNoticeEventType, '');
    const pins = state.getStateEvents(roomPinsEventType, '');
    const encrypted = state.getStateEvents('m.room.encryption', '') !== null;
    const joinRule: unknown = state.getStateEvents('m.room.join_rules', '')?.getContent().join_rule;
    const named = encrypted || (typeof joinRule === 'string' && joinRule !== 'public');
    // 按用户 ID 的字面排好：同步时成员的先后会变，排好了没变的快照才认得出没变。
    const joinedMembers = room
      .getJoinedMembers()
      .toSorted((left, right) =>
        left.userId < right.userId ? -1 : left.userId > right.userId ? 1 : 0,
      );
    const joinedMemberIds = joinedMembers.map((member) => member.userId);
    const statusEvents = state.getStateEvents(matrixAgentStatusEventType).map((event) =>
      Object.freeze({
        content: event.getContent(),
        sender: event.getSender(),
        stateKey: event.getStateKey(),
      }),
    );
    const presence = this.#cardPresence(statusEvents, joinedMemberIds);
    const crew = readCrewState(state, joinedMembers);
    const self = client.getUserId();
    return {
      kind: 'ready',
      room: Object.freeze({
        canSpeak: self !== null && state.maySendMessage(self),
        encrypted,
        joinedMemberIds: Object.freeze(joinedMemberIds),
        ...(named
          ? {
              memberNames: Object.freeze(
                joinedMembers.map((member) =>
                  Object.freeze({
                    displayName: member.rawDisplayName,
                    matrixUserId: member.userId,
                  }),
                ),
              ),
            }
          : {}),
        name: room.name.trim() || roomId,
        ...(!encrypted && joinRule === 'public' ? { publicLobby: true as const } : {}),
        ...(notice === null ? {} : { notice: notice.getContent() }),
        ...(pins === null ? {} : { pins: pins.getContent() }),
        ...(crew === undefined ? {} : { crew }),
        roomId,
        ...(rosterPolicy === null ? {} : { rosterPolicy: rosterPolicy.getContent() }),
        statusEvents: Object.freeze(statusEvents),
        ...(topic === undefined ? {} : { topic }),
        ...(presence === undefined ? {} : { presence }),
      }),
    };
  }

  subscribe(roomId: string, listener: () => void): () => void {
    void roomId;
    const detachClients = this.#clients.subscribe(listener);
    // 问到的在线状态不跟同步一起来，单独通知。
    const detachPresence = this.#presence?.subscribe(listener);
    return () => {
      detachClients();
      detachPresence?.();
    };
  }

  /**
   * 只看还在房间里、写名片的 Agent：离开的人名片还留在房间状态里，问不到也用不着。
   * 是不是名片在这里只看 `liveness` 一个字段，整条校验在网关里。
   */
  #cardPresence(
    statusEvents: readonly MatrixLobbyStateEvent[],
    joinedMemberIds: readonly string[],
  ): ReadonlyMap<string, MatrixPresenceObservation> | undefined {
    if (this.#presence === undefined) return undefined;
    const joined = new Set(joinedMemberIds);
    const cardHolders = new Set(
      statusEvents.flatMap((event) =>
        event.sender !== undefined && joined.has(event.sender) && isCard(event.content)
          ? [event.sender]
          : [],
      ),
    );
    return cardHolders.size === 0 ? undefined : this.#presence.observe([...cardHolders]);
  }
}

/** 角色和在负责什么两类状态；一条都没有时不去数成员事件（公共大厅里人多）。 */
function readCrewState(
  state: RoomState,
  joinedMembers: readonly RoomMember[],
): MatrixLobbyRoomSnapshot['crew'] {
  const read = (type: string): readonly MatrixLobbyStateEvent[] =>
    state.getStateEvents(type).map((event) =>
      Object.freeze({
        content: event.getContent(),
        sender: event.getSender(),
        stateKey: event.getStateKey(),
      }),
    );
  const roles = read(roomAgentRoleEventType);
  const focuses = read(roomAgentFocusEventType);
  if (roles.length === 0 && focuses.length === 0) return undefined;
  const memberEventIds = new Map<string, string>();
  for (const member of joinedMembers) {
    const eventId = member.events.member?.getId();
    if (eventId !== undefined) memberEventIds.set(member.userId, eventId);
  }
  return Object.freeze({
    roles: Object.freeze(roles),
    focuses: Object.freeze(focuses),
    memberEventIds,
  });
}

function isCard(content: unknown): boolean {
  return (
    typeof content === 'object' &&
    content !== null &&
    'liveness' in content &&
    content.liveness === 'presence'
  );
}

function readRoomTopic(state: RoomState): string | undefined {
  const topicEvent = state.getStateEvents('m.room.topic', '');
  if (topicEvent === null) {
    return undefined;
  }
  const content: unknown = topicEvent.getContent();
  if (typeof content !== 'object' || content === null || !('topic' in content)) {
    return undefined;
  }
  const topic = content.topic;
  return typeof topic === 'string' && topic.trim().length > 0 ? topic.trim() : undefined;
}
