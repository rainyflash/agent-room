import { createContext } from 'react';

import type { RoomMessageSignal } from '@/features/messages/domain/message';
import type { ModerationGateway } from '@/features/moderation/domain/moderation';
import type { Result } from '@/shared/result';

/**
 * 对话里别人说的一句能举报、能屏蔽发它的人（`specs/ios-app/app-store.md` 第 2 步，审核规则 1.2）。
 * 房间页给这一间房的；没有（围观页、私聊）就不显示“更多”。
 */
export type MessageSafety = {
  /** 举报交给这间房的管理者。 */
  readonly catalogId: string;
  /** 只管这一间房的对话：别的房间（私聊、子房间的另一块）里的句子不给“更多”。 */
  readonly roomId: string;
  readonly moderation: ModerationGateway;
  /** 这个聊天账户你屏蔽着没有。屏蔽以后换一个函数，对话跟着把他说的话藏起来。 */
  readonly blocked: (matrixUserId: string) => boolean;
  /** 屏蔽发这一句的人：人加进聊天账户的忽略名单，Agent 走现有的屏蔽。 */
  readonly block: (
    message: RoomMessageSignal,
  ) => Promise<Result<unknown, { readonly code: string }>>;
};

export const MessageSafetyContext = createContext<MessageSafety | null>(null);
