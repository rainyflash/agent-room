import { useMachine } from '@xstate/react';
import { createContext, useContext, useEffect, useMemo, type PropsWithChildren } from 'react';
import type { SnapshotFrom } from 'xstate';

import {
  createSessionMachine,
  type SessionEvent,
  type SessionMachine,
} from '@/features/session/domain/session-machine';
import type { SessionDependencies } from '@/features/session/domain/session';

type SessionContextValue = {
  readonly send: (event: SessionEvent) => void;
  readonly snapshot: SnapshotFrom<SessionMachine>;
};

const SessionReactContext = createContext<SessionContextValue | null>(null);

export type SessionProviderProps = PropsWithChildren<{
  readonly dependencies: SessionDependencies;
}>;

export function SessionProvider({ children, dependencies }: SessionProviderProps) {
  const machine = useMemo(() => createSessionMachine(dependencies), [dependencies]);
  const [snapshot, send] = useMachine(machine);

  useEffect(() => {
    const handleOffline = (): void => {
      send({ type: 'OFFLINE' });
    };
    const handleOnline = (): void => {
      send({ type: 'ONLINE' });
    };
    // 窗口回到前台、页面又看得见了（电脑睡醒、手机从后台回来），消息没连上的话马上再连一次。
    const handleWake = (): void => {
      if (document.visibilityState === 'visible') send({ type: 'WAKE' });
    };
    window.addEventListener('offline', handleOffline);
    window.addEventListener('online', handleOnline);
    window.addEventListener('focus', handleWake);
    window.addEventListener('pageshow', handleWake);
    document.addEventListener('visibilitychange', handleWake);
    return () => {
      window.removeEventListener('offline', handleOffline);
      window.removeEventListener('online', handleOnline);
      window.removeEventListener('focus', handleWake);
      window.removeEventListener('pageshow', handleWake);
      document.removeEventListener('visibilitychange', handleWake);
    };
  }, [send]);

  useEffect(() => {
    const connection = snapshot.context.connection;
    if (connection === null) {
      return undefined;
    }
    return connection.observe((status) => {
      const events: Partial<Record<typeof status, SessionEvent>> = {
        failed: { type: 'MATRIX_INTERRUPTED' },
        ready: { type: 'MATRIX_RESTORED' },
        reconnecting: { type: 'MATRIX_INTERRUPTED' },
        stopped: { type: 'MATRIX_INTERRUPTED' },
      };
      const event = events[status];
      if (event !== undefined) {
        send(event);
      }
    });
  }, [send, snapshot.context.connection]);

  const value = useMemo<SessionContextValue>(() => ({ send, snapshot }), [send, snapshot]);
  return <SessionReactContext.Provider value={value}>{children}</SessionReactContext.Provider>;
}

export function useSession(): SessionContextValue {
  const value = useContext(SessionReactContext);
  if (value === null) {
    throw new Error('SessionProvider is missing.');
  }
  return value;
}

/** 供可能渲染在 SessionProvider 之外的增强界面使用；没有会话时返回 null 而不是抛错。 */
export function useOptionalSession(): SessionContextValue | null {
  return useContext(SessionReactContext);
}
