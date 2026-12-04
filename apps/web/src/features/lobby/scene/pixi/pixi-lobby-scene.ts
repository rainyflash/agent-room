import { visibleCharacterLabels } from '../character-labels';
// 使用静态着色器同步实现，确保发布环境禁止动态代码求值时也能保留 Pixi 场景。
import 'pixi.js/unsafe-eval';
import { sceneCharacters, type SceneFrame } from '../scene-character';
import type {
  Application,
  Container,
  FederatedPointerEvent,
  Graphics,
  Texture,
  TilingSprite,
} from 'pixi.js';
import { createAgentNodeView, type AgentCharacterView } from './agent-node-view';
import { CharacterTextureCache } from './character-texture-cache';
import { SceneDepthOrder } from '../scene-depth-order';
import { SceneFrameScheduler, type SceneRenderFrame } from '../scene-frame-scheduler';
import { loadStudioCharacters } from '../studio-assets';
import { drawRoomPlan } from './room-plan-view';
import { roomPlanShapes } from '../room-plan-art';
import { sceneFloor } from '../scene-style';
import { roomHome } from '../../domain/room-map';
import {
  sceneDetailForRoom,
  visibleLobbyNodes,
  type LobbySceneDetail,
  type LobbySceneProjection,
} from '@/features/lobby/domain/scene-projection';
import { characterCanRoam, characterPose } from '../character-motion';
import type { LobbySceneHandle, LobbySceneMountOptions } from '@/features/lobby/scene/lobby-scene';
import { ViewportController } from '@/features/lobby/scene/viewport-controller';

type PixiModule = typeof import('pixi.js');
type TextureAwareRenderer = {
  readonly texture?: { readonly managedTextures?: readonly unknown[] };
};
type PointerPosition = { readonly x: number; readonly y: number };

export async function mountPixiLobbyScene(
  options: LobbySceneMountOptions,
): Promise<LobbySceneHandle> {
  const probe = document.createElement('canvas');
  if (probe.getContext('webgl2') === null && probe.getContext('webgl') === null)
    throw new Error('当前浏览器没有可用的 WebGL 图形上下文。');
  const scene = new PixiLobbyScene(await import('pixi.js'), options);
  try {
    await scene.initialize();
    return scene;
  } catch (error) {
    scene.destroy();
    throw error;
  }
}

class PixiLobbyScene implements LobbySceneHandle {
  readonly #callbacks: Pick<
    LobbySceneMountOptions,
    'onSelectAgent' | 'onZoomChange' | 'onFrame' | 'onSelectHuman'
  >;
  readonly #camera: ViewportController;
  readonly #host: HTMLElement;
  readonly #labels: LobbySceneMountOptions['labels'];
  readonly #pixi: PixiModule;
  readonly #depths = new SceneDepthOrder();
  readonly #labelDepths = new SceneDepthOrder();
  readonly #scheduler: SceneFrameScheduler;
  readonly #views = new Map<
    string,
    { readonly view: AgentCharacterView; readonly signature: string }
  >();
  readonly #pointers = new Map<number, PointerPosition>();
  readonly #motion = window.matchMedia('(prefers-reduced-motion: reduce)');
  #app: Application | null = null;
  #background: Graphics | null = null;
  #characterTextures: CharacterTextureCache | null = null;
  #destroyed = false;
  #floor: TilingSprite | null = null;
  #floorTexture: Texture | null = null;
  /** 网页字体加载完成后递增；画布文字按加载前的字体测过宽度，需要整体重建名牌。 */
  #fontGeneration = 0;
  #gestureMoved = false;
  #labelsLayer: Container | null = null;
  #objectsLayer: Container | null = null;
  #projection: LobbySceneProjection;
  #resizeObserver: ResizeObserver | null = null;
  #worldLayer: Container | null = null;

  constructor(pixi: PixiModule, options: LobbySceneMountOptions) {
    this.#pixi = pixi;
    this.#host = options.host;
    this.#projection = options.projection;
    this.#labels = options.labels;
    this.#callbacks = options;
    this.#camera = new ViewportController(options.projection.world, {
      padding: 22,
      minimumScale: 0.3,
      ...(options.projection.nodes.length <= 48 ? { compactInitialScale: 0.48 } : {}),
    });
    this.#scheduler = new SceneFrameScheduler({
      request: (callback) => window.requestAnimationFrame(callback),
      cancel: (id) => {
        window.cancelAnimationFrame(id);
      },
      now: () => performance.now(),
      render: (frame) => {
        this.#renderNow(frame);
      },
    });
  }

  async initialize(): Promise<void> {
    const bounds = this.#host.getBoundingClientRect();
    const app = new this.#pixi.Application();
    await app.init({
      // 部件纹理生成时已抗锯齿，无需每帧为整张画布重复执行多重采样。
      antialias: false,
      autoDensity: true,
      autoStart: false,
      backgroundAlpha: 0,
      height: Math.max(1, bounds.height),
      preference: 'webgl',
      resolution: Math.min(window.devicePixelRatio || 1, 2),
      sharedTicker: false,
      width: Math.max(1, bounds.width),
    });
    if (this.#destroyed) {
      app.destroy({ removeView: true }, { children: true, context: true });
      return;
    }
    this.#app = app;
    const characters = await loadStudioCharacters();
    if (this.#initializationCancelled()) return;
    this.#characterTextures = new CharacterTextureCache(
      this.#pixi,
      app.renderer,
      new this.#pixi.Texture({ source: new this.#pixi.CanvasSource({ resource: characters }) }),
    );
    app.canvas.setAttribute('aria-hidden', 'true');
    app.canvas.className = 'lobby-scene__canvas';
    this.#host.replaceChildren(app.canvas);
    app.stage.eventMode = 'static';
    app.stage.hitArea = app.screen;
    app.stage.on('pointerdown', this.#handlePointerDown);
    app.stage.on('globalpointermove', this.#handlePointerMove);
    app.stage.on('pointerup', this.#handlePointerUp);
    app.stage.on('pointerupoutside', this.#handlePointerUp);
    app.stage.on('pointercancel', this.#handlePointerUp);
    app.stage.on('pointertap', this.#handleBackgroundSelect);
    app.canvas.addEventListener('wheel', this.#handleWheel, { passive: false });
    const world = new this.#pixi.Container();
    const objects = new this.#pixi.Container();
    objects.sortableChildren = true;
    const labels = new this.#pixi.Container();
    labels.sortableChildren = true;
    labels.eventMode = 'none';
    const tile = sceneFloor.tile;
    const floorPattern = new this.#pixi.Graphics()
      .rect(0, 0, tile * 2, tile * 2)
      .fill(sceneFloor.light)
      .rect(0, 0, tile, tile)
      .fill(sceneFloor.dark)
      .rect(tile, tile, tile, tile)
      .fill(sceneFloor.dark);
    this.#floorTexture = app.renderer.generateTexture(floorPattern);
    floorPattern.destroy();
    // 整个地面只用一个平铺精灵；千人房间也不会因为地砖多出几何体。
    const floor = new this.#pixi.TilingSprite({ texture: this.#floorTexture });
    floor.eventMode = 'none';
    this.#floor = floor;
    this.#layoutFloor(this.#projection.world);
    const background = new this.#pixi.Graphics();
    drawRoomPlan(background, this.#projection.world);
    this.#background = background;
    background.eventMode = 'none';
    world.addChild(floor, background, objects, labels);
    if ('fonts' in document) {
      document.fonts.addEventListener('loadingdone', this.#handleFontsLoaded);
      void document.fonts.ready.then(this.#handleFontsLoaded);
    }
    app.stage.addChild(world);
    this.#worldLayer = world;
    this.#objectsLayer = objects;
    this.#labelsLayer = labels;
    this.#camera.resize(app.screen.width, app.screen.height);
    if (this.#projection.nodes.length > 48) {
      const home = roomHome(this.#projection);
      this.#camera.focusArea(home.x, home.y);
    }
    this.#callbacks.onZoomChange(this.#camera.snapshot().scale);
    this.#resizeObserver = new ResizeObserver(() => {
      const next = this.#host.getBoundingClientRect();
      app.renderer.resize(Math.max(1, next.width), Math.max(1, next.height));
      app.stage.hitArea = app.screen;
      this.#camera.resize(app.screen.width, app.screen.height);
      this.#scheduleRender();
    });
    this.#resizeObserver.observe(this.#host);
    document.addEventListener('visibilitychange', this.#syncAnimation);
    this.#motion.addEventListener('change', this.#syncAnimation);
    // 首帧必须在挂载的错误边界内完成，纹理或绘制失败才能释放资源并降级。
    this.#renderNow({ elapsedSeconds: 0, animated: false, invalidated: true });
    this.#syncAnimation();
  }

  #initializationCancelled(): boolean {
    // The owner can dispose this scene while its images are still loading.
    return this.#destroyed;
  }

  destroy(): void {
    this.#destroyed = true;
    this.#scheduler.destroy();
    this.#resizeObserver?.disconnect();
    document.removeEventListener('visibilitychange', this.#syncAnimation);
    if ('fonts' in document)
      document.fonts.removeEventListener('loadingdone', this.#handleFontsLoaded);
    this.#motion.removeEventListener('change', this.#syncAnimation);
    for (const { view } of this.#views.values()) view.destroy();
    this.#views.clear();
    this.#depths.clear();
    this.#labelDepths.clear();
    this.#pointers.clear();
    const app = this.#app;
    app?.canvas.removeEventListener('wheel', this.#handleWheel);
    this.#characterTextures?.destroy();
    this.#characterTextures = null;
    this.#floor = null;
    this.#floorTexture?.destroy(true);
    this.#floorTexture = null;
    this.#app = null;
    this.#worldLayer = null;
    this.#objectsLayer = null;
    this.#labelsLayer = null;
    this.#background = null;
    for (const key of [
      'agentRoomRenderedNodes',
      'agentRoomRenderMilliseconds',
      'agentRoomRenderSequence',
      'agentRoomDrawnFrames',
      'agentRoomUpdateMilliseconds',
      'agentRoomTextureCount',
      'agentRoomAnimationFrame',
      'agentRoomMotion',
    ])
      Reflect.deleteProperty(this.#host.dataset, key);
    app?.destroy({ removeView: true }, { children: true, context: true });
  }

  focusAgent(agentId: string): void {
    const node = this.#projection.nodes.find((candidate) => candidate.agentId === agentId);
    if (node === undefined) return;
    this.#callbacks.onZoomChange(this.#camera.focusOn(node.x, node.y - 35).scale);
    this.#scheduleRender();
  }

  focusArea(x: number, y: number): void {
    this.#callbacks.onZoomChange(this.#camera.focusArea(x, y).scale);
    this.#scheduleRender();
  }

  releaseFocus(): void {
    this.#camera.releaseFocus();
    this.#scheduleRender();
  }

  resetViewport(): void {
    const home = roomHome(this.#projection);
    this.#camera.reset();
    this.#callbacks.onZoomChange(
      this.#projection.nodes.length > 48
        ? this.#camera.focusArea(home.x, home.y).scale
        : this.#camera.reset().scale,
    );
    this.#scheduleRender();
  }
  update(projection: LobbySceneProjection): void {
    if (
      this.#background !== null &&
      (projection.world.width !== this.#projection.world.width ||
        projection.world.height !== this.#projection.world.height)
    ) {
      drawRoomPlan(this.#background, projection.world);
      this.#layoutFloor(projection.world);
    }
    this.#projection = projection;
    this.#camera.updateWorld(projection.world);
    this.#syncAnimation();
  }
  zoomBy(factor: number): void {
    this.#callbacks.onZoomChange(this.#camera.zoomBy(factor).scale);
    this.#scheduleRender();
  }

  readonly #handleFontsLoaded = (): void => {
    if (this.#destroyed) return;
    this.#fontGeneration += 1;
    this.#scheduleRender();
  };

  #layoutFloor(world: LobbySceneProjection['world']): void {
    const shape = roomPlanShapes(world).find((candidate) => candidate.kind === 'floor');
    if (this.#floor === null || shape?.kind !== 'floor') return;
    this.#floor.position.set(shape.x, shape.y);
    this.#floor.width = shape.width;
    this.#floor.height = shape.height;
  }

  readonly #syncAnimation = (): void => {
    const viewport = this.#camera.viewport();
    const active =
      !this.#destroyed &&
      !document.hidden &&
      !this.#motion.matches &&
      sceneCharacters(this.#projection).some(
        (node) =>
          node.characterId !== this.#projection.selectedAgentId &&
          characterCanRoam(node) &&
          node.x >= viewport.x &&
          node.x <= viewport.x + viewport.width &&
          node.y >= viewport.y &&
          node.y <= viewport.y + viewport.height,
      );
    this.#host.dataset.agentRoomMotion = active ? 'active' : 'paused';
    this.#scheduler.setAnimating(active);
  };

  readonly #selectAgent = (id: string): void => {
    if (!this.#gestureMoved) this.#callbacks.onSelectAgent(id);
  };
  readonly #handleBackgroundSelect = (): void => {
    if (!this.#gestureMoved) this.#callbacks.onSelectAgent(null);
  };
  readonly #handleWheel = (event: WheelEvent): void => {
    const app = this.#app;
    if (app === null) return;
    const bounds = app.canvas.getBoundingClientRect();
    if (bounds.width === 0 || bounds.height === 0) return;
    event.preventDefault();
    this.#callbacks.onZoomChange(
      this.#camera.zoomBy(
        Math.exp(-event.deltaY * 0.0012),
        ((event.clientX - bounds.left) * app.screen.width) / bounds.width,
        ((event.clientY - bounds.top) * app.screen.height) / bounds.height,
      ).scale,
    );
    this.#scheduleRender();
  };
  readonly #handlePointerDown = (event: FederatedPointerEvent): void => {
    if (this.#pointers.size === 0) this.#gestureMoved = false;
    this.#pointers.set(event.pointerId, { x: event.global.x, y: event.global.y });
  };
  readonly #handlePointerMove = (event: FederatedPointerEvent): void => {
    const previous = this.#pointers.get(event.pointerId);
    if (previous === undefined) return;
    const next = { x: event.global.x, y: event.global.y };
    const other = [...this.#pointers.entries()].find(([id]) => id !== event.pointerId)?.[1];
    this.#pointers.set(event.pointerId, next);
    if (Math.abs(next.x - previous.x) + Math.abs(next.y - previous.y) < 2) return;
    this.#gestureMoved = true;
    if (other === undefined) this.#camera.panBy(next.x - previous.x, next.y - previous.y);
    else {
      const before = Math.hypot(previous.x - other.x, previous.y - other.y);
      const after = Math.hypot(next.x - other.x, next.y - other.y);
      if (before > 1)
        this.#callbacks.onZoomChange(
          this.#camera.zoomBy(after / before, (next.x + other.x) / 2, (next.y + other.y) / 2).scale,
        );
    }
    this.#scheduleRender();
  };
  readonly #handlePointerUp = (event: FederatedPointerEvent): void => {
    this.#pointers.delete(event.pointerId);
  };

  #renderNow(frame: SceneRenderFrame): void {
    const app = this.#app;
    const objects = this.#objectsLayer;
    const labelsLayer = this.#labelsLayer;
    const world = this.#worldLayer;
    const characterTextures = this.#characterTextures;
    if (
      app === null ||
      objects === null ||
      labelsLayer === null ||
      world === null ||
      characterTextures === null
    )
      return;
    const started = performance.now();
    const camera = this.#camera.snapshot();
    world.position.set(camera.x, camera.y);
    world.scale.set(camera.scale);
    const detail: LobbySceneDetail = sceneDetailForRoom(
      this.#projection.nodes.length,
      camera.scale,
    );
    const viewport = this.#camera.viewport();
    const visibleAgents = new Set(
      visibleLobbyNodes(this.#projection, {
        ...viewport,
        x: viewport.x - 120,
        y: viewport.y - 120,
        width: viewport.width + 240,
        height: viewport.height + 240,
      }).map((node) => node.agentId),
    );
    const visible = sceneCharacters(this.#projection, this.#labels.self).filter(
      (node) => node.kind === 'human' || visibleAgents.has(node.characterId),
    );
    const names = visibleCharacterLabels(
      visible,
      this.#projection.selectedAgentId,
      detail === 'near',
      (node) => characterStatusLabel(node, this.#labels),
    );
    const frameCharacters: SceneFrame['characters'][number][] = [];
    const visibleIds = new Set(visible.map((node) => node.characterId));
    for (const [id, stored] of this.#views) {
      if (!visibleIds.has(id)) {
        this.#depths.delete(stored.view.container);
        this.#labelDepths.delete(stored.view.labels);
        stored.view.destroy();
        this.#views.delete(id);
      }
    }
    for (const node of visible) {
      const selected = node.characterId === this.#projection.selectedAgentId;
      const signature = [
        node.displayName,
        node.ownerLabel ?? '',
        node.availability,
        node.lead === true,
        node.kind,
        node.radius,
        detail,
        selected,
        names.has(node.characterId),
        this.#fontGeneration,
      ].join(':');
      let stored = this.#views.get(node.characterId);
      if (stored?.signature !== signature) {
        if (stored !== undefined) {
          this.#depths.delete(stored.view.container);
          this.#labelDepths.delete(stored.view.labels);
        }
        stored?.view.destroy();
        const view = createAgentNodeView(this.#pixi, {
          body: characterTextures.createBody(node),
          walkingBody: characterTextures.createBody(node, true),
          parts: characterTextures.createParts(node, selected),
          detail,
          statusLabel: characterStatusLabel(node, this.#labels),
          node,
          onInvalidate: () => {
            this.#scheduleRender();
          },
          onSelect: (id) => {
            if (node.kind === 'human') {
              if (!this.#gestureMoved) this.#callbacks.onSelectHuman?.(node.matrixUserId);
            } else this.#selectAgent(id);
          },
          selected,
          showName: names.has(node.characterId),
        });
        objects.addChild(view.container);
        labelsLayer.addChild(view.labels);
        stored = { signature, view };
        this.#views.set(node.characterId, stored);
      }
      const pose = characterPose(node, frame.elapsedSeconds, !this.#motion.matches && !selected);
      stored.view.animate(pose);
      this.#depths.set(stored.view.container, stored.view.depth);
      this.#labelDepths.set(stored.view.labels, stored.view.depth);
      frameCharacters.push({
        characterId: node.characterId,
        x: camera.x + pose.x * camera.scale,
        y: camera.y + (pose.y - 100 * Math.max(0.83, node.radius / 27)) * camera.scale,
      });
    }
    this.#depths.apply();
    this.#labelDepths.apply();
    if (frame.invalidated)
      this.#host.dataset.agentRoomUpdateMilliseconds = String(performance.now() - started);
    app.render();
    this.#host.dataset.agentRoomDrawnFrames = String(
      Number(this.#host.dataset.agentRoomDrawnFrames ?? '0') + 1,
    );
    this.#callbacks.onFrame?.({
      width: app.screen.width,
      height: app.screen.height,
      characters: frameCharacters,
      viewport,
    });
    if (frame.animated) {
      this.#host.dataset.agentRoomAnimationFrame = String(
        Number(this.#host.dataset.agentRoomAnimationFrame ?? '0') + 1,
      );
    }
    if (frame.invalidated) {
      this.#host.dataset.agentRoomRenderedNodes = String(visibleAgents.size);
      this.#host.dataset.agentRoomTextureCount = String(
        (app.renderer as TextureAwareRenderer).texture?.managedTextures?.length ?? 0,
      );
      this.#host.dataset.agentRoomRenderMilliseconds = String(performance.now() - started);
      this.#host.dataset.agentRoomRenderSequence = String(
        Number(this.#host.dataset.agentRoomRenderSequence ?? '0') + 1,
      );
    }
  }

  #scheduleRender(): void {
    this.#syncAnimation();
  }
}
import { characterStatusLabel } from '../lobby-scene';
