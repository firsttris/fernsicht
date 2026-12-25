import { sessionSearch } from "@fernsicht/ui";
import {
  Outlet,
  type RouterHistory,
  createRootRoute,
  createRoute,
  createRouter,
  redirect,
} from "@tanstack/react-router";

import { AppLayout } from "./routes/app-layout";
import { DevicesPage } from "./routes/devices";
import { SessionPage } from "./routes/session";
import { SettingsPage, settingsSearch } from "./routes/settings";

const rootRoute = createRootRoute({ component: Outlet });

const appRoute = createRoute({
  getParentRoute: () => rootRoute,
  id: "app",
  component: AppLayout,
});

const indexRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/",
  beforeLoad: () => {
    throw redirect({ to: "/devices" });
  },
});

const devicesRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/devices",
  component: DevicesPage,
});

const settingsRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/settings",
  validateSearch: settingsSearch,
  component: SettingsPage,
});

export type SessionSearch = { mode: "desktop" | "gaming" };

const sessionRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/session/$deviceId",
  validateSearch: sessionSearch,
  component: SessionPage,
});

const routeTree = rootRoute.addChildren([
  indexRoute,
  appRoute.addChildren([devicesRoute, settingsRoute]),
  sessionRoute,
]);

/** Browser history by default; tests pass a memory history. */
export function createAppRouter(history?: RouterHistory) {
  return createRouter({ routeTree, history, defaultPreload: "intent" });
}

declare module "@tanstack/react-router" {
  interface Register {
    router: ReturnType<typeof createAppRouter>;
  }
}
