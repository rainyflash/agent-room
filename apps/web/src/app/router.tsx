import {
  createRootRoute,
  createRoute,
  createRouter,
  lazyRouteComponent,
  redirect,
} from '@tanstack/react-router';
import { type ComponentProps, type ComponentType, lazy, Suspense, useCallback } from 'react';

import { RootLayout } from '@/app/root-layout';
import { RouteUnavailable } from '@/app/route-unavailable';
import {
  exploreFilterFromSearch,
  exploreSearchFromFilter,
  normalizeExploreSearch,
  type ExploreFilter,
} from '@/features/explore/domain/explore';
import { normalizeWatchSearch } from '@/features/public-watch/domain/public-watch';
import {
  rememberRoomPageLayout,
  rememberedRoomPageLayout,
  resolveRoomPageLayout,
} from '@/features/lobby/application/room-page-layout';
import { LobbyStateBoundary } from '@/features/lobby/ui/lobby-state-boundary';
import { PublicLobbyEntryBoundary } from '@/features/lobby-entry/ui/public-lobby-entry-boundary';
import { ConnectionPage } from '@/features/session/ui/connection-page';
import { LandingPage } from '@/features/landing/ui/landing-page';
import { useSession } from '@/features/session/ui/session-provider';
import { isSettingsSection } from '@/features/settings/ui/settings-sections';
import {
  contextIdentifierSchema,
  lobbySearchWithAgent,
  lobbySearchWithDirectSession,
  lobbySearchWithDoor,
  lobbySearchWithLayout,
  lobbySearchWithMessage,
  lobbySearchWithView,
  lobbySearchWithRoomPanel,
  normalizeConnectSearch,
  normalizeLobbySearch,
  normalizeWorkspaceSearch,
  routeIdentifierSchema,
} from '@/shared/routing/route-state';

// 首页与连接页随入口一起加载；其余页面打开时再下载，入口包小一些，冷启动更快。
// 直接挂在路由上的页面由路由先加载好再渲染；放在边界组件里的页面自己带 Suspense。
function lazyPage<Props extends object>(
  load: () => Promise<ComponentType<Props>>,
): ComponentType<Props> {
  const Page = lazy(async () => ({ default: await load() }));
  return function LazyPage(props: Props) {
    return (
      <Suspense fallback={null}>
        <Page {...(props as ComponentProps<typeof Page>)} />
      </Suspense>
    );
  };
}

const InboxPage = lazyPage(async () => (await import('@/features/inbox/ui/inbox-page')).InboxPage);
const SettingsRoute = lazyPage(
  async () => (await import('@/features/settings/ui/settings-route')).SettingsRoute,
);
const GuidePage = lazyRouteComponent(() => import('@/features/guide/ui/guide-page'), 'GuidePage');
const PrivacyPage = lazyRouteComponent(
  () => import('@/features/privacy/ui/privacy-page'),
  'PrivacyPage',
);
const TermsPage = lazyRouteComponent(() => import('@/features/terms/ui/terms-page'), 'TermsPage');
// 打开别人发来的邀请链接（specs/room-people/design.md）。
const JoinInvitePage = lazyPage(
  async () => (await import('@/features/room-directory/ui/join-invite-page')).JoinInvitePage,
);
const RoomDirectoryPage = lazyPage(
  async () => (await import('@/features/room-directory/ui/room-directory-page')).RoomDirectoryPage,
);
// 围观页带着大厅场景（Pixi），打开时再下载。
const PublicWatchPage = lazyPage(
  async () => (await import('@/features/public-watch/ui/public-watch-page')).PublicWatchPage,
);
// 发现页：公开房间的目录（specs/public-rooms/design.md“发现页”）。
const ExplorePage = lazyPage(
  async () => (await import('@/features/explore/ui/explore-page')).ExplorePage,
);
const AccountWorkspacePage = lazyPage(
  async () => (await import('@/features/workspace/ui/account-workspace-page')).AccountWorkspacePage,
);

const LobbyPage = lazy(async () => {
  const module = await import('@/features/lobby/ui/lobby-page');
  return { default: module.LobbyPage };
});

const rootRoute = createRootRoute({ component: RootLayout });
// “关于与更新”并进了设置：旧链接转到“设置 → 关于”。
const aboutRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/about',
  beforeLoad: () => {
    // eslint-disable-next-line @typescript-eslint/only-throw-error -- 路由库用抛出 redirect 表示跳转。
    throw redirect({ params: { section: 'about' }, replace: true, to: '/settings/$section' });
  },
});

const guideRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/guide',
  component: GuidePage,
});
const indexRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/',
  component: LandingPage,
});
// 隐私说明：MCP 目录和应用目录收录时要看，不登录也能打开。
const privacyRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/privacy',
  component: PrivacyPage,
});
// 使用条款：注册时要勾同意（specs/terms-of-use/design.md），注册页链到这里，不登录也能打开。
const termsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/terms',
  component: TermsPage,
});

// 不登录也能看公共大厅（specs/public-lobby-watch/design.md）：/watch 是默认大厅。
// 大厅人多分成几间时，`?shard=` 看第几间（specs/launch-capacity/design.md 第 4 步）。
const watchRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/watch',
  validateSearch: normalizeWatchSearch,
  component: WatchBoundary,
});
const watchLobbyRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/watch/$slug',
  validateSearch: normalizeWatchSearch,
  component: WatchLobbyBoundary,
});

const connectRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/connect',
  validateSearch: normalizeConnectSearch,
  component: ConnectionPage,
});

const lobbyRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/lobby/$catalogId',
  validateSearch: normalizeLobbySearch,
  component: LobbyBoundary,
});

// 首次使用页已经去掉（界面翻新第 3 步）：旧链接转到“我的 Agent”。
const onboardingRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/onboarding',
  beforeLoad: () => {
    // eslint-disable-next-line @typescript-eslint/only-throw-error -- 路由库用抛出 redirect 表示跳转。
    throw redirect({ replace: true, search: {}, to: '/workspace' });
  },
});

const workspaceRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/workspace',
  validateSearch: normalizeWorkspaceSearch,
  component: WorkspaceBoundary,
});

// 邀请链接是 `/join#<秘密>`：秘密在入口渲染之前就收进这个标签页、从地址栏去掉了。
const joinRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/join',
  component: JoinBoundary,
});

const roomDirectoryRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/rooms',
  component: RoomDirectoryBoundary,
});
// 发现页不登录也能看，但放在登录会话里：从顶栏点过来、点回去都不会断开消息。
// `/explore/$code` 是打开着一间房的详情；搜索、筛选和排序都在地址上。
const exploreRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/explore',
  validateSearch: normalizeExploreSearch,
  component: ExploreBoundary,
});
const exploreRoomRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/explore/$code',
  validateSearch: normalizeExploreSearch,
  component: ExploreRoomBoundary,
});
const inboxRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/inbox',
  component: InboxBoundary,
});

const lobbyInstanceRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/lobby/$catalogId/instance/$roomId',
  validateSearch: normalizeLobbySearch,
  component: LobbyInstanceBoundary,
});

const settingsIndexRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/settings',
  beforeLoad: () => {
    // eslint-disable-next-line @typescript-eslint/only-throw-error -- 路由库用抛出 redirect 表示跳转。
    throw redirect({ params: { section: 'general' }, replace: true, to: '/settings/$section' });
  },
});

const settingsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/settings/$section',
  component: SettingsBoundary,
});

const adminRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/admin/$scope',
  component: AdminBoundary,
});

const routeTree = rootRoute.addChildren([
  aboutRoute,
  guideRoute,
  indexRoute,
  privacyRoute,
  termsRoute,
  watchRoute,
  watchLobbyRoute,
  connectRoute,
  onboardingRoute,
  workspaceRoute,
  roomDirectoryRoute,
  exploreRoute,
  exploreRoomRoute,
  joinRoute,
  inboxRoute,
  lobbyRoute,
  lobbyInstanceRoute,
  settingsIndexRoute,
  settingsRoute,
  adminRoute,
]);

export const router = createRouter({
  routeTree,
  defaultNotFoundComponent: () => (
    <RouteUnavailable invalid routeLabel={window.location.pathname} />
  ),
});

function WatchBoundary() {
  const { shard } = watchRoute.useSearch();
  const navigate = watchRoute.useNavigate();
  const onSelectShard = useCallback(
    (next: number | null) => {
      void navigate({ search: next === null ? {} : { shard: next }, to: '/watch' });
    },
    [navigate],
  );
  return <PublicWatchPage onSelectShard={onSelectShard} shard={shard ?? null} slug={null} />;
}

function WatchLobbyBoundary() {
  const { slug } = watchLobbyRoute.useParams();
  const { shard } = watchLobbyRoute.useSearch();
  const navigate = watchLobbyRoute.useNavigate();
  const onSelectShard = useCallback(
    (next: number | null) => {
      void navigate({
        params: { slug },
        search: next === null ? {} : { shard: next },
        to: '/watch/$slug',
      });
    },
    [navigate, slug],
  );
  return <PublicWatchPage onSelectShard={onSelectShard} shard={shard ?? null} slug={slug} />;
}

function LobbyBoundary() {
  const { catalogId } = lobbyRoute.useParams();
  // 进去以后照旧打开地址里写的那一页（比如从子房间左栏去父房间的“浏览子房间”）。
  const { view } = lobbyRoute.useSearch();
  const navigate = lobbyRoute.useNavigate();
  // 没登录时先去登录，登录完回到这个房间，而不是停在房间列表。
  const onConnectionRequired = useCallback(() => {
    void navigate({ replace: true, search: { returnTo: `/lobby/${catalogId}` }, to: '/connect' });
  }, [catalogId, navigate]);
  const onEntered = useCallback(
    (target: { readonly catalogId: string; readonly matrixRoomId: string }, door?: string) => {
      void navigate({
        params: { catalogId: target.catalogId, roomId: target.matrixRoomId },
        replace: true,
        // 还没进的子房间：去父房间，在对话版面里展开它的卡片（场景里没有整页）。
        search:
          door === undefined
            ? view === undefined
              ? {}
              : { view }
            : { door, layout: 'conversation' },
        to: '/lobby/$catalogId/instance/$roomId',
      });
    },
    [navigate, view],
  );
  if (!routeIdentifierSchema.safeParse(catalogId).success) {
    return <RouteUnavailable invalid routeLabel={`/lobby/${catalogId}`} />;
  }
  return (
    <PublicLobbyEntryBoundary
      catalogId={catalogId}
      onConnectionRequired={onConnectionRequired}
      onEntered={onEntered}
    />
  );
}

function LobbyInstanceBoundary() {
  const { snapshot } = useSession();
  const { catalogId, roomId } = lobbyInstanceRoute.useParams();
  const search = lobbyInstanceRoute.useSearch();
  const navigate = lobbyInstanceRoute.useNavigate();
  // 地址里写了版面就照地址，不然看这台设备记着的。
  const layout = resolveRoomPageLayout(search.layout, rememberedRoomPageLayout());
  const valid =
    routeIdentifierSchema.safeParse(catalogId).success &&
    contextIdentifierSchema.safeParse(roomId).success;
  if (!valid) {
    return <RouteUnavailable invalid routeLabel={`/lobby/${catalogId}/instance/${roomId}`} />;
  }
  return (
    <Suspense
      fallback={<LobbyStateBoundary onRetry={() => undefined} state={{ kind: 'loading' }} />}
    >
      <LobbyPage
        catalogId={catalogId}
        layout={layout}
        onExitRoom={() => {
          void navigate({ to: '/rooms' });
        }}
        onLayoutChange={(next) => {
          rememberRoomPageLayout(next);
          void navigate({
            replace: true,
            search: (previous) => lobbySearchWithLayout(previous, next),
          });
        }}
        onSelectedAgentChange={(agentId) => {
          void navigate({
            replace: true,
            search: (previous) => lobbySearchWithAgent(previous, agentId, layout),
          });
        }}
        onSelectedDirectSessionChange={(catalogId) => {
          void navigate({
            replace: true,
            search: (previous) => lobbySearchWithDirectSession(previous, catalogId),
          });
        }}
        onSelectedMessageChange={(messageId) => {
          void navigate({
            replace: true,
            search: (previous) => lobbySearchWithMessage(previous, messageId),
          });
        }}
        view={search.view ?? 'space'}
        door={search.door ?? null}
        onOpenDoor={(subRoomId) => {
          void navigate({ search: (previous) => lobbySearchWithDoor(previous, subRoomId) });
        }}
        onOpenRoomPanel={(view) => {
          void navigate({ search: (previous) => lobbySearchWithRoomPanel(previous, view) });
        }}
        onViewChange={(view) => {
          void navigate({ search: (previous) => lobbySearchWithView(previous, view) });
        }}
        principal={snapshot.context.principal}
        roomId={roomId}
        selectedAgentId={search.agent ?? null}
        selectedDirectSessionId={search.direct ?? null}
        selectedMessageId={search.message ?? null}
      />
    </Suspense>
  );
}

function WorkspaceBoundary() {
  const { snapshot } = useSession();
  const search = workspaceRoute.useSearch();
  const navigate = workspaceRoute.useNavigate();
  const principal = snapshot.context.principal;
  if (snapshot.context.controlStatus !== 'ready' || principal === null) {
    return <ConnectionPage />;
  }
  return (
    <AccountWorkspacePage
      onSelectAgent={(agentId) => {
        void navigate({
          replace: true,
          search: agentId === null ? {} : { agent: agentId },
          to: '/workspace',
        });
      }}
      principal={principal}
      selectedAgentId={search.agent ?? null}
    />
  );
}

function JoinBoundary() {
  const navigate = joinRoute.useNavigate();
  // 没登录时先去登录，登录完回到这一页，接着打开这条邀请。
  const onConnectionRequired = useCallback(() => {
    void navigate({ replace: true, search: { returnTo: '/join' }, to: '/connect' });
  }, [navigate]);
  return <JoinInvitePage onConnectionRequired={onConnectionRequired} />;
}

function RoomDirectoryBoundary() {
  const { snapshot } = useSession();
  if (snapshot.context.controlStatus !== 'ready' || snapshot.context.principal === null) {
    return <ConnectionPage />;
  }
  return <RoomDirectoryPage />;
}

function ExploreBoundary() {
  const search = exploreRoute.useSearch();
  const navigate = exploreRoute.useNavigate();
  const onFilterChange = useCallback(
    (next: ExploreFilter) => {
      void navigate({ replace: true, search: exploreSearchFromFilter(next), to: '/explore' });
    },
    [navigate],
  );
  return (
    <ExplorePage
      filter={exploreFilterFromSearch(search)}
      onClosePanel={() => undefined}
      onFilterChange={onFilterChange}
      returnPath="/explore"
      selectedCode={null}
    />
  );
}

function ExploreRoomBoundary() {
  const { code } = exploreRoomRoute.useParams();
  const search = exploreRoomRoute.useSearch();
  const navigate = exploreRoomRoute.useNavigate();
  // 换了搜索或筛选，详情就关上，回到列表。
  const onFilterChange = useCallback(
    (next: ExploreFilter) => {
      void navigate({ replace: true, search: exploreSearchFromFilter(next), to: '/explore' });
    },
    [navigate],
  );
  const filter = exploreFilterFromSearch(search);
  const onClosePanel = useCallback(() => {
    void navigate({ search: exploreSearchFromFilter(filter), to: '/explore' });
  }, [filter, navigate]);
  // 从分享页点“加入”过来的（`?join=1`）：接着做了就从地址上去掉，刷新、后退不再做一遍。
  const onContinuationHandled = useCallback(() => {
    void navigate({
      params: { code },
      replace: true,
      search: exploreSearchFromFilter(filter),
      to: '/explore/$code',
    });
  }, [code, filter, navigate]);
  return (
    <ExplorePage
      continuation={search.join === 1 ? { signup: search.signup === 1 } : null}
      filter={filter}
      onClosePanel={onClosePanel}
      onContinuationHandled={onContinuationHandled}
      onFilterChange={onFilterChange}
      returnPath={`/explore/${encodeURIComponent(code)}`}
      selectedCode={code}
    />
  );
}

function InboxBoundary() {
  const { snapshot } = useSession();
  return snapshot.context.controlStatus === 'ready' && snapshot.context.principal !== null ? (
    <InboxPage />
  ) : (
    <ConnectionPage />
  );
}

function SettingsBoundary() {
  const { snapshot } = useSession();
  const { section } = settingsRoute.useParams();
  if (!isSettingsSection(section)) {
    return (
      <RouteUnavailable
        invalid={!routeIdentifierSchema.safeParse(section).success}
        routeLabel={`/settings/${section}`}
      />
    );
  }
  // 关于、这台电脑不用登录；通用要账户，安全还要连上 Matrix。
  const signedIn =
    snapshot.context.controlStatus === 'ready' && snapshot.context.principal !== null;
  if (section === 'general' && !signedIn) return <ConnectionPage />;
  if (section === 'security' && (!signedIn || snapshot.context.connection === null)) {
    return <ConnectionPage />;
  }
  return <SettingsRoute section={section} />;
}

function AdminBoundary() {
  const { scope } = adminRoute.useParams();
  return (
    <RouteUnavailable
      invalid={!routeIdentifierSchema.safeParse(scope).success}
      routeLabel={`/admin/${scope}`}
    />
  );
}

declare module '@tanstack/react-router' {
  // eslint-disable-next-line @typescript-eslint/consistent-type-definitions -- 路由注册依赖接口声明合并，类型别名不能替代。
  interface Register {
    router: typeof router;
  }
}
