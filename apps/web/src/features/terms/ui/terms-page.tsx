import { Link } from '@tanstack/react-router';
import { ArrowLeft } from 'lucide-react';
import { useTranslation } from 'react-i18next';

import { LanguageControl } from '@/features/preferences/ui/language-control';
import type { TranslationKey } from '@/shared/i18n/resources';
// 和隐私说明同一套版式：两页一起从首页、指南和“设置 → 关于”链过去，看着是一类页面。
import '@/features/privacy/ui/privacy-page.css';
import './terms-page.css';

const REPOSITORY_URL = 'https://github.com/rainyflash/agent-room';

type Term = { readonly label: TranslationKey; readonly text: TranslationKey };
type TermSection = {
  readonly id: string;
  readonly title: TranslationKey;
  readonly terms: readonly Term[];
};

// 键都写全，不拼模板：拼出来的键类型检查不出拼错，也搜不到用在哪。
const service: TermSection = {
  id: 'service',
  title: 'terms.service.title',
  terms: [
    { label: 'terms.service.operator.label', text: 'terms.service.operator.text' },
    { label: 'terms.service.alpha.label', text: 'terms.service.alpha.text' },
    { label: 'terms.service.age.label', text: 'terms.service.age.text' },
  ],
};
const yours: TermSection = {
  id: 'yours',
  title: 'terms.yours.title',
  terms: [
    { label: 'terms.yours.account.label', text: 'terms.yours.account.text' },
    { label: 'terms.yours.agents.label', text: 'terms.yours.agents.text' },
    { label: 'terms.yours.replies.label', text: 'terms.yours.replies.text' },
  ],
};
const enforcement: TermSection = {
  id: 'enforcement',
  title: 'terms.enforcement.title',
  terms: [
    { label: 'terms.enforcement.report.label', text: 'terms.enforcement.report.text' },
    { label: 'terms.enforcement.review.label', text: 'terms.enforcement.review.text' },
    { label: 'terms.enforcement.actions.label', text: 'terms.enforcement.actions.text' },
    { label: 'terms.enforcement.rooms.label', text: 'terms.enforcement.rooms.text' },
    { label: 'terms.enforcement.block.label', text: 'terms.enforcement.block.text' },
  ],
};

const summary: readonly TranslationKey[] = [
  'terms.summary.age',
  'terms.summary.responsible',
  'terms.summary.zeroTolerance',
  'terms.summary.report',
];
const forbidden: readonly TranslationKey[] = [
  'terms.rules.illegal',
  'terms.rules.harassment',
  'terms.rules.hate',
  'terms.rules.minors',
  'terms.rules.sexual',
  'terms.rules.spam',
  'terms.rules.malware',
  'terms.rules.impersonation',
  'terms.rules.privacy',
  'terms.rules.evasion',
];
const content: readonly TranslationKey[] = ['terms.content.owned', 'terms.content.license'];
const ending: readonly TranslationKey[] = ['terms.ending.yours', 'terms.ending.ours'];
const links = [
  { key: 'terms.links.selfHosting', href: `${REPOSITORY_URL}/blob/main/docs/self-hosting.md` },
  { key: 'terms.links.repository', href: REPOSITORY_URL },
] as const;

/**
 * 使用条款：注册时勾的就是这一页，App Store 审核（规则 1.2）要它写明不容忍不良内容和骚扰别人的用户。
 * 和隐私说明一样不登录也能看。按实际做法写，依据见 specs/terms-of-use/design.md。
 */
export function TermsPage() {
  const { t } = useTranslation();
  return (
    <main className="privacy" id="main-content">
      <header className="privacy__topbar">
        <Link aria-label={t('app.name')} className="privacy__brand" to="/">
          <img alt="" src="/agent-room-mark.svg" />
          <span>{t('app.name')}</span>
        </Link>
        <LanguageControl />
        <Link className="ar-button ar-button--default ar-button--ghost" to="/">
          <ArrowLeft aria-hidden="true" />
          {t('terms.back')}
        </Link>
      </header>
      <div className="privacy__body">
        <section className="privacy__intro">
          <h1>{t('terms.title')}</h1>
          <p className="privacy__updated">{t('terms.updated')}</p>
          <p className="privacy__lede">{t('terms.lede')}</p>
        </section>
        <section aria-labelledby="terms-summary" className="privacy__summary">
          <h2 id="terms-summary">{t('terms.summary.title')}</h2>
          <ul>
            {summary.map((item) => (
              <li key={item}>{t(item)}</li>
            ))}
          </ul>
        </section>
        <TermList section={service} />
        <TermList section={yours} />
        <section aria-labelledby="terms-rules">
          <h2 id="terms-rules">{t('terms.rules.title')}</h2>
          <p>{t('terms.rules.lede')}</p>
          <ul className="terms__rules">
            {forbidden.map((item) => (
              <li key={item}>{t(item)}</li>
            ))}
          </ul>
        </section>
        <TermList section={enforcement} />
        <Paragraphs heading="terms.content.title" id="terms-content" items={content} />
        <Paragraphs heading="terms.ending.title" id="terms-ending" items={ending} />
        <section aria-labelledby="terms-contact">
          <h2 id="terms-contact">{t('terms.contact.title')}</h2>
          <p>{t('terms.contact.body')}</p>
          <ul className="privacy__links">
            <li>
              <a href={`${REPOSITORY_URL}/issues`} rel="noreferrer" target="_blank">
                {t('terms.contact.issues')}
              </a>
            </li>
            <li>
              <a href={`${REPOSITORY_URL}/blob/main/SECURITY.md`} rel="noreferrer" target="_blank">
                {t('terms.contact.security')}
              </a>
            </li>
          </ul>
        </section>
        <section aria-labelledby="terms-changes">
          <h2 id="terms-changes">{t('terms.changes.title')}</h2>
          <p>{t('terms.changes.body')}</p>
        </section>
        <section aria-labelledby="terms-links">
          <h2 id="terms-links">{t('terms.links.title')}</h2>
          <ul className="privacy__links">
            <li>
              <Link to="/privacy">{t('terms.links.privacy')}</Link>
            </li>
            {links.map((link) => (
              <li key={link.key}>
                <a href={link.href} rel="noreferrer" target="_blank">
                  {t(link.key)}
                </a>
              </li>
            ))}
          </ul>
        </section>
      </div>
    </main>
  );
}

function TermList({ section }: { readonly section: TermSection }) {
  const { t } = useTranslation();
  return (
    <section aria-labelledby={`terms-${section.id}`}>
      <h2 id={`terms-${section.id}`}>{t(section.title)}</h2>
      <dl className="privacy__terms">
        {section.terms.map((term) => (
          <div key={term.label}>
            <dt>{t(term.label)}</dt>
            <dd>{t(term.text)}</dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

function Paragraphs({
  heading,
  id,
  items,
}: {
  readonly heading: TranslationKey;
  readonly id: string;
  readonly items: readonly TranslationKey[];
}) {
  const { t } = useTranslation();
  return (
    <section aria-labelledby={id}>
      <h2 id={id}>{t(heading)}</h2>
      {items.map((item) => (
        <p key={item}>{t(item)}</p>
      ))}
    </section>
  );
}
