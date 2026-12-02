import { Button } from '@agent-room/ui-system';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link } from '@tanstack/react-router';
import { ArrowRight, CircleAlert, FileWarning, LoaderCircle, ShieldAlert } from 'lucide-react';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';

import {
  publicReportQueueQueryKey,
  publicReportQueueQueryOptions,
} from '@/features/moderation/data/moderation-queries';
import type {
  ModerationCaseOutcome,
  PublicModerationCase,
  PublicReportGateway,
} from '@/features/moderation/domain/moderation';
import './public-report-queue.css';

/**
 * 设置里的“举报”（specs/moderation/public-report-queue.md）：公共空间里还没结的举报，最早的在前。
 * 只给平台治理的人看；运营方答应过 24 小时内处理。每条能去那间房找到那一句，处理完点“已处理”，
 * 看过不用动的点“不用处理”。
 */
export function PublicReportQueue({ gateway }: { readonly gateway: PublicReportGateway }) {
  const { t } = useTranslation();
  const queue = useQuery(publicReportQueueQueryOptions(gateway));
  if (queue.isPending) {
    return (
      <p className="moderation-ledger__empty" role="status">
        <LoaderCircle aria-hidden="true" />
        {t('moderation.publicQueue.loading')}
      </p>
    );
  }
  const result = queue.data;
  if (!result?.ok) {
    return (
      <p className="moderation-ledger__empty" role="alert">
        <CircleAlert aria-hidden="true" />
        {t('moderation.publicQueue.loadFailed')}
      </p>
    );
  }
  const { cases, reviewer } = result.value;
  if (!reviewer) {
    return <p className="moderation-ledger__empty">{t('moderation.publicQueue.unavailable')}</p>;
  }
  return (
    <section aria-labelledby="public-report-queue-title" className="moderation-ledger">
      <header>
        <FileWarning aria-hidden="true" />
        <h3 id="public-report-queue-title">{t('moderation.publicQueue.title')}</h3>
        <span>{cases.length}</span>
      </header>
      <p className="moderation-ledger__privacy">{t('moderation.publicQueue.detail')}</p>
      {cases.length === 0 ? (
        <p className="moderation-ledger__empty">{t('moderation.publicQueue.empty')}</p>
      ) : (
        <ol>
          {cases.map((entry) => (
            <PublicReportItem entry={entry} gateway={gateway} key={entry.caseId} />
          ))}
        </ol>
      )}
    </section>
  );
}

function PublicReportItem({
  entry,
  gateway,
}: {
  readonly entry: PublicModerationCase;
  readonly gateway: PublicReportGateway;
}) {
  const { i18n, t } = useTranslation();
  const queryClient = useQueryClient();
  const [failed, setFailed] = useState(false);
  const close = useMutation({
    mutationFn: async (outcome: ModerationCaseOutcome) => {
      const result = await gateway.closeCase(entry.caseId, outcome);
      if (!result.ok) throw new Error(result.error.code);
      return result.value;
    },
    onError: () => {
      setFailed(true);
    },
    onSuccess: async () => {
      setFailed(false);
      await queryClient.invalidateQueries({ queryKey: publicReportQueueQueryKey });
    },
  });
  const formatter = new Intl.DateTimeFormat(i18n.resolvedLanguage, {
    dateStyle: 'medium',
    timeStyle: 'short',
  });
  const waitingHours = Math.floor((Date.now() - entry.createdAtUnixMs) / 3_600_000);
  const roomKind =
    entry.room.kind === 'public_lobby'
      ? 'lobby'
      : entry.room.parentCatalogId === null
        ? 'room'
        : 'subRoom';
  const titleId = `public-report-${entry.caseId}`;
  return (
    <li aria-labelledby={titleId}>
      <div className="moderation-ledger__row">
        <div>
          <strong id={titleId}>
            {t(`moderation.reason.${entry.reason}`)} · {entry.room.name}
          </strong>
          <span>
            {t(`moderation.publicQueue.kind.${roomKind}`)} ·{' '}
            {formatter.format(entry.createdAtUnixMs)} ·{' '}
            {t('moderation.publicQueue.waiting', { count: waitingHours })}
          </span>
        </div>
      </div>
      {entry.description === '' ? null : (
        <p className="moderation-ledger__description">{entry.description}</p>
      )}
      {entry.evidence.reporterSubmittedExcerpt === null ? (
        <p className="moderation-ledger__privacy">{t('moderation.governance.case.noExcerpt')}</p>
      ) : (
        <figure className="moderation-ledger__excerpt">
          <figcaption>{t('moderation.governance.case.explicitExcerpt')}</figcaption>
          <blockquote>{entry.evidence.reporterSubmittedExcerpt}</blockquote>
        </figure>
      )}
      {entry.evidence.endToEndEncrypted ? (
        <span className="moderation-ledger__encrypted">
          <ShieldAlert aria-hidden="true" />
          {t('moderation.governance.case.encrypted')}
        </span>
      ) : null}
      <div className="public-report-queue__actions">
        <Link
          params={{ catalogId: entry.room.catalogId }}
          search={
            entry.evidence.matrixEventId === null
              ? {}
              : { message: entry.evidence.matrixEventId, view: 'conversation' as const }
          }
          to="/lobby/$catalogId"
        >
          {t('moderation.publicQueue.openRoom')}
          <ArrowRight aria-hidden="true" />
        </Link>
        <Button
          disabled={close.isPending}
          onClick={() => {
            close.mutate('resolved');
          }}
          size="compact"
          type="button"
        >
          {t('moderation.publicQueue.resolve')}
        </Button>
        <Button
          disabled={close.isPending}
          onClick={() => {
            close.mutate('dismissed');
          }}
          size="compact"
          tone="quiet"
          type="button"
        >
          {t('moderation.publicQueue.dismiss')}
        </Button>
      </div>
      {failed ? (
        <p className="moderation-ledger__empty" role="alert">
          <CircleAlert aria-hidden="true" />
          {t('moderation.publicQueue.closeFailed')}
        </p>
      ) : null}
    </li>
  );
}
