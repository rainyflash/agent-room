// @vitest-environment jsdom

import '@testing-library/jest-dom/vitest';

import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { I18nextProvider } from 'react-i18next';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import { i18n, initializeI18n } from '@/shared/i18n/i18n';
import { err, ok } from '@/shared/result';

import type { PushRoomLevel, PushRoomLevelGateway } from '../domain/push';
import { RoomPushSettings } from './room-push-settings';

const workspace = vi.hoisted(() => ({
  muted: new Set<string>(),
  change: vi.fn(),
}));
vi.mock('@/features/personal-workspace/ui/personal-workspace-provider', () => ({
  usePersonalWorkspace: () => ({
    snapshot: { index: { muted: workspace.muted } },
    change: workspace.change,
  }),
}));

const ROOM = '!room:matrix.test';

function gateway(
  level: PushRoomLevel,
  save: PushRoomLevelGateway['setRoomLevel'] = (_room, next) =>
    Promise.resolve(ok({ level: next, defaultLevel: 'mentions' })),
): PushRoomLevelGateway {
  return {
    config: () => Promise.resolve(ok({ available: true })),
    roomLevel: () => Promise.resolve(ok({ level, defaultLevel: 'mentions' })),
    setRoomLevel: save,
  };
}

function renderWith(push: PushRoomLevelGateway): void {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const wrap = (children: ReactNode) => (
    <I18nextProvider i18n={i18n}>
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    </I18nextProvider>
  );
  render(wrap(<RoomPushSettings gateway={push} roomId={ROOM} />));
}

describe('房间设置的“推送”一节', () => {
  beforeAll(async () => {
    await initializeI18n();
    await i18n.changeLanguage('zh-CN');
  });

  afterEach(() => {
    cleanup();
    workspace.muted.clear();
    workspace.change.mockReset();
  });

  it('三档单选，默认的那一档写“默认”，点了马上存', async () => {
    const save = vi.fn<PushRoomLevelGateway['setRoomLevel']>((_room, next) =>
      Promise.resolve(ok({ level: next, defaultLevel: 'mentions' })),
    );
    renderWith(gateway('mentions', save));

    const mentions = await screen.findByRole('radio', { name: /只推 @ 我（默认）/u });
    expect(mentions).toBeChecked();
    expect(screen.getByRole('radio', { name: /不推送/u })).not.toBeChecked();

    fireEvent.click(screen.getByRole('radio', { name: /有消息就推/u }));
    await waitFor(() => {
      expect(save).toHaveBeenCalledWith(ROOM, 'all');
    });
    expect(await screen.findByText('存好了，下一条消息起照这个推。')).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: /有消息就推/u })).toBeChecked();
  });

  it('没存成就退回原来那一档，说一声', async () => {
    const push = gateway('mentions', () =>
      Promise.resolve(err({ code: 'push.rejected', retryable: true, status: 503 })),
    );
    renderWith(push);

    fireEvent.click(await screen.findByRole('radio', { name: /不推送/u }));
    expect(await screen.findByText('没存成，还是原来那一档。过一会儿再试。')).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByRole('radio', { name: /只推 @ 我/u })).toBeChecked();
    });
  });

  it('开着免打扰时说一声，能在这里取消', async () => {
    workspace.muted.add(ROOM);
    renderWith(gateway('all'));

    expect(await screen.findByText('这间房开着免打扰')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: '取消免打扰' }));
    expect(workspace.change).toHaveBeenCalledWith({ kind: 'mute', id: ROOM, value: false });
  });

  it('读不到时给“再试一次”', async () => {
    const push = gateway('mentions');
    push.roomLevel = vi
      .fn()
      .mockResolvedValueOnce(err({ code: 'push.room_unknown', retryable: false, status: 404 }))
      .mockResolvedValueOnce(ok({ level: 'off', defaultLevel: 'all' }));
    renderWith(push);

    expect(
      await screen.findByText('这间房在这里设不了，或者你已经不在里面了。'),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: '再试一次' }));
    expect(await screen.findByRole('radio', { name: /不推送/u })).toBeChecked();
    expect(screen.getByRole('radio', { name: /有消息就推（默认）/u })).toBeInTheDocument();
  });
});
