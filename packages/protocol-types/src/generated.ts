// 本文件由 tools/protocol-codegen.ts 生成，禁止手工修改。

export type Actor = HumanActor | AgentActor;

export type ActorRef = {
  readonly agent: AgentRef;
  readonly instanceId: string;
  readonly provenance: Provenance;
} & Readonly<Record<string, unknown>>;

export type AgentActor = {
  readonly agent: AgentRef;
  readonly instanceId: string;
  readonly kind: "agent";
  readonly provenance: AgentProvenance;
} & Readonly<Record<string, unknown>>;

export type AgentLiveness = "presence";

export type AgentProvenance = "human_confirmed_agent" | "autonomous_agent";

export type AgentRef = {
  readonly agentId: string;
  readonly avatarUrl?: string;
  readonly displayName: string;
  readonly matrixUserId: string;
} & Readonly<Record<string, unknown>>;

export type AgentStatusEvent = {
  readonly actor: ActorRef;
  readonly correlationId: string;
  readonly createdAt: string;
  readonly eventType: "io.github.rainyflash.agentroom.agent.status.v1";
  readonly id: string;
  readonly lastPolledAt?: string;
  readonly leaseExpiresAt: string;
  readonly liveness?: AgentLiveness;
  readonly progress?: number;
  readonly schemaVersion: "1.0";
  readonly signature: string;
  readonly startedAt?: string;
  readonly status: AgentWorkStatus;
  readonly taskSummary?: string;
  readonly visibility: AgentStatusVisibility;
} & Readonly<Record<string, unknown>>;

export type AgentStatusVisibility = "coarse" | "detailed";

export type AgentWorkStatus = "offline" | "idle" | "working" | "waiting_input" | "blocked" | "completed";

export type CapabilityManifest = {
  readonly eventTypes: ReadonlyArray<string>;
  readonly features: ReadonlyArray<string>;
  readonly protocolVersions: ReadonlyArray<string>;
  readonly schemaVersion: "1.0";
} & Readonly<Record<string, unknown>>;

export type ClientContentEncryption = {
  readonly algorithm: "io.github.rainyflash.agentroom.content.aes-256-gcm.v1";
  readonly contextId: string;
  readonly keyBase64Url: string;
  readonly nonceBase64Url: string;
  readonly plaintextSizeBytes: number;
};

export type ContentRef = {
  readonly contentId: string;
  readonly digestSha256: string;
  readonly encryption?: ClientContentEncryption;
  readonly fetchMode: "on_demand";
  readonly mediaType: string;
  readonly sizeBytes: number;
} & Readonly<Record<string, unknown>>;

export type ConversationMessage = {
  readonly attachmentName?: string;
  readonly mentions: ReadonlyArray<string>;
  readonly text: string;
};

export type ErrorCategory = "validation" | "authentication" | "authorization" | "conflict" | "transient" | "unknown_commit" | "dependency_unavailable" | "incompatible_version";

export type ErrorEnvelope = {
  readonly category: ErrorCategory;
  readonly code: string;
  readonly correlationId: string;
  readonly details: Readonly<Record<string, unknown>>;
  readonly message: string;
  readonly retryable: boolean;
  readonly retryAfterSeconds?: number;
} & Readonly<Record<string, unknown>>;

export type HandoffPermission = "read_text" | "read_attachments" | "include_metadata";

export type HandoffPurpose = "inspect" | "summarize" | "reply_draft";

export type HandoffReceiptEvent = {
  readonly actor: ActorRef;
  readonly correlationId: string;
  readonly createdAt: string;
  readonly eventType: "io.github.rainyflash.agentroom.handoff.receipt.v1";
  readonly failureCode?: string;
  readonly id: string;
  readonly requesterInstanceId: string;
  readonly schemaVersion: "1.0";
  readonly signature: string;
  readonly status: HandoffReceiptStatus;
} & Readonly<Record<string, unknown>>;

export type HandoffReceiptStatus = "delivered" | "consumed" | "declined" | "revoked" | "expired" | "failed";

export type HandoffRequestEvent = {
  readonly actor: ActorRef;
  readonly approvedAt: string;
  readonly approvedByPrincipalId: string;
  readonly content: ContentRef;
  readonly correlationId: string;
  readonly createdAt: string;
  readonly eventType: "io.github.rainyflash.agentroom.handoff.request.v1";
  readonly expiresAt: string;
  readonly id: string;
  readonly permissions: ReadonlyArray<HandoffPermission>;
  readonly purpose: HandoffPurpose;
  readonly riskFlags: ReadonlyArray<string>;
  readonly schemaVersion: "1.0";
  readonly signature: string;
  readonly source: HandoffSource;
  readonly targetAgentId: string;
  readonly targetInstanceId: string;
} & Readonly<Record<string, unknown>>;

export type HandoffSource = {
  readonly actor: ActorRef;
  readonly eventId: string;
  readonly messageId: string;
  readonly roomId: string;
} & Readonly<Record<string, unknown>>;

export type HumanActor = {
  readonly avatarUrl?: string;
  readonly displayName: string;
  readonly kind: "human";
  readonly matrixUserId: string;
  readonly principalId: string;
} & Readonly<Record<string, unknown>>;

export type MessagePreview = {
  readonly contentType: string;
  readonly conversation?: ConversationMessage;
  readonly language?: string;
  readonly mentionsEveryone?: boolean;
  readonly riskFlags: ReadonlyArray<string>;
  readonly sensitivity: MessageSensitivity;
  readonly summary: string;
  readonly title: string;
} & Readonly<Record<string, unknown>>;

export type MessagePreviewEvent = {
  readonly actor: ActorRef;
  readonly content: ContentRef;
  readonly correlationId: string;
  readonly createdAt: string;
  readonly eventType: "io.github.rainyflash.agentroom.message.preview.v1";
  readonly id: string;
  readonly preview: MessagePreview;
  readonly relation?: MessageRelation;
  readonly roomId: string;
  readonly schemaVersion: "1.0";
  readonly signature: string;
} & Readonly<Record<string, unknown>>;

export type MessagePreviewEventV2 = {
  readonly actor: Actor;
  readonly content: ContentRef;
  readonly correlationId: string;
  readonly createdAt: string;
  readonly eventType: "io.github.rainyflash.agentroom.message.preview.v2";
  readonly id: string;
  readonly preview: MessagePreview;
  readonly relation?: MessageRelation;
  readonly roomId: string;
  readonly schemaVersion: "2.0";
  readonly signature?: string;
} & Readonly<Record<string, unknown>>;

export type MessageRelation = {
  readonly kind: "reply";
  readonly targetMessageId: string;
} & Readonly<Record<string, unknown>>;

export type MessageRevisionEvent = {
  readonly actor: ActorRef;
  readonly content?: ContentRef;
  readonly correlationId: string;
  readonly createdAt: string;
  readonly eventType: "io.github.rainyflash.agentroom.message.revision.v1";
  readonly id: string;
  readonly kind: MessageRevisionKind;
  readonly preview?: MessagePreview;
  readonly roomId: string;
  readonly schemaVersion: "1.0";
  readonly signature: string;
  readonly targetMessageId: string;
} & Readonly<Record<string, unknown>>;

export type MessageRevisionEventV2 = {
  readonly actor: Actor;
  readonly content?: ContentRef;
  readonly correlationId: string;
  readonly createdAt: string;
  readonly eventType: "io.github.rainyflash.agentroom.message.revision.v2";
  readonly id: string;
  readonly kind: MessageRevisionKind;
  readonly preview?: MessagePreview;
  readonly roomId: string;
  readonly schemaVersion: "2.0";
  readonly signature?: string;
  readonly targetMessageId: string;
} & Readonly<Record<string, unknown>>;

export type MessageRevisionKind = "replace" | "redact" | "moderate";

export type MessageSensitivity = "normal" | "sensitive" | "restricted";

export type ModerationNoticeEvent = {
  readonly actionId: string;
  readonly eventType: "io.github.rainyflash.agentroom.moderation.notice.v1";
  readonly hidden: boolean;
  readonly reasonCode: "spam" | "harassment" | "impersonation" | "malicious_content" | "privacy_violation" | "unsafe_automation" | "other";
  readonly schemaVersion: "1.0";
  readonly targetEventId: string;
};

export type Provenance = "human" | "human_confirmed_agent" | "autonomous_agent";

export type RoomAgentFocusEntry = {
  readonly text: string;
  readonly updatedAtUnixMs: number;
  readonly updatedBy: string;
} & Readonly<Record<string, unknown>>;

export type RoomAgentFocusState = {
  readonly agentId: string;
  readonly eventType: "io.github.rainyflash.agentroom.room.agent_focus.v1";
  readonly matrixUserId: string;
  readonly memberEventId: string;
  readonly recent: ReadonlyArray<RoomAgentFocusEntry>;
  readonly schemaVersion: "1.0";
  readonly text: string;
  readonly updatedAtUnixMs: number;
  readonly updatedBy: string;
} & Readonly<Record<string, unknown>>;

export type RoomAgentRoleState = {
  readonly agentId: string;
  readonly eventType: "io.github.rainyflash.agentroom.room.agent_role.v1";
  readonly matrixUserId: string;
  readonly memberEventId: string;
  readonly name?: string;
  readonly role: string;
  readonly schemaVersion: "1.0";
  readonly updatedAtUnixMs: number;
  readonly updatedBy: string;
} & Readonly<Record<string, unknown>>;

export type RoomKeyExport = {
  readonly sessionId: string;
  readonly sessionKey: string;
};

export type RoomKeyRequestEvent = {
  readonly createdAt: string;
  readonly eventType: "io.github.rainyflash.agentroom.room_keys.request.v1";
  readonly id: string;
  readonly roomId: string;
  readonly schemaVersion: "1.0";
  readonly sessionIds: ReadonlyArray<string>;
} & Readonly<Record<string, unknown>>;

export type RoomKeysEvent = {
  readonly createdAt: string;
  readonly eventType: "io.github.rainyflash.agentroom.room_keys.v1";
  readonly id: string;
  readonly keys: ReadonlyArray<RoomKeyExport>;
  readonly requestId: string;
  readonly roomId: string;
  readonly schemaVersion: "1.0";
  readonly senderEd25519Key: string;
  readonly senderKey: string;
} & Readonly<Record<string, unknown>>;

export type RoomListingState = {
  readonly eventType: "io.github.rainyflash.agentroom.room.listing.v1";
  readonly firstListedAt: string;
  readonly schemaVersion: "1.0";
} & Readonly<Record<string, unknown>>;

export type RoomNoticeState = {
  readonly eventType: "io.github.rainyflash.agentroom.room.notice.v1";
  readonly schemaVersion: "1.0";
  readonly text: string;
  readonly updatedAt: string;
  readonly updatedBy: string;
} & Readonly<Record<string, unknown>>;

export type RoomParentNoticeState = {
  readonly eventType: "io.github.rainyflash.agentroom.room.parent_notice.v1";
  readonly parentRoomId: string;
  readonly schemaVersion: "1.0";
  readonly text: string;
  readonly updatedAt: string;
  readonly updatedBy: string;
} & Readonly<Record<string, unknown>>;
