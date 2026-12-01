import { createActor, waitFor } from 'xstate';
import { describe, expect, it, vi } from 'vitest';

import type {
  BrowserGateway,
  ControlPlaneGateway,
  MatrixConnection,
  MatrixGateway,
  SessionDependencies,
  SessionFailure,
  WebSession,
} from './session';
import {
  AUTOMATIC_RETRY_DELAYS_MS,
  createSessionMachine,
  QUIET_AUTOMATIC_RETRIES,
  RECENT_AUTHENTICATION_WINDOW_MS,
} from './session-machine';
import { err, ok } from '@/shared/result';

const session: WebSession = {
  authenticatedAtUnixMs: 1_700_000_000_000,
  displayName: 'Local Developer',
  expiresAtUnixMs: 1_700_028_800_000,
  locale: 'en',
  matrixUserId: '@user-0123456789abcdef:matrix.agent-room.test',
  principalId: '018c251e-7b5a-7c7f-8a28-2de53f56a9a3',
  recentlyAuthenticated: true,
};

function connection(): MatrixConnection {
  return {
    deviceId: 'WEBDEVICE',
    userId: session.matrixUserId,
    disconnect: () => undefined,
    observe: () => () => undefined,
    waitUntilPrepared: () => Promise.resolve(ok(undefined)),
  };
}

function dependencies(
  overrides: {
    readonly controlPlane?: Partial<ControlPlaneGateway>;
    readonly matrix?: Partial<MatrixGateway>;
    readonly browser?: Partial<BrowserGateway>;
  } = {},
) {
  const navigations: string[] = [];
  const browser: BrowserGateway = {
    currentPath: () => '/lobby/public?directory=open',
    isOnline: () => true,
    replacePath: (path) => {
      navigations.push(path);
    },
    ...overrides.browser,
  };
  const controlPlane: ControlPlaneGateway = {
    beginAuthentication: () => Promise.resolve(ok({ kind: 'browser-navigation' })),
    logout: () => Promise.resolve(ok(undefined)),
    readSession: () => Promise.resolve(ok(session)),
    ...overrides.controlPlane,
  };
  const matrix: MatrixGateway = {
    disconnect: vi.fn(),
    beginAuthentication: () => Promise.resolve(ok({ kind: 'browser-navigation' })),
    logout: () => Promise.resolve(ok(undefined)),
    restore: () =>
      Promise.resolve(
        ok({
          connection: connection(),
          kind: 'connected',
          returnPath: '/lobby/public?directory=open',
        }),
      ),
    ...overrides.matrix,
  };
  const value: SessionDependencies = {
    browser,
    controlPlane,
    matrix,
    privateState: { clear: vi.fn() },
  };
  return { navigations, value };
}

describe('Web 会话状态机', () => {
  it('验证回调失败时保留旧会话并停止自动进房，不能伪装成本次验证成功', async () => {
    const restore = vi.fn<MatrixGateway['restore']>();
    const logout = vi.fn<ControlPlaneGateway['logout']>();
    const runtime = dependencies({
      controlPlane: { logout },
      browser: { currentPath: () => '/connect?authentication=expired' },
      matrix: { restore },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('degraded'));
    expect(actor.getSnapshot().context.principal).toEqual(session);
    expect(runtime.navigations).toEqual([]);
    expect(restore).not.toHaveBeenCalled();
    actor.send({ type: 'CONTROL_HEALTHY' });
    expect(actor.getSnapshot().matches('degraded')).toBe(true);
    expect(logout).not.toHaveBeenCalled();
    actor.stop();
  });
  it.each(['/connect', '/connect?loginToken=consumed', '/connect#status'])(
    '连接就绪后从 %s 自动进入房间',
    async (path) => {
      const beginAuthentication = vi.fn<MatrixGateway['beginAuthentication']>();
      const runtime = dependencies({
        browser: { currentPath: () => path },
        matrix: {
          beginAuthentication,
          restore: () => Promise.resolve(ok({ kind: 'connected', connection: connection() })),
        },
      });
      const actor = createActor(createSessionMachine(runtime.value)).start();
      await waitFor(actor, (snapshot) => snapshot.matches('ready'));
      expect(runtime.navigations).toEqual(['/rooms']);
      expect(beginAuthentication).not.toHaveBeenCalled();
      actor.stop();
    },
  );

  it('读到的“最近登录过”到点就改成没有，不再让确认框白白提交', async () => {
    vi.useFakeTimers();
    try {
      const runtime = dependencies();
      const actor = createActor(createSessionMachine(runtime.value)).start();
      await waitFor(actor, (snapshot) => snapshot.matches('ready'));
      expect(actor.getSnapshot().context.principal?.recentlyAuthenticated).toBe(true);

      vi.advanceTimersByTime(RECENT_AUTHENTICATION_WINDOW_MS - 1);
      expect(actor.getSnapshot().context.principal?.recentlyAuthenticated).toBe(true);
      vi.advanceTimersByTime(1);
      expect(actor.getSnapshot().context.principal).toEqual({
        ...session,
        recentlyAuthenticated: false,
      });
      expect(actor.getSnapshot().matches('ready')).toBe(true);
      actor.stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it('服务器说要重新登录，马上改成没有；退出登录以后通知也不碍事', async () => {
    const listeners = new Set<() => void>();
    const runtime = dependencies();
    const actor = createActor(
      createSessionMachine({
        ...runtime.value,
        reauthentication: {
          subscribe: (listener) => {
            listeners.add(listener);
            return () => {
              listeners.delete(listener);
            };
          },
        },
      }),
    ).start();
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));

    for (const listener of listeners) listener();
    expect(actor.getSnapshot().context.principal?.recentlyAuthenticated).toBe(false);
    expect(actor.getSnapshot().matches('ready')).toBe(true);

    actor.send({ type: 'LOGOUT' });
    await waitFor(actor, (snapshot) => snapshot.matches('unauthenticated'));
    for (const listener of listeners) listener();
    expect(actor.getSnapshot().context.principal).toBeNull();

    actor.stop();
    expect(listeners.size).toBe(0);
  });

  it('依赖健康报告降级不会撤销已经验证的云端账户能力', async () => {
    const runtime = dependencies();
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));
    actor.send({
      type: 'CONTROL_DEGRADED',
      reachable: true,
      failure: {
        boundary: 'control-plane',
        code: 'control_plane.readiness_degraded',
        offline: false,
        retryable: true,
      },
    });
    expect(actor.getSnapshot().matches('degraded')).toBe(true);
    expect(actor.getSnapshot().context.controlStatus).toBe('ready');
    expect(actor.getSnapshot().context.principal).toEqual(session);
    actor.stop();
  });

  it('自动连接消息期间仍能退出云端账户', async () => {
    const logout = vi.fn<ControlPlaneGateway['logout']>().mockResolvedValue(ok(undefined));
    const runtime = dependencies({
      controlPlane: { logout },
      matrix: { restore: () => Promise.resolve(ok({ kind: 'authentication-required' })) },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('awaitingBrowserNavigation'));
    expect(actor.getSnapshot().context.controlStatus).toBe('ready');

    actor.send({ type: 'LOGOUT' });
    await waitFor(actor, (snapshot) => snapshot.matches('unauthenticated'));
    expect(logout).toHaveBeenCalledOnce();
    expect(actor.getSnapshot().context.principal).toBeNull();
    expect(actor.getSnapshot().context.controlStatus).toBe('unauthenticated');
    actor.stop();
  });

  it('退出失败会锁定本地工作区并保留重试，不能重新联网后静默恢复旧会话', async () => {
    const logout = vi
      .fn<ControlPlaneGateway['logout']>()
      .mockResolvedValueOnce(
        err({
          boundary: 'control-plane',
          code: 'control_plane.unreachable',
          offline: true,
          retryable: true,
        }),
      )
      .mockResolvedValueOnce(ok(undefined));
    const runtime = dependencies({ controlPlane: { logout } });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));

    actor.send({ type: 'LOGOUT' });
    const failed = await waitFor(actor, (snapshot) => snapshot.matches('signOutFailed'));
    expect(failed.context.principal).toBeNull();
    expect(failed.context.connection).toBeNull();
    expect(failed.context.controlStatus).toBe('unauthenticated');
    expect(failed.context.failure?.code).toBe('control_plane.unreachable');
    actor.send({ type: 'ONLINE' });
    actor.send({ type: 'LOGIN' });
    expect(actor.getSnapshot().matches('signOutFailed')).toBe(true);

    actor.send({ type: 'RETRY' });
    await waitFor(actor, (snapshot) => snapshot.matches('unauthenticated'));
    expect(logout).toHaveBeenCalledTimes(2);
    expect(actor.getSnapshot().context.failure).toBeNull();
    actor.stop();
  });

  it('换个账号登录：退出成功以后直接去登录，不停在退出后的页面', async () => {
    const calls: string[] = [];
    const runtime = dependencies({
      controlPlane: {
        beginAuthentication: (_returnPath, intent) => {
          // 要能填别的账户：桌面端不拿系统浏览器里原账户的网页登录换。
          calls.push(`login:${intent ?? 'default'}`);
          return Promise.resolve(ok({ kind: 'browser-navigation' }));
        },
        logout: () => {
          calls.push('logout');
          return Promise.resolve(ok(undefined));
        },
      },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));

    actor.send({ type: 'SWITCH_ACCOUNT' });
    const navigating = await waitFor(actor, (snapshot) =>
      snapshot.matches('awaitingBrowserNavigation'),
    );

    expect(calls).toEqual(['logout', 'login:reauthenticate']);
    expect(navigating.context.principal).toBeNull();
    expect(navigating.context.switchingAccount).toBe(false);
    actor.stop();
  });

  it('换账号的登录没成，再点登录就是普通登录', async () => {
    const intents: (string | undefined)[] = [];
    const runtime = dependencies({
      controlPlane: {
        beginAuthentication: (_returnPath, intent) => {
          intents.push(intent);
          return Promise.resolve(
            intents.length === 1
              ? err({
                  boundary: 'browser',
                  code: 'browser.authentication_navigation_failed',
                  offline: false,
                  retryable: true,
                } satisfies SessionFailure)
              : ok({ kind: 'browser-navigation' }),
          );
        },
        logout: () => Promise.resolve(ok(undefined)),
      },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));

    actor.send({ type: 'SWITCH_ACCOUNT' });
    const failed = await waitFor(actor, (snapshot) => snapshot.matches('degraded'));
    expect(failed.context.switchingAccount).toBe(false);
    actor.send({ type: 'LOGIN' });
    await waitFor(actor, (snapshot) => snapshot.matches('awaitingBrowserNavigation'));

    expect(intents).toEqual(['reauthenticate', undefined]);
    actor.stop();
  });

  it('换账号时退出没成：重试成功后照样去登录；改点退出就只退出', async () => {
    const offline = err({
      boundary: 'control-plane',
      code: 'control_plane.unreachable',
      offline: true,
      retryable: true,
    } satisfies SessionFailure);
    const logout = vi
      .fn<ControlPlaneGateway['logout']>()
      .mockResolvedValueOnce(offline)
      .mockResolvedValueOnce(ok(undefined))
      .mockResolvedValueOnce(offline)
      .mockResolvedValueOnce(ok(undefined));
    const beginAuthentication = vi
      .fn<ControlPlaneGateway['beginAuthentication']>()
      .mockResolvedValue(ok({ kind: 'browser-navigation' }));
    const runtime = dependencies({ controlPlane: { beginAuthentication, logout } });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));

    actor.send({ type: 'SWITCH_ACCOUNT' });
    await waitFor(actor, (snapshot) => snapshot.matches('signOutFailed'));
    expect(beginAuthentication).not.toHaveBeenCalled();
    actor.send({ type: 'RETRY' });
    await waitFor(actor, (snapshot) => snapshot.matches('awaitingBrowserNavigation'));
    expect(beginAuthentication).toHaveBeenCalledOnce();
    actor.stop();

    const second = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(second, (snapshot) => snapshot.matches('ready'));
    second.send({ type: 'SWITCH_ACCOUNT' });
    await waitFor(second, (snapshot) => snapshot.matches('signOutFailed'));
    second.send({ type: 'LOGOUT' });
    await waitFor(second, (snapshot) => snapshot.matches('unauthenticated'));
    expect(beginAuthentication).toHaveBeenCalledOnce();
    second.stop();
  });

  it('Matrix 注销抛出异常也会执行控制平面注销并报告失败', async () => {
    const logout = vi.fn<ControlPlaneGateway['logout']>().mockResolvedValue(ok(undefined));
    const runtime = dependencies({
      controlPlane: { logout },
      matrix: { logout: () => Promise.reject(new Error('测试适配器异常')) },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));

    actor.send({ type: 'LOGOUT' });
    const failed = await waitFor(actor, (snapshot) => snapshot.matches('signOutFailed'));

    expect(logout).toHaveBeenCalledOnce();
    expect(failed.context.failure?.code).toBe('session.cleanup_failed');
    actor.stop();
  });

  it('重新联网收到 401 时立即隔离旧身份、Matrix 连接和私有缓存', async () => {
    const readSession = vi
      .fn<ControlPlaneGateway['readSession']>()
      .mockResolvedValueOnce(ok(session))
      .mockResolvedValueOnce(
        err({
          boundary: 'control-plane',
          code: 'authentication.session_required',
          offline: false,
          retryable: false,
        }),
      );
    const disconnect = vi.fn();
    const clear = vi.fn();
    const runtime = dependencies({ controlPlane: { readSession }, matrix: { disconnect } });
    runtime.value.privateState.clear = clear;
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));
    clear.mockClear();
    disconnect.mockClear();

    actor.send({ type: 'OFFLINE' });
    actor.send({ type: 'ONLINE' });
    const ended = await waitFor(actor, (snapshot) => snapshot.matches('unauthenticated'));

    expect(ended.context.principal).toBeNull();
    expect(ended.context.connection).toBeNull();
    expect(ended.context.controlStatus).toBe('unauthenticated');
    expect(disconnect).toHaveBeenCalledOnce();
    expect(clear).toHaveBeenCalledOnce();
    actor.stop();
  });

  it('账户登录到期只锁定界面，重新登录同一账户仍复用已保存的通信设备', async () => {
    const logout = vi.fn<MatrixGateway['logout']>().mockResolvedValue(ok(undefined));
    const restore = vi
      .fn<MatrixGateway['restore']>()
      .mockResolvedValue(ok({ kind: 'connected', connection: connection() }));
    const readSession = vi
      .fn<ControlPlaneGateway['readSession']>()
      .mockResolvedValueOnce(
        err({
          boundary: 'control-plane',
          code: 'authentication.session_required',
          offline: false,
          retryable: false,
        }),
      )
      .mockResolvedValue(ok(session));
    const runtime = dependencies({
      controlPlane: {
        readSession,
        beginAuthentication: () => Promise.resolve(ok({ kind: 'session-established' })),
      },
      matrix: { logout, restore },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('unauthenticated'));
    expect(actor.getSnapshot().context.principal).toBeNull();
    expect(logout).not.toHaveBeenCalled();
    expect(restore).not.toHaveBeenCalled();
    actor.send({ type: 'LOGIN' });
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));
    expect(restore).toHaveBeenCalledWith(session.matrixUserId);
    actor.send({ type: 'LOGOUT' });
    await waitFor(actor, (snapshot) => snapshot.matches('unauthenticated'));
    expect(logout).toHaveBeenCalledOnce();
    actor.stop();
  });

  it('Matrix 不可用时保留独立的云端账户能力', async () => {
    const runtime = dependencies({
      matrix: {
        restore: () =>
          Promise.resolve(
            err({
              boundary: 'matrix',
              code: 'matrix.restore_failed',
              offline: false,
              retryable: true,
            }),
          ),
      },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    const degraded = await waitFor(actor, (snapshot) => snapshot.matches('degraded'));

    expect(degraded.context.controlStatus).toBe('ready');
    expect(degraded.context.principal).toEqual(session);
    expect(degraded.context.connection).toBeNull();
    actor.stop();
  });

  it('公开健康探针恢复后仍需重验身份，不能直接沿用旧账号', async () => {
    const readSession = vi
      .fn<ControlPlaneGateway['readSession']>()
      .mockResolvedValueOnce(ok(session))
      .mockResolvedValueOnce(
        err({
          boundary: 'control-plane',
          code: 'authentication.session_required',
          offline: false,
          retryable: false,
        }),
      );
    const runtime = dependencies({ controlPlane: { readSession } });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));
    actor.send({
      type: 'CONTROL_DEGRADED',
      reachable: false,
      failure: {
        boundary: 'control-plane',
        code: 'control_plane.unreachable',
        offline: false,
        retryable: true,
      },
    });
    expect(actor.getSnapshot().context.controlStatus).toBe('unavailable');

    actor.send({ type: 'CONTROL_HEALTHY' });
    const ended = await waitFor(actor, (snapshot) => snapshot.matches('unauthenticated'));

    expect(readSession).toHaveBeenCalledTimes(2);
    expect(ended.context.principal).toBeNull();
    actor.stop();
  });

  it('恢复两条会话并在首次同步后回到原始深链', async () => {
    const runtime = dependencies();
    const actor = createActor(createSessionMachine(runtime.value)).start();

    const ready = await waitFor(actor, (snapshot) => snapshot.matches('ready'));

    expect(ready.context.principal).toEqual(session);
    expect(ready.context.connection?.userId).toBe(session.matrixUserId);
    expect(runtime.navigations).toEqual(['/lobby/public?directory=open']);
    expect(ready.context.resumePath).toBeNull();
    actor.stop();
  });

  it('没有控制面会话时给出可执行登录动作', async () => {
    const requestedPaths: string[] = [];
    const runtime = dependencies({
      controlPlane: {
        beginAuthentication: (path) => {
          requestedPaths.push(path);
          return Promise.resolve(ok({ kind: 'browser-navigation' }));
        },
        readSession: () =>
          Promise.resolve(
            err({
              boundary: 'control-plane',
              code: 'authentication.session_required',
              offline: false,
              retryable: false,
            }),
          ),
      },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('unauthenticated'));

    actor.send({ type: 'LOGIN' });
    await waitFor(actor, (snapshot) => snapshot.matches('awaitingBrowserNavigation'));

    expect(requestedPaths).toEqual(['/lobby/public?directory=open']);
    actor.stop();
  });

  it('桌面会话建立后重新读取服务端真相而不是伪造本地登录态', async () => {
    let reads = 0;
    const runtime = dependencies({
      controlPlane: {
        beginAuthentication: () => Promise.resolve(ok({ kind: 'session-established' })),
        readSession: () => {
          reads += 1;
          return reads === 1
            ? Promise.resolve(
                err({
                  boundary: 'control-plane',
                  code: 'authentication.session_required',
                  offline: false,
                  retryable: false,
                }),
              )
            : Promise.resolve(ok(session));
        },
      },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('unauthenticated'));

    actor.send({ type: 'LOGIN' });
    const ready = await waitFor(actor, (snapshot) => snapshot.matches('ready'));

    expect(reads).toBe(2);
    expect(ready.context.principal).toEqual(session);
    actor.stop();
  });

  it('账户就绪后自动连接桌面消息会话，无需第二次登录操作', async () => {
    let restores = 0;
    const beginAuthentication = vi
      .fn<MatrixGateway['beginAuthentication']>()
      .mockResolvedValue(ok({ kind: 'session-established' }));
    const runtime = dependencies({
      matrix: {
        beginAuthentication,
        restore: () => {
          restores += 1;
          return restores === 1
            ? Promise.resolve(ok({ kind: 'authentication-required' }))
            : Promise.resolve(ok({ connection: connection(), kind: 'connected' }));
        },
      },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    const ready = await waitFor(actor, (snapshot) => snapshot.matches('ready'));

    expect(beginAuthentication).toHaveBeenCalledExactlyOnceWith(
      '/lobby/public?directory=open',
      'automatic',
    );
    expect(restores).toBe(2);
    expect(ready.context.connection?.userId).toBe(session.matrixUserId);
    actor.stop();
  });

  it('浏览器里的登录还没回来时点“重新开始登录”，按交互方式重来，不被上一次的记号挡住', async () => {
    let restores = 0;
    const beginAuthentication = vi
      .fn<MatrixGateway['beginAuthentication']>()
      // 第一次一直等着浏览器回来（人关掉了登录页）。
      .mockReturnValueOnce(new Promise(() => undefined))
      .mockResolvedValue(ok({ kind: 'session-established' }));
    const runtime = dependencies({
      matrix: {
        beginAuthentication,
        restore: () => {
          restores += 1;
          return restores < 3
            ? Promise.resolve(ok({ kind: 'authentication-required' }))
            : Promise.resolve(ok({ connection: connection(), kind: 'connected' }));
        },
      },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('authenticating'));

    actor.send({ type: 'RETRY' });
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));

    expect(beginAuthentication.mock.calls.map(([, mode]) => mode)).toEqual([
      'automatic',
      'interactive',
    ]);
    actor.stop();
  });

  it('消息没连上、过一会儿能好的，自己按退避再连，连上以后从零算', async () => {
    vi.useFakeTimers();
    try {
      const restoreFailure: SessionFailure = {
        boundary: 'matrix',
        code: 'matrix.restore_failed',
        offline: false,
        retryable: true,
      };
      const restore = vi
        .fn<MatrixGateway['restore']>()
        .mockResolvedValueOnce(err(restoreFailure))
        .mockResolvedValueOnce(err(restoreFailure))
        .mockResolvedValue(ok({ connection: connection(), kind: 'connected' }));
      const runtime = dependencies({ matrix: { restore } });
      const actor = createActor(createSessionMachine(runtime.value)).start();
      await vi.waitFor(() => {
        expect(actor.getSnapshot().matches('degraded')).toBe(true);
      });
      expect(restore).toHaveBeenCalledTimes(1);
      expect(actor.getSnapshot().context.automaticRetries).toBe(0);

      await vi.advanceTimersByTimeAsync(AUTOMATIC_RETRY_DELAYS_MS[0] ?? 0);
      await vi.waitFor(() => {
        expect(restore).toHaveBeenCalledTimes(2);
      });
      await vi.waitFor(() => {
        expect(actor.getSnapshot().matches('degraded')).toBe(true);
      });
      expect(actor.getSnapshot().context.automaticRetries).toBe(1);

      // 第二次要等得更久：只过第一次的那一段还不再连。
      await vi.advanceTimersByTimeAsync(AUTOMATIC_RETRY_DELAYS_MS[0] ?? 0);
      expect(restore).toHaveBeenCalledTimes(2);
      await vi.advanceTimersByTimeAsync(AUTOMATIC_RETRY_DELAYS_MS[1] ?? 0);
      await vi.waitFor(() => {
        expect(actor.getSnapshot().matches('ready')).toBe(true);
      });
      expect(restore).toHaveBeenCalledTimes(3);
      expect(actor.getSnapshot().context.automaticRetries).toBe(0);
      actor.stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it('窗口回到前台时马上再连，不等退避到点', async () => {
    const restoreFailure: SessionFailure = {
      boundary: 'matrix',
      code: 'matrix.restore_failed',
      offline: false,
      retryable: true,
    };
    const restore = vi
      .fn<MatrixGateway['restore']>()
      .mockResolvedValueOnce(err(restoreFailure))
      .mockResolvedValue(ok({ connection: connection(), kind: 'connected' }));
    const runtime = dependencies({ matrix: { restore } });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('degraded'));

    actor.send({ type: 'WAKE' });
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));
    expect(restore).toHaveBeenCalledTimes(2);
    actor.stop();
  });

  it('人点了“重新连接”又没连上：直接算过了安静的那几次，不再装作正在连接', async () => {
    const restore = vi.fn<MatrixGateway['restore']>().mockResolvedValue(
      err({
        boundary: 'matrix',
        code: 'matrix.restore_failed',
        offline: false,
        retryable: true,
      }),
    );
    const runtime = dependencies({ matrix: { restore } });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('degraded'));
    expect(actor.getSnapshot().context.automaticRetries).toBe(0);

    actor.send({ type: 'RETRY' });
    await waitFor(
      actor,
      (snapshot) => snapshot.matches('degraded') && restore.mock.calls.length === 2,
    );
    expect(actor.getSnapshot().context.automaticRetries).toBe(QUIET_AUTOMATIC_RETRIES);
    actor.stop();
  });

  it('再连也多半一样的错不自己再连，回到前台也不连，等人点', async () => {
    vi.useFakeTimers();
    try {
      const restore = vi.fn<MatrixGateway['restore']>().mockResolvedValue(
        err({
          boundary: 'matrix',
          code: 'matrix.login_exchange_failed',
          offline: false,
          retryable: true,
        }),
      );
      const runtime = dependencies({ matrix: { restore } });
      const actor = createActor(createSessionMachine(runtime.value)).start();
      await vi.waitFor(() => {
        expect(actor.getSnapshot().matches('degraded')).toBe(true);
      });

      actor.send({ type: 'WAKE' });
      await vi.advanceTimersByTimeAsync(5 * 60_000);
      expect(restore).toHaveBeenCalledTimes(1);
      expect(actor.getSnapshot().matches('degraded')).toBe(true);
      actor.stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it('控制面健康恢复不会掩盖 Matrix 故障', async () => {
    const matrixFailure: SessionFailure = {
      boundary: 'matrix',
      code: 'matrix.restore_failed',
      offline: false,
      retryable: true,
    };
    const runtime = dependencies({
      matrix: { restore: () => Promise.resolve(err(matrixFailure)) },
    });
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('degraded'));

    actor.send({ type: 'CONTROL_HEALTHY' });

    expect(actor.getSnapshot().matches('degraded')).toBe(true);
    expect(actor.getSnapshot().context.failure).toEqual(matrixFailure);
    actor.stop();
  });

  it('控制面不可达降级期间发生 Matrix 重连恢复时重新核对控制面会话而不留下失效的 controlStatus', async () => {
    const runtime = dependencies();
    const actor = createActor(createSessionMachine(runtime.value)).start();
    await waitFor(actor, (snapshot) => snapshot.matches('ready'));

    actor.send({
      type: 'CONTROL_DEGRADED',
      reachable: false,
      failure: {
        boundary: 'control-plane',
        code: 'control_plane.unreachable',
        offline: false,
        retryable: true,
      },
    });
    expect(actor.getSnapshot().matches('degraded')).toBe(true);
    expect(actor.getSnapshot().context.controlStatus).toBe('unavailable');

    actor.send({ type: 'MATRIX_INTERRUPTED' });
    expect(actor.getSnapshot().matches('reconnecting')).toBe(true);

    actor.send({ type: 'MATRIX_RESTORED' });
    const recovered = await waitFor(actor, (snapshot) => snapshot.matches('ready'));
    expect(recovered.context.controlStatus).toBe('ready');
    expect(recovered.context.failure).toBeNull();
    actor.stop();
  });
});
