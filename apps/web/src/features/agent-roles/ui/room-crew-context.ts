import { createContext, useContext } from 'react';

import type { AgentRolesGateway, RoomCrew } from '../domain/agent-roles';

/** 房间里此刻的负责人：输入框上面那一句用。 */
export type CrewLead = {
  readonly matrixUserId: string;
  readonly agentId: string;
  /** 这间房里显示的名字。 */
  readonly name: string;
  /** 叫不醒：离线，也没有电脑开着后台回复替它收着。 */
  readonly offline: boolean;
};

/** 房主改分工的那个口子；不是房主、房间归档了时没有。 */
export type CrewEditor = {
  readonly catalogId: string;
  readonly gateway: AgentRolesGateway;
};

/**
 * 一间房的分工（`specs/agent-roles/design.md`），房间页给，对话、输入框、Agent 详情从这里拿：中间隔着好几层。
 * 私聊、围观页、公共大厅没有。
 */
export type RoomCrewView = {
  /** Matrix 房间 ID：只给这间房的对话用。 */
  readonly roomId: string;
  readonly crew: RoomCrew;
  /** 房间里此刻的 Agent 名片上签的原名，按 Matrix ID。 */
  readonly originalNames: ReadonlyMap<string, string>;
  /** 按 Matrix ID 怎么称呼：房间里的 Agent（房间里的名字）和认得出名字的人。 */
  readonly names: ReadonlyMap<string, string>;
  readonly lead: CrewLead | null;
  /** 点消息作者的名字打开这个 Agent 的详情；不给就只是字。 */
  readonly openAgent: ((agentId: string) => void) | null;
  readonly editor: CrewEditor | null;
  readonly selfMatrixUserId: string | null;
};

export const RoomCrewContext = createContext<RoomCrewView | null>(null);

/** 这间房的分工；不是这间房（私聊、别的房间的对话）时为空。 */
export function useRoomCrew(roomId: string | null): RoomCrewView | null {
  const view = useContext(RoomCrewContext);
  return roomId !== null && view?.roomId === roomId ? view : null;
}

/** 不管是哪间房：Agent 详情只开在房间页上，用眼前这间房的。 */
export function useCurrentRoomCrew(): RoomCrewView | null {
  return useContext(RoomCrewContext);
}
