import { Button } from '@agent-room/ui-system';
import { Ellipsis, Flag, ShieldBan } from 'lucide-react';
import { useContext, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import type { RoomMessageSignal } from '@/features/messages/domain/message';
import { RoomDeskMenu } from '@/features/lobby/ui/room-desk-menu';
import { MessageReportDialog } from '@/features/moderation/ui/message-report-control';
import { MessageSafetyContext, type MessageSafety } from '@/features/moderation/ui/message-safety';

import './message-safety-menu.css';

/** 这一句给不给“更多”：房间页给了这间房的、是别人说的、还在的。 */
export function messageSafetyFor(
  safety: MessageSafety | null,
  message: RoomMessageSignal,
  own: boolean,
): MessageSafety | null {
  return safety !== null &&
    !own &&
    safety.roomId === message.roomId &&
    message.lifecycle === 'active'
    ? safety
    : null;
}

/**
 * 对话里别人说的一句后面的“更多”：举报这一句、屏蔽发它的人（`specs/ios-app/app-store.md` 第 2 步）。
 * 菜单是 `RoomDeskMenu`；举报打开现成的举报对话框，屏蔽先在菜单里问一句。
 */
export function MessageSafetyMenu({
  message,
  own,
}: {
  readonly message: RoomMessageSignal;
  readonly own: boolean;
}) {
  const { t } = useTranslation();
  const safety = messageSafetyFor(useContext(MessageSafetyContext), message, own);
  const anchor = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const [reporting, setReporting] = useState(false);
  if (safety === null) return null;
  const name = message.actor.displayName;
  return (
    <>
      <button
        aria-expanded={open}
        aria-haspopup="dialog"
        aria-label={t('moderation.messageMenu.open', { name })}
        className="conversation-message__action"
        onClick={() => {
          setOpen(true);
        }}
        ref={anchor}
        title={t('moderation.messageMenu.open', { name })}
        type="button"
      >
        <Ellipsis aria-hidden="true" />
      </button>
      {open ? (
        <RoomDeskMenu
          anchor={anchor}
          label={t('moderation.messageMenu.open', { name })}
          onClose={() => {
            setOpen(false);
          }}
        >
          <MenuBody
            message={message}
            onClose={() => {
              setOpen(false);
            }}
            onReport={() => {
              setOpen(false);
              setReporting(true);
            }}
            safety={safety}
          />
        </RoomDeskMenu>
      ) : null}
      {reporting ? (
        <MessageReportDialog
          catalogId={safety.catalogId}
          gateway={safety.moderation}
          message={message}
          onClose={() => {
            setReporting(false);
          }}
        />
      ) : null}
    </>
  );
}

function MenuBody({
  message,
  onClose,
  onReport,
  safety,
}: {
  readonly message: RoomMessageSignal;
  readonly onClose: () => void;
  readonly onReport: () => void;
  readonly safety: MessageSafety;
}) {
  const { t } = useTranslation();
  const body = useRef<HTMLDivElement>(null);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const name = message.actor.displayName;

  // 换到“问一句”时焦点放到“取消”，回来时放回“屏蔽”那一项。
  useEffect(() => {
    body.current
      ?.querySelector<HTMLElement>(confirming ? '[data-first]' : '[data-opens="block"]')
      ?.focus();
  }, [confirming]);

  const block = (): void => {
    setBusy(true);
    setFailure(null);
    void (async () => {
      const result = await safety.block(message);
      setBusy(false);
      if (result.ok) onClose();
      else setFailure(result.error.code);
    })();
  };

  return (
    <div className="message-safety-menu" ref={body}>
      {confirming ? (
        <div
          aria-label={t('moderation.messageMenu.blockTitle', { name })}
          className="message-safety-menu__confirm"
          role="group"
        >
          <strong>{t('moderation.messageMenu.blockTitle', { name })}</strong>
          <p>
            {t(
              message.actor.kind === 'agent'
                ? 'moderation.messageMenu.blockAgentDetail'
                : 'moderation.messageMenu.blockPersonDetail',
            )}
          </p>
          {failure === null ? null : (
            <p className="message-safety-menu__failure" role="alert">
              <span>{t('moderation.messageMenu.blockFailed')}</span>
              <code>{failure}</code>
            </p>
          )}
          <div className="message-safety-menu__actions">
            <Button
              data-first=""
              disabled={busy}
              onClick={() => {
                setFailure(null);
                setConfirming(false);
              }}
              size="compact"
              tone="quiet"
            >
              {t('moderation.messageMenu.cancel')}
            </Button>
            <Button disabled={busy} onClick={block} size="compact" tone="alert">
              {t('moderation.messageMenu.block', { name })}
            </Button>
          </div>
        </div>
      ) : (
        <ul className="room-desk-menu__items">
          <li>
            <button
              aria-haspopup="dialog"
              className="room-desk-menu__item"
              onClick={onReport}
              type="button"
            >
              <Flag aria-hidden="true" />
              <span>{t('moderation.messageMenu.report')}</span>
            </button>
          </li>
          <li>
            <button
              className="room-desk-menu__item"
              data-opens="block"
              onClick={() => {
                setConfirming(true);
              }}
              type="button"
            >
              <ShieldBan aria-hidden="true" />
              <span>{t('moderation.messageMenu.block', { name })}</span>
            </button>
          </li>
        </ul>
      )}
    </div>
  );
}
