import { useTranslation } from 'react-i18next';

import './agent-roles.css';

/**
 * 名字后面那个浅底的小标签：负责人、顾问。助手是大多数，不写。颜色不另起，名字的颜色照旧跟着它的机器人。
 * 前面是真的空格，读屏读成“前端 #2316 负责人”。
 */
export function RoleTag({ role }: { readonly role: 'lead' | 'advisor' | 'assistant' | undefined }) {
  const { t } = useTranslation();
  if (role === undefined || role === 'assistant') return null;
  return (
    <>
      {' '}
      <span className="agent-role-tag" data-role={role}>
        {t(role === 'lead' ? 'agentRoles.role.lead' : 'agentRoles.role.advisor')}
      </span>
    </>
  );
}
