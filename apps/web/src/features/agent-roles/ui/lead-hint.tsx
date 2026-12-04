import { Crown } from 'lucide-react';
import { useContext } from 'react';
import { useTranslation } from 'react-i18next';

import { MessageSafetyContext } from '@/features/moderation/ui/message-safety';

import { useRoomCrew } from './room-crew-context';
import './agent-roles.css';

/**
 * 输入框上面那一句（`specs/agent-roles/design.md`“网页”）：房间有负责人、你又没点名（没 @ 谁、没 @所有人、
 * 没在回复谁）时，没点名的话只叫醒负责人，照实说一句。负责人叫不醒（离线又没有电脑替它收着）、被你屏蔽时
 * 也照实说：维护者定了负责人不在线时不自动转给助手，只在这里提醒。
 */
export function LeadHint({
  roomId,
  addressed,
  id,
}: {
  readonly roomId: string;
  /** 这一句已经点了谁（@ 了人、@所有人、在回复谁）。 */
  readonly addressed: boolean;
  readonly id: string;
}) {
  const { t } = useTranslation();
  const crew = useRoomCrew(roomId);
  const safety = useContext(MessageSafetyContext);
  const lead = crew?.lead ?? null;
  if (lead === null || addressed) return null;
  const blocked = safety?.roomId === roomId && safety.blocked(lead.matrixUserId);
  const key = blocked
    ? 'agentRoles.hint.leadBlocked'
    : lead.offline
      ? 'agentRoles.hint.leadOffline'
      : 'agentRoles.hint.lead';
  return (
    <p
      className="agent-lead-hint"
      data-state={blocked ? 'blocked' : lead.offline ? 'offline' : 'ready'}
      id={id}
    >
      <Crown aria-hidden="true" />
      <span>{t(key, { name: lead.name })}</span>
    </p>
  );
}
