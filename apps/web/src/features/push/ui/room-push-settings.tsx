import { Banner, Button, Spinner } from '@agent-room/ui-system';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { RefreshCw } from 'lucide-react';
import { useId } from 'react';
import { useTranslation } from 'react-i18next';

import { usePersonalWorkspace } from '@/features/personal-workspace/ui/personal-workspace-provider';
import type { Result } from '@/shared/result';

import { roomPushLevelQueryKey, useRoomPushLevel } from '../data/room-push-queries';
import {
  pushRoomLevels,
  type PushFailure,
  type PushRoomLevel,
  type PushRoomLevelGateway,
  type RoomPushLevel,
} from '../domain/push';

import './room-push-settings.css';

export type RoomPushSettingsProps = {
  readonly gateway: PushRoomLevelGateway;
  /** Matrix 房间号：档按它存。 */
  readonly roomId: string;
};

type LevelResult = Result<RoomPushLevel, PushFailure>;

/**
 * 房间设置的“推送”一节（specs/ios-app/push.md“每个房间推什么”）：这间房在手机上推什么，三档单选，点了马上存。
 * 设置跟着账户走，登记过的每台手机都照它推。开着免打扰（个人工作区的 `mute`）时什么都不推，说一声、给一个
 * “取消免打扰”。
 */
export function RoomPushSettings({ gateway, roomId }: RoomPushSettingsProps) {
  const { t } = useTranslation();
  const headingId = useId();
  const state = useRoomPushLevel(gateway, roomId);

  let content;
  if (state.isPending) {
    content = (
      <p className="room-push__note" role="status">
        <Spinner />
        {t('roomPush.loading')}
      </p>
    );
  } else if (state.isError || !state.data.ok) {
    content = (
      <>
        <Banner tone="warning">
          {t(
            state.data?.ok === false && state.data.error.code === 'push.room_unknown'
              ? 'roomPush.error.room_unknown'
              : 'roomPush.error.load',
          )}
        </Banner>
        <Button
          className="room-push__retry"
          icon={<RefreshCw aria-hidden="true" />}
          onClick={() => void state.refetch()}
          size="compact"
          tone="quiet"
        >
          {t('roomPush.retry')}
        </Button>
      </>
    );
  } else {
    content = <LevelChoices gateway={gateway} roomId={roomId} view={state.data.value} />;
  }

  return (
    <section aria-labelledby={headingId} className="room-push">
      <h3 id={headingId}>{t('roomPush.title')}</h3>
      <p className="room-push__note">{t('roomPush.detail')}</p>
      <MutedNotice roomId={roomId} />
      {content}
    </section>
  );
}

function LevelChoices({
  gateway,
  roomId,
  view,
}: RoomPushSettingsProps & { readonly view: RoomPushLevel }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const statusId = useId();
  const update = useMutation({
    mutationFn: async (level: PushRoomLevel) => await gateway.setRoomLevel(roomId, level),
    onSuccess: (result) => {
      if (result.ok) queryClient.setQueryData<LevelResult>(roomPushLevelQueryKey(roomId), result);
    },
  });
  // 存的时候先照点的那一档显示；没存成退回服务器说的那一档。
  const shown = update.isPending ? update.variables : view.level;
  const failed = update.data?.ok === false || update.isError;
  let status: string | null = null;
  if (update.isPending) status = t('roomPush.saving');
  else if (failed) status = null;
  else if (update.data?.ok === true) status = t('roomPush.saved');

  return (
    <>
      <fieldset aria-describedby={statusId} className="room-push__choices">
        <legend>{t('roomPush.legend')}</legend>
        {pushRoomLevels.map((level) => (
          <label key={level}>
            <input
              checked={shown === level}
              disabled={update.isPending}
              name={`room-push-${roomId}`}
              onChange={() => {
                update.reset();
                update.mutate(level);
              }}
              type="radio"
              value={level}
            />
            <span>
              <strong>
                {t(`roomPush.level.${level}.label`)}
                {level === view.defaultLevel ? (
                  <span className="room-push__default">{t('roomPush.default')}</span>
                ) : null}
              </strong>
              <small>{t(`roomPush.level.${level}.detail`)}</small>
            </span>
          </label>
        ))}
      </fieldset>
      <p aria-live="polite" className="room-push__status" id={statusId}>
        {status}
      </p>
      {failed ? <Banner tone="danger">{t('roomPush.error.save')}</Banner> : null}
    </>
  );
}

/** 开着免打扰时这里的档不起作用：说一声，给一个“取消免打扰”（和收件箱、子房间“⋯”里是同一个开关）。 */
function MutedNotice({ roomId }: { readonly roomId: string }) {
  const { t } = useTranslation();
  const personal = usePersonalWorkspace();
  if (personal?.snapshot.index.muted.has(roomId) !== true) return null;
  return (
    <Banner
      action={
        <Button
          onClick={() => {
            personal.change({ kind: 'mute', id: roomId, value: false });
          }}
          size="compact"
          tone="ghost"
        >
          {t('roomPush.muted.unmute')}
        </Button>
      }
      role={null}
      title={t('roomPush.muted.title')}
      tone="info"
    >
      {t('roomPush.muted.detail')}
    </Banner>
  );
}
