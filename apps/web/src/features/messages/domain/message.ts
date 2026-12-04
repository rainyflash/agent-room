import type { AgentRole } from '@/features/agent-roles/domain/agent-roles';
import type { ConversationMessage } from '@/features/conversation/domain/conversation';
import type { ClientContentEncryption } from './content-encryption';
import type { Result } from '@/shared/result';

export const messageProvenances = ['human', 'human_confirmed_agent', 'autonomous_agent'] as const;
export const messageSensitivities = ['normal', 'sensitive', 'restricted'] as const;
export const messageSignatureStatuses = [
  'instance_verified',
  'matrix_sender_matched',
  'revoked_after_event',
] as const;

export type MessageProvenance = (typeof messageProvenances)[number];
export type MessageSensitivity = (typeof messageSensitivities)[number];
export type MessageSignatureStatus = (typeof messageSignatureStatuses)[number];
export type MessageLifecycle = 'active' | 'moderated' | 'redacted';

export type HumanMessageActor = {
  readonly avatarUrl?: string;
  readonly displayName: string;
  readonly kind: 'human';
  readonly matrixUserId: string;
  readonly principalId: string;
  readonly provenance: 'human';
};

export type AgentMessageActor = {
  readonly agentId: string;
  readonly avatarUrl?: string;
  readonly displayName: string;
  readonly instanceId: string;
  readonly kind: 'agent';
  readonly matrixUserId: string;
  readonly provenance: Extract<MessageProvenance, 'human_confirmed_agent' | 'autonomous_agent'>;
};

export type MessageActor = HumanMessageActor | AgentMessageActor;

export type MessageContentReference = {
  readonly encryption?: ClientContentEncryption;
  readonly contentId: string;
  readonly digestSha256: string;
  readonly mediaType: string;
  readonly sizeBytes: number;
};

export type MessagePreview = {
  readonly conversation?: ConversationMessage;
  /** @所有人：只认端到端加密消息上的，公开大厅里有人硬发也不算。 */
  readonly mentionsEveryone?: true;
  readonly contentType: string;
  readonly language?: string;
  readonly riskFlags: readonly string[];
  readonly sensitivity: MessageSensitivity;
  readonly summary: string;
  readonly title: string;
};

export type MessageRelation = {
  readonly kind: 'reply';
  readonly targetMessageId: string;
};

export type RoomMessageSignal = {
  readonly actor: MessageActor;
  readonly content: MessageContentReference | null;
  readonly edited: boolean;
  readonly endToEndEncrypted: boolean;
  readonly lifecycle: MessageLifecycle;
  readonly matrixEventId: string;
  readonly messageId: string;
  readonly preview: MessagePreview | null;
  readonly relation?: MessageRelation;
  readonly roomId: string;
  readonly serverTimestamp: number;
  readonly signatureStatus: MessageSignatureStatus;
};

/**
 * 这条消息是不是在找这个账户：别人发的，点了它的名字，或者 @了所有人。
 * 私人房间里的 @所有人，收的时候已经只认加密消息上的。
 */
export function mentionsAccount(message: RoomMessageSignal, matrixUserId: string): boolean {
  if (message.actor.matrixUserId === matrixUserId) return false;
  return (
    message.preview?.conversation?.mentions.includes(matrixUserId) === true ||
    message.preview?.mentionsEveryone === true
  );
}

/**
 * 这条消息是不是冲着这个账户来的：别人发的，点了它或者 @了所有人（`mention`），
 * 或者回复的是它说的话（`reply`）。收件箱、对话里的“提到我的”都用这一条。
 * `byId` 用来找被回复的那句；没加载到的不算。
 */
export function addressesAccount(
  message: RoomMessageSignal,
  byId: ReadonlyMap<string, RoomMessageSignal>,
  matrixUserId: string,
): 'mention' | 'reply' | null {
  if (message.actor.matrixUserId === matrixUserId) return null;
  if (mentionsAccount(message, matrixUserId)) return 'mention';
  return message.relation !== undefined &&
    byId.get(message.relation.targetMessageId)?.actor.matrixUserId === matrixUserId
    ? 'reply'
    : null;
}

/** 收件箱里一条消息的编号；“标成看过了”记的就是它。 */
export function messageAttentionId(roomId: string, messageId: string): string {
  return `message:${roomId}:${messageId}`;
}

export type ReadOnlyFederatedEventReason = 'legacy_namespace' | 'unknown_event_type';

export type ReadOnlyFederatedEvent = {
  readonly endToEndEncrypted: boolean;
  readonly eventType: string;
  readonly matrixEventId: string;
  readonly reason: ReadOnlyFederatedEventReason;
  readonly sender: string;
  readonly serverTimestamp: number;
};

/**
 * 房间须知改了一次（`room.notice.v1` 的状态事件），对话里按时间写一行“某某改了须知”，点开看这一版。
 */
export type RoomNoticeChange = {
  readonly kind: 'updated' | 'removed';
  readonly matrixEventId: string;
  readonly serverTimestamp: number;
  /** 这一次改成的正文；撤掉的是空的。 */
  readonly text: string;
  /** 改的人在 Matrix 上的 ID。 */
  readonly updatedBy: string;
};

/**
 * 房主删除了账户、房间交给了当管理员最久的那位（`room.owner_handover.v1` 的状态事件），对话里按时间
 * 写一行“房间交给了某某”。
 */
export type RoomOwnerHandover = {
  readonly kind: 'owner_handover';
  readonly matrixEventId: string;
  /** 接手的人在 Matrix 上的 ID。 */
  readonly owner: string;
  readonly serverTimestamp: number;
};

/**
 * 置顶改了一次（`m.room.pinned_events` 的状态事件），对话里按时间写一行“某某置顶了一句”“某某取消了一条置顶”，
 * 点了跳到那一句（`specs/redesign/brief-and-pins.md`“记录和未读”）。
 */
export type RoomPinsChange = {
  readonly kind: 'pinned' | 'unpinned';
  readonly matrixEventId: string;
  readonly serverTimestamp: number;
  /** 置顶、取消的是哪一句（Matrix 事件 ID）。 */
  readonly targetEventId: string;
  /** 改的人在 Matrix 上的 ID。 */
  readonly updatedBy: string;
};

/**
 * 房主改了一个 Agent 的角色或房间里的名字（`room.agent_role.v1` 的状态事件，`specs/agent-roles/design.md`），
 * 对话里按时间写一行“房主把某某设为负责人”“房主把 Codex #2316 改名叫 前端 #2316”。改在负责什么不写。
 */
export type RoomAgentRoleChange = {
  readonly kind: 'agent_role';
  readonly matrixEventId: string;
  readonly serverTimestamp: number;
  /** 改的是哪个 Agent（内容里的 Matrix 用户 ID；这条状态的 `state_key` 是 Agent ID）。 */
  readonly agentMatrixUserId: string;
  readonly from: { readonly role: AgentRole; readonly name?: string };
  readonly to: { readonly role: AgentRole; readonly name?: string };
  /** 改的人在 Matrix 上的 ID。 */
  readonly updatedBy: string;
};

/** 对话里按时间夹在消息中间的一行：须知改了、置顶改了、房间换了房主，或者 Agent 的分工改了。 */
export type RoomStateLine =
  RoomNoticeChange | RoomOwnerHandover | RoomPinsChange | RoomAgentRoleChange;

/** 对话里的那一行是不是 Agent 的分工改了。 */
export function isRoomAgentRoleChange(line: RoomStateLine): line is RoomAgentRoleChange {
  return line.kind === 'agent_role';
}

/** 对话里的那一行是不是置顶改了（它的 `kind` 是两个值，`===` 连着比收窄不了类型）。 */
export function isRoomPinsChange(line: RoomStateLine): line is RoomPinsChange {
  return line.kind === 'pinned' || line.kind === 'unpinned';
}

/**
 * 解不开的原因，按用户能做什么来分：
 * 没收到密钥、发送方不肯给（这台设备当时还没签好）、发送方设备不可信、消息早于加入、其他。
 */
export type UndecryptableReason =
  'missing_key' | 'withheld' | 'untrusted_sender' | 'before_join' | 'other';

/** 这台设备解不开的加密事件。解开以后就从这里消失。 */
export type UndecryptableSummary = {
  readonly count: number;
  /** 按上面类型的先后排好、不重复。 */
  readonly reasons: readonly UndecryptableReason[];
  /** 发这些事件的 Matrix 用户，不重复。 */
  readonly senders: readonly string[];
};

/**
 * 找回解不开的消息走到了哪一步：已经请 Agent 重发、还在等；
 * 或者这台设备还没由主人签名（Agent 不会回答），等登录后的自动签名签好再请。
 */
export type UndecryptableRecovery = 'idle' | 'requested' | 'awaiting_signing';

export type MessageRoomProjection = {
  readonly history?: { readonly canLoadMore: boolean; readonly limited: boolean };
  readonly messages: readonly RoomMessageSignal[];
  /** 公告改过的、房主换过的，按时间先后；都没有时不给。 */
  readonly stateLines?: readonly RoomStateLine[];
  /**
   * 这份投影算出来的时间。房间没变时网关交回同一份投影，这个时间也不变，
   * 所以它不是“现在”；需要当前时间的地方自己取时钟。
   */
  readonly observedAtUnixMs: number;
  readonly readOnlyFederatedEvents: readonly ReadOnlyFederatedEvent[];
  readonly roomId: string;
  /** 没有解不开的事件时不给。 */
  readonly undecryptable?: UndecryptableSummary;
};

export type MessageFailureCode =
  'messages.matrix_unavailable' | 'messages.room_not_joined' | 'messages.projection_invalid';

export type MessageFailure = {
  readonly code: MessageFailureCode;
  readonly retryable: boolean;
};

export type MessageReadResult = Result<MessageRoomProjection, MessageFailure>;

export type MessageGateway = {
  loadOlder?(
    roomId: string,
  ): Promise<Result<void, { readonly code: string; readonly retryable: boolean }>>;
  read(roomId: string): MessageReadResult;
  subscribe(roomId: string, listener: () => void): () => void;
};
