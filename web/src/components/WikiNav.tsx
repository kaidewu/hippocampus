import { useQueryClient } from "@tanstack/react-query";
import { Link, useRouter } from "@tanstack/react-router";
import { useId, useRef } from "react";
import { logout } from "../api/session";

const current = { "aria-current": "page" } as const;

export function WikiNav() {
  const router = useRouter();
  const queryClient = useQueryClient();
  const moreId = useId();
  const more = useRef<HTMLDivElement>(null);
  const close = () => more.current?.hidePopover?.();

  const signOut = async () => {
    close();
    try {
      await logout();
    } finally {
      queryClient.clear();
      await router.navigate({ to: "/login" });
    }
  };

  return (
    <nav aria-label="Explore" className="wiki-nav">
      <Link to="/library" activeProps={current}>Index</Link>
      <Link to="/graph" activeProps={current}>Graph</Link>
      <button type="button" className="wiki-more" popoverTarget={moreId} aria-controls={moreId}>More</button>
      <div ref={more} id={moreId} popover="auto" className="wiki-popover">
        <Link to="/persona" activeProps={current} onClick={close}>Living Persona</Link>
        <Link to="/dictionary" activeProps={current} onClick={close}>Personal Dictionary</Link>
        <Link to="/timeline" activeProps={current} onClick={close}>Memory Timeline</Link>
        <Link to="/conversations" activeProps={current} onClick={close}>Conversations</Link>
        <Link to="/activity" activeProps={current} onClick={close}>Activity</Link>
        <hr />
        <button type="button" onClick={() => void signOut()}>Sign out</button>
      </div>
    </nav>
  );
}
