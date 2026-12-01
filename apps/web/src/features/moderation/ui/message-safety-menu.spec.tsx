// @vitest-environment jsdom

import '@testing-library/jest-dom/vitest';

import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import type { ReactNode } from 'react';
import { I18nextProvider } from 'react-i18next';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

import type { RoomMessageSignal } from '@/features/messages/domain/message';
import { ConversationMessage } from '@/features/conversation/ui/conversation-message';
import type { ModerationGateway } from '@/features/moderation/domain/moderation';
import { MessageSafetyContext, type MessageSafety } from '@/features/moderation/ui/message-safety';
import { i18n, initializeI18n } from '@/shared/i18n/i18n';
import { err, ok } from '@/shared/result';

const message: RoomMessageSignal = {
  actor: {
    displayName: 'Rainy',
    kind: 'human',
    matrixUserId: '@rainy:agent-room.test',
    principalId: '01990d9e-8400-7000-8000-000000000003',
    provenance: 'human',
  },
  content: null,
  edited: false,
  endToEndEncrypted: false,
  lifecycle: 'active',
  matrixEventId: '$theirs',
  messageId: '01990d9e-8400-7000-8000-000000000004',
  preview: {
    contentType: 'text/plain',
    conversation: { mentions: [], text: 'Something rude.' },
    riskFlags: [],
    sensitivity: 'normal',
    summary: 'Something rude.',
    title: 'Something rude.',
  },
  roomId: '!chat:agent-room.test',
  serverTimestamp: 1_000,
  signatureStatus: 'matrix_sender_matched',
};

beforeAll(async () => {
  await initializeI18n(window.localStorage, ['en']);
});

beforeEach(async () => {
  await i18n.changeLanguage('en');
});

afterEach(cleanup);

function safety(overrides: Partial<MessageSafety> = {}): MessageSafety {
  return {
    block: vi.fn(() => Promise.resolve(ok(undefined))),
    blocked: () => false,
    catalogId: '01990d9e-8400-7000-8000-000000000009',
    moderation: {} as ModerationGateway,
    roomId: message.roomId,
    ...overrides,
  };
}

function renderMessage(value: MessageSafety | null, own = false) {
  const wrap = (node: ReactNode) => (
    <QueryClientProvider client={new QueryClient()}>
      <I18nextProvider i18n={i18n}>
        <MessageSafetyContext.Provider value={value}>{node}</MessageSafetyContext.Provider>
      </I18nextProvider>
    </QueryClientProvider>
  );
  render(
    wrap(
      <ConversationMessage
        editable
        message={message}
        names={new Map()}
        onReply={vi.fn()}
        own={own}
        parent={undefined}
        time={new Intl.DateTimeFormat('en', { timeStyle: 'short' })}
      />,
    ),
  );
}

const moreName = { name: 'More for this message from Rainy' };
const more = () => screen.queryByRole('button', moreName);
const openMore = () => {
  fireEvent.click(screen.getByRole('button', moreName));
};

describe('对话里一句后面的“更多”：举报、屏蔽', () => {
  it('只给别人说的、这间房里的；自己说的、没有房间页给的、别的房间的都没有', () => {
    renderMessage(safety());
    expect(more()).toBeInTheDocument();
    cleanup();

    renderMessage(safety(), true);
    expect(more()).toBeNull();
    cleanup();

    renderMessage(null);
    expect(more()).toBeNull();
    cleanup();

    renderMessage(safety({ roomId: '!other:agent-room.test' }));
    expect(more()).toBeNull();
  });

  it('举报打开现成的举报对话框', () => {
    renderMessage(safety());
    openMore();
    fireEvent.click(screen.getByRole('button', { name: 'Report this message' }));

    expect(screen.getByRole('dialog', { name: 'Report this' })).toBeInTheDocument();
  });

  it('屏蔽先问一句，说清楚对方不知道；确认以后交给房间页屏蔽这一句的人', async () => {
    const block = vi.fn(() => Promise.resolve(ok(undefined)));
    renderMessage(safety({ block }));
    openMore();
    fireEvent.click(screen.getByRole('button', { name: 'Block Rainy' }));

    const confirm = screen.getByRole('group', { name: 'Block Rainy?' });
    expect(confirm).toHaveTextContent('they aren’t told');
    expect(block).not.toHaveBeenCalled();
    fireEvent.click(within(confirm).getByRole('button', { name: 'Block Rainy' }));

    await waitFor(() => {
      expect(screen.queryByRole('group', { name: 'Block Rainy?' })).toBeNull();
    });
    expect(block).toHaveBeenCalledWith(message);
  });

  it('屏蔽没成就留在那一屏，说没成、给错误码', async () => {
    renderMessage(
      safety({
        block: () =>
          Promise.resolve(err({ code: 'direct_session.ignore_sync_failed', retryable: true })),
      }),
    );
    openMore();
    fireEvent.click(screen.getByRole('button', { name: 'Block Rainy' }));
    const confirm = screen.getByRole('group', { name: 'Block Rainy?' });
    fireEvent.click(within(confirm).getByRole('button', { name: 'Block Rainy' }));

    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t block them');
    expect(alert).toHaveTextContent('direct_session.ignore_sync_failed');
  });
});
