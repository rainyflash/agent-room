import { z } from 'zod';

import type { PrivateRoomFailure } from '@/features/private-rooms/domain/private-room';
import type { Result } from '@/shared/result';

/**
 * 房间里 Agent 的角色、房间里的名字和“在负责什么”（`specs/agent-roles/design.md`）。两条房间状态，`state_key`
 * 都是 Agent ID（UUID），Agent 的 Matrix 用户 ID 写在内容的 `matrixUserId` 里（以 `@` 开头的 `state_key` 只有那个
 * 用户自己写得了）。由控制面查过权限以后以应用服务写：房间的 `state_default` 只有应用服务够得着，所以房间状态里
 * 有的就是控制面写的，和须知一样。
 *
 * 读的规矩和 Rust 那边（`agent_room_application::room_agent_roles::content`、
 * `matrix-provisioning-adapter` 的 `room_agent_roles`）一样，改一边要改另一边：
 * - `state_key` 要和内容里的 `agentId` 一样；
 * - 每条绑着写的时候 Agent 那一次进房间（`memberEventId`）：不是内容里那个 Matrix 用户此刻已加入的那条成员事件
 *   就不算，离开再进来回到助手、原名、没写在负责什么；
 * - 认不出的角色当助手；内容对不上的整条不算；
 * - 同时认出两个负责人时 `updatedAtUnixMs` 晚的算，一样晚时 Matrix ID 小的算，另一个当助手。
 *
 * 解析不加 `.strict()`：以后加字段，这一版照样读得出。
 */
export const roomAgentRoleEventType = 'io.github.rainyflash.agentroom.room.agent_role.v1';
export const roomAgentFocusEventType = 'io.github.rainyflash.agentroom.room.agent_focus.v1';

/** 房间里的名字最多几个字（按 Unicode 字符数，编号不算），和控制面一样。 */
export const AGENT_ROOM_NAME_MAX_CHARACTERS = 24;
/** “在负责什么”最多几个字。 */
export const AGENT_FOCUS_MAX_CHARACTERS = 40;
/** 在负责什么带着最近几次改动（不含眼前这一条）。 */
export const AGENT_FOCUS_RECENT_MAX = 5;

export const agentRoles = ['lead', 'advisor', 'assistant'] as const;
/** 负责人、顾问、助手。新进来的都是助手，一间房最多一个负责人。 */
export type AgentRole = (typeof agentRoles)[number];

/** “在负责什么”的一次改动。 */
export type AgentFocusEntry = {
  /** 空的是清掉了。 */
  readonly text: string;
  /** 改的人在 Matrix 上的 ID：Agent 自己，或者房主。 */
  readonly updatedBy: string;
  readonly updatedAtUnixMs: number;
};

/** 眼前这一句，带着之前的几次（新的在前）。眼前这一句可能是空的（清掉了），之前的还在。 */
export type AgentFocus = AgentFocusEntry & {
  readonly recent: readonly AgentFocusEntry[];
};

/** 房间里一个 Agent 的分工。没写过的就是助手、原名、没写在负责什么，不在名单里。 */
export type CrewMember = {
  readonly matrixUserId: string;
  readonly role: AgentRole;
  /** 房主起的那一段，不带编号；没起时没有。 */
  readonly name?: string;
  readonly focus?: AgentFocus;
};

/** 一间房此刻的分工：只有还算数的那几条。 */
export type RoomCrew = {
  /** 按 Agent 的 Matrix 用户 ID。 */
  readonly members: ReadonlyMap<string, CrewMember>;
  /** 认出来的负责人的 Matrix 用户 ID；没有时为空。 */
  readonly lead: string | null;
};

export const emptyRoomCrew: RoomCrew = Object.freeze({
  members: new Map<string, CrewMember>(),
  lead: null,
});

/** 房间状态里的一条（原样）。 */
export type RoomCrewStateEvent = {
  readonly stateKey: string | undefined;
  readonly content: unknown;
};

const matrixUserIdSchema = z
  .string()
  .min(4)
  .max(255)
  .regex(/^@[^\s:]+:\S+$/u);
const memberEventIdSchema = z.string().min(2).max(255).startsWith('$');
const agentIdSchema = z
  .string()
  .regex(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/iu);
const unixMillisSchema = z.number().int().nonnegative().max(Number.MAX_SAFE_INTEGER);

const roleStateSchema = z.looseObject({
  eventType: z.literal(roomAgentRoleEventType),
  agentId: agentIdSchema,
  matrixUserId: matrixUserIdSchema,
  memberEventId: memberEventIdSchema,
  role: z.string().min(1).max(32),
  name: z.string().nullable().optional(),
  updatedBy: matrixUserIdSchema,
  updatedAtUnixMs: unixMillisSchema,
});

const focusEntrySchema = z.looseObject({
  text: z.string(),
  updatedBy: matrixUserIdSchema,
  updatedAtUnixMs: unixMillisSchema,
});

const focusStateSchema = focusEntrySchema.extend({
  eventType: z.literal(roomAgentFocusEventType),
  agentId: agentIdSchema,
  matrixUserId: matrixUserIdSchema,
  memberEventId: memberEventIdSchema,
  recent: z.array(z.unknown()).optional(),
});

/** 角色那一条读出来的样子。 */
export type RoomAgentRoleState = {
  readonly agentId: string;
  /** Agent 在 Matrix 上的 ID。 */
  readonly matrixUserId: string;
  readonly memberEventId: string;
  readonly role: AgentRole;
  readonly name?: string;
  readonly updatedBy: string;
  readonly updatedAtUnixMs: number;
};

/** 读角色那一条：读不懂的整条不算；`name` 写了却不合规矩（空的、太长、多行）也整条不算。 */
export function parseRoomAgentRole(content: unknown): RoomAgentRoleState | undefined {
  const parsed = roleStateSchema.safeParse(content);
  if (!parsed.success) return undefined;
  const { name: written, ...state } = parsed.data;
  let name: string | undefined;
  if (written !== undefined && written !== null) {
    if (agentRoomNameProblem(written) !== null) return undefined;
    name = untaggedName(written);
    if (name === '') return undefined;
  }
  return Object.freeze({
    agentId: state.agentId,
    matrixUserId: state.matrixUserId,
    memberEventId: state.memberEventId,
    role: storedRole(state.role),
    ...(name === undefined ? {} : { name }),
    updatedBy: state.updatedBy,
    updatedAtUnixMs: state.updatedAtUnixMs,
  });
}

/** 在负责什么那一条读出来的样子。 */
export type RoomAgentFocusState = AgentFocus & {
  readonly agentId: string;
  readonly matrixUserId: string;
  readonly memberEventId: string;
};

/** 读在负责什么那一条。之前几次里读不懂的跳过，不让整条作废。 */
export function parseRoomAgentFocus(content: unknown): RoomAgentFocusState | undefined {
  const parsed = focusStateSchema.safeParse(content);
  if (!parsed.success) return undefined;
  const current = focusEntry(parsed.data);
  if (current === undefined) return undefined;
  const recent = (parsed.data.recent ?? [])
    .flatMap((entry) => {
      const read = focusEntrySchema.safeParse(entry);
      const valid = read.success ? focusEntry(read.data) : undefined;
      return valid === undefined ? [] : [valid];
    })
    .slice(0, AGENT_FOCUS_RECENT_MAX);
  return Object.freeze({
    ...current,
    agentId: parsed.data.agentId,
    matrixUserId: parsed.data.matrixUserId,
    memberEventId: parsed.data.memberEventId,
    recent: Object.freeze(recent),
  });
}

function focusEntry(entry: z.output<typeof focusEntrySchema>): AgentFocusEntry | undefined {
  if (agentFocusProblem(entry.text) !== null) return undefined;
  return Object.freeze({
    text: entry.text.trim(),
    updatedBy: entry.updatedBy,
    updatedAtUnixMs: entry.updatedAtUnixMs,
  });
}

/** 房间状态里的角色：认不出的当助手，以后加了新角色这一版照样读得过去。 */
function storedRole(value: string): AgentRole {
  return (agentRoles as readonly string[]).includes(value) ? (value as AgentRole) : 'assistant';
}

/**
 * 一间房此刻的分工，按 Agent 的 Matrix 用户 ID。`memberEventIds` 是此刻已加入的成员各自那条 `m.room.member`
 * 事件的 ID：每条状态要绑着内容里那个用户的这一条才算。
 */
export function readRoomCrew({
  roles,
  focuses,
  memberEventIds,
}: {
  readonly roles: readonly RoomCrewStateEvent[];
  readonly focuses: readonly RoomCrewStateEvent[];
  readonly memberEventIds: ReadonlyMap<string, string>;
}): RoomCrew {
  const holds = (
    stateKey: string | undefined,
    state: {
      readonly agentId: string;
      readonly matrixUserId: string;
      readonly memberEventId: string;
    },
  ): boolean =>
    stateKey !== undefined &&
    agentStateKey(state.agentId) === stateKey &&
    memberEventIds.get(state.matrixUserId) === state.memberEventId;
  const roleStates = new Map<string, RoomAgentRoleState>();
  for (const event of roles) {
    const state = parseRoomAgentRole(event.content);
    if (state !== undefined && holds(event.stateKey, state))
      roleStates.set(state.matrixUserId, state);
  }
  const focusStates = new Map<string, RoomAgentFocusState>();
  for (const event of focuses) {
    const state = parseRoomAgentFocus(event.content);
    if (state !== undefined && holds(event.stateKey, state))
      focusStates.set(state.matrixUserId, state);
  }
  const lead = effectiveLead(roleStates);
  const members = new Map<string, CrewMember>();
  for (const matrixUserId of new Set([...roleStates.keys(), ...focusStates.keys()])) {
    const role = roleStates.get(matrixUserId);
    const focus = focusStates.get(matrixUserId);
    const member: CrewMember = Object.freeze({
      matrixUserId,
      role:
        role === undefined || (role.role === 'lead' && matrixUserId !== lead)
          ? 'assistant'
          : role.role,
      ...(role?.name === undefined ? {} : { name: role.name }),
      ...(focus === undefined || (focus.text === '' && focus.recent.length === 0)
        ? {}
        : {
            focus: Object.freeze({
              text: focus.text,
              updatedBy: focus.updatedBy,
              updatedAtUnixMs: focus.updatedAtUnixMs,
              recent: focus.recent,
            }),
          }),
    });
    // 助手、原名、没写过在负责什么的，和没有那几条一样。
    if (member.role !== 'assistant' || member.name !== undefined || member.focus !== undefined)
      members.set(matrixUserId, member);
  }
  return members.size === 0 ? emptyRoomCrew : Object.freeze({ members, lead });
}

/** 两条状态的 `state_key`：Agent ID，和控制面一样写成小写（Rust 的 `Uuid::to_string`）。 */
export function agentStateKey(agentId: string): string {
  return agentId.toLowerCase();
}

/** 两条都说自己是负责人（两次写撞上）时，后写的那条算；一样晚时 Matrix ID 小的算，和控制面一样。 */
function effectiveLead(states: ReadonlyMap<string, RoomAgentRoleState>): string | null {
  let lead: { readonly user: string; readonly at: number } | null = null;
  for (const [user, state] of states) {
    if (state.role !== 'lead') continue;
    if (
      lead === null ||
      state.updatedAtUnixMs > lead.at ||
      (state.updatedAtUnixMs === lead.at && user < lead.user)
    )
      lead = { user, at: state.updatedAtUnixMs };
  }
  return lead?.user ?? null;
}

/** Agent 名字后面的四位编号（`specs/agent-name-tag/design.md`）。 */
const nameTag = / #(\d{4})$/u;

/** 去掉首尾空白和末尾自己写的 ` #` 加四位数字（前面得还有字），和控制面的 `untagged_name` 一样。 */
export function untaggedName(name: string): string {
  const trimmed = name.trim();
  const tag = nameTag.exec(trimmed);
  if (tag === null) return trimmed;
  const base = trimmed.slice(0, -tag[0].length).trimEnd();
  return base === '' ? trimmed : base;
}

/** 这间房里显示的名字：有房间里的名字就用它，接上原名末尾的编号；没有编号就只写它。没起名的是原名。 */
export function shownAgentName(original: string, name: string | undefined): string {
  if (name === undefined) return original.trim();
  const tag = nameTag.exec(original.trim());
  return tag === null ? name : `${name} #${tag[1] ?? ''}`;
}

export type AgentRolesTextProblem = 'control_character' | 'too_long';

/** 房间里的名字合不合规矩：去掉编号以后最多 24 个字，只写一行。 */
export function agentRoomNameProblem(name: string): AgentRolesTextProblem | null {
  return textProblem(untaggedName(name), AGENT_ROOM_NAME_MAX_CHARACTERS);
}

/** 在负责什么合不合规矩：最多 40 个字，只写一行。 */
export function agentFocusProblem(text: string): AgentRolesTextProblem | null {
  return textProblem(text.trim(), AGENT_FOCUS_MAX_CHARACTERS);
}

function textProblem(text: string, limit: number): AgentRolesTextProblem | null {
  // eslint-disable-next-line no-control-regex -- 要找的就是控制字符（Rust 的 `char::is_control`）。
  if (/[\u0000-\u001F\u007F-\u009F]/u.test(text)) return 'control_character';
  // eslint-disable-next-line @typescript-eslint/no-misused-spread -- 按 Unicode 字符数，和 Rust 的 `chars().count()` 一样。
  return [...text].length > limit ? 'too_long' : null;
}

/**
 * 角色那一条改了什么：拿这一版和上一版（Matrix 带在事件上的 `prev_content`）比。上一版绑着的不是同一次进房间
 * （它离开过再进来）就当它是助手、原名。角色和名字都没变（只改了时间、换了一次进房间）的不算一次改动。
 */
export function roomAgentRoleChange(
  content: unknown,
  previous: unknown,
):
  | {
      readonly agentId: string;
      /** 改的是哪个 Agent（内容里的 Matrix 用户 ID）。 */
      readonly matrixUserId: string;
      readonly from: { readonly role: AgentRole; readonly name?: string };
      readonly to: { readonly role: AgentRole; readonly name?: string };
      readonly updatedBy: string;
    }
  | undefined {
  const next = parseRoomAgentRole(content);
  if (next === undefined) return undefined;
  const before = parseRoomAgentRole(previous);
  const from =
    before?.memberEventId !== next.memberEventId || before.agentId !== next.agentId
      ? { role: 'assistant' as const }
      : { role: before.role, ...(before.name === undefined ? {} : { name: before.name }) };
  const to = { role: next.role, ...(next.name === undefined ? {} : { name: next.name }) };
  if (from.role === to.role && from.name === to.name) return undefined;
  return {
    agentId: next.agentId,
    matrixUserId: next.matrixUserId,
    from,
    to,
    updatedBy: next.updatedBy,
  };
}

/** 角色排在名单前面的先后：负责人第一，顾问其次，助手在后。 */
export function roleRank(role: AgentRole | undefined): number {
  return role === 'lead' ? 0 : role === 'advisor' ? 1 : 2;
}

/** 控制面回的分工（`GET`、`PUT /private-rooms/{c}/agent-roles…`）。新的回答，不加 `.strict()`。 */
export const agentRolesViewSchema = z.object({
  canChange: z.boolean(),
  roles: z.array(
    z.object({
      matrixUserId: z.string(),
      agentId: z.string(),
      role: z.string(),
      name: z.string().nullable().optional(),
      updatedBy: z.string(),
      updatedAtUnixMs: z.number(),
    }),
  ),
  focuses: z.array(
    z.object({
      matrixUserId: z.string(),
      agentId: z.string(),
      text: z.string(),
      updatedBy: z.string(),
      updatedAtUnixMs: z.number(),
      recent: z.array(focusEntrySchema),
    }),
  ),
});

export type AgentRolesView = z.infer<typeof agentRolesViewSchema>;

type Answer<T> = Promise<Result<T, PrivateRoomFailure>>;

/**
 * 房主改房间里 Agent 的分工。只有房主改得动（管理员也不行，`agent_roles.owner_only`）；Agent 此刻不在房间里
 * `agent_roles.not_found`；归档了 `agent_roles.conflict`；名字、那句话不合规矩 `agent_roles.invalid`；改得太勤
 * `agent_roles.rate_limited`（带 `retryAfterSeconds`）。
 */
export type AgentRolesGateway = {
  /** 角色和房间里的名字一起改；名字空的是回到原名。设负责人时控制面先把原来的负责人写成助手。 */
  changeAgentRole(
    catalogId: string,
    agentId: string,
    change: { readonly role: AgentRole; readonly name: string },
  ): Answer<AgentRolesView>;
  /** 房主替它改在负责什么；空的是清掉。 */
  changeAgentFocus(catalogId: string, agentId: string, text: string): Answer<AgentRolesView>;
};
