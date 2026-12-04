import { queryOptions, useQuery } from '@tanstack/react-query';

import { err } from '@/shared/result';

import type { PushRoomLevelGateway } from '../domain/push';

/** 测试和夹具里没有这项服务时不去问；查询本来也不会跑。 */
const unavailable = { code: 'push.unavailable', retryable: false } as const;

export const pushConfigQueryKey = ['push', 'config'] as const;
export const roomPushLevelQueryKey = (roomId: string) => ['push', 'room-level', roomId] as const;

/** 部署开没开推送：没开时房间设置里没有“推送”一节。 */
export function usePushAvailable(gateway: PushRoomLevelGateway | undefined) {
  return useQuery(
    queryOptions({
      enabled: gateway !== undefined,
      queryKey: pushConfigQueryKey,
      queryFn: async () => (gateway === undefined ? err(unavailable) : await gateway.config()),
      networkMode: 'always',
      retry: false,
      staleTime: 5 * 60_000,
    }),
  );
}

/** 这间房在手机上推什么（specs/ios-app/push.md“每个房间推什么”）。别的设备改了随下一次打开设置重读。 */
export function useRoomPushLevel(gateway: PushRoomLevelGateway | undefined, roomId: string) {
  return useQuery(
    queryOptions({
      enabled: gateway !== undefined,
      queryKey: roomPushLevelQueryKey(roomId),
      queryFn: async () =>
        gateway === undefined ? err(unavailable) : await gateway.roomLevel(roomId),
      networkMode: 'always',
      retry: false,
      staleTime: 0,
    }),
  );
}
