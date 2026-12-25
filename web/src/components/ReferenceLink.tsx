import { Link } from "@tanstack/react-router";
import { createContext, useContext, useEffect, useId, useRef, useState, type PointerEvent } from "react";
import { handleKey } from "../lib/format";
import type { TrailState } from "../lib/trail";
import type { NodeType } from "../types/api";

const OPEN_MS = 300;
const GRACE_MS = 150;

export type Interest = { id: string; handle: string; name: string; type: NodeType; anchor: HTMLElement };

export interface ReferenceState {
  trail?: TrailState;
  article: string | null;
  active: string | null;
  shownId: string | null;
  previewId: string;
  show(interest: Interest): void;
  hide(id: string, grace?: boolean): void;
}

export const ReferenceContext = createContext<ReferenceState>({
  article: null,
  active: null,
  shownId: null,
  previewId: "",
  show: () => {},
  hide: () => {},
});

type Held = { interest: Interest; article: string | null; open: boolean; leaving: boolean };

/** `article` is the bare node key; `linked` holds full handles. */
export function useReferences(
  article: string | null,
  linked: ReadonlySet<string>,
): { references: Omit<ReferenceState, "trail">; preview: Interest | null } {
  const [held, setHeld] = useState<Held | null>(null);
  const previewId = useId();
  const live = held && held.article === article && linked.has(held.interest.handle) ? held : null;
  // Dropped, not just ignored, so returning to the article cannot revive it.
  if (held && !live) setHeld(null);

  const id = live?.interest.id;
  const open = live?.open ?? false;
  const leaving = live?.leaving ?? false;

  useEffect(() => {
    if (!id || open || leaving) return;
    const timer = setTimeout(() => setHeld((h) => (h?.interest.id === id ? { ...h, open: true } : h)), OPEN_MS);
    return () => clearTimeout(timer);
  }, [id, open, leaving]);

  useEffect(() => {
    if (!id || !leaving) return;
    const timer = setTimeout(() => setHeld((h) => (h?.interest.id === id && h.leaving ? null : h)), GRACE_MS);
    return () => clearTimeout(timer);
  }, [id, leaving]);

  useEffect(() => {
    if (!id) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      const editable = e.target instanceof Element && e.target.matches("input, textarea, select, [contenteditable]");
      if (!editable) e.preventDefault();
      setHeld(null);
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [id]);

  const references: Omit<ReferenceState, "trail"> = {
    article,
    previewId,
    active: live?.interest.handle ?? null,
    shownId: open ? (id ?? null) : null,
    show: (interest) =>
      setHeld((h) =>
        h && h.interest.id === interest.id && h.article === article
          ? { ...h, leaving: false }
          : { interest, article, open: false, leaving: false },
      ),
    hide: (target, grace = false) =>
      setHeld((h) => {
        if (!h || h.interest.id !== target) return h;
        return grace ? { ...h, leaving: true } : null;
      }),
  };

  return { references, preview: open && live ? live.interest : null };
}

export function ReferenceLink({ handle, name, type }: { handle: string; name: string; type: NodeType }) {
  const { trail, active, shownId, previewId, show, hide } = useContext(ReferenceContext);
  const id = useId();
  const pressed = useRef(false);
  const interest = (anchor: HTMLElement): Interest => ({ id, handle, name, type, anchor });
  const mouse = (e: PointerEvent) => e.pointerType === "mouse";

  return (
    <Link
      to="/nodes/$key"
      params={{ key: handleKey(handle) }}
      state={trail ? { trail } : undefined}
      data-current={active === handle ? "" : undefined}
      aria-describedby={shownId === id ? previewId : undefined}
      onPointerEnter={(e) => {
        if (mouse(e)) show(interest(e.currentTarget));
      }}
      onPointerLeave={(e) => {
        if (mouse(e)) hide(id, true);
      }}
      onPointerDown={() => {
        pressed.current = true;
      }}
      onPointerCancel={() => {
        pressed.current = false;
      }}
      onFocus={(e) => {
        if (!pressed.current) show(interest(e.currentTarget));
        pressed.current = false;
      }}
      onBlur={() => hide(id)}
      onClick={() => {
        pressed.current = false;
        hide(id);
      }}
    >
      {name}
    </Link>
  );
}
