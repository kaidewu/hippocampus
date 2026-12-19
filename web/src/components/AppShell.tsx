import { Outlet } from "@tanstack/react-router";
import { TopBar } from "./TopBar";

export function AppShell() {
  return (
    <>
      <TopBar />
      <Outlet />
    </>
  );
}
