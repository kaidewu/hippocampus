import {
  Outlet,
  createRootRouteWithContext,
  createRoute,
  createRouter,
  redirect,
} from "@tanstack/react-router";
import type { QueryClient } from "@tanstack/react-query";
import { getSession } from "./api/session";
import { UnauthorizedError } from "./api/client";
import { AppShell } from "./components/AppShell";
import { createQueryClient } from "./queryClient";
import { isConcealed } from "./lib/privacy";
import { LoginView } from "./views/LoginView";
import { NotFoundView } from "./views/NotFoundView";
import { SearchView } from "./views/SearchView";
import { DocumentView } from "./views/DocumentView";
import { NodeView } from "./views/NodeView";
import { GraphView } from "./views/GraphView";
import { ActivityView } from "./views/ActivityView";
import { SettingsView } from "./views/SettingsView";
import { LibraryView } from "./views/LibraryView";
import { ConversationsView } from "./views/ConversationsView";
import { ConversationView } from "./views/ConversationView";
import { PersonaView } from "./views/PersonaView";
import { DictionaryView } from "./views/DictionaryView";
import { TimelineView } from "./views/TimelineView";
import { normalizeTimeline } from "./lib/timelineParams";
import { normalizeDictionary } from "./lib/dictionaryParams";
import { normalizeLibrary, normalizeCursor } from "./lib/libraryParams";
import { normalizeActivity } from "./lib/activityParams";
import { normalizeGraph } from "./lib/graphParams";
import { normalizeDocSearch } from "./lib/detailParams";
import { normalizeSearch, parseSearch, stringifySearch } from "./lib/searchParams";
import type { TrailState } from "./lib/trail";

interface RouterContext {
  queryClient: QueryClient;
}

const rootRoute = createRootRouteWithContext<RouterContext>()({
  component: Outlet,
  notFoundComponent: NotFoundView,
});

const loginRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/login",
  validateSearch: (search: Record<string, unknown>): { next?: string } =>
    typeof search.next === "string" ? { next: search.next } : {},
  component: function Login() {
    return <LoginView next={loginRoute.useSearch().next} />;
  },
});

const appRoute = createRoute({
  getParentRoute: () => rootRoute,
  id: "_app",
  component: AppShell,
  beforeLoad: async ({ context, location }) => {
    try {
      await context.queryClient.ensureQueryData({ queryKey: ["session"], queryFn: getSession });
    } catch (error) {
      if (error instanceof UnauthorizedError) {
        throw redirect({ to: "/login", search: { next: location.href } });
      }
      throw error;
    }
  },
});

const indexRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/",
});

const searchRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/search",
  validateSearch: normalizeSearch,
  beforeLoad: ({ search }) => {
    if (!search.q) throw redirect({ to: "/", replace: true });
  },
  component: SearchView,
});

const nodeRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/nodes/$key",
  component: NodeView,
});

const docRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/docs/$key",
  validateSearch: normalizeDocSearch,
  component: DocumentView,
});

const libraryRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/library",
  validateSearch: normalizeLibrary,
  component: LibraryView,
});

const conversationsRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/conversations",
  validateSearch: normalizeCursor,
  component: ConversationsView,
});

const conversationRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/conversations/$id",
  component: ConversationView,
});

const personaRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/persona",
  component: PersonaView,
});

const dictionaryRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/dictionary",
  validateSearch: normalizeDictionary,
  component: DictionaryView,
});

const timelineRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/timeline",
  validateSearch: normalizeTimeline,
  component: TimelineView,
});

const graphRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/graph",
  validateSearch: normalizeGraph,
  component: GraphView,
});

const activityRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/activity",
  validateSearch: normalizeActivity,
  component: ActivityView,
});

const settingsRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/settings",
  component: SettingsView,
});

const routeTree = rootRoute.addChildren([
  loginRoute,
  appRoute.addChildren([indexRoute, searchRoute, libraryRoute, conversationsRoute, conversationRoute, personaRoute, dictionaryRoute, timelineRoute, graphRoute, nodeRoute, docRoute, activityRoute, settingsRoute]),
]);

export function createAppRouter(queryClient: QueryClient, history?: Parameters<typeof createRouter>[0]["history"]) {
  return createRouter({ routeTree, history, context: { queryClient },
    defaultPreload: false,
    parseSearch,
    stringifySearch,
   });
}

export type AppRouter = ReturnType<typeof createAppRouter>;

declare module "@tanstack/react-router" {
  interface Register {
    router: AppRouter;
  }
  interface HistoryState {
    trail?: TrailState;
  }
}

export function createApp(history?: Parameters<typeof createRouter>[0]["history"]) {
  const queryClient: QueryClient = createQueryClient(() => {
    if (isConcealed()) return; // restoring finds the expiry itself, without losing the place now
    void router.navigate({ to: "/login", search: { next: router.state.location.href } });
  });
  const router = createAppRouter(queryClient, history);
  return { queryClient, router };
}
