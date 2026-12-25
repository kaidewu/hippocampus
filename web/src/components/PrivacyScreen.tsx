import type { QueryClient } from "@tanstack/react-query";
import { useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { UnauthorizedError } from "../api/client";
import { getSession } from "../api/session";
import { currentTurn, isConcealed, restorePlace, reveal, subscribePrivacy } from "../lib/privacy";
import type { AppRouter } from "../router";

const CHECK_LIMIT = 10_000;

interface Props {
  queryClient: QueryClient;
  router: AppRouter;
}

function Shield({ queryClient, router }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const turn = useSyncExternalStore(subscribePrivacy, currentTurn);
  const [checking, setChecking] = useState<number | null>(null);
  const [failed, setFailed] = useState(false);
  const pending = checking === turn;

  useLayoutEffect(() => {
    if (!dialog.current?.open) dialog.current?.showModal();
    title.current?.focus();
  }, []);

  const restore = async () => {
    if (pending) return;
    const started = currentTurn();
    const stale = () => started !== currentTurn() || !isConcealed();
    const fail = () => {
      setChecking(null);
      setFailed(true);
    };
    setChecking(started);
    setFailed(false);
    let timer: number | undefined;
    const limit = new Promise<never>((_, reject) => {
      timer = window.setTimeout(() => reject(new Error("session check timed out")), CHECK_LIMIT);
    });
    try {
      await Promise.race([getSession(), limit]);
      if (!stale()) reveal();
    } catch (error) {
      if (stale()) return;
      if (!(error instanceof UnauthorizedError)) return fail();
      queryClient.clear();
      const { pathname, href } = router.state.location;
      if (pathname !== "/login") await router.navigate({ to: "/login", search: { next: href }, replace: true });
      if (stale()) return;
      if (router.state.location.pathname === "/login") reveal("/login");
      else fail();
    } finally {
      window.clearTimeout(timer);
    }
  };

  return (
    <dialog
      ref={dialog}
      className="privacy-screen"
      aria-labelledby="privacy-title"
      onCancel={(e) => e.preventDefault()}
      onClose={(e) => {
        if (e.currentTarget.isConnected && !e.currentTarget.open) e.currentTarget.showModal();
      }}
    >
      <h1 id="privacy-title" ref={title} tabIndex={-1}>The wiki is hidden</h1>
      <p>This only covers the screen. You are still signed in, and any screen sharing keeps running.</p>
      <button type="button" aria-busy={pending || undefined} onClick={() => void restore()}>
        {pending ? "Checking your session…" : "Show the wiki"}
      </button>
      {failed && !pending && <p role="alert">Could not confirm your session. The wiki stays hidden. Try again.</p>}
    </dialog>
  );
}

export function PrivacyScreen(props: Props) {
  const concealed = useSyncExternalStore(subscribePrivacy, isConcealed);
  const was = useRef(false);

  // Here and not in the shield: focus is trapped until the dialog has left the page.
  useLayoutEffect(() => {
    if (was.current && !concealed) restorePlace();
    was.current = concealed;
  }, [concealed]);

  return concealed ? createPortal(<Shield {...props} />, document.body) : null;
}
