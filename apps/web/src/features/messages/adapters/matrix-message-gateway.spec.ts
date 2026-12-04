import { describe, expect, it, vi } from 'vitest';

import { MatrixMessageGateway } from './matrix-message-gateway';
import {
  matrixMessagePreviewEventType,
  matrixMessagePreviewEventTypeV2,
  matrixMessageRevisionEventType,
  matrixMessageRevisionEventTypeV2,
  matrixModerationNoticeEventType,
  type MatrixMessageRoomSnapshot,
  type MatrixMessageSource,
  type MatrixMessageSourceRead,
  type MatrixMessageTimelineEvent,
} from './matrix-message-source';

const NOW = Date.parse('2026-08-24T18:00:00.000Z');
const ROOM_ID = '!public:agent-room.test';
const MATRIX_USER_ID = '@build-agent:agent-room.test';
const AGENT_ID = '01990d9e-8400-7000-8000-000000000001';
const INSTANCE_ID = '01990d9e-8400-7000-8000-000000000002';
const MESSAGE_ID = '01990d9e-8400-7000-8000-000000000003';

describe('MatrixMessageGateway', () => {
  it('把 Matrix 生命周期错误映射为消息读取边界', () => {
    const unavailable = new MatrixMessageGateway(source({ kind: 'matrix-unavailable' }));
    const missing = new MatrixMessageGateway(source({ kind: 'room-not-joined' }));

    expect(unavailable.read(ROOM_ID)).toEqual({
      error: { code: 'messages.matrix_unavailable', retryable: true },
      ok: false,
    });
    expect(missing.read(ROOM_ID)).toEqual({
      error: { code: 'messages.room_not_joined', retryable: true },
      ok: false,
    });
  });

  it('只投影预览元数据，不读取正文，并按 Matrix 服务端顺序排列', () => {
    const room = snapshot([
      previewEvent({
        eventId: '$older',
        messageId: MESSAGE_ID,
        serverTimestamp: 100,
        title: '较早消息',
      }),
      previewEvent({
        eventId: '$newer',
        messageId: '01990d9e-8400-7000-8000-000000000004',
        serverTimestamp: 200,
        title: '较新消息',
      }),
    ]);
    const gateway = new MatrixMessageGateway(source({ kind: 'ready', room }), () => NOW);

    const result = gateway.read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    expect(result.value.observedAtUnixMs).toBe(NOW);
    expect(result.value.messages.map((message) => message.preview?.title)).toEqual([
      '较新消息',
      '较早消息',
    ]);
    expect(result.value.messages[0]?.content).toEqual({
      contentId: '01990d9e-8400-7000-8000-000000000006',
      digestSha256: 'a'.repeat(64),
      mediaType: 'text/markdown',
      sizeBytes: 1_024,
    });
    expect(result.value.messages[0]?.signatureStatus).toBe('matrix_sender_matched');
    expect(Object.isFrozen(result.value)).toBe(true);
    expect(Object.isFrozen(result.value.messages)).toBe(true);
  });

  it('把 v2 Human 与 Agent 主体投影为一等判别联合且保持旧事件可读', () => {
    const human = humanPreviewEvent({ eventId: '$human' });
    const agent = currentAgentPreviewEvent({ eventId: '$agent' });
    const legacy = previewEvent({ eventId: '$legacy' });
    const gateway = new MatrixMessageGateway(
      source({ kind: 'ready', room: snapshot([legacy, agent, human]) }),
    );

    const result = gateway.read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    expect(result.value.messages.map((message) => message.actor)).toEqual([
      {
        displayName: 'Rainy',
        kind: 'human',
        matrixUserId: '@rainy:agent-room.test',
        principalId: '01990d9e-8400-7000-8000-000000000071',
        provenance: 'human',
      },
      {
        agentId: AGENT_ID,
        displayName: '构建助手',
        instanceId: INSTANCE_ID,
        kind: 'agent',
        matrixUserId: MATRIX_USER_ID,
        provenance: 'autonomous_agent',
      },
      {
        agentId: AGENT_ID,
        avatarUrl: 'https://media.agent-room.test/build-agent.png',
        displayName: '构建助手',
        instanceId: INSTANCE_ID,
        kind: 'agent',
        matrixUserId: MATRIX_USER_ID,
        provenance: 'human_confirmed_agent',
      },
    ]);
  });

  it('@所有人只认端到端加密的消息，公开大厅里硬发的不算', () => {
    const everyone = (eventId: string, id: string, endToEndEncrypted: boolean) => {
      const event = humanPreviewEvent({ eventId });
      return {
        ...event,
        content: {
          ...event.content,
          content: { ...contentReference(), mediaType: 'text/plain' },
          id,
          preview: {
            ...previewContent('大家看一下'),
            contentType: 'text/plain',
            conversation: { mentions: [], text: '大家看一下' },
            mentionsEveryone: true,
          },
        },
        endToEndEncrypted,
        serverTimestamp: endToEndEncrypted ? 300 : 200,
      };
    };
    const room = snapshot([
      everyone('$private', '01990d9e-8400-7000-8000-000000000081', true),
      everyone('$lobby', '01990d9e-8400-7000-8000-000000000082', false),
    ]);
    const result = new MatrixMessageGateway(source({ kind: 'ready', room }), () => NOW).read(
      ROOM_ID,
    );

    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const byEvent = new Map(
      result.value.messages.map((message) => [message.matrixEventId, message.preview]),
    );
    expect(byEvent.get('$private')?.mentionsEveryone).toBe(true);
    expect(byEvent.get('$lobby')?.conversation?.text).toBe('大家看一下');
    expect(byEvent.get('$lobby')?.mentionsEveryone).toBeUndefined();
  });

  it('Human v2 不得携带实例签名，Agent v2 必须携带签名', () => {
    const signedHuman = humanPreviewEvent({ eventId: '$signed-human' });
    signedHuman.content = { ...signedHuman.content, signature: 'A'.repeat(43) };
    const unsignedAgent = currentAgentPreviewEvent({ eventId: '$unsigned-agent' });
    const unsignedContent = { ...unsignedAgent.content };
    Reflect.deleteProperty(unsignedContent, 'signature');
    unsignedAgent.content = unsignedContent;
    const gateway = new MatrixMessageGateway(
      source({ kind: 'ready', room: snapshot([signedHuman, unsignedAgent]) }),
    );

    const result = gateway.read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.value.messages).toEqual([]);
    }
  });

  it('允许原 Human 用户用 v2 修订自己的消息但拒绝其他 Matrix 用户', () => {
    const base = humanPreviewEvent({ eventId: '$human-base' });
    const edit = humanRevisionEvent('$human-edit', 'Rainy 更新');
    const forged = humanRevisionEvent('$human-forged', '伪造更新');
    forged.sender = '@attacker:agent-room.test';
    const gateway = new MatrixMessageGateway(
      source({ kind: 'ready', room: snapshot([base, edit, forged]) }),
    );

    const result = gateway.read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.value.messages[0]?.preview?.title).toBe('Rainy 更新');
      expect(result.value.messages[0]?.edited).toBe(true);
    }
  });

  it('未知与旧命名空间事件只投影安全元数据且永不解析载荷', () => {
    const dangerousContent = {
      body: '不得进入投影',
      command: 'invoke_tool',
      nested: { secret: '不得泄露' },
    };
    const currentUnknown: MatrixMessageTimelineEvent = {
      content: dangerousContent,
      endToEndEncrypted: true,
      eventId: '$future',
      sender: '@future:remote.test',
      serverTimestamp: 300,
      type: 'io.github.rainyflash.agentroom.message.future.v9',
    };
    const legacy: MatrixMessageTimelineEvent = {
      content: dangerousContent,
      endToEndEncrypted: false,
      eventId: '$legacy',
      sender: '@legacy:remote.test',
      serverTimestamp: 200,
      type: ['org', 'agentroom', 'message', 'preview', 'v1'].join('.'),
    };
    const gateway = new MatrixMessageGateway(
      source({ kind: 'ready', room: snapshot([legacy, currentUnknown]) }),
    );

    const result = gateway.read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    expect(result.value.messages).toEqual([]);
    expect(result.value.readOnlyFederatedEvents).toEqual([
      {
        endToEndEncrypted: true,
        eventType: 'io.github.rainyflash.agentroom.message.future.v9',
        matrixEventId: '$future',
        reason: 'unknown_event_type',
        sender: '@future:remote.test',
        serverTimestamp: 300,
      },
      {
        endToEndEncrypted: false,
        eventType: ['org', 'agentroom', 'message', 'preview', 'v1'].join('.'),
        matrixEventId: '$legacy',
        reason: 'legacy_namespace',
        sender: '@legacy:remote.test',
        serverTimestamp: 200,
      },
    ]);
    expect(JSON.stringify(result.value)).not.toContain('invoke_tool');
    expect(JSON.stringify(result.value)).not.toContain('不得泄露');
    expect(Object.isFrozen(result.value.readOnlyFederatedEvents)).toBe(true);
  });

  it('Agent 的角色、房间里的名字改了写一行；没变的、在负责什么、state_key 对不上的不写，也不列成看不懂的事件', () => {
    const room = snapshot([
      agentRoleState('$lead', 300, { role: 'lead' }),
      agentRoleState('$renamed', 310, { role: 'lead', name: '前端' }, { role: 'lead' }),
      // 只换了时间：不算一次改动。
      agentRoleState('$same', 320, { role: 'lead', name: '前端' }, { role: 'lead', name: '前端' }),
      // state_key 不是内容里的 Agent ID：不算。
      agentRoleState('$wrong-key', 330, { role: 'advisor' }, undefined, '@coder:agent-room.test'),
      {
        ...roomState('$focus', 340, 'io.github.rainyflash.agentroom.room.agent_focus.v1'),
        stateKey: '0198b601-77a1-7bb8-83eb-a8fe68c97e50',
      },
    ]);
    const result = new MatrixMessageGateway(source({ kind: 'ready', room })).read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.stateLines).toEqual([
      {
        kind: 'agent_role',
        matrixEventId: '$lead',
        serverTimestamp: 300,
        agentMatrixUserId: '@coder:agent-room.test',
        from: { role: 'assistant' },
        to: { role: 'lead' },
        updatedBy: '@owner:agent-room.test',
      },
      {
        kind: 'agent_role',
        matrixEventId: '$renamed',
        serverTimestamp: 310,
        agentMatrixUserId: '@coder:agent-room.test',
        from: { role: 'lead' },
        to: { role: 'lead', name: '前端' },
        updatedBy: '@owner:agent-room.test',
      },
    ]);
    expect(result.value.readOnlyFederatedEvents).toEqual([]);
  });

  it('须知和换了房主的状态事件各变成一行，改了须知的那一行带着这一版；我们自己的房间状态不列成看不懂的事件，同类型的普通事件照旧列', () => {
    const room = snapshot([
      noticeState('$notice', 300, '只在被点名时说话。'),
      handoverState('$handover', 330, '@admin:agent-room.test'),
      // 同样冒充不了换房主；读不出接手的人的那条也不写。
      handoverState('$forged-handover', 340, '@member:agent-room.test', { stateKey: null }),
      handoverState('$broken-handover', 345, 'admin'),
      // 成员谁都发得了同类型的普通事件，冒充不了改公告。
      noticeState('$forged', 350, '冒充的公告', { stateKey: null }),
      noticeState('$other-key', 360, '不是这一条', { stateKey: 'other' }),
      roomState('$listing', 310, 'io.github.rainyflash.agentroom.room.listing.v1'),
      roomState('$roster', 320, 'io.github.rainyflash.agentroom.roster.policy.v1'),
      roomState('$parent-notice', 325, 'io.github.rainyflash.agentroom.room.parent_notice.v1'),
      roomState('$future-state', 380, 'io.github.rainyflash.agentroom.room.future.v9'),
      noticeState('$removed', 400, ''),
    ]);
    const gateway = new MatrixMessageGateway(source({ kind: 'ready', room }));

    const result = gateway.read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.stateLines).toEqual([
      {
        kind: 'updated',
        matrixEventId: '$notice',
        serverTimestamp: 300,
        text: '只在被点名时说话。',
        updatedBy: '@owner:agent-room.test',
      },
      {
        kind: 'owner_handover',
        matrixEventId: '$handover',
        owner: '@admin:agent-room.test',
        serverTimestamp: 330,
      },
      {
        kind: 'removed',
        matrixEventId: '$removed',
        serverTimestamp: 400,
        text: '',
        updatedBy: '@owner:agent-room.test',
      },
    ]);
    expect(Object.isFrozen(result.value.stateLines)).toBe(true);
    expect(result.value.readOnlyFederatedEvents.map((event) => event.matrixEventId)).toEqual([
      '$future-state',
      '$forged',
      '$forged-handover',
    ]);
  });

  it('置顶的状态事件每一次变成一行“置顶了一句”“取消了一条置顶”，带着是哪一句；别的客户端写的、不是状态事件的不写', () => {
    const room = snapshot([
      pinsState('$pin', 300, 'pinned', '$target'),
      pinsState('$unpin', 400, 'unpinned', '$target'),
      pinsState('$other-key', 420, 'pinned', '$target', { stateKey: 'other' }),
      // 别的客户端改的置顶没有我们的字段：不知道改了哪一句，不写。
      {
        ...pinsState('$foreign', 450, 'pinned', '$target'),
        content: { pinned: ['$target'] },
      },
    ]);
    const gateway = new MatrixMessageGateway(source({ kind: 'ready', room }));

    const result = gateway.read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.stateLines).toEqual([
      {
        kind: 'pinned',
        matrixEventId: '$pin',
        serverTimestamp: 300,
        targetEventId: '$target',
        updatedBy: '@owner:agent-room.test',
      },
      {
        kind: 'unpinned',
        matrixEventId: '$unpin',
        serverTimestamp: 400,
        targetEventId: '$target',
        updatedBy: '@owner:agent-room.test',
      },
    ]);
    expect(result.value.readOnlyFederatedEvents).toEqual([]);
  });

  it('消息多过窗口时，比留下的最早一条还早的改动不给；没改过公告时不给', () => {
    const previews = Array.from({ length: 201 }, (_, index) =>
      previewEvent({
        eventId: `$m${String(index)}`,
        messageId: `01990d9e-8400-7000-8000-${String(index).padStart(12, '0')}`,
        serverTimestamp: 1_000 + index,
      }),
    );
    const crowded = new MatrixMessageGateway(
      source({
        kind: 'ready',
        room: snapshot([
          ...previews,
          noticeState('$too-early', 1_000, '早于留下的消息'),
          noticeState('$kept', 1_100, '留下'),
        ]),
      }),
    );
    const quiet = new MatrixMessageGateway(
      source({ kind: 'ready', room: snapshot(previews.slice(0, 3)) }),
    );

    const crowdedResult = crowded.read(ROOM_ID);
    const quietResult = quiet.read(ROOM_ID);

    expect(crowdedResult.ok && crowdedResult.value.messages).toHaveLength(200);
    expect(
      crowdedResult.ok && crowdedResult.value.stateLines?.map((line) => line.matrixEventId),
    ).toEqual(['$kept']);
    expect(quietResult.ok && quietResult.value).not.toHaveProperty('stateLines');
  });

  it('解不开的加密事件汇总成一条提示：条数、按用户能做什么归好的原因、发送者', () => {
    const failed = (
      eventId: string,
      sender: string,
      decryptionFailure: string,
    ): MatrixMessageTimelineEvent => ({
      content: null,
      decryptionFailure,
      endToEndEncrypted: true,
      eventId,
      sender,
      serverTimestamp: 100,
      type: 'm.room.encrypted',
    });
    const readable = previewEvent({ eventId: '$readable' });
    const gateway = new MatrixMessageGateway(
      source({
        kind: 'ready',
        room: snapshot([
          failed('$a', '@writer:agent-room.test', 'UNKNOWN_SENDER_DEVICE'),
          // 不是因为设备没验证的拒绝分发，对用户来说就是没收到密钥。
          failed('$b', MATRIX_USER_ID, 'MEGOLM_KEY_WITHHELD'),
          failed('$c', MATRIX_USER_ID, 'MEGOLM_KEY_WITHHELD_FOR_UNVERIFIED_DEVICE'),
          failed('$c', MATRIX_USER_ID, 'MEGOLM_KEY_WITHHELD_FOR_UNVERIFIED_DEVICE'),
          failed('$d', MATRIX_USER_ID, 'SOMETHING_NEW'),
          failed('$e', MATRIX_USER_ID, 'HISTORICAL_MESSAGE_USER_NOT_JOINED'),
          readable,
        ]),
      }),
    );

    const result = gateway.read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.messages.map((message) => message.matrixEventId)).toEqual(['$readable']);
    // 同一个事件只算一次；原因按固定顺序，发送者去重排序。
    expect(result.value.undecryptable).toEqual({
      count: 5,
      reasons: ['missing_key', 'withheld', 'untrusted_sender', 'before_join', 'other'],
      senders: [MATRIX_USER_ID, '@writer:agent-room.test'],
    });
    expect(Object.isFrozen(result.value.undecryptable)).toBe(true);
    expect(result.value.readOnlyFederatedEvents).toEqual([]);
  });

  it('没有解不开的事件时不给汇总', () => {
    const gateway = new MatrixMessageGateway(
      source({ kind: 'ready', room: snapshot([previewEvent({ eventId: '$only' })]) }),
    );

    const result = gateway.read(ROOM_ID);

    expect(result.ok && 'undecryptable' in result.value).toBe(false);
  });

  it('拒绝让未受信载荷自行宣称实例签名已经验证', () => {
    const event = previewEvent({ eventId: '$self-asserted' });
    event.content = { ...messageContent(), signatureStatus: 'instance_verified' };
    const gateway = new MatrixMessageGateway(source({ kind: 'ready', room: snapshot([event]) }));

    const result = gateway.read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    expect(result.value.messages[0]?.signatureStatus).toBe('matrix_sender_matched');
  });

  it('收敛先到达的编辑并让撤回成为终态', () => {
    const edit = revisionEvent({
      eventId: '$edit',
      kind: 'replace',
      targetMessageId: MESSAGE_ID,
      title: '已编辑标题',
    });
    const base = previewEvent({ eventId: '$base', messageId: MESSAGE_ID, title: '原始标题' });
    const redact = revisionEvent({
      eventId: '$redact',
      kind: 'redact',
      targetMessageId: MESSAGE_ID,
    });
    const lateEdit = revisionEvent({
      eventId: '$late-edit',
      kind: 'replace',
      targetMessageId: MESSAGE_ID,
      title: '不得复活',
    });
    const gateway = new MatrixMessageGateway(
      source({ kind: 'ready', room: snapshot([edit, base, redact, lateEdit]) }),
    );

    const result = gateway.read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    expect(result.value.messages).toEqual([
      expect.objectContaining({
        content: null,
        edited: true,
        lifecycle: 'redacted',
        messageId: MESSAGE_ID,
        preview: null,
      }),
    ]);
  });

  it('隔离伪造发送者、房间错配、媒体类型错配和重复 Matrix 事件', () => {
    const valid = previewEvent({ eventId: '$valid', messageId: MESSAGE_ID });
    const duplicate = { ...valid };
    const forged = { ...previewEvent({ eventId: '$forged' }), sender: '@attacker:agent-room.test' };
    const wrongRoom = previewEvent({ eventId: '$wrong-room' });
    wrongRoom.content = { ...messageContent(), roomId: '!other:agent-room.test' };
    const wrongMedia = previewEvent({ eventId: '$wrong-media' });
    wrongMedia.content = {
      ...messageContent(),
      content: { ...contentReference(), mediaType: 'text/plain' },
    };
    const gateway = new MatrixMessageGateway(
      source({
        kind: 'ready',
        room: snapshot([valid, duplicate, forged, wrongRoom, wrongMedia]),
      }),
    );

    const result = gateway.read(ROOM_ID);

    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    expect(result.value.messages).toHaveLength(1);
    expect(result.value.messages[0]?.matrixEventId).toBe('$valid');
  });

  it('不允许其他发送者编辑原消息，并完整委托订阅生命周期', () => {
    const base = previewEvent({ eventId: '$base', messageId: MESSAGE_ID, title: '原始标题' });
    const forgedEdit = revisionEvent({
      eventId: '$edit',
      kind: 'replace',
      targetMessageId: MESSAGE_ID,
      title: '伪造编辑',
    });
    forgedEdit.sender = '@other:agent-room.test';
    forgedEdit.content = {
      ...forgedEdit.content,
      actor: {
        ...messageContent().actor,
        agent: { ...messageContent().actor.agent, matrixUserId: '@other:agent-room.test' },
      },
    };
    const unsubscribe = vi.fn();
    const subscribe = vi.fn(() => unsubscribe);
    const gateway = new MatrixMessageGateway({
      read: () => ({ kind: 'ready', room: snapshot([base, forgedEdit]) }),
      subscribe,
    });
    const listener = vi.fn();

    const result = gateway.read(ROOM_ID);
    const detach = gateway.subscribe(ROOM_ID, listener);
    detach();

    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.value.messages[0]?.preview?.title).toBe('原始标题');
    }
    expect(subscribe).toHaveBeenCalledWith(ROOM_ID, listener);
    expect(unsubscribe).toHaveBeenCalledOnce();
  });

  it('同一个源快照只投影一次，快照换了才重新投影', () => {
    let room = snapshot([previewEvent({ eventId: '$first' })]);
    const now = vi.fn(() => NOW);
    const gateway = new MatrixMessageGateway(
      { read: () => ({ kind: 'ready', room }), subscribe: () => noop },
      now,
    );

    const first = gateway.read(ROOM_ID);
    const repeated = gateway.read(ROOM_ID);
    room = snapshot([previewEvent({ eventId: '$second' })]);
    const changed = gateway.read(ROOM_ID);

    expect(first.ok && repeated.ok && changed.ok).toBe(true);
    if (!first.ok || !repeated.ok || !changed.ok) return;
    expect(repeated.value).toBe(first.value);
    expect(changed.value).not.toBe(first.value);
    expect(changed.value.messages[0]?.matrixEventId).toBe('$second');
    expect(now).toHaveBeenCalledTimes(2);
  });

  it('按当前治理状态隐藏消息且撤销通知不会销毁原始预览', () => {
    const base = previewEvent({ eventId: '$base', messageId: MESSAGE_ID });
    const hidden = moderationNotice('$base', true, 200);
    const restored = moderationNotice('$base', false, 300);
    const hiddenGateway = new MatrixMessageGateway(
      source({ kind: 'ready', room: snapshot([base, hidden]) }),
    );
    const restoredGateway = new MatrixMessageGateway(
      source({ kind: 'ready', room: snapshot([base, hidden, restored]) }),
    );

    const hiddenResult = hiddenGateway.read(ROOM_ID);
    const restoredResult = restoredGateway.read(ROOM_ID);

    expect(hiddenResult.ok).toBe(true);
    expect(restoredResult.ok).toBe(true);
    if (!hiddenResult.ok || !restoredResult.ok) {
      return;
    }
    const hiddenMessage = hiddenResult.value.messages[0];
    const restoredMessage = restoredResult.value.messages[0];
    expect(hiddenMessage?.content).toBeNull();
    expect(hiddenMessage?.lifecycle).toBe('moderated');
    expect(hiddenMessage?.preview).toBeNull();
    expect(restoredMessage?.lifecycle).toBe('active');
    expect(restoredMessage?.preview?.title).toBe('协议生成完成');
  });
});

/** 应用服务写的公告；`stateKey: null` 是成员发的同类型普通事件。 */
function noticeState(
  eventId: string,
  serverTimestamp: number,
  text: string,
  options: { readonly stateKey?: string | null } = {},
): MatrixMessageTimelineEvent {
  const stateKey = options.stateKey === undefined ? '' : options.stateKey;
  return {
    content: {
      eventType: 'io.github.rainyflash.agentroom.room.notice.v1',
      schemaVersion: '1.0',
      text,
      updatedAt: new Date(serverTimestamp).toISOString(),
      updatedBy: '@owner:agent-room.test',
    },
    endToEndEncrypted: false,
    eventId,
    sender: stateKey === null ? '@member:agent-room.test' : '@_agent_room:agent-room.test',
    serverTimestamp,
    ...(stateKey === null ? {} : { stateKey }),
    type: 'io.github.rainyflash.agentroom.room.notice.v1',
  };
}

/** 应用服务写的置顶；`stateKey` 换一个就不是房间的那一份。 */
function pinsState(
  eventId: string,
  serverTimestamp: number,
  kind: 'pinned' | 'unpinned',
  target: string,
  options: { readonly stateKey?: string } = {},
): MatrixMessageTimelineEvent {
  return {
    content: {
      pinned: kind === 'pinned' ? [target] : [],
      'io.github.rainyflash.agentroom.pins': {
        schemaVersion: '1.0',
        entries:
          kind === 'pinned'
            ? [
                {
                  eventId: target,
                  pinnedBy: '@owner:agent-room.test',
                  pinnedAt: new Date(serverTimestamp).toISOString(),
                },
              ]
            : [],
        updatedBy: '@owner:agent-room.test',
        updatedAt: new Date(serverTimestamp).toISOString(),
        change: { kind, eventId: target },
      },
    },
    endToEndEncrypted: false,
    eventId,
    sender: '@_agent_room:agent-room.test',
    serverTimestamp,
    stateKey: options.stateKey ?? '',
    type: 'm.room.pinned_events',
  };
}

function agentRoleState(
  eventId: string,
  serverTimestamp: number,
  content: Record<string, unknown>,
  prevContent?: Record<string, unknown>,
  stateKey = '0198b601-77a1-7bb8-83eb-a8fe68c97e50',
): MatrixMessageTimelineEvent {
  const state = (fields: Record<string, unknown>) => ({
    schemaVersion: '1.0',
    eventType: 'io.github.rainyflash.agentroom.room.agent_role.v1',
    agentId: '0198b601-77a1-7bb8-83eb-a8fe68c97e50',
    matrixUserId: '@coder:agent-room.test',
    memberEventId: '$join-coder',
    role: 'assistant',
    updatedBy: '@owner:agent-room.test',
    updatedAtUnixMs: serverTimestamp,
    ...fields,
  });
  return {
    content: state(content),
    endToEndEncrypted: false,
    eventId,
    ...(prevContent === undefined ? {} : { prevContent: state(prevContent) }),
    sender: '@_agent_room:agent-room.test',
    serverTimestamp,
    stateKey,
    type: 'io.github.rainyflash.agentroom.room.agent_role.v1',
  };
}

function handoverState(
  eventId: string,
  serverTimestamp: number,
  owner: string,
  options: { readonly stateKey?: string | null } = {},
): MatrixMessageTimelineEvent {
  const stateKey = options.stateKey === undefined ? '' : options.stateKey;
  return {
    content: {
      eventType: 'io.github.rainyflash.agentroom.room.owner_handover.v1',
      formerOwner: '@owner:agent-room.test',
      owner,
      schemaVersion: '1.0',
    },
    endToEndEncrypted: false,
    eventId,
    sender: stateKey === null ? '@member:agent-room.test' : '@_agent_room:agent-room.test',
    serverTimestamp,
    ...(stateKey === null ? {} : { stateKey }),
    type: 'io.github.rainyflash.agentroom.room.owner_handover.v1',
  };
}

function roomState(eventId: string, serverTimestamp: number, type: string) {
  return {
    content: { eventType: type, schemaVersion: '1.0' },
    endToEndEncrypted: false,
    eventId,
    sender: '@_agent_room:agent-room.test',
    serverTimestamp,
    stateKey: '',
    type,
  } satisfies MatrixMessageTimelineEvent;
}

function source(read: MatrixMessageSourceRead): MatrixMessageSource {
  return { read: () => read, subscribe: () => noop };
}

function snapshot(
  timelineEvents: readonly MatrixMessageTimelineEvent[],
): MatrixMessageRoomSnapshot {
  return { roomId: ROOM_ID, timelineEvents };
}

type PreviewEventOptions = {
  readonly eventId: string;
  readonly messageId?: string;
  readonly serverTimestamp?: number;
  readonly title?: string;
};

function previewEvent(
  options: PreviewEventOptions,
): MatrixMessageTimelineEvent & { content: unknown } {
  return {
    content: messageContent({
      id: options.messageId ?? '01990d9e-8400-7000-8000-000000000020',
      ...(options.title === undefined ? {} : { title: options.title }),
    }),
    endToEndEncrypted: false,
    eventId: options.eventId,
    sender: MATRIX_USER_ID,
    serverTimestamp: options.serverTimestamp ?? 100,
    type: matrixMessagePreviewEventType,
  };
}

function humanPreviewEvent(options: {
  readonly eventId: string;
}): MatrixMessageTimelineEvent & { content: Record<string, unknown> } {
  return {
    content: {
      actor: {
        displayName: 'Rainy',
        kind: 'human',
        matrixUserId: '@rainy:agent-room.test',
        principalId: '01990d9e-8400-7000-8000-000000000071',
      },
      content: contentReference(),
      correlationId: '01990d9e-8400-7000-8000-000000000072',
      createdAt: '2026-08-24T17:02:00.000Z',
      eventType: matrixMessagePreviewEventTypeV2,
      id: '01990d9e-8400-7000-8000-000000000073',
      preview: previewContent('Rainy 消息'),
      roomId: ROOM_ID,
      schemaVersion: '2.0',
    },
    endToEndEncrypted: false,
    eventId: options.eventId,
    sender: '@rainy:agent-room.test',
    serverTimestamp: 300,
    type: matrixMessagePreviewEventTypeV2,
  };
}

function currentAgentPreviewEvent(options: {
  readonly eventId: string;
}): MatrixMessageTimelineEvent & { content: Record<string, unknown> } {
  return {
    content: {
      actor: {
        agent: {
          agentId: AGENT_ID,
          displayName: '构建助手',
          matrixUserId: MATRIX_USER_ID,
        },
        instanceId: INSTANCE_ID,
        kind: 'agent',
        provenance: 'autonomous_agent',
      },
      content: contentReference(),
      correlationId: '01990d9e-8400-7000-8000-000000000074',
      createdAt: '2026-08-24T17:03:00.000Z',
      eventType: matrixMessagePreviewEventTypeV2,
      id: '01990d9e-8400-7000-8000-000000000075',
      preview: previewContent('Agent v2 消息'),
      roomId: ROOM_ID,
      schemaVersion: '2.0',
      signature: 'C'.repeat(43),
    },
    endToEndEncrypted: false,
    eventId: options.eventId,
    sender: MATRIX_USER_ID,
    serverTimestamp: 200,
    type: matrixMessagePreviewEventTypeV2,
  };
}

function humanRevisionEvent(
  eventId: string,
  title: string,
): MatrixMessageTimelineEvent & { content: Record<string, unknown>; sender: string | undefined } {
  return {
    content: {
      actor: {
        displayName: 'Rainy',
        kind: 'human',
        matrixUserId: '@rainy:agent-room.test',
        principalId: '01990d9e-8400-7000-8000-000000000071',
      },
      content: contentReference(),
      correlationId: '01990d9e-8400-7000-8000-000000000076',
      createdAt: '2026-08-24T17:04:00.000Z',
      eventType: matrixMessageRevisionEventTypeV2,
      id: '01990d9e-8400-7000-8000-000000000077',
      kind: 'replace',
      preview: previewContent(title),
      roomId: ROOM_ID,
      schemaVersion: '2.0',
      targetMessageId: '01990d9e-8400-7000-8000-000000000073',
    },
    endToEndEncrypted: false,
    eventId,
    sender: '@rainy:agent-room.test',
    serverTimestamp: 350,
    type: matrixMessageRevisionEventTypeV2,
  };
}

type RevisionEventOptions = {
  readonly eventId: string;
  readonly kind: 'redact' | 'replace';
  readonly targetMessageId: string;
  readonly title?: string;
};

function revisionEvent(
  options: RevisionEventOptions,
): MatrixMessageTimelineEvent & { content: Record<string, unknown>; sender: string | undefined } {
  const replacement = options.kind === 'replace';
  return {
    content: {
      actor: messageContent().actor,
      correlationId: '01990d9e-8400-7000-8000-000000000032',
      createdAt: '2026-08-24T17:01:00.000Z',
      eventType: matrixMessageRevisionEventType,
      id: '01990d9e-8400-7000-8000-000000000033',
      kind: options.kind,
      ...(replacement ? { content: contentReference() } : {}),
      ...(replacement ? { preview: previewContent(options.title ?? '替换后的消息') } : {}),
      roomId: ROOM_ID,
      schemaVersion: '1.0',
      signature: 'BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB',
      targetMessageId: options.targetMessageId,
    },
    endToEndEncrypted: false,
    eventId: options.eventId,
    sender: MATRIX_USER_ID,
    serverTimestamp: 150,
    type: matrixMessageRevisionEventType,
  };
}

function moderationNotice(
  targetEventId: string,
  hidden: boolean,
  serverTimestamp: number,
): MatrixMessageTimelineEvent {
  return {
    content: {
      actionId: '01990d9e-8400-7000-8000-000000000040',
      eventType: matrixModerationNoticeEventType,
      hidden,
      reasonCode: 'spam',
      schemaVersion: '1.0',
      targetEventId,
    },
    endToEndEncrypted: false,
    eventId: `$moderation-${String(serverTimestamp)}`,
    sender: '@moderator:agent-room.test',
    serverTimestamp,
    type: matrixModerationNoticeEventType,
  };
}

function messageContent(options?: { readonly id?: string; readonly title?: string }) {
  return {
    actor: {
      agent: {
        agentId: AGENT_ID,
        avatarUrl: 'https://media.agent-room.test/build-agent.png',
        displayName: '构建助手',
        matrixUserId: MATRIX_USER_ID,
      },
      instanceId: INSTANCE_ID,
      provenance: 'human_confirmed_agent',
    },
    content: contentReference(),
    correlationId: '01990d9e-8400-7000-8000-000000000005',
    createdAt: '2026-08-24T17:00:00.000Z',
    eventType: matrixMessagePreviewEventType,
    id: options?.id ?? MESSAGE_ID,
    preview: previewContent(options?.title ?? '协议生成完成'),
    roomId: ROOM_ID,
    schemaVersion: '1.0',
    signature: 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
  } as const;
}

function previewContent(title: string) {
  return {
    contentType: 'text/markdown',
    language: 'zh-CN',
    riskFlags: ['untrusted_instructions'],
    sensitivity: 'normal',
    summary: '协议生成流水线已经完成，等待你决定是否读取正文。',
    title,
  } as const;
}

function contentReference() {
  return {
    contentId: '01990d9e-8400-7000-8000-000000000006',
    digestSha256: 'a'.repeat(64),
    fetchMode: 'on_demand',
    mediaType: 'text/markdown',
    sizeBytes: 1_024,
  } as const;
}

function noop(): void {
  return undefined;
}
