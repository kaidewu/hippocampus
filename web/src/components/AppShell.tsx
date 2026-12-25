import { Outlet, useRouterState } from "@tanstack/react-router";
import { WikiHeader } from "./WikiHeader";

export function AppShell() {
  const home = useRouterState({ select: (s) => s.location.pathname === "/" });
  return (
    <div data-view={home ? "home" : "page"}>
      <WikiHeader home={home} />
      <Outlet />
    </div>
  );
}
