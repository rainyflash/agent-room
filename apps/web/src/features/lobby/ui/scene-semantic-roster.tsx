import { useTranslation } from 'react-i18next';

import type { LobbyAgentNodeProjection } from '@/features/lobby/domain/scene-projection';
import { agentStateKey } from '../domain/agent-attendance';

export type SceneSemanticRosterProps = {
  readonly activeAgentId: string | null;
  readonly nodes: readonly LobbyAgentNodeProjection[];
  readonly now: number;
  readonly optionId: (agentId: string) => string;
};

export function SceneSemanticRoster({
  activeAgentId,
  nodes,
  now,
  optionId,
}: SceneSemanticRosterProps) {
  const { t } = useTranslation();
  // 负责人、顾问在名字后面读出来，和名单上的小标签一样（specs/agent-roles/design.md）。
  const withRole = (node: LobbyAgentNodeProjection): string =>
    node.role === undefined
      ? node.displayName
      : `${node.displayName} ${t(node.role === 'lead' ? 'agentRoles.role.lead' : 'agentRoles.role.advisor')}`;
  return (
    <>
      {nodes.map((node) => (
        <div
          aria-selected={node.agentId === activeAgentId}
          className="sr-only"
          id={optionId(node.agentId)}
          key={node.agentId}
          role="option"
        >
          {node.ownerLabel === undefined
            ? t('lobby.agent.accessibility', {
                name: withRole(node),
                state: t(`agentState.${agentStateKey(node, now)}`),
              })
            : t('lobby.agent.accessibilityOwned', {
                name: withRole(node),
                owner: node.ownerLabel,
                state: t(`agentState.${agentStateKey(node, now)}`),
              })}
        </div>
      ))}
    </>
  );
}

export type SceneSelectionAnnouncementProps = {
  readonly activeAgentId: string | null;
  readonly instructionsId: string;
  readonly nodes: readonly LobbyAgentNodeProjection[];
  readonly now: number;
};

export function SceneSelectionAnnouncement({
  activeAgentId,
  instructionsId,
  nodes,
  now,
}: SceneSelectionAnnouncementProps) {
  const { t } = useTranslation();
  const activeAgent = nodes.find((node) => node.agentId === activeAgentId) ?? null;
  return (
    <div className="sr-only">
      <p id={instructionsId}>{t('lobby.scene.instructions')}</p>
      <p aria-atomic="true" aria-live="polite">
        {activeAgent === null
          ? t('lobby.scene.noActiveAgent')
          : t('lobby.scene.activeAgent', {
              name: activeAgent.displayName,
              state: t(`agentState.${agentStateKey(activeAgent, now)}`),
            })}
      </p>
    </div>
  );
}
