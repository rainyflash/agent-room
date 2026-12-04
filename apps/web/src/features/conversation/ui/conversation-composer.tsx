import { Button } from '@agent-room/ui-system';
import { ArrowUp, AtSign, Reply, X } from 'lucide-react';
import { useEffect, useLayoutEffect, useState, type RefObject } from 'react';
import { AttachmentButton, AttachmentPreview, selectAttachment } from './attachment-picker';
import type { AttachmentFailure } from '../domain/conversation-attachment';
import './conversation-attachments.css';
import { useTranslation } from 'react-i18next';
import {
  maximumChatCharacters,
  maximumMentions,
  mentionsFull,
  type ConversationParticipant,
} from '@/features/conversation/domain/conversation';
import type { useConversationComposer } from '@/features/conversation/ui/use-conversation-composer';
import type { TypingNotifier } from '@/features/conversation/domain/typing';
import { useTypingNotice } from '@/features/conversation/ui/use-typing-notice';
import { LeadHint } from '@/features/agent-roles/ui/lead-hint';

export type ConversationComposerController = ReturnType<typeof useConversationComposer>;

/** @ 菜单里“所有人”这一项的值；Matrix 用户 ID 都以 @ 开头，撞不上。 */
const everyoneOption = 'everyone';

/** 字数到上限的九成才显示计数。 */
const nearCharacterLimit = Math.floor(maximumChatCharacters * 0.9);

// Soft keyboards have no Shift key, so on touch screens Enter makes a new line and the button sends.
function enterSends(): boolean {
  return typeof window.matchMedia !== 'function' || !window.matchMedia('(pointer: coarse)').matches;
}

// 输入框从一行起，随内容长高到 CSS 的 max-height 为止；面板变宽变窄时按新宽度重算。
function fitToContent(element: HTMLTextAreaElement | null): void {
  if (element === null) return;
  element.style.height = 'auto';
  element.style.height = `${String(element.scrollHeight)}px`;
}

function useAutoGrow(input: RefObject<HTMLTextAreaElement | null>, text: string): void {
  useLayoutEffect(() => {
    fitToContent(input.current);
  }, [input, text]);
  useEffect(() => {
    const element = input.current;
    if (element === null || typeof ResizeObserver === 'undefined') return;
    let width = element.clientWidth;
    const observer = new ResizeObserver(() => {
      if (element.clientWidth === width) return;
      width = element.clientWidth;
      fitToContent(element);
    });
    observer.observe(element);
    return () => {
      observer.disconnect();
    };
  }, [input]);
}

export function ConversationComposer({
  composer,
  roomId,
  participants,
  names,
  canSend,
  writesAllowed,
  input,
  typing,
  allowEveryone = false,
}: {
  readonly composer: ConversationComposerController;
  readonly roomId: string;
  readonly participants: readonly ConversationParticipant[];
  readonly names: ReadonlyMap<string, string>;
  readonly canSend: boolean;
  readonly writesAllowed: boolean;
  readonly input: RefObject<HTMLTextAreaElement | null>;
  /** 打字时告诉房间里的人；不给就不说。 */
  readonly typing?: TypingNotifier | undefined;
  /** 私人房间里 @ 菜单多一项“所有人”。 */
  readonly allowEveryone?: boolean;
}) {
  const { t } = useTranslation();
  const [fileFailure, setFileFailure] = useState<AttachmentFailure | 'oneFile' | null>(null);
  const { publication } = composer;
  const canEdit = composer.editable && writesAllowed;
  const pending = publication.matches('unknown') || publication.matches('acceptedBindingPending');
  const submitting = publication.matches('publishing') || publication.matches('reconciling');
  const failed = publication.matches('failed');
  const unavailable = publication.matches('identityUnavailable');
  const keyboardHint = enterSends() ? `chat-${roomId}-keyboard` : undefined;
  const characters = Array.from(composer.text).length;
  useAutoGrow(input, composer.text);
  useTypingNotice(typing, roomId, composer.text, canEdit && !submitting);
  return (
    <form
      className="conversation-panel__composer"
      onDragOver={(event) => {
        if (event.dataTransfer.types.includes('Files')) event.preventDefault();
      }}
      onDrop={(event) => {
        if (!event.dataTransfer.files.length) return;
        event.preventDefault();
        if (canEdit) void selectAttachment(event.dataTransfer.files, composer).then(setFileFailure);
      }}
      onSubmit={(event) => {
        event.preventDefault();
        if (canSend) composer.submit();
      }}
    >
      {composer.draftPersistence === 'unavailable' ? (
        <p role="alert">{t('conversation.draftUnavailable')}</p>
      ) : null}
      {composer.reply === null ? null : (
        <div className="conversation-panel__reply">
          <Reply aria-hidden="true" />
          <span>{t('conversation.replying', { name: composer.reply.actor.displayName })}</span>
          <button
            type="button"
            disabled={!canEdit}
            aria-label={t('conversation.cancelReply')}
            onClick={composer.cancelReply}
          >
            <X aria-hidden="true" />
          </button>
        </div>
      )}
      {composer.mentions.length === 0 && !composer.mentionsEveryone ? null : (
        <div className="conversation-panel__mentions">
          {composer.mentionsEveryone ? (
            <button
              type="button"
              disabled={!canEdit}
              aria-label={t('conversation.removeEveryone')}
              onClick={composer.removeMentionEveryone}
            >
              {t('conversation.everyoneChip')}
              <X aria-hidden="true" />
            </button>
          ) : null}
          {composer.mentions.map((id) => (
            <button
              type="button"
              key={id}
              disabled={!canEdit}
              title={id}
              aria-label={t('conversation.removeMention', {
                name: names.get(id) ?? t('conversation.unknownMention'),
              })}
              onClick={() => {
                composer.removeMention(id);
              }}
            >
              @{names.get(id) ?? t('conversation.unknownMention')}
              <X aria-hidden="true" />
            </button>
          ))}
        </div>
      )}
      <AttachmentPreview composer={composer} disabled={!canEdit} />
      {canEdit ? (
        <LeadHint
          addressed={
            composer.mentions.length > 0 || composer.mentionsEveryone || composer.reply !== null
          }
          id={`chat-${roomId}-lead`}
          roomId={roomId}
        />
      ) : null}
      <label className="sr-only" htmlFor={`chat-${roomId}`}>
        {t('conversation.input')}
      </label>
      <textarea
        onPaste={(event) => {
          if (canEdit && event.clipboardData.files.length) {
            event.preventDefault();
            void selectAttachment(event.clipboardData.files, composer).then(setFileFailure);
          }
        }}
        id={`chat-${roomId}`}
        ref={input}
        rows={1}
        aria-describedby={keyboardHint}
        maxLength={maximumChatCharacters}
        placeholder={t('conversation.placeholder')}
        value={composer.text}
        disabled={!canEdit}
        onChange={(event) => {
          composer.changeText(event.target.value);
        }}
        onKeyDown={(event) => {
          if (
            event.key === 'Enter' &&
            !event.shiftKey &&
            !event.nativeEvent.isComposing &&
            enterSends()
          ) {
            event.preventDefault();
            if (canSend) composer.submit();
          }
        }}
      />
      {keyboardHint === undefined ? null : (
        <span id={keyboardHint} className="sr-only">
          {t('conversation.keyboard')}
        </span>
      )}
      {fileFailure !== null ? <p role="alert">{t(`attachments.${fileFailure}`)}</p> : null}
      {composer.attachmentFailure !== null ? (
        <p role="alert">{t(`attachments.${composer.attachmentFailure}`)}</p>
      ) : null}
      <div className="conversation-panel__tools">
        <AttachmentButton composer={composer} disabled={!canEdit} onFailure={setFileFailure} />
        <label>
          <AtSign aria-hidden="true" />
          <span className="sr-only">{t('conversation.mention')}</span>
          <select
            aria-label={t('conversation.mention')}
            value=""
            disabled={!canEdit || mentionsFull(composer.mentions)}
            onChange={(event) => {
              const value = event.target.value;
              if (value) {
                if (value === everyoneOption) composer.mentionEveryone();
                else composer.mention(value);
                input.current?.focus();
              }
            }}
          >
            <option value="">{t('conversation.mention')}</option>
            {allowEveryone && !composer.mentionsEveryone ? (
              <option value={everyoneOption}>{t('conversation.mentionEveryone')}</option>
            ) : null}
            {participants
              .filter((participant) => !composer.mentions.includes(participant.matrixUserId))
              .map((participant) => (
                <option key={participant.matrixUserId} value={participant.matrixUserId}>
                  {participant.displayName}
                </option>
              ))}
          </select>
        </label>
        {/* 点满了 @ 菜单就停用，在旁边说明为什么。 */}
        {mentionsFull(composer.mentions) ? (
          <span className="conversation-panel__limit">
            {t('conversation.mentionLimit', { count: maximumMentions })}
          </span>
        ) : null}
        {/* 离上限还远时不显示字数，快满了才提醒。 */}
        {characters >= nearCharacterLimit ? (
          <span className="conversation-panel__count">
            {t('conversation.count', { count: characters })}
          </span>
        ) : null}
        <Button
          type="submit"
          disabled={!canSend}
          icon={<ArrowUp aria-hidden="true" />}
          size="compact"
          tone="send"
        >
          {t(submitting ? 'conversation.sending' : 'conversation.send')}
        </Button>
      </div>
      {composer.text.length > 0 && !composer.valid ? (
        <p role="alert">{t('conversation.invalid')}</p>
      ) : null}
      {publication.matches('published') ? <p role="status">{t('conversation.sent')}</p> : null}
      {pending ? (
        <div role="status">
          <p>{t('conversation.pending')}</p>
          <Button onClick={composer.reconcile} size="compact">
            {t('conversation.check')}
          </Button>
        </div>
      ) : null}
      {failed ? (
        <div role="alert">
          <p>
            {t(
              publication.context.failure?.code === 'publication.encryption_not_ready' ||
                publication.context.failure?.code === 'publication.identity_changed'
                ? `messages.failure.${publication.context.failure.code}`
                : 'conversation.failed',
            )}
          </p>
          {publication.context.failure?.retryable ? (
            <Button onClick={composer.retry} size="compact">
              {t(
                publication.context.failure.code === 'publication.identity_changed'
                  ? 'conversation.confirmIdentity'
                  : 'conversation.retry',
              )}
            </Button>
          ) : null}
          {publication.can({ type: 'CLOSE' }) ? (
            <Button onClick={composer.edit} size="compact">
              {t('conversation.edit')}
            </Button>
          ) : null}
        </div>
      ) : null}
      {unavailable ? (
        <div role="alert">
          <p>{t('conversation.unavailable')}</p>
          <Button onClick={composer.retryIdentity} size="compact">
            {t('conversation.retry')}
          </Button>
        </div>
      ) : null}
    </form>
  );
}
