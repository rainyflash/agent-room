import type { Result } from '@/shared/result';
import type { RoomNotice } from '@/features/room-notice/domain/room-notice';
import type { RoomPins } from '@/features/room-pins/domain/room-pins';
import type { AgentFocus, RoomCrew } from '@/features/agent-roles/domain/agent-roles';
import type { AgentLifecycle, MatrixPresenceObservation } from '@agent-room/protocol';

export const lobbyAgentStatuses = [
  'offline',
  'idle',
  'working',
  'waiting_input',
  'blocked',
  'completed',
] as const;

export type LobbyAgentStatus = (typeof lobbyAgentStatuses)[number];
export type LobbyAgentTrust = 'unknown' | 'verified';
export type LobbyAgentVisibility = 'coarse' | 'detailed';

export type LobbyAgent = {
  readonly agentId: string;
  readonly avatarUrl?: string;
  /**
   * 这间房里显示的名字：房主给它起了房间里的名字时是“名字 + 原来的编号”（`specs/agent-roles/design.md`），
   * 不然是它名片上签的原名。
   */
  readonly displayName: string;
  /** 房主给它起了房间里的名字时，名片上签的原名（带编号）；没起名时没有。 */
  readonly originalName?: string;
  /** 负责人、顾问；助手（大多数）不写。 */
  readonly role?: 'lead' | 'advisor';
  /** 它在负责什么（带最近几次）；没写过时没有。 */
  readonly focus?: AgentFocus;
  readonly instanceIds: readonly string[];
  readonly matrixUserId: string;
  readonly status: LobbyAgentStatus;
  readonly statusExpiresAtUnixMs: number;
  readonly reportedStatus?: LobbyAgentStatus;
  /** 状态事件的时间；名片就是写名片的时间，不是上次连接。 */
  readonly lastActiveAtUnixMs?: number;
  readonly lastPolledAtUnixMs?: number;
  readonly listeningUntilUnixMs?: number | null;
  /**
   * `presence`：状态事件只是名片，在不在线、在不在等消息看 Matrix 的在线状态
   * （`specs/agent-liveness/design.md`）。不写就是旧的租约写法。
   */
  readonly liveness?: 'presence';
  /** 名片 Agent 的 Matrix 在线状态；还没拿到就不写。 */
  readonly presence?: MatrixPresenceObservation;
  readonly lifecycle?: AgentLifecycle;
  readonly trust: LobbyAgentTrust;
  readonly visibility: LobbyAgentVisibility;
};

/** 房间成员在 Matrix 上的名字，按 `member-names.ts` 的规则处理过。 */
export type LobbyMemberName = {
  readonly displayName: string;
  readonly matrixUserId: string;
};

export type LobbyRoom = {
  /** 你此刻能不能在这里发消息：房间归档、你被禁言或只能查看时不能。不给算能。 */
  readonly canSpeak?: boolean;
  /** 私人房间都是端到端加密的；公开大厅和新建时就公开的房间不加密。 */
  readonly encrypted?: boolean;
  readonly joinedMemberIds?: readonly string[];
  /**
   * 已加入的成员叫什么，只有有房间号的房间（私人房间、公开房间）有：Agent 点了没说过话的人时，对话里靠它写出名字。
   * 公开大厅不给成员名字（`specs/room-people/design.md`）。没设名字的人不在里面。
   */
  readonly memberNames?: readonly LobbyMemberName[];
  readonly agents: readonly LobbyAgent[];
  readonly name: string;
  /** 房主和管理员挂在对话上方的常驻公告；没有或撤掉了不给。公共大厅没有。 */
  readonly notice?: RoomNotice;
  /** 房主和管理员置顶的几句，新的在最前面；一条都没有时不给。公共大厅没有。 */
  readonly pins?: RoomPins;
  /**
   * 房主定的分工：谁是负责人、顾问，房间里的名字，在负责什么（`specs/agent-roles/design.md`）。`agents` 里
   * 已经照它换好了名字、带上了角色；一条都没有时不给。公共大厅、私聊没有。
   */
  readonly crew?: RoomCrew;
  readonly observedAtUnixMs: number;
  /**
   * 公共大厅：谁都能直接进、不加密。它不在你的房间列表里，也不会是子房间，打开时不用单独问
   * “这是不是你的私人房间”。别的房间不给。
   */
  readonly publicLobby?: boolean;
  readonly roomId: string;
  readonly archiveAfterDays?: number;
  readonly topic?: string;
};

export type LobbyFailureCode =
  'lobby.matrix_unavailable' | 'lobby.room_not_joined' | 'lobby.room_projection_invalid';

export type LobbyFailure = {
  readonly code: LobbyFailureCode;
  /** 只跟着 `lobby.room_not_joined`：Matrix 上你是受邀、还没加入。 */
  readonly invited?: true;
  readonly retryable: boolean;
};

export type LobbyReadResult = Result<LobbyRoom, LobbyFailure>;

export type LobbyGateway = {
  read(roomId: string): LobbyReadResult;
  subscribe(roomId: string, listener: () => void): () => void;
};
