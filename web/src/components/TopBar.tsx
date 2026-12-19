import { useQueryClient } from "@tanstack/react-query";
import { useRouter } from "@tanstack/react-router";
import { useId, useState } from "react";
import { logout } from "../api/session";
import { NavMenu } from "./NavMenu";

export function TopBar() {
  const router = useRouter();
  const queryClient = useQueryClient();
  const menuId = useId();
  const [open, setOpen] = useState(false);

  const signOut = async () => {
    try {
      await logout();
    } finally {
      queryClient.clear();
      await router.navigate({ to: "/login" });
    }
  };

  return (
    <header className="topbar glass">
      <div className="container topbar-inner">
        <span className="wordmark">Hippocampus</span>
        <button
          type="button"
          className="ghost menu-toggle"
          aria-expanded={open}
          aria-controls={menuId}
          onClick={() => setOpen((o) => !o)}
        >
          Menu
        </button>
        <NavMenu id={menuId} open={open} onNavigate={() => setOpen(false)} />
        <button type="button" className="ghost" onClick={() => void signOut()}>
          Sign out
        </button>
      </div>
    </header>
  );
}
