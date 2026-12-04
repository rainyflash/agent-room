import {
  agentRolesViewSchema,
  type AgentRole,
  type AgentRolesGateway,
  type AgentRolesView,
} from '@/features/agent-roles/domain/agent-roles';
import {
  PrivateRoomHttp,
  type PrivateRoomHttpOptions,
} from '@/features/private-rooms/adapters/private-room-http';
import type { PrivateRoomFailure } from '@/features/private-rooms/domain/private-room';
import type { Result } from '@/shared/result';

type Answer<T> = Promise<Result<T, PrivateRoomFailure>>;

/**
 * 房主改房间里 Agent 的分工（`specs/agent-roles/design.md`“控制面”）。和私人房间的客户端一样经组合根注入的
 * fetch 带着登录发请求（桌面端由原生层代发）；回答是新的，不加 `.strict()`。
 */
export class ControlPlaneAgentRolesClient implements AgentRolesGateway {
  readonly #http: PrivateRoomHttp;

  constructor(options: PrivateRoomHttpOptions) {
    this.#http = new PrivateRoomHttp(options);
  }

  changeAgentRole(
    catalogId: string,
    agentId: string,
    change: { readonly role: AgentRole; readonly name: string },
  ): Answer<AgentRolesView> {
    return this.#http.request(
      agentPath(catalogId, agentId),
      { body: JSON.stringify({ role: change.role, name: change.name }), method: 'PUT' },
      agentRolesViewSchema,
    );
  }

  changeAgentFocus(catalogId: string, agentId: string, text: string): Answer<AgentRolesView> {
    return this.#http.request(
      `${agentPath(catalogId, agentId)}/focus`,
      { body: JSON.stringify({ text }), method: 'PUT' },
      agentRolesViewSchema,
    );
  }
}

function agentPath(catalogId: string, agentId: string): string {
  return `/private-rooms/${encodeURIComponent(catalogId)}/agent-roles/${encodeURIComponent(agentId)}`;
}
