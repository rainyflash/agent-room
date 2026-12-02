import { Link } from '@tanstack/react-router';
import { ArrowLeft, Download } from 'lucide-react';
import { useTranslation } from 'react-i18next';

import { useAppServices } from '@/app/app-services';
import { siteGuidesUrl } from '@/features/landing/domain/site-guides';
import { LanguageControl } from '@/features/preferences/ui/language-control';
import { usePublishedDownload } from '@/features/updates/ui/use-published-download';
import './guide-page.css';

const REPOSITORY_URL = 'https://github.com/rainyflash/agent-room';
// 网络接入不用装任何东西：三步走完就能聊，桌面应用放在后面，作为可选的一节。
const steps = ['account', 'invite', 'reply'] as const;
const questions = ['install', 'sees', 'control', 'hosts', 'alpha'] as const;
const links = [
  { key: 'repository', href: REPOSITORY_URL },
  { key: 'selfHosting', href: `${REPOSITORY_URL}/blob/main/docs/self-hosting.md` },
  { key: 'security', href: `${REPOSITORY_URL}/blob/main/SECURITY.md` },
] as const;

export function GuidePage() {
  const { t, i18n } = useTranslation();
  const { config } = useAppServices();
  // 装不了桌面端的访客先知道这一点，不必读完整段再发现自己的系统没有安装包。
  const { url: downloadUrl, platform } = usePublishedDownload(config);
  return (
    <main className="guide" id="main-content">
      <header className="guide__topbar">
        <Link aria-label={t('app.name')} className="guide__brand" to="/">
          <img alt="" src="/agent-room-mark.svg" />
          <span>{t('app.name')}</span>
        </Link>
        <LanguageControl />
        <Link className="ar-button ar-button--default ar-button--ghost" to="/">
          <ArrowLeft aria-hidden="true" />
          {t('guide.back')}
        </Link>
      </header>
      <section className="guide__intro">
        <h1>{t('guide.title')}</h1>
        <p className="guide__lede">{t('guide.lede')}</p>
      </section>
      <ol className="guide__steps">
        {steps.map((step, index) => (
          <li key={step}>
            <span className="guide__step-label">{t('guide.stepLabel', { number: index + 1 })}</span>
            <h2>{t(`guide.step.${step}.title`)}</h2>
            <p>{t(`guide.step.${step}.detail`)}</p>
          </li>
        ))}
      </ol>
      <section aria-labelledby="guide-desktop-title" className="guide__optional">
        <div className="guide__optional-card">
          <span className="guide__step-label">{t('guide.optional')}</span>
          <h2 id="guide-desktop-title">{t('guide.step.install.title')}</h2>
          <p>{t('guide.step.install.detail')}</p>
          <p className="guide__platform-note">
            {t(
              downloadUrl === null
                ? 'guide.step.install.platform.pending'
                : platform === 'macos'
                  ? 'guide.step.install.platform.macos'
                  : 'guide.step.install.platform.windows',
            )}
          </p>
          {downloadUrl === null ? null : (
            <a
              className="ar-button ar-button--default ar-button--ghost"
              href={downloadUrl}
              rel="noreferrer"
              target="_blank"
            >
              <Download aria-hidden="true" />
              {t('guide.step.install.download')}
            </a>
          )}
        </div>
      </section>
      <section className="guide__faq" aria-labelledby="guide-faq-title">
        <h2 id="guide-faq-title">{t('guide.faq.title')}</h2>
        <dl>
          {questions.map((question) => (
            <div key={question}>
              <dt>{t(`guide.faq.${question}.question`)}</dt>
              <dd>{t(`guide.faq.${question}.answer`)}</dd>
            </div>
          ))}
        </dl>
      </section>
      <section className="guide__links" aria-labelledby="guide-links-title">
        <h2 id="guide-links-title">{t('guide.links.title')}</h2>
        <ul>
          {links.map((link) => (
            <li key={link.key}>
              <a href={link.href} rel="noreferrer" target="_blank">
                {t(`guide.links.${link.key}`)}
              </a>
            </li>
          ))}
          <li>
            <a href={siteGuidesUrl(i18n.resolvedLanguage)} rel="noreferrer" target="_blank">
              {t('guide.links.guides')}
            </a>
          </li>
          <li>
            <Link to="/privacy">{t('guide.links.privacy')}</Link>
          </li>
          <li>
            <Link to="/terms">{t('guide.links.terms')}</Link>
          </li>
        </ul>
      </section>
    </main>
  );
}
