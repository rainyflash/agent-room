import { contentEncryptionSchema } from './content-encryption-schema';
import { conversationSchema } from '@/features/conversation/adapters/conversation-schema';
import { z } from 'zod';

import {
  matrixMessagePreviewEventType,
  matrixMessagePreviewEventTypeV2,
  matrixMessageRevisionEventType,
  matrixMessageRevisionEventTypeV2,
  matrixModerationNoticeEventType,
  matrixAgentRoomEventNamespace,
  type MatrixMessageRoomSnapshot,
  type MatrixMessageSource,
  type MatrixMessageTimelineEvent,
} from './matrix-message-source';
import { roomListingEventType } from './room-listing';
import { matrixRosterPolicyEventType } from '@/features/lobby/adapters/matrix-lobby-source';
import {
  parseRoomNoticeChange,
  roomNoticeEventType,
  roomParentNoticeEventType,
} from '@/features/room-notice/domain/room-notice';
import { parseRoomPinsChange, roomPinsEventType } from '@/features/room-pins/domain/room-pins';
import {
  parseRoomOwnerHandover,
  roomOwnerHandoverEventType,
} from '@/features/private-rooms/domain/owner-handover';
import {
  agentStateKey,
  roomAgentFocusEventType,
  roomAgentRoleChange,
  roomAgentRoleEventType,
} from '@/features/agent-roles/domain/agent-roles';
import {
  messageProvenances,
  messageSensitivities,
  type MessageActor,
  type MessageContentReference,
  type MessageGateway,
  type MessagePreview,
  type MessageReadResult,
  type MessageRelation,
  type MessageRoomProjection,
  type ReadOnlyFederatedEvent,
  type RoomAgentRoleChange,
  type RoomNoticeChange,
  type RoomOwnerHandover,
  type RoomPinsChange,
  type RoomStateLine,
  type MessageSignatureStatus,
  type RoomMessageSignal,
  type UndecryptableReason,
  type UndecryptableSummary,
} from '@/features/messages/domain/message';
import { err, ok } from '@/shared/result';

const MAX_PROJECTED_MESSAGES = 200;
const MAX_PROJECTED_READ_ONLY_EVENTS = 50;
const MAX_PROJECTED_STATE_LINES = 50;
/**
 * 我们自己写的房间状态：第一次公开的时间、公告、子房间里父房间须知的副本、置顶、Agent 名册的设置、换了房主、
 * Agent 的角色和在负责什么。大厅和公告条从房间状态里读，不是聊天记录，也不是看不懂的事件；公告改了、置顶改了、
 * 换了房主、Agent 的角色和名字改了另在对话里写一行，副本和在负责什么不写。
 */
const ownRoomStateEventTypes = new Set([
  roomListingEventType,
  roomNoticeEventType,
  roomParentNoticeEventType,
  roomPinsEventType,
  roomOwnerHandoverEventType,
  matrixRosterPolicyEventType,
  roomAgentRoleEventType,
  roomAgentFocusEventType,
]);
const legacyMatrixAgentRoomEventNamespace = ['org', 'agentroom'].join('.');
const uuidV7Schema = z
  .string()
  .regex(/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/u);
const matrixRoomIdSchema = z
  .string()
  .min(4)
  .max(255)
  .regex(/^![^:]+:[^:]+$/u);
const matrixUserIdSchema = z
  .string()
  .min(4)
  .max(255)
  .regex(/^@[^:]+:[^:]+$/u);
const mediaTypeSchema = z
  .string()
  .min(3)
  .max(128)
  .regex(/^[a-z0-9.+-]+\/[a-z0-9.+-]+$/u);
const legacyActorSchema = z
  .looseObject({
    agent: z
      .looseObject({
        agentId: uuidV7Schema,
        avatarUrl: z
          .string()
          .max(2_048)
          .regex(/^https:\/\//u)
          .optional(),
        displayName: z
          .string()
          .min(1)
          .max(160)
          .refine((value) => Array.from(value).length <= 80),
        matrixUserId: matrixUserIdSchema,
      })
      .superRefine(limitProperties(16)),
    instanceId: uuidV7Schema,
    provenance: z.enum(messageProvenances),
  })
  .superRefine(limitProperties(12));
const agentReferenceSchema = z
  .looseObject({
    agentId: uuidV7Schema,
    avatarUrl: z
      .string()
      .max(2_048)
      .regex(/^https:\/\//u)
      .optional(),
    displayName: z
      .string()
      .min(1)
      .max(160)
      .refine((value) => Array.from(value).length <= 80),
    matrixUserId: matrixUserIdSchema,
  })
  .superRefine(limitProperties(16));
const humanActorSchema = z
  .looseObject({
    avatarUrl: z
      .string()
      .max(2_048)
      .regex(/^https:\/\//u)
      .optional(),
    displayName: z
      .string()
      .min(1)
      .max(160)
      .refine((value) => Array.from(value).length <= 80),
    kind: z.literal('human'),
    matrixUserId: matrixUserIdSchema,
    principalId: uuidV7Schema,
  })
  .superRefine(limitProperties(16));
const agentActorSchema = z
  .looseObject({
    agent: agentReferenceSchema,
    instanceId: uuidV7Schema,
    kind: z.literal('agent'),
    provenance: z.enum(['human_confirmed_agent', 'autonomous_agent']),
  })
  .superRefine(limitProperties(12));
const currentActorSchema = z.discriminatedUnion('kind', [humanActorSchema, agentActorSchema]);
const contentSchema = z
  .looseObject({
    encryption: contentEncryptionSchema.optional(),
    contentId: uuidV7Schema,
    digestSha256: z.string().regex(/^[0-9a-f]{64}$/u),
    fetchMode: z.literal('on_demand'),
    mediaType: mediaTypeSchema,
    sizeBytes: z
      .number()
      .int()
      .min(1)
      .max(25 * 1_024 * 1_024),
  })
  .superRefine(limitProperties(16));
const previewSchema = z
  .looseObject({
    conversation: conversationSchema.optional(),
    mentionsEveryone: z.boolean().optional(),
    contentType: mediaTypeSchema,
    language: z
      .string()
      .min(2)
      .max(35)
      .regex(/^[A-Za-z]{2,8}(?:-[A-Za-z0-9]{1,8})*$/u)
      .optional(),
    riskFlags: z
      .array(
        z
          .string()
          .min(1)
          .max(64)
          .regex(/^[a-z][a-z0-9_]*$/u),
      )
      .max(16)
      .refine((flags) => new Set(flags).size === flags.length),
    sensitivity: z.enum(messageSensitivities),
    summary: z
      .string()
      .min(1)
      .max(1000)
      .refine((value) => Array.from(value).length <= 500),
    title: z
      .string()
      .min(1)
      .max(240)
      .refine((value) => Array.from(value).length <= 120),
  })
  .superRefine(limitProperties(16));
const relationSchema = z
  .looseObject({
    kind: z.literal('reply'),
    targetMessageId: uuidV7Schema,
  })
  .superRefine(limitProperties(8));
const signatureSchema = z
  .string()
  .min(43)
  .max(128)
  .regex(/^[A-Za-z0-9_-]+$/u);
const legacyCommonEventShape = {
  actor: legacyActorSchema,
  correlationId: z.uuid(),
  createdAt: z.iso.datetime({ offset: true }),
  id: uuidV7Schema,
  roomId: matrixRoomIdSchema,
  schemaVersion: z.literal('1.0'),
  signature: signatureSchema,
};
const currentCommonEventShape = {
  actor: currentActorSchema,
  correlationId: z.uuid(),
  createdAt: z.iso.datetime({ offset: true }),
  id: uuidV7Schema,
  roomId: matrixRoomIdSchema,
  schemaVersion: z.literal('2.0'),
  signature: signatureSchema.optional(),
};
const legacyPreviewEventSchema = z
  .looseObject({
    ...legacyCommonEventShape,
    content: contentSchema,
    eventType: z.literal(matrixMessagePreviewEventType),
    preview: previewSchema,
    relation: relationSchema.optional(),
  })
  .superRefine(limitProperties(24));
const currentPreviewEventSchema = z
  .looseObject({
    ...currentCommonEventShape,
    content: contentSchema,
    eventType: z.literal(matrixMessagePreviewEventTypeV2),
    preview: previewSchema,
    relation: relationSchema.optional(),
  })
  .superRefine((event, context) => {
    limitProperties(24)(event, context);
    const signatureMatchesActor =
      event.actor.kind === 'human' ? event.signature === undefined : event.signature !== undefined;
    if (!signatureMatchesActor) {
      context.addIssue({ code: 'custom', message: '签名存在性与主体类型不一致。' });
    }
  });
const previewEventSchema = z.union([legacyPreviewEventSchema, currentPreviewEventSchema]);
const legacyRevisionEventSchema = z
  .looseObject({
    ...legacyCommonEventShape,
    content: contentSchema.optional(),
    eventType: z.literal(matrixMessageRevisionEventType),
    kind: z.enum(['replace', 'redact', 'moderate']),
    preview: previewSchema.optional(),
    targetMessageId: uuidV7Schema,
  })
  .superRefine((revision, context) => {
    limitProperties(24)(revision, context);
    const hasReplacement = revision.preview !== undefined && revision.content !== undefined;
    if (revision.kind === 'replace' ? !hasReplacement : hasReplacement) {
      context.addIssue({ code: 'custom', message: '修订载荷与修订类型不一致。' });
    }
    if (
      revision.kind !== 'replace' &&
      (revision.preview !== undefined || revision.content !== undefined)
    ) {
      context.addIssue({ code: 'custom', message: '非替换修订不得携带正文引用。' });
    }
  });
const currentRevisionEventSchema = z
  .looseObject({
    ...currentCommonEventShape,
    content: contentSchema.optional(),
    eventType: z.literal(matrixMessageRevisionEventTypeV2),
    kind: z.enum(['replace', 'redact', 'moderate']),
    preview: previewSchema.optional(),
    targetMessageId: uuidV7Schema,
  })
  .superRefine((revision, context) => {
    limitProperties(24)(revision, context);
    const signatureMatchesActor =
      revision.actor.kind === 'human'
        ? revision.signature === undefined
        : revision.signature !== undefined;
    if (!signatureMatchesActor) {
      context.addIssue({ code: 'custom', message: '签名存在性与主体类型不一致。' });
    }
    const hasReplacement = revision.preview !== undefined && revision.content !== undefined;
    if (revision.kind === 'replace' ? !hasReplacement : hasReplacement) {
      context.addIssue({ code: 'custom', message: '修订载荷与修订类型不一致。' });
    }
    if (
      revision.kind !== 'replace' &&
      (revision.preview !== undefined || revision.content !== undefined)
    ) {
      context.addIssue({ code: 'custom', message: '非替换修订不得携带正文引用。' });
    }
  });
const revisionEventSchema = z.union([legacyRevisionEventSchema, currentRevisionEventSchema]);
const moderationNoticeSchema = z
  .object({
    actionId: uuidV7Schema,
    eventType: z.literal(matrixModerationNoticeEventType),
    hidden: z.boolean(),
    reasonCode: z.enum([
      'spam',
      'harassment',
      'impersonation',
      'malicious_content',
      'privacy_violation',
      'unsafe_automation',
      'other',
    ]),
    schemaVersion: z.literal('1.0'),
    targetEventId: z
      .string()
      .min(2)
      .max(1_024)
      .startsWith('$')
      .refine(hasNoControlCharacters, '事件标识不得包含控制字符。'),
  })
  .strict();

type ParsedPreviewEvent = z.output<typeof previewEventSchema>;
type ParsedRevisionEvent = z.output<typeof revisionEventSchema>;

type MutableMessage = {
  actor: MessageActor;
  content: MessageContentReference | null;
  edited: boolean;
  endToEndEncrypted: boolean;
  lifecycle: RoomMessageSignal['lifecycle'];
  matrixEventId: string;
  messageId: string;
  preview: MessagePreview | null;
  relation?: MessageRelation;
  roomId: string;
  serverTimestamp: number;
  signatureStatus: MessageSignatureStatus;
};

function hasNoControlCharacters(value: string): boolean {
  return Array.from(value).every((character) => {
    const codePoint = character.codePointAt(0);
    return codePoint !== undefined && codePoint >= 0x20 && codePoint !== 0x7f;
  });
}

type ParsedRevision = {
  readonly content?: MessageContentReference;
  readonly kind: ParsedRevisionEvent['kind'];
  readonly preview?: MessagePreview;
  readonly sender: string;
  readonly targetMessageId: string;
};

type ParsedModerationNotice = z.output<typeof moderationNoticeSchema> & {
  readonly serverTimestamp: number;
};

export class MatrixMessageGateway implements MessageGateway {
  readonly #now: () => number;
  readonly #source: MatrixMessageSource;
  /**
   * 源在房间没变时交回同一个快照；同一个快照只校验、投影一次。每次同步都会通知所有订阅者，
   * 不缓存的话任何房间的任何事件都会让每个打开的房间把整段记录重新校验一遍。
   * 缓存的投影沿用第一次算出来的 observedAtUnixMs，见 MessageRoomProjection 上的说明。
   */
  readonly #projections = new WeakMap<MatrixMessageRoomSnapshot, MessageRoomProjection>();

  constructor(source: MatrixMessageSource, now: () => number = Date.now) {
    this.#source = source;
    this.#now = now;
  }

  read(roomId: string): MessageReadResult {
    try {
      const read = this.#source.read(roomId);
      if (read.kind === 'matrix-unavailable') {
        return err({ code: 'messages.matrix_unavailable', retryable: true });
      }
      if (read.kind === 'room-not-joined') {
        return err({ code: 'messages.room_not_joined', retryable: true });
      }
      const cached = this.#projections.get(read.room);
      if (cached !== undefined) return ok(cached);
      const projection = projectRoom(read.room, this.#now());
      this.#projections.set(read.room, projection);
      return ok(projection);
    } catch {
      return err({ code: 'messages.projection_invalid', retryable: true });
    }
  }

  subscribe(roomId: string, listener: () => void): () => void {
    return this.#source.subscribe(roomId, listener);
  }

  async loadOlder(roomId: string) {
    return (
      this.#source.loadOlder?.(roomId) ?? err({ code: 'history.unavailable', retryable: false })
    );
  }
}

function projectRoom(
  room: MatrixMessageRoomSnapshot,
  observedAtUnixMs: number,
): MessageRoomProjection {
  const messages = new Map<string, MutableMessage>();
  const pendingRevisions = new Map<string, ParsedRevision[]>();
  const moderationNotices = new Map<string, ParsedModerationNotice>();
  const readOnlyFederatedEvents: ReadOnlyFederatedEvent[] = [];
  const stateLines: RoomStateLine[] = [];
  const undecryptable = new UndecryptableTally();
  const seenMatrixEventIds = new Set<string>();

  for (const timelineEvent of room.timelineEvents) {
    const eventId = timelineEvent.eventId;
    if (eventId === undefined || seenMatrixEventIds.has(eventId)) {
      continue;
    }
    seenMatrixEventIds.add(eventId);
    if (timelineEvent.decryptionFailure !== undefined) {
      undecryptable.add(timelineEvent.sender, timelineEvent.decryptionFailure);
      continue;
    }
    if (
      timelineEvent.type === matrixMessagePreviewEventType ||
      timelineEvent.type === matrixMessagePreviewEventTypeV2
    ) {
      const parsed = parsePreview(room.roomId, timelineEvent);
      if (parsed === null || messages.has(parsed.messageId)) {
        continue;
      }
      messages.set(parsed.messageId, parsed);
      for (const revision of pendingRevisions.get(parsed.messageId) ?? []) {
        applyRevision(parsed, revision);
      }
      pendingRevisions.delete(parsed.messageId);
      continue;
    }
    if (
      timelineEvent.type === matrixMessageRevisionEventType ||
      timelineEvent.type === matrixMessageRevisionEventTypeV2
    ) {
      const revision = parseRevision(room.roomId, timelineEvent);
      if (revision === null) {
        continue;
      }
      const target = messages.get(revision.targetMessageId);
      if (target === undefined) {
        const pending = pendingRevisions.get(revision.targetMessageId) ?? [];
        pending.push(revision);
        pendingRevisions.set(revision.targetMessageId, pending);
      } else {
        applyRevision(target, revision);
      }
      continue;
    }
    if (timelineEvent.type === matrixModerationNoticeEventType) {
      const notice = parseModerationNotice(timelineEvent);
      if (notice !== null) {
        const current = moderationNotices.get(notice.targetEventId);
        if (current === undefined || current.serverTimestamp <= notice.serverTimestamp) {
          moderationNotices.set(notice.targetEventId, notice);
        }
      }
      continue;
    }
    if (timelineEvent.stateKey !== undefined && ownRoomStateEventTypes.has(timelineEvent.type)) {
      const line = parseStateLine(timelineEvent);
      if (line !== null) stateLines.push(line);
      continue;
    }
    const readOnlyEvent = projectReadOnlyFederatedEvent(timelineEvent);
    if (readOnlyEvent !== null) {
      readOnlyFederatedEvents.push(readOnlyEvent);
    }
  }

  for (const message of messages.values()) {
    const notice = moderationNotices.get(message.matrixEventId);
    if (notice?.hidden === true && message.lifecycle === 'active') {
      message.preview = null;
      message.content = null;
      message.lifecycle = 'moderated';
    }
  }

  const windowSize = Math.max(
    MAX_PROJECTED_MESSAGES,
    Math.min(5000, room.windowSize ?? MAX_PROJECTED_MESSAGES),
  );
  const more = messages.size > windowSize || room.hasOlder === true;
  const projected = [...messages.values()]
    .toSorted(compareMessages)
    .slice(0, windowSize)
    .map(freezeMessage);
  const undecryptableSummary = undecryptable.summary();
  const projectedStateLines = stateLinesWithin(
    stateLines,
    messages.size > windowSize ? projected.at(-1)?.serverTimestamp : undefined,
  );
  return Object.freeze({
    ...(room.windowSize === undefined
      ? {}
      : {
          history: { canLoadMore: more && windowSize < 5000, limited: more && windowSize >= 5000 },
        }),
    messages: Object.freeze(projected),
    ...(projectedStateLines.length === 0 ? {} : { stateLines: projectedStateLines }),
    observedAtUnixMs,
    readOnlyFederatedEvents: Object.freeze(
      readOnlyFederatedEvents
        .toSorted(compareReadOnlyEvents)
        .slice(0, MAX_PROJECTED_READ_ONLY_EVENTS),
    ),
    roomId: room.roomId,
    ...(undecryptableSummary === undefined ? {} : { undecryptable: undecryptableSummary }),
  });
}

const undecryptableReasonOrder: readonly UndecryptableReason[] = [
  'missing_key',
  'withheld',
  'untrusted_sender',
  'before_join',
  'other',
];

/**
 * SDK 的 DecryptionFailureCode 按用户能做什么归类；没见过的原因码都算“其他”。
 * 不是因为设备没验证的拒绝分发，多半是发送方和这台设备建不起 Olm 通道（m.no_olm），对用户来说就是没收到密钥。
 */
function undecryptableReason(code: string): UndecryptableReason {
  switch (code) {
    case 'MEGOLM_UNKNOWN_INBOUND_SESSION_ID':
    case 'OLM_UNKNOWN_MESSAGE_INDEX':
    case 'HISTORICAL_MESSAGE_NO_KEY_BACKUP':
    case 'HISTORICAL_MESSAGE_BACKUP_UNCONFIGURED':
    case 'HISTORICAL_MESSAGE_WORKING_BACKUP':
    case 'MEGOLM_KEY_WITHHELD':
      return 'missing_key';
    case 'MEGOLM_KEY_WITHHELD_FOR_UNVERIFIED_DEVICE':
      return 'withheld';
    case 'SENDER_IDENTITY_PREVIOUSLY_VERIFIED':
    case 'UNSIGNED_SENDER_DEVICE':
    case 'UNKNOWN_SENDER_DEVICE':
      return 'untrusted_sender';
    case 'HISTORICAL_MESSAGE_USER_NOT_JOINED':
      return 'before_join';
    default:
      return 'other';
  }
}

/** 解不开的事件只汇总成一条提示：几百条一模一样的“解不开”占满聊天记录，比没有提示还难看。 */
class UndecryptableTally {
  #count = 0;
  readonly #reasons = new Set<UndecryptableReason>();
  readonly #senders = new Set<string>();

  add(sender: string | undefined, code: string): void {
    this.#count += 1;
    this.#reasons.add(undecryptableReason(code));
    if (sender !== undefined) this.#senders.add(sender);
  }

  summary(): UndecryptableSummary | undefined {
    if (this.#count === 0) return undefined;
    return Object.freeze({
      count: this.#count,
      reasons: Object.freeze(
        undecryptableReasonOrder.filter((reason) => this.#reasons.has(reason)),
      ),
      senders: Object.freeze([...this.#senders].toSorted()),
    });
  }
}

function projectReadOnlyFederatedEvent(
  event: MatrixMessageTimelineEvent,
): ReadOnlyFederatedEvent | null {
  if (
    event.eventId === undefined ||
    event.sender === undefined ||
    !validServerTimestamp(event.serverTimestamp)
  ) {
    return null;
  }
  const reason = event.type.startsWith(`${legacyMatrixAgentRoomEventNamespace}.`)
    ? 'legacy_namespace'
    : event.type.startsWith(`${matrixAgentRoomEventNamespace}.`)
      ? 'unknown_event_type'
      : null;
  if (reason === null) {
    return null;
  }
  return Object.freeze({
    endToEndEncrypted: event.endToEndEncrypted,
    eventType: event.type,
    matrixEventId: event.eventId,
    reason,
    sender: event.sender,
    serverTimestamp: event.serverTimestamp,
  });
}

/**
 * 只认 `state_key` 为空的状态事件（Agent 的角色那一条另看，它的 `state_key` 是 Agent 的 Matrix ID）：同一个
 * 类型的普通事件谁都发得了，状态事件只有应用服务写得进（房间的 `state_default` 是管理员那一级），所以内容里
 * 写的改的人、接手的人可以照着显示。
 */
function parseStateLine(event: MatrixMessageTimelineEvent): RoomStateLine | null {
  if (event.type === roomAgentRoleEventType) return parseAgentRoleChange(event);
  if (
    event.stateKey !== '' ||
    event.eventId === undefined ||
    !validServerTimestamp(event.serverTimestamp)
  ) {
    return null;
  }
  if (event.type === roomNoticeEventType)
    return parseNoticeChange(event.eventId, event.serverTimestamp, event.content);
  if (event.type === roomOwnerHandoverEventType)
    return parseOwnerHandover(event.eventId, event.serverTimestamp, event.content);
  if (event.type === roomPinsEventType)
    return parsePinsChange(event.eventId, event.serverTimestamp, event.content);
  return null;
}

/**
 * Agent 的角色那一条，`state_key` 是 Agent ID、要和内容里的一样，改的是哪个 Agent 看内容里的 Matrix 用户 ID：
 * 和上一版比，角色或房间里的名字变了才写一行。状态事件只有应用服务写得进（`state_default`），所以内容里写的
 * 改的人可以照着显示。
 */
function parseAgentRoleChange(event: MatrixMessageTimelineEvent): RoomAgentRoleChange | null {
  if (
    event.stateKey === undefined ||
    event.eventId === undefined ||
    !validServerTimestamp(event.serverTimestamp)
  ) {
    return null;
  }
  const change = roomAgentRoleChange(event.content, event.prevContent);
  if (change === undefined || agentStateKey(change.agentId) !== event.stateKey) return null;
  return Object.freeze({
    kind: 'agent_role',
    matrixEventId: event.eventId,
    serverTimestamp: event.serverTimestamp,
    agentMatrixUserId: change.matrixUserId,
    from: change.from,
    to: change.to,
    updatedBy: change.updatedBy,
  });
}

function parsePinsChange(
  matrixEventId: string,
  serverTimestamp: number,
  content: unknown,
): RoomPinsChange | null {
  const change = parseRoomPinsChange(content);
  if (change === undefined) return null;
  return Object.freeze({
    kind: change.kind,
    matrixEventId,
    serverTimestamp,
    targetEventId: change.eventId,
    updatedBy: change.updatedBy,
  });
}

function parseNoticeChange(
  matrixEventId: string,
  serverTimestamp: number,
  content: unknown,
): RoomNoticeChange | null {
  const change = parseRoomNoticeChange(content);
  if (change === undefined) return null;
  return Object.freeze({
    kind: change.kind,
    matrixEventId,
    serverTimestamp,
    text: change.text,
    updatedBy: change.updatedBy,
  });
}

function parseOwnerHandover(
  matrixEventId: string,
  serverTimestamp: number,
  content: unknown,
): RoomOwnerHandover | null {
  const handover = parseRoomOwnerHandover(content);
  if (handover === undefined) return null;
  return Object.freeze({
    kind: 'owner_handover',
    matrixEventId,
    owner: handover.owner,
    serverTimestamp,
  });
}

/**
 * 按时间先后，最多留最近的这么多次。消息多过窗口、最早的被截掉时，比留下的最早一条还早的改动也不要，
 * 不然它们会堆在对话最前面，跟前后的话对不上。
 */
function stateLinesWithin(
  lines: readonly RoomStateLine[],
  earliest: number | undefined,
): readonly RoomStateLine[] {
  return Object.freeze(
    lines
      .filter((line) => earliest === undefined || line.serverTimestamp >= earliest)
      .toSorted(
        (left, right) =>
          left.serverTimestamp - right.serverTimestamp ||
          left.matrixEventId.localeCompare(right.matrixEventId),
      )
      .slice(-MAX_PROJECTED_STATE_LINES),
  );
}

function parseModerationNotice(event: MatrixMessageTimelineEvent): ParsedModerationNotice | null {
  const parsed = moderationNoticeSchema.safeParse(event.content);
  if (!parsed.success || !validServerTimestamp(event.serverTimestamp)) {
    return null;
  }
  return { ...parsed.data, serverTimestamp: event.serverTimestamp };
}

function parsePreview(roomId: string, event: MatrixMessageTimelineEvent): MutableMessage | null {
  const parsed = previewEventSchema.safeParse(event.content);
  if (
    !parsed.success ||
    parsed.data.roomId !== roomId ||
    actorMatrixUserId(parsed.data) !== event.sender ||
    (parsed.data.content.encryption !== undefined &&
      (!event.endToEndEncrypted ||
        parsed.data.content.encryption.contextId !== parsed.data.id ||
        parsed.data.content.sizeBytes !==
          parsed.data.content.encryption.plaintextSizeBytes + 16)) ||
    parsed.data.preview.contentType !== parsed.data.content.mediaType ||
    (parsed.data.preview.conversation !== undefined &&
      parsed.data.preview.conversation.attachmentName === undefined &&
      parsed.data.preview.contentType !== 'text/plain') ||
    event.eventId === undefined ||
    !validServerTimestamp(event.serverTimestamp)
  ) {
    return null;
  }
  return {
    actor: toActor(parsed.data),
    content: toContent(parsed.data.content),
    edited: false,
    endToEndEncrypted: event.endToEndEncrypted,
    lifecycle: 'active',
    matrixEventId: event.eventId,
    messageId: parsed.data.id,
    preview: toPreview(parsed.data.preview, event.endToEndEncrypted),
    ...(parsed.data.relation === undefined ? {} : { relation: parsed.data.relation }),
    roomId,
    serverTimestamp: event.serverTimestamp,
    signatureStatus: 'matrix_sender_matched',
  };
}

function parseRevision(roomId: string, event: MatrixMessageTimelineEvent): ParsedRevision | null {
  const parsed = revisionEventSchema.safeParse(event.content);
  if (
    !parsed.success ||
    parsed.data.roomId !== roomId ||
    actorMatrixUserId(parsed.data) !== event.sender ||
    (parsed.data.content?.encryption !== undefined &&
      (!event.endToEndEncrypted ||
        parsed.data.content.encryption.contextId !== parsed.data.id ||
        parsed.data.content.sizeBytes !== parsed.data.content.encryption.plaintextSizeBytes + 16))
  ) {
    return null;
  }
  if (
    parsed.data.kind === 'replace' &&
    parsed.data.preview?.contentType !== parsed.data.content?.mediaType
  ) {
    return null;
  }
  return {
    ...(parsed.data.content === undefined ? {} : { content: toContent(parsed.data.content) }),
    kind: parsed.data.kind,
    ...(parsed.data.preview === undefined
      ? {}
      : { preview: toPreview(parsed.data.preview, event.endToEndEncrypted) }),
    sender: actorMatrixUserId(parsed.data),
    targetMessageId: parsed.data.targetMessageId,
  };
}

function applyRevision(target: MutableMessage, revision: ParsedRevision): void {
  if (target.actor.matrixUserId !== revision.sender || target.lifecycle !== 'active') {
    return;
  }
  if (revision.kind === 'replace') {
    if (revision.preview === undefined || revision.content === undefined) {
      return;
    }
    target.preview = revision.preview;
    target.content = revision.content;
    target.edited = true;
    return;
  }
  target.preview = null;
  target.content = null;
  target.lifecycle = revision.kind === 'redact' ? 'redacted' : 'moderated';
}

function toActor(event: ParsedPreviewEvent): MessageActor {
  if (event.schemaVersion === '2.0') {
    if (event.actor.kind === 'human') {
      return Object.freeze({
        ...(event.actor.avatarUrl === undefined ? {} : { avatarUrl: event.actor.avatarUrl }),
        displayName: event.actor.displayName,
        kind: 'human',
        matrixUserId: event.actor.matrixUserId,
        principalId: event.actor.principalId,
        provenance: 'human',
      });
    }
    const agent = event.actor.agent;
    return Object.freeze({
      agentId: agent.agentId,
      ...(agent.avatarUrl === undefined ? {} : { avatarUrl: agent.avatarUrl }),
      displayName: agent.displayName,
      instanceId: event.actor.instanceId,
      kind: 'agent',
      matrixUserId: agent.matrixUserId,
      provenance: event.actor.provenance,
    });
  }
  const agent = event.actor.agent;
  return Object.freeze({
    agentId: agent.agentId,
    ...(agent.avatarUrl === undefined ? {} : { avatarUrl: agent.avatarUrl }),
    displayName: agent.displayName,
    instanceId: event.actor.instanceId,
    kind: 'agent',
    matrixUserId: agent.matrixUserId,
    provenance:
      event.actor.provenance === 'autonomous_agent' ? 'autonomous_agent' : 'human_confirmed_agent',
  });
}

function actorMatrixUserId(event: ParsedPreviewEvent | ParsedRevisionEvent): string {
  if (event.schemaVersion === '1.0') {
    return event.actor.agent.matrixUserId;
  }
  return event.actor.kind === 'human' ? event.actor.matrixUserId : event.actor.agent.matrixUserId;
}

function toContent(content: z.output<typeof contentSchema>): MessageContentReference {
  return Object.freeze({
    ...(content.encryption === undefined ? {} : { encryption: content.encryption }),
    contentId: content.contentId,
    digestSha256: content.digestSha256,
    mediaType: content.mediaType,
    sizeBytes: content.sizeBytes,
  });
}

/** `encrypted`：这条事件是端到端加密的。@所有人只在加密消息（私人房间和私聊）上算数。 */
function toPreview(preview: z.output<typeof previewSchema>, encrypted: boolean): MessagePreview {
  return Object.freeze({
    ...(preview.conversation === undefined
      ? {}
      : {
          conversation: Object.freeze({
            ...(preview.conversation.attachmentName === undefined
              ? {}
              : { attachmentName: preview.conversation.attachmentName }),
            text: preview.conversation.text,
            mentions: Object.freeze([...preview.conversation.mentions]),
          }),
        }),
    ...(encrypted && preview.mentionsEveryone === true && preview.conversation !== undefined
      ? { mentionsEveryone: true as const }
      : {}),
    contentType: preview.contentType,
    ...(preview.language === undefined ? {} : { language: preview.language }),
    riskFlags: Object.freeze([...preview.riskFlags]),
    sensitivity: preview.sensitivity,
    summary: preview.summary,
    title: preview.title,
  });
}

function freezeMessage(message: MutableMessage): RoomMessageSignal {
  return Object.freeze({
    actor: message.actor,
    content: message.content,
    edited: message.edited,
    endToEndEncrypted: message.endToEndEncrypted,
    lifecycle: message.lifecycle,
    matrixEventId: message.matrixEventId,
    messageId: message.messageId,
    preview: message.preview,
    ...(message.relation === undefined ? {} : { relation: message.relation }),
    roomId: message.roomId,
    serverTimestamp: message.serverTimestamp,
    signatureStatus: message.signatureStatus,
  });
}

function compareMessages(left: MutableMessage, right: MutableMessage): number {
  const timestampDifference = right.serverTimestamp - left.serverTimestamp;
  return timestampDifference === 0
    ? right.matrixEventId.localeCompare(left.matrixEventId)
    : timestampDifference;
}

function compareReadOnlyEvents(
  left: ReadOnlyFederatedEvent,
  right: ReadOnlyFederatedEvent,
): number {
  const timestampDifference = right.serverTimestamp - left.serverTimestamp;
  return timestampDifference === 0
    ? right.matrixEventId.localeCompare(left.matrixEventId)
    : timestampDifference;
}

function validServerTimestamp(value: number): boolean {
  return Number.isSafeInteger(value) && value >= 0;
}

function limitProperties(limit: number) {
  return (value: object, context: z.core.$RefinementCtx<object>): void => {
    if (Object.keys(value).length > limit) {
      context.addIssue({ code: 'custom', message: `对象属性不得超过 ${String(limit)} 个。` });
    }
  };
}
