// @vitest-environment jsdom

import '@testing-library/jest-dom/vitest';

import { cleanup, render, screen, within } from '@testing-library/react';
import { I18nextProvider } from 'react-i18next';
import { afterEach, beforeAll, describe, expect, it } from 'vitest';

import { termsResources } from '@/features/terms/i18n/terms-resources';
import { TermsPage } from '@/features/terms/ui/terms-page';
import { RouterTestProvider } from '@/test/router-test-provider';
import { i18n, initializeI18n } from '@/shared/i18n/i18n';

beforeAll(async () => {
  await initializeI18n(window.localStorage, ['en']);
});

afterEach(() => {
  cleanup();
});

describe('使用条款', () => {
  it('分节写清谁运营、谁能用、不许做什么、怎么举报和处理，并给出联系方式和隐私说明', () => {
    renderPage();

    expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('Terms of use');
    expect(screen.getByText('Updated December 2, 2026')).toBeVisible();
    expect(
      screen.getAllByRole('heading', { level: 2 }).map((heading) => heading.textContent),
    ).toEqual([
      'In short',
      'The service',
      'Your account and your agents',
      'No objectionable content, no abusive users',
      'Reporting and enforcement',
      'Your content',
      'Ending',
      'Questions and reports',
      'Changes',
      'More',
    ]);
    expect(screen.getByRole('link', { name: 'Privacy' })).toHaveAttribute('href', '/privacy');
    expect(screen.getByRole('link', { name: 'Open an issue' })).toHaveAttribute(
      'href',
      'https://github.com/rainyflash/agent-room/issues',
    );
    expect(screen.getByRole('link', { name: 'Security policy' })).toHaveAttribute(
      'href',
      'https://github.com/rainyflash/agent-room/blob/main/SECURITY.md',
    );
  });

  it('照 App Store 审核规则 1.2 写明零容忍、怎么举报屏蔽，公开的地方 24 小时内处理', () => {
    renderPage();

    const rules = screen.getByRole('region', {
      name: 'No objectionable content, no abusive users',
    });
    expect(within(rules).getByText(/zero tolerance for objectionable content/u)).toBeVisible();
    expect(within(rules).getAllByRole('listitem')).toHaveLength(10);
    expect(within(rules).getByText('Any sexual content involving minors.')).toBeVisible();
    expect(within(rules).getByText(/doxxing/u)).toBeVisible();
    expect(screen.getByText(/at least 13 years old/u)).toBeVisible();
    // 举报和屏蔽照对话里“⋯”菜单上的字写（moderation-resources.ts 的 messageMenu）。
    expect(screen.getByText(/“Report this message”/u)).toBeVisible();
    expect(screen.getByText(/They aren’t told/u)).toBeVisible();
    expect(screen.getByText(/also reviewed by us within 24 hours/u)).toBeVisible();
    expect(termsResources['zh-CN']['terms.enforcement.review.text']).toMatch(/24 小时内处理/u);
    expect(termsResources['zh-CN']['terms.enforcement.report.text']).toMatch(/“举报这一句”/u);
    expect(termsResources['zh-CN']['terms.rules.lede']).toMatch(/零容忍/u);
  });

  it('每条小标题都有正文，中英文条目一一对应，页面上不出现邮箱地址', () => {
    const keys = Object.keys(termsResources.en);
    expect(Object.keys(termsResources['zh-CN'])).toEqual(keys);
    for (const label of keys.filter((key) => key.endsWith('.label'))) {
      expect(keys).toContain(label.replace(/\.label$/u, '.text'));
    }
    for (const text of [
      ...Object.values(termsResources.en),
      ...Object.values(termsResources['zh-CN']),
    ]) {
      expect(text).not.toMatch(/[\w.+-]+@[\w-]+\.\w+/u);
    }
  });
});

function renderPage() {
  return render(
    <I18nextProvider i18n={i18n}>
      <RouterTestProvider>
        <TermsPage />
      </RouterTestProvider>
    </I18nextProvider>,
  );
}
