import { assign, enqueueActions, fromCallback, fromPromise, setup } from 'xstate';

import type {
  AuthenticationMode,
  AuthenticationStartOutcome,
  MatrixConnection,
  SessionDependencies,
  SessionFailure,
  WebSession,
} from './session';
import { err, type Result } from '@/shared/result';
import { cleanupSession } from './session-cleanup';
import { authenticationCallbackFailure } from './authentication-callback';

export type AuthenticationTarget = 'control' | 'matrix';

/**
 * 要最近登录过的操作（删账户、删 Agent、撤销电脑、房间治理）认的窗口，和控制面默认的
 * `DEFAULT_RECENT_AUTHENTICATION_MILLIS` 一样。会话只在读的那一刻说“最近登录过”，之后不再读，
 * 各处的确认框却一直照它显示：从读到的那一刻起按页面自己的钟算，到点就改成没有。只会比服务器
 * 晚、不会比它早，电脑的钟不准也一样；晚的那一段由服务器拒了以后的通知补上（agent-room-ops#34）。
 */
export const RECENT_AUTHENTICATION_WINDOW_MS = 5 * 60 * 1_000;
const RECENT_AUTHENTICATION_EXPIRY = 'recent-authentication-expiry';

/**
 * 消息没连上、又是过一会儿能好的那几种（多半是电脑睡醒、手机从后台回来时网络还没通），
 * 会话自己再连，不等人点“重新连接”。只认下面这几个：别的可重试的错（登录换不成、退出没完成、
 * 想不到的异常）再连也多半一样，或者会去走登录，照旧等人。
 */
const AUTOMATIC_RETRY_CODES: ReadonlySet<string> = new Set([
  'matrix.crypto_initialization_failed',
  'matrix.desktop_session_unreachable',
  'matrix.initial_sync_failed',
  'matrix.initial_sync_timeout',
  'matrix.restore_failed',
  'matrix.restore_stuck',
  'matrix_session.rate_limited',
  'matrix_session.unavailable',
]);

/** 第几次自己再连之前等多久；用完以后一直按最后一个。 */
export const AUTOMATIC_RETRY_DELAYS_MS: readonly number[] = [2_000, 5_000, 10_000, 30_000, 60_000];

/** 头几次自己再连时界面照“正在连接”说，过了这几次才把错和按钮摆出来（后台照样接着连）。 */
export const QUIET_AUTOMATIC_RETRIES = 3;

/** 这个错会话自己会再连。 */
export function retriesAutomatically(failure: SessionFailure | null): boolean {
  return (
    failure !== null &&
    failure.boundary === 'matrix' &&
    failure.retryable &&
    AUTOMATIC_RETRY_CODES.has(failure.code)
  );
}

export type SessionContext = {
  readonly authenticationMode: AuthenticationMode;
  readonly authenticationTarget: AuthenticationTarget;
  /**
   * 上次连上以后自己再连了几次，连上就从零算。人点了“重新连接”至少记成
   * {@link QUIET_AUTOMATIC_RETRIES} 次：他正看着，再没连上就直接说，不再装作正在连接。
   */
  readonly automaticRetries: number;
  readonly connection: MatrixConnection | null;
  readonly controlStatus: 'checking' | 'ready' | 'unavailable' | 'unauthenticated';
  readonly failure: SessionFailure | null;
  readonly principal: WebSession | null;
  readonly resumePath: string | null;
  /** 换个账号登录：退出成功以后直接开始登录（`specs/sign-out/design.md`）。 */
  readonly switchingAccount: boolean;
};

export type SessionEvent =
  | {
      readonly type: 'CONTROL_DEGRADED';
      readonly failure: SessionFailure;
      readonly reachable: boolean;
    }
  | { readonly type: 'CONTROL_HEALTHY' }
  | { readonly type: 'LOGIN' }
  | { readonly type: 'LOGOUT' }
  | { readonly type: 'MATRIX_INTERRUPTED' }
  | { readonly type: 'MATRIX_RESTORED' }
  | { readonly type: 'OFFLINE' }
  | { readonly type: 'ONLINE' }
  | { readonly type: 'RECENT_AUTHENTICATION_EXPIRED' }
  | { readonly type: 'RETRY' }
  | { readonly type: 'SWITCH_ACCOUNT' }
  /** 窗口回到前台、页面又看得见了：自己再连的那几种不用等下一次，马上再连。 */
  | { readonly type: 'WAKE' };

type ControlSessionOutcome =
  | { readonly kind: 'authenticated'; readonly session: WebSession }
  | { readonly kind: 'failure'; readonly failure: SessionFailure }
  | { readonly kind: 'unauthenticated' };

const unexpectedFailure: SessionFailure = {
  boundary: 'browser',
  code: 'session.unexpected_failure',
  offline: false,
  retryable: true,
};

export function createSessionMachine(dependencies: SessionDependencies) {
  const loadControlSession = fromPromise(async (): Promise<ControlSessionOutcome> => {
    const result = await dependencies.controlPlane.readSession();
    if (result.ok) {
      return { kind: 'authenticated', session: result.value };
    }
    return result.error.code === 'authentication.session_required'
      ? { kind: 'unauthenticated' }
      : { failure: result.error, kind: 'failure' };
  });

  const restoreMatrix = fromPromise<
    Awaited<ReturnType<SessionDependencies['matrix']['restore']>>,
    { readonly principal: WebSession | null }
  >(async ({ input }) => {
    const principal = input.principal;
    return principal === null
      ? err(unexpectedFailure)
      : await dependencies.matrix.restore(principal.matrixUserId);
  });

  const authenticate = fromPromise<
    Result<AuthenticationStartOutcome, SessionFailure>,
    {
      readonly mode: AuthenticationMode;
      readonly returnPath: string;
      readonly switchingAccount: boolean;
      readonly target: AuthenticationTarget;
    }
  >(async ({ input }) => {
    if (input.target === 'control') {
      // 换账号时要能填别的账户：桌面端平时拿系统浏览器里已有的网页登录换，那份还是原来的账户。
      return input.switchingAccount
        ? await dependencies.controlPlane.beginAuthentication(input.returnPath, 'reauthenticate')
        : await dependencies.controlPlane.beginAuthentication(input.returnPath);
    }
    return await dependencies.matrix.beginAuthentication(input.returnPath, input.mode);
  });

  const synchronize = fromPromise<
    Result<void, SessionFailure>,
    { readonly connection: MatrixConnection | null }
  >(async ({ input }) => {
    const connection = input.connection;
    return connection === null ? err(unexpectedFailure) : await connection.waitUntilPrepared();
  });

  const signOut = fromPromise(() => cleanupSession(dependencies));

  const watchReauthentication = fromCallback<SessionEvent>(
    ({ sendBack }) =>
      dependencies.reauthentication?.subscribe(() => {
        sendBack({ type: 'RECENT_AUTHENTICATION_EXPIRED' });
      }) ?? (() => undefined),
  );

  return setup({
    types: {
      context: {} as SessionContext,
      events: {} as SessionEvent,
    },
    actors: {
      authenticate,
      loadControlSession,
      restoreMatrix,
      signOut,
      synchronize,
      watchReauthentication,
    },
    actions: {
      expireRecentAuthentication: assign({
        principal: ({ context }) =>
          context.principal === null
            ? null
            : { ...context.principal, recentlyAuthenticated: false },
      }),
      // 每读到一次会话重新起算；读到的不是“最近登录过”就不用等。
      scheduleRecentAuthenticationExpiry: enqueueActions(({ context, enqueue }) => {
        enqueue.cancel(RECENT_AUTHENTICATION_EXPIRY);
        if (context.principal?.recentlyAuthenticated === true) {
          enqueue.raise(
            { type: 'RECENT_AUTHENTICATION_EXPIRED' },
            { delay: RECENT_AUTHENTICATION_WINDOW_MS, id: RECENT_AUTHENTICATION_EXPIRY },
          );
        }
      }),
      automaticAuthentication: assign({ authenticationMode: 'automatic' }),
      countAutomaticRetry: assign({
        automaticRetries: ({ context }) => context.automaticRetries + 1,
      }),
      resetAutomaticRetries: assign({ automaticRetries: 0 }),
      markManualRetry: assign({
        automaticRetries: ({ context }) =>
          Math.max(context.automaticRetries, QUIET_AUTOMATIC_RETRIES),
      }),
      interactiveAuthentication: assign({ authenticationMode: 'interactive' }),
      clearFailure: assign({ failure: null }),
      clearPrivateState: () => {
        dependencies.privateState.clear();
      },
      clearResumePath: assign({ resumePath: null }),
      clearSession: assign({
        authenticationMode: 'automatic',
        authenticationTarget: 'control',
        connection: null,
        controlStatus: 'unauthenticated',
        failure: null,
        principal: null,
        resumePath: null,
      }),
      invalidatePrivateState: () => {
        dependencies.matrix.disconnect();
        dependencies.privateState.clear();
      },
      setControlUnavailable: assign({ controlStatus: 'unavailable' }),
      resumeRequestedRoute: ({ context }) => {
        if (authenticationCallbackFailure(dependencies.browser.currentPath()) !== null) return;
        const requested = context.resumePath ?? dependencies.browser.currentPath();
        const destination = /^\/connect(?:[?#]|$)/u.test(requested) ? '/rooms' : requested;
        dependencies.browser.replacePath(destination);
      },
      setControlFailure: assign({
        // 依赖健康报告不能撤销已经验证的云端账户访问能力。
        controlStatus: ({ context, event }) =>
          event.type === 'CONTROL_DEGRADED' && event.reachable
            ? context.controlStatus
            : 'unavailable',
        failure: ({ event }) =>
          event.type === 'CONTROL_DEGRADED' ? event.failure : unexpectedFailure,
      }),
      setNavigationFailure: assign({
        failure: {
          boundary: 'browser',
          code: 'browser.authentication_navigation_stalled',
          offline: false,
          retryable: true,
        },
      }),
      setUnexpectedFailure: assign({ failure: unexpectedFailure }),
    },
    guards: {
      retriesAutomatically: ({ context }) =>
        context.principal !== null && retriesAutomatically(context.failure),
    },
    delays: {
      automaticRetry: ({ context }) =>
        AUTOMATIC_RETRY_DELAYS_MS[
          Math.min(context.automaticRetries, AUTOMATIC_RETRY_DELAYS_MS.length - 1)
        ] ?? 60_000,
    },
  }).createMachine({
    id: 'web-session',
    initial: dependencies.browser.isOnline() ? 'booting' : 'offline',
    context: {
      authenticationMode: 'automatic',
      authenticationTarget: 'control',
      automaticRetries: 0,
      connection: null,
      controlStatus: 'checking',
      failure: null,
      principal: null,
      resumePath: null,
      switchingAccount: false,
    },
    invoke: { id: 'watch-reauthentication', src: 'watchReauthentication' },
    on: {
      LOGOUT: { target: '.signingOut', actions: assign({ switchingAccount: false }) },
      RECENT_AUTHENTICATION_EXPIRED: { actions: 'expireRecentAuthentication' },
      SWITCH_ACCOUNT: { target: '.signingOut', actions: assign({ switchingAccount: true }) },
    },
    states: {
      booting: {
        entry: assign({ controlStatus: 'checking' }),
        invoke: {
          id: 'load-control-session',
          src: 'loadControlSession',
          onDone: [
            {
              guard: ({ event }) =>
                event.output.kind === 'authenticated' &&
                authenticationCallbackFailure(dependencies.browser.currentPath()) !== null,
              target: 'degraded',
              actions: [
                assign({
                  controlStatus: 'ready',
                  principal: ({ event }) =>
                    event.output.kind === 'authenticated' ? event.output.session : null,
                  failure: {
                    boundary: 'identity',
                    code: 'authentication.callback_failed',
                    offline: false,
                    retryable: true,
                  },
                }),
                'scheduleRecentAuthenticationExpiry',
              ],
            },
            {
              guard: ({ event }) => event.output.kind === 'authenticated',
              target: 'restoring',
              actions: [
                ({ context, event }) => {
                  if (
                    event.output.kind === 'authenticated' &&
                    context.principal?.principalId !== event.output.session.principalId
                  ) {
                    dependencies.matrix.disconnect();
                    dependencies.privateState.clear();
                  }
                },
                assign({
                  controlStatus: 'ready',
                  failure: null,
                  principal: ({ event }) => {
                    return event.output.kind === 'authenticated' ? event.output.session : null;
                  },
                }),
                'scheduleRecentAuthenticationExpiry',
              ],
            },
            {
              guard: ({ event }) => event.output.kind === 'unauthenticated',
              target: 'invalidating',
            },
            {
              guard: ({ event }) => event.output.kind === 'failure' && event.output.failure.offline,
              target: 'offline',
              actions: assign({
                controlStatus: 'unavailable',
                failure: ({ event }) =>
                  event.output.kind === 'failure' ? event.output.failure : unexpectedFailure,
              }),
            },
            {
              target: 'degraded',
              actions: assign({
                controlStatus: 'unavailable',
                failure: ({ event }) =>
                  event.output.kind === 'failure' ? event.output.failure : unexpectedFailure,
              }),
            },
          ],
          onError: {
            target: 'degraded',
            actions: ['setUnexpectedFailure', 'setControlUnavailable'],
          },
        },
        on: { OFFLINE: 'offline' },
      },
      unauthenticated: {
        on: {
          LOGIN: {
            target: 'authenticating',
            actions: 'interactiveAuthentication',
          },
          OFFLINE: 'offline',
          RETRY: { target: 'booting', actions: 'interactiveAuthentication' },
        },
      },
      authenticating: {
        exit: assign({ switchingAccount: false }),
        invoke: {
          id: 'authenticate-session',
          src: 'authenticate',
          input: ({ context }) => ({
            mode: context.authenticationMode,
            returnPath: dependencies.browser.currentPath(),
            switchingAccount: context.switchingAccount,
            target: context.authenticationTarget,
          }),
          onDone: [
            {
              guard: ({ event }) =>
                event.output.ok && event.output.value.kind === 'session-established',
              target: 'booting',
              actions: ['clearFailure', 'automaticAuthentication'],
            },
            {
              guard: ({ event }) =>
                event.output.ok && event.output.value.kind === 'browser-navigation',
              target: 'awaitingBrowserNavigation',
            },
            {
              guard: ({ event }) => !event.output.ok && event.output.error.offline,
              target: 'offline',
              actions: assign({
                failure: ({ event }) => (event.output.ok ? null : event.output.error),
              }),
            },
            {
              guard: ({ event }) => !event.output.ok,
              target: 'degraded',
              actions: assign({
                failure: ({ event }) => (event.output.ok ? null : event.output.error),
              }),
            },
          ],
          onError: {
            target: 'degraded',
            actions: 'setUnexpectedFailure',
          },
        },
        // 人点了“重新开始登录”：按交互方式重来。还按自动方式的话，上一次没走完的登录留下的记号
        // 会把这次挡成“登录被打断”，要再点一次“重新连接”才真的重来。
        on: {
          OFFLINE: 'offline',
          RETRY: { target: 'booting', actions: 'interactiveAuthentication' },
        },
      },
      awaitingBrowserNavigation: {
        after: {
          10_000: {
            actions: 'setNavigationFailure',
            target: 'degraded',
          },
        },
        on: {
          OFFLINE: 'offline',
          RETRY: { target: 'booting', actions: 'interactiveAuthentication' },
        },
      },
      restoring: {
        entry: assign({ connection: null }),
        invoke: {
          id: 'restore-matrix-session',
          src: 'restoreMatrix',
          input: ({ context }) => ({ principal: context.principal }),
          onDone: [
            {
              guard: ({ event }) => event.output.ok && event.output.value.kind === 'connected',
              target: 'syncing',
              actions: assign({
                connection: ({ event }) => {
                  return event.output.ok && event.output.value.kind === 'connected'
                    ? event.output.value.connection
                    : null;
                },
                failure: null,
                resumePath: ({ event }) => {
                  return event.output.ok && event.output.value.kind === 'connected'
                    ? (event.output.value.returnPath ?? null)
                    : null;
                },
              }),
            },
            {
              guard: ({ event }) =>
                event.output.ok && event.output.value.kind === 'authentication-required',
              target: 'authenticating',
              actions: assign({
                authenticationTarget: () => {
                  return 'matrix' as const;
                },
                failure: null,
              }),
            },
            {
              guard: ({ event }) => !event.output.ok && event.output.error.offline,
              target: 'offline',
              actions: assign({
                failure: ({ event }) => (event.output.ok ? null : event.output.error),
              }),
            },
            {
              target: 'degraded',
              actions: assign({
                failure: ({ event }) => (event.output.ok ? unexpectedFailure : event.output.error),
              }),
            },
          ],
          onError: {
            target: 'degraded',
            actions: 'setUnexpectedFailure',
          },
        },
        on: { OFFLINE: 'offline' },
      },
      syncing: {
        invoke: {
          id: 'synchronize-matrix',
          src: 'synchronize',
          input: ({ context }) => ({ connection: context.connection }),
          onDone: [
            { guard: ({ event }) => event.output.ok, target: 'ready' },
            {
              guard: ({ event }) => !event.output.ok && event.output.error.offline,
              target: 'offline',
              actions: assign({
                failure: ({ event }) => (event.output.ok ? null : event.output.error),
              }),
            },
            {
              target: 'degraded',
              actions: assign({
                failure: ({ event }) => (event.output.ok ? unexpectedFailure : event.output.error),
              }),
            },
          ],
          onError: {
            target: 'degraded',
            actions: 'setUnexpectedFailure',
          },
        },
        on: { OFFLINE: 'offline' },
      },
      ready: {
        entry: [
          'clearFailure',
          'resumeRequestedRoute',
          'clearResumePath',
          'automaticAuthentication',
          'resetAutomaticRetries',
        ],
        on: {
          CONTROL_DEGRADED: { target: 'degraded', actions: 'setControlFailure' },
          MATRIX_INTERRUPTED: 'reconnecting',
          OFFLINE: 'offline',
          RETRY: { target: 'restoring', actions: 'interactiveAuthentication' },
        },
      },
      degraded: {
        // 电脑睡醒、手机从后台回来时第一次再连常常赶在网络通之前，以前就停在这里等人点
        // “重新连接”。过一会儿能好的那几种自己再连：越往后等得越久，窗口回到前台、网络
        // 回来了马上再连。走 booting 而不是直接 restoring：先核对一遍账户登录还在。
        after: {
          automaticRetry: {
            guard: 'retriesAutomatically',
            target: 'booting',
            actions: ['automaticAuthentication', 'countAutomaticRetry'],
          },
        },
        on: {
          CONTROL_HEALTHY: [
            {
              guard: ({ context }) => context.failure?.boundary === 'control-plane',
              target: 'booting',
            },
          ],
          LOGIN: {
            target: 'authenticating',
            actions: 'interactiveAuthentication',
          },
          MATRIX_INTERRUPTED: 'reconnecting',
          OFFLINE: 'offline',
          ONLINE: {
            guard: 'retriesAutomatically',
            target: 'booting',
            actions: ['automaticAuthentication', 'countAutomaticRetry'],
          },
          RETRY: {
            target: 'booting',
            actions: ['interactiveAuthentication', 'markManualRetry'],
          },
          WAKE: {
            guard: 'retriesAutomatically',
            target: 'booting',
            actions: ['automaticAuthentication', 'countAutomaticRetry'],
          },
        },
      },
      reconnecting: {
        after: { 1_200: 'restoring' },
        on: {
          CONTROL_DEGRADED: { target: 'degraded', actions: 'setControlFailure' },
          MATRIX_RESTORED: [
            {
              guard: ({ context }) => context.controlStatus === 'ready' && context.failure === null,
              target: 'ready',
            },
            {
              target: 'booting',
            },
          ],
          OFFLINE: 'offline',
          RETRY: { target: 'restoring', actions: 'interactiveAuthentication' },
        },
      },
      offline: {
        entry: ['setControlUnavailable', 'automaticAuthentication'],
        on: {
          ONLINE: 'booting',
          RETRY: { target: 'booting', actions: 'interactiveAuthentication' },
        },
      },
      signingOut: {
        // logout 自行停止连接并在清理完成前持有设备锁，避免其他窗口提前打开加密库。
        entry: ['clearPrivateState', 'clearSession'],
        on: { LOGOUT: {}, SWITCH_ACCOUNT: {} },
        invoke: {
          id: 'sign-out',
          src: 'signOut',
          onDone: [
            {
              // 服务器退出时连身份服务的登录一起结束了，这次登录给的是能填别的账户的登录页。
              guard: ({ context, event }) => event.output.ok && context.switchingAccount,
              target: 'authenticating',
              actions: 'interactiveAuthentication',
            },
            { guard: ({ event }) => event.output.ok, target: 'unauthenticated' },
            {
              target: 'signOutFailed',
              actions: assign({
                failure: ({ event }) => (event.output.ok ? null : event.output.error),
              }),
            },
          ],
          onError: { target: 'signOutFailed', actions: 'setUnexpectedFailure' },
        },
      },
      invalidating: {
        // 云端登录到期必须隔离界面，但不应注销独立的 Matrix 设备和加密历史。
        // 再次登录后仍由 restore(expectedUserId) 校验账户；只有主动退出才撤销凭据。
        entry: ['invalidatePrivateState', 'clearSession'],
        always: 'unauthenticated',
      },
      signOutFailed: {
        on: { RETRY: 'signingOut' },
      },
    },
  });
}

export type SessionMachine = ReturnType<typeof createSessionMachine>;
