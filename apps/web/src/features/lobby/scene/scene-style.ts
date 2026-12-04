import type { AgentStateKey } from '@/features/lobby/domain/agent-attendance';
import type { SceneCharacter } from './scene-character';

/**
 * 游戏大厅场景的颜色、描边与名牌几何。Pixi 与无 WebGL 的 SVG 回退共用这一份，
 * 以前两边各写一套字面量，选中环、徽标描边和名牌位置已经悄悄不一致。
 * 画布读不到 CSS 变量，这里的颜色与 packages/ui-system 的令牌保持同值。
 */
export const sceneInk = '#2a2733';
export const sceneFont = 'Geist Variable, Noto Sans SC Variable, sans-serif';

export const sceneStrokeWidth = { wall: 6, furniture: 3 } as const;

export const sceneFloor = { tile: 56, light: '#fff1d3', dark: '#fbe6bc' } as const;

export const characterShadow = { color: sceneInk, alpha: 0.16 } as const;

export const selectionRing = {
  outer: sceneInk,
  outerWidth: 6,
  inner: '#ffc53d',
  innerWidth: 3,
} as const;

export const humanMarker = { fill: sceneInk, mark: '#ffffff' } as const;

/**
 * 负责人头上的小记号（specs/agent-roles/design.md“网页”）：一颗明黄的星，描一圈墨色。位置以脚为原点，
 * 在头顶上面一点。
 */
export const leadMark = {
  x: 0,
  y: -100,
  outerRadius: 9,
  innerRadius: 4,
  points: 5,
  fill: '#ffc53d',
  strokeWidth: 2,
} as const;

/** 星的几个顶点，SVG 和 Pixi 画的是同一颗。 */
export function leadMarkPoints(): readonly number[] {
  const coordinates: number[] = [];
  for (let index = 0; index < leadMark.points * 2; index += 1) {
    const radius = index % 2 === 0 ? leadMark.outerRadius : leadMark.innerRadius;
    const angle = -Math.PI / 2 + (index * Math.PI) / leadMark.points;
    coordinates.push(leadMark.x + Math.cos(angle) * radius, leadMark.y + Math.sin(angle) * radius);
  }
  return coordinates;
}

/**
 * 状态贴纸与头顶圆点共用的底色：在等消息是薄荷绿，重连中和离线是灰，别的白底，人也是白底。
 * 彩色底上只放墨色字，对比度都在 8:1 以上。
 */
const availabilityFill: Readonly<Record<AgentStateKey, string>> = {
  waiting: '#bde8d8',
  on_resume: '#ffffff',
  unknown: '#ffffff',
  reconnecting: '#e9e4da',
  offline: '#e9e4da',
};

export function characterFill(node: Pick<SceneCharacter, 'availability'>): string {
  return node.availability === undefined ? '#ffffff' : availabilityFill[node.availability];
}

/** 重连中、离线的人物画淡一些；名牌和贴纸不跟着变淡，灰色贴纸已经说明了，名字要保持可读。 */
export function characterDimmed(node: Pick<SceneCharacter, 'availability'>): boolean {
  return node.availability === 'reconnecting' || node.availability === 'offline';
}

/**
 * 名牌在人物脚下；标签避让在 character-labels.ts 里预留了 y + 8 到 y + 66 的高度，
 * 名牌下还写着“谁的 Agent”时再往下多留 {@link ownerTag} 那一行。
 */
export const nameplate = {
  top: 12,
  height: 26,
  paddingX: 10,
  fontSize: 15,
  fontWeight: '600',
  fill: '#ffffff',
  stroke: sceneInk,
  strokeWidth: 2,
} as const;

export const statusSticker = {
  gap: 4,
  height: 22,
  paddingX: 8,
  fontSize: 13,
  fontWeight: '600',
  stroke: sceneInk,
  strokeWidth: 2,
} as const;

/** 贴纸下面一行“谁的 Agent”：比贴纸小一号，白底，免得和在不在等消息的颜色混在一起。 */
export const ownerTag = {
  gap: 4,
  height: 20,
  paddingX: 7,
  fontSize: 12,
  fontWeight: '500',
  fill: '#ffffff',
  stroke: sceneInk,
  strokeWidth: 1.5,
} as const;

/** 名牌、贴纸、“谁的 Agent”从上到下的位置；Pixi 和 SVG 回退共用。 */
export function labelStack(hasStatus: boolean): {
  readonly status: number;
  readonly owner: number;
} {
  const status = nameplate.top + nameplate.height + statusSticker.gap;
  return {
    status,
    owner:
      (hasStatus ? status + statusSticker.height : nameplate.top + nameplate.height) + ownerTag.gap,
  };
}

const segments = new Intl.Segmenter(undefined, { granularity: 'grapheme' });

/** SVG 回退拿不到画布测量，按字形估宽：中日韩与表情占满一个字号，其余约 0.56 个字号。 */
export function estimatedTextWidth(text: string, fontSize: number): number {
  let width = 0;
  for (const { segment } of segments.segment(text)) {
    const codePoint = segment.codePointAt(0) ?? 0;
    width += codePoint >= 0x2e80 ? fontSize : fontSize * 0.56;
  }
  return Math.ceil(width);
}
