// @vitest-environment jsdom
import '@testing-library/jest-dom/vitest';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { I18nextProvider } from 'react-i18next';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import type {
  ModerationCase,
  PublicModerationCase,
  PublicReportGateway,
} from '@/features/moderation/domain/moderation';
import { i18n, initializeI18n } from '@/shared/i18n/i18n';
import { err, ok } from '@/shared/result';
import { RouterTestProvider } from '@/test/router-test-provider';
import { PublicReportQueue } from './public-report-queue';

const CATALOG_ID = '0198b601-77a1-7bb8-83eb-a8fe68c97e55';

beforeAll(async () => {
  await initializeI18n(window.localStorage, ['en']);
});

afterEach(cleanup);

function reported(caseId: string, room: Partial<PublicModerationCase['room']> = {}) {
  return {
    caseId,
    createdAtUnixMs: Date.now() - 5 * 3_600_000,
    description: 'Keeps posting the same link',
    evidence: {
      endToEndEncrypted: false,
      matrixEventId: '$spam:matrix.test',
      reporterSubmittedExcerpt: 'Buy now at example.test',
      roomCatalogId: CATALOG_ID,
    },
    reason: 'spam',
    resolvedAtUnixMs: null,
    room: {
      catalogId: CATALOG_ID,
      kind: 'public_lobby',
      name: 'Default public lobby',
      parentCatalogId: null,
      ...room,
    },
    state: 'open',
    targetKind: 'event',
    targetReference: '$spam:matrix.test',
  } satisfies PublicModerationCase;
}

function renderQueue(gateway: PublicReportGateway) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <RouterTestProvider>
        <I18nextProvider i18n={i18n}>
          <PublicReportQueue gateway={gateway} />
        </I18nextProvider>
      </RouterTestProvider>
    </QueryClientProvider>,
  );
}

describe('设置里的“举报”', () => {
  it('列出公共空间里还没结的举报：在哪间房、等了多久、附上的那一句，能去房间找到那一句', async () => {
    const gateway: PublicReportGateway = {
      closeCase: vi.fn(),
      listPublicCases: () =>
        Promise.resolve(
          ok({ cases: [reported('0198b601-77a1-7bb8-83eb-a8fe68c97e60')], reviewer: true }),
        ),
    };
    renderQueue(gateway);
    const item = await screen.findByRole('listitem', { name: 'Spam · Default public lobby' });
    expect(within(item).getByText(/Public lobby.*waiting 5 h/u)).toBeVisible();
    expect(within(item).getByText('Keeps posting the same link')).toBeVisible();
    expect(within(item).getByText('Buy now at example.test')).toBeVisible();
    expect(within(item).getByRole('link', { name: 'Go to the room' })).toHaveAttribute(
      'href',
      `/lobby/${CATALOG_ID}?message=%24spam%3Amatrix.test&view=conversation`,
    );
  });

  it('点“已处理”结掉这一条、重新读队列；没结上照实说', async () => {
    let open = [reported('0198b601-77a1-7bb8-83eb-a8fe68c97e61', { kind: 'private_room' })];
    const closeCase = vi
      .fn<PublicReportGateway['closeCase']>()
      .mockResolvedValueOnce(err({ code: 'moderation.dependency_unavailable', retryable: true }))
      .mockImplementationOnce((caseId) => {
        open = [];
        return Promise.resolve(ok({ caseId, state: 'resolved' } as unknown as ModerationCase));
      });
    const gateway: PublicReportGateway = {
      closeCase,
      listPublicCases: () => Promise.resolve(ok({ cases: open, reviewer: true })),
    };
    renderQueue(gateway);
    const item = await screen.findByRole('listitem', { name: 'Spam · Default public lobby' });
    expect(within(item).getByText(/Public room/u)).toBeVisible();

    fireEvent.click(within(item).getByRole('button', { name: 'Handled' }));
    expect(await within(item).findByRole('alert')).toHaveTextContent(
      'Couldn’t close this report. Try again.',
    );
    fireEvent.click(within(item).getByRole('button', { name: 'Handled' }));
    expect(await screen.findByText('Nothing is waiting.')).toBeVisible();
    expect(closeCase).toHaveBeenLastCalledWith('0198b601-77a1-7bb8-83eb-a8fe68c97e61', 'resolved');
  });

  it('不是平台治理的人直接打开这一栏，只说看不了', async () => {
    renderQueue({
      closeCase: vi.fn(),
      listPublicCases: () => Promise.resolve(ok({ cases: [], reviewer: false })),
    });
    expect(
      await screen.findByText('Only the service’s moderators can see reports here.'),
    ).toBeVisible();
    expect(screen.queryByRole('list')).not.toBeInTheDocument();
  });
});
