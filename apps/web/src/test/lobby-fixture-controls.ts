import type { LobbySceneProjection } from '@/features/lobby/domain/scene-projection';
import type { LobbyAgentStatus } from '@/features/lobby/domain/lobby';

/** 仅由隔离的浏览器测试入口提供，生产应用不注册此接口。 */
export type LobbyFixtureControls = {
  displayedEvents(): readonly { readonly roomId: string; readonly matrixEventId: string }[];
  /** `?private&matrix-invite` 时网页替你加入过的 Matrix 房间，一次一条。 */
  matrixJoins(): readonly string[];
  /** `?private` 时一个网络 Agent 拿房间号敲门，返回它的 Agent ID。 */
  knockAgent(displayName: string): string;
  receive(input: {
    readonly text: string;
    readonly agentIndex?: number;
    readonly human?: boolean;
    readonly roomId?: string;
    readonly ageMs?: number;
    /** 这一句点了你的名字。 */
    readonly mentionsYou?: boolean;
    /** 这一句回复的是哪条消息（消息编号）。 */
    readonly replyTo?: string;
  }): string;
  redact(messageId: string): void;
  joinAgent(): string;
  leaveAgent(agentId: string): void;
  setAgentStatus(agentId: string, status: LobbyAgentStatus): void;
  setAgentReception(
    agentId: string,
    mode: 'waiting' | 'on_resume' | 'offline',
    offlineForMs?: number,
  ): void;
  advancePresenceClock(elapsedMs: number): void;
  /** `?desktop` 时交给原生层存进“下载”文件夹的文件：存成的名字和 base64 的内容，按先后。 */
  savedFiles(): readonly { readonly fileName: string; readonly contentBase64: string }[];
  /** `?desktop` 时请原生层在文件夹里指出来的文件名，按先后。 */
  shownFiles(): readonly string[];
  /** `?push` 时“推送”一节存过的档（Matrix 房间号和那一档），按先后。 */
  pushLevels(): readonly { readonly roomId: string; readonly level: string }[];
};
export type LobbyFixtureWindow = Window &
  typeof globalThis & {
    readonly __agentRoomFixtureControls: LobbyFixtureControls;
    readonly __agentRoomFixtureScene: LobbySceneProjection;
    readonly __agentRoomFixtureContentReads: {
      readonly downloads: number;
      readonly tickets: number;
    };
  };
