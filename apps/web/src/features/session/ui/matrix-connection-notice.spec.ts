import { describe, expect, it } from 'vitest';

import type { MatrixConnection, SessionFailure, WebSession } from '../domain/session';
import type { SessionContext } from '../domain/session-machine';
import { matrixConnectionNotice } from './matrix-connection-notice';

const principal: WebSession = {
  authenticatedAtUnixMs: 1_700_000_000_000,
  displayName: 'Local Developer',
  expiresAtUnixMs: 1_700_028_800_000,
  locale: 'zh-CN',
  matrixUserId: '@user-0123456789abcdef:matrix.agent-room.test',
  principalId: '018c251e-7b5a-7c7f-8a28-2de53f56a9a3',
  recentlyAuthenticated: true,
};

const connection: MatrixConnection = {
  deviceId: 'DESKTOPDEVICE',
  userId: principal.matrixUserId,
  disconnect: () => undefined,
  observe: () => () => undefined,
  waitUntilPrepared: () => Promise.reject(new Error('测试里不会用到')),
};

function failure(overrides: Partial<SessionFailure> = {}): SessionFailure {
  return {
    boundary: 'matrix',
    code: 'matrix.authentication_interrupted',
    offline: false,
    retryable: true,
    ...overrides,
  };
}

function context(overrides: Partial<SessionContext> = {}): SessionContext {
  return {
    authenticationMode: 'automatic',
    authenticationTarget: 'matrix',
    automaticRetries: 0,
    connection: null,
    controlStatus: 'ready',
    failure: null,
    principal,
    resumePath: null,
    switchingAccount: false,
    ...overrides,
  };
}

describe('消息没连上时怎么说', () => {
  it('没登录账户、消息已经连上时都不说', () => {
    expect(matrixConnectionNotice('degraded', context({ principal: null }))).toBeNull();
    expect(matrixConnectionNotice('ready', context({ connection }))).toBeNull();
  });

  it('正在恢复、同步、重连时只说正在连', () => {
    for (const state of ['booting', 'restoring', 'syncing', 'reconnecting'] as const) {
      expect(matrixConnectionNotice(state, context())).toEqual({ kind: 'connecting' });
    }
  });

  it('登录 Matrix 时算正在连：网页端整页跳走之前、桌面端等控制面发的时候都一样', () => {
    expect(matrixConnectionNotice('authenticating', context())).toEqual({
      kind: 'connecting',
    });
    expect(matrixConnectionNotice('awaitingBrowserNavigation', context())).toEqual({
      kind: 'connecting',
    });
    expect(
      matrixConnectionNotice('authenticating', context({ authenticationTarget: 'control' })),
    ).toBeNull();
  });

  it('上次连接没走完：说消息没连上，给“重新连接”', () => {
    expect(matrixConnectionNotice('degraded', context({ failure: failure() }))).toEqual({
      kind: 'actionRequired',
      action: 'retry',
      actionKey: 'connection.action.reconnect',
      failureKey: 'connection.state.failure.connectionInterrupted',
    });
  });

  it('会话自己在再连的那几种，头几次照“正在连接”说，之后才摆出错误和按钮', () => {
    const transient = failure({ code: 'matrix.restore_failed' });
    expect(
      matrixConnectionNotice('degraded', context({ failure: transient, automaticRetries: 0 })),
    ).toEqual({ kind: 'connecting' });
    expect(
      matrixConnectionNotice('degraded', context({ failure: transient, automaticRetries: 2 })),
    ).toEqual({ kind: 'connecting' });
    expect(
      matrixConnectionNotice('degraded', context({ failure: transient, automaticRetries: 3 })),
    ).toMatchObject({ kind: 'actionRequired', action: 'retry' });
  });

  it('要重新登录时给“登录”，重的动作（退出登录）留给连接页', () => {
    expect(matrixConnectionNotice('unauthenticated', context())).toMatchObject({
      kind: 'actionRequired',
      action: 'login',
      actionKey: 'connection.action.loginMatrix',
    });
    expect(
      matrixConnectionNotice(
        'degraded',
        context({ failure: failure({ code: 'matrix.identity_mismatch', retryable: false }) }),
      ),
    ).toEqual({
      kind: 'actionRequired',
      action: null,
      actionKey: null,
      failureKey: 'connection.state.failure.identityMismatch',
    });
  });

  it('只是控制面出错、消息还连着时，不算消息没连上', () => {
    expect(
      matrixConnectionNotice(
        'degraded',
        context({
          connection,
          failure: failure({ boundary: 'control-plane', code: 'control_plane.readiness_degraded' }),
        }),
      ),
    ).toBeNull();
  });
});
