import { Crown, PenLine } from 'lucide-react';
import { useTranslation } from 'react-i18next';

import type { RoomAgentRoleChange } from '@/features/messages/domain/message';

import { shownAgentName } from '../domain/agent-roles';
import { useCurrentRoomCrew } from './room-crew-context';

/**
 * 对话里按时间夹着的一行：房主改了一个 Agent 的角色或房间里的名字（`specs/agent-roles/design.md`“网页”），
 * “房主把某某设为负责人”“房主把 Codex #2316 改名叫 前端 #2316”。时间用状态事件自己的。角色和名字一次都改了
 * 写两句。样子照须知改了的那一行（`room-notice-change.css`）。
 */
export function AgentRoleChangeLine({
  change,
  names,
  selfMatrixUserId,
  time,
}: {
  readonly change: RoomAgentRoleChange;
  /** 按 Matrix ID 的名字：房间里此刻没有的 Agent（离开了）从这里找它签的原名。 */
  readonly names: ReadonlyMap<string, string>;
  readonly selfMatrixUserId: string | null;
  readonly time: Intl.DateTimeFormat;
}) {
  const { t } = useTranslation();
  const crew = useCurrentRoomCrew();
  const original =
    crew?.originalNames.get(change.agentMatrixUserId) ??
    names.get(change.agentMatrixUserId) ??
    change.agentMatrixUserId;
  const actor = t(
    change.updatedBy === selfMatrixUserId ? 'agentRoles.change.self' : 'agentRoles.change.owner',
  );
  const from = shownAgentName(original, change.from.name);
  const to = shownAgentName(original, change.to.name);
  const sentences: { readonly key: string; readonly text: string; readonly renamed: boolean }[] =
    [];
  if (change.from.name !== change.to.name)
    sentences.push({
      key: 'name',
      renamed: true,
      text:
        change.to.name === undefined
          ? t('agentRoles.change.unnamed', { actor, from, to })
          : t('agentRoles.change.renamed', { actor, from, to }),
    });
  if (change.from.role !== change.to.role)
    sentences.push({
      key: 'role',
      renamed: false,
      text: t(`agentRoles.change.${change.to.role}`, { actor, name: to }),
    });
  return (
    <div className="room-notice-change">
      {sentences.map((sentence) => (
        <p className="room-notice-change__line" key={sentence.key}>
          {sentence.renamed ? <PenLine aria-hidden="true" /> : <Crown aria-hidden="true" />}
          <span>{sentence.text}</span>
          <time dateTime={new Date(change.serverTimestamp).toISOString()}>
            {time.format(change.serverTimestamp)}
          </time>
        </p>
      ))}
    </div>
  );
}
