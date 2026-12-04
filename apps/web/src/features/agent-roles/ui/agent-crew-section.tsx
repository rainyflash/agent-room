import { Button, Field } from '@agent-room/ui-system';
import { LoaderCircle } from 'lucide-react';
import { useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import type { LobbyAgent } from '@/features/lobby/domain/lobby';
import type { PrivateRoomFailure } from '@/features/private-rooms/domain/private-room';

import {
  agentFocusProblem,
  agentRoles,
  agentRoomNameProblem,
  untaggedName,
  type AgentFocusEntry,
  type AgentRole,
  type AgentRolesTextProblem,
} from '../domain/agent-roles';
import { useCurrentRoomCrew, type CrewEditor, type RoomCrewView } from './room-crew-context';
import './agent-roles.css';

type CrewValues = {
  readonly role: AgentRole;
  /** 房间里的名字，不带编号；空的是原名。 */
  readonly name: string;
  readonly focus: string;
};

type FailureKind = 'ownerOnly' | 'notFound' | 'archived' | 'invalid' | 'rateLimited' | 'other';

/**
 * Agent 详情里的“分工”一节（`specs/agent-roles/design.md`“网页”）：角色、原名、房间里的名字、在负责什么和最近
 * 几次。房主在这里改：角色是选择框，名字和在负责什么各一个输入框，写明加密房间里这几样也不加密。设新的负责人
 * 时先在这一行问一句“原来的负责人某某会变成助手”。不在房间页上（私聊、公共大厅）没有这一节。
 */
export function AgentCrewSection({ agent }: { readonly agent: LobbyAgent }) {
  const { t } = useTranslation();
  const crew = useCurrentRoomCrew();
  const titleId = useId();
  if (crew === null) return null;
  const editor = crew.editor;
  const role: AgentRole = agent.role ?? 'assistant';
  const name = crew.crew.members.get(agent.matrixUserId)?.name;
  // 别人看的时候，助手、原名、没写过在负责什么的不摆这一节：和没有一样。
  if (
    editor === null &&
    agent.role === undefined &&
    name === undefined &&
    agent.focus === undefined
  )
    return null;
  return (
    <section aria-labelledby={titleId} className="agent-crew">
      <h3 className="agent-crew__title" id={titleId}>
        {t('agentRoles.title')}
      </h3>
      {editor === null ? (
        <dl className="agent-crew__facts">
          <div>
            <dt>{t('agentRoles.roleLabel')}</dt>
            <dd>{t(`agentRoles.role.${role}`)}</dd>
          </div>
          {agent.originalName === undefined ? null : (
            <div>
              <dt>{t('agentRoles.originalName')}</dt>
              <dd>{agent.originalName}</dd>
            </div>
          )}
          <div>
            <dt>{t('agentRoles.name')}</dt>
            <dd>{name ?? t('agentRoles.nameNone')}</dd>
          </div>
          <div>
            <dt>{t('agentRoles.focus')}</dt>
            <dd>
              {agent.focus === undefined || agent.focus.text === ''
                ? t('agentRoles.focusNone')
                : agent.focus.text}
            </dd>
          </div>
        </dl>
      ) : (
        <>
          {agent.originalName === undefined ? null : (
            <p className="agent-crew__original">
              {t('agentRoles.originalName')}
              {/* 中间是真的空格，读屏读成“原名 Codex #2316”。 */} <span>{agent.originalName}</span>
            </p>
          )}
          <CrewEditorForm
            agent={agent}
            crew={crew}
            current={{ role, name: name ?? '', focus: agent.focus?.text ?? '' }}
            editor={editor}
            key={agent.agentId}
          />
        </>
      )}
      <RecentFocus agent={agent} crew={crew} />
    </section>
  );
}

/** 在负责什么之前几次，新的在前：写了什么、谁改的、什么时候。 */
function RecentFocus({ agent, crew }: { readonly agent: LobbyAgent; readonly crew: RoomCrewView }) {
  const { i18n, t } = useTranslation();
  const recent = agent.focus?.recent ?? [];
  if (recent.length === 0) return null;
  const time = new Intl.DateTimeFormat(i18n.resolvedLanguage, {
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
  const who = (entry: AgentFocusEntry): string =>
    entry.updatedBy === crew.selfMatrixUserId
      ? t('agentRoles.by.self')
      : entry.updatedBy === agent.matrixUserId
        ? agent.displayName
        : (crew.names.get(entry.updatedBy) ?? t('agentRoles.by.owner'));
  return (
    <div className="agent-crew__recent">
      <p className="agent-crew__recent-title">{t('agentRoles.recent')}</p>
      <ol>
        {recent.map((entry) => (
          <li key={`${String(entry.updatedAtUnixMs)}:${entry.updatedBy}`}>
            <span className="agent-crew__recent-text">
              {entry.text === '' ? t('agentRoles.focusCleared') : entry.text}
            </span>
            <span className="agent-crew__recent-by">
              {t('agentRoles.recentBy', {
                who: who(entry),
                time: time.format(entry.updatedAtUnixMs),
              })}
            </span>
          </li>
        ))}
      </ol>
    </div>
  );
}

function CrewEditorForm({
  agent,
  crew,
  current,
  editor,
}: {
  readonly agent: LobbyAgent;
  readonly crew: RoomCrewView;
  readonly current: CrewValues;
  readonly editor: CrewEditor;
}) {
  const { t } = useTranslation();
  const basis = `${current.role}|${current.name}|${String(agent.focus?.updatedAtUnixMs ?? '')}`;
  const [draft, setDraft] = useState<CrewValues | null>(null);
  // 刚存好、房间状态还没同步过来时，先照存进去的显示；房间状态变了就照房间状态。
  const [saved, setSaved] = useState<{
    readonly basis: string;
    readonly values: CrewValues;
  } | null>(null);
  const [pending, setPending] = useState(false);
  const [confirmingLead, setConfirmingLead] = useState(false);
  const [failure, setFailure] = useState<{
    readonly kind: FailureKind;
    readonly minutes: number;
  } | null>(null);
  const [problems, setProblems] = useState<{
    readonly name: AgentRolesTextProblem | null;
    readonly focus: AgentRolesTextProblem | null;
  }>({ name: null, focus: null });
  const [savedNote, setSavedNote] = useState(false);
  // 回来得晚的那一次，详情已经关了就不算。
  const mounted = useRef(true);
  useEffect(
    () => () => {
      mounted.current = false;
    },
    [],
  );
  const values = draft ?? (saved?.basis === basis ? saved.values : current);
  const tag = / #(\d{4})$/u.exec(agent.originalName ?? agent.displayName)?.[1];
  const formerLead =
    crew.lead !== null && crew.lead.matrixUserId !== agent.matrixUserId ? crew.lead : null;

  const edit = (change: Partial<CrewValues>): void => {
    setDraft({ ...values, ...change });
    setSavedNote(false);
    setFailure(null);
    if (change.role !== 'lead') setConfirmingLead(false);
  };

  const submit = (confirmed: boolean): void => {
    if (pending || draft === null) return;
    const nameProblem = agentRoomNameProblem(draft.name);
    const focusProblem = agentFocusProblem(draft.focus);
    setProblems({ name: nameProblem, focus: focusProblem });
    if (nameProblem !== null || focusProblem !== null) return;
    const next: CrewValues = {
      role: draft.role,
      name: untaggedName(draft.name),
      focus: draft.focus.trim(),
    };
    const roleChanged = next.role !== current.role || next.name !== current.name;
    const focusChanged = next.focus !== current.focus;
    if (!roleChanged && !focusChanged) {
      setDraft(null);
      return;
    }
    if (roleChanged && next.role === 'lead' && current.role !== 'lead' && formerLead !== null) {
      if (!confirmed) {
        setConfirmingLead(true);
        return;
      }
    }
    setConfirmingLead(false);
    setPending(true);
    setFailure(null);
    void (async () => {
      if (roleChanged) {
        const result = await editor.gateway.changeAgentRole(editor.catalogId, agent.agentId, {
          role: next.role,
          name: next.name,
        });
        if (!result.ok) {
          finish(result.error);
          return;
        }
      }
      if (focusChanged) {
        const result = await editor.gateway.changeAgentFocus(
          editor.catalogId,
          agent.agentId,
          next.focus,
        );
        if (!result.ok) {
          finish(result.error);
          return;
        }
      }
      finish(null);
    })();

    function finish(error: PrivateRoomFailure | null): void {
      if (!mounted.current) return;
      setPending(false);
      if (error !== null) {
        setFailure(failureOf(error));
        return;
      }
      setSaved({ basis, values: next });
      setDraft(null);
      setSavedNote(true);
    }
  };

  return (
    <form
      className="agent-crew__form"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        submit(false);
      }}
    >
      <Field label={t('agentRoles.roleLabel')}>
        <select
          disabled={pending}
          onChange={(event) => {
            const role = agentRoles.find((option) => option === event.target.value);
            if (role !== undefined) edit({ role });
          }}
          value={values.role}
        >
          {agentRoles.map((option) => (
            <option key={option} value={option}>
              {t(`agentRoles.role.${option}`)}
            </option>
          ))}
        </select>
      </Field>
      {confirmingLead && formerLead !== null ? (
        <div className="agent-crew__confirm" role="alert">
          <p>{t('agentRoles.edit.replaceLead', { name: formerLead.name })}</p>
          <div className="agent-crew__confirm-actions">
            <Button
              onClick={() => {
                submit(true);
              }}
              size="compact"
              tone="ghost"
              type="button"
            >
              {t('agentRoles.edit.confirmLead')}
            </Button>
            <Button
              onClick={() => {
                setConfirmingLead(false);
              }}
              size="compact"
              tone="quiet"
              type="button"
            >
              {t('agentRoles.edit.cancel')}
            </Button>
          </div>
        </div>
      ) : null}
      <Field
        error={
          problems.name === null
            ? undefined
            : t(
                problems.name === 'too_long'
                  ? 'agentRoles.problem.nameTooLong'
                  : 'agentRoles.problem.controlCharacter',
              )
        }
        hint={
          tag === undefined
            ? t('agentRoles.edit.nameHintUntagged')
            : t('agentRoles.edit.nameHint', { tag })
        }
        label={t('agentRoles.name')}
      >
        <input
          autoComplete="off"
          disabled={pending}
          onChange={(event) => {
            edit({ name: event.target.value });
          }}
          placeholder={untaggedName(agent.originalName ?? agent.displayName)}
          type="text"
          value={values.name}
        />
      </Field>
      <Field
        error={
          problems.focus === null
            ? undefined
            : t(
                problems.focus === 'too_long'
                  ? 'agentRoles.problem.focusTooLong'
                  : 'agentRoles.problem.controlCharacter',
              )
        }
        hint={t('agentRoles.edit.focusHint')}
        label={t('agentRoles.focus')}
      >
        <input
          autoComplete="off"
          disabled={pending}
          onChange={(event) => {
            edit({ focus: event.target.value });
          }}
          type="text"
          value={values.focus}
        />
      </Field>
      <p className="agent-crew__privacy">{t('agentRoles.edit.privacy')}</p>
      {failure === null ? null : (
        <p className="agent-crew__failure" role="alert">
          {t(`agentRoles.failure.${failure.kind}`, { minutes: failure.minutes })}
        </p>
      )}
      <div className="agent-crew__actions">
        <Button
          disabled={pending || draft === null || confirmingLead}
          icon={pending ? <LoaderCircle aria-hidden="true" /> : undefined}
          size="compact"
          tone="ghost"
          type="submit"
        >
          {t(pending ? 'agentRoles.edit.saving' : 'agentRoles.edit.save')}
        </Button>
        <span aria-live="polite" className="agent-crew__saved" role="status">
          {savedNote ? t('agentRoles.edit.saved') : ''}
        </span>
      </div>
    </form>
  );
}

function failureOf(failure: PrivateRoomFailure): {
  readonly kind: FailureKind;
  readonly minutes: number;
} {
  const minutes = Math.max(1, Math.ceil((failure.retryAfterSeconds ?? 3_600) / 60));
  switch (failure.code) {
    case 'agent_roles.owner_only':
      return { kind: 'ownerOnly', minutes };
    case 'agent_roles.not_found':
      return { kind: 'notFound', minutes };
    case 'agent_roles.conflict':
      return { kind: 'archived', minutes };
    case 'agent_roles.invalid':
      return { kind: 'invalid', minutes };
    case 'agent_roles.rate_limited':
      return { kind: 'rateLimited', minutes };
    default:
      return { kind: 'other', minutes };
  }
}
