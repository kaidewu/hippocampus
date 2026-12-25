// Privacy Mode: a visual cover, not a lock. No React here; `startPrivacy` must run before the router exists.
const FLAG = "hippocampus:concealed";
const ATTRIBUTE = "data-concealed";

let concealed = false;
let turn = 0;
let here = 0;
let place: { focus: Element | null; x: number; y: number } | undefined;
const listeners = new Set<() => void>();

export const isShortcut = (e: KeyboardEvent) =>
  e.altKey && e.shiftKey && !e.ctrlKey && !e.metaKey && e.code === "KeyH";
export const isConcealed = () => concealed;
export const currentTurn = () => turn;
export function subscribePrivacy(listener: () => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}
const notify = () => listeners.forEach((listener) => listener());

const flag = {
  get(): boolean {
    try {
      return sessionStorage.getItem(FLAG) !== null;
    } catch {
      return false;
    }
  },
  set(on: boolean) {
    try {
      if (on) sessionStorage.setItem(FLAG, "1");
      else sessionStorage.removeItem(FLAG);
    } catch {
      // Blocked storage only means a reload shows the wiki.
    }
  },
};

const cover = (on: boolean) => document.documentElement.toggleAttribute(ATTRIBUTE, on);
const address = () => location.pathname + location.search + location.hash;
// The prototype methods, so the router never hears these writes.
const write = (state: unknown, url?: string) => History.prototype.replaceState.call(history, state, "", url);

function mask() {
  write({ ...history.state, concealedHref: history.state?.concealedHref ?? address() }, "/");
}

function unmask() {
  const { concealedHref, ...state } = history.state ?? {};
  if (typeof concealedHref === "string") write(state, concealedHref);
}

export function conceal() {
  turn++;
  if (!concealed) {
    concealed = true;
    place = { focus: document.activeElement, x: window.scrollX, y: window.scrollY };
    cover(true);
    flag.set(true);
    mask();
  }
  notify();
}

/** With `shown`, the entry keeps the real address and the caller's page has nothing to go back to. */
export function reveal(shown?: string) {
  concealed = false;
  flag.set(false);
  if (shown === undefined) unmask();
  else {
    place = undefined;
    write(history.state, shown);
  }
  cover(false);
  notify();
}

export function restorePlace() {
  const saved = place;
  place = undefined;
  const target = saved?.focus;
  if (target instanceof HTMLElement && target.isConnected) target.focus({ preventScroll: true });
  if (!target || document.activeElement !== target) {
    document.querySelector<HTMLElement>(".wiki-header .privacy-button, .wiki-login input[type=password]")?.focus({ preventScroll: true });
  }
  if (saved) window.scrollTo({ left: saved.x, top: saved.y, behavior: "instant" });
}

export function resumePrivacy() {
  if (flag.get()) conceal();
}

export function startPrivacy(): () => void {
  const { pushState, replaceState } = history;
  const wrap = (method: History["pushState"]) =>
    function (data: Record<string, unknown> | null, unused: string, url?: string | URL | null) {
      if (typeof data?.__TSR_index === "number") here = data.__TSR_index;
      const { concealedHref, ...state } = data ?? {};
      if (!concealed) return method.call(history, concealedHref === undefined ? data : state, unused, url);
      const real = String(url ?? history.state?.concealedHref ?? address());
      method.call(history, { ...state, concealedHref: real }, unused, "/");
    };
  history.pushState = wrap(History.prototype.pushState);
  history.replaceState = wrap(History.prototype.replaceState);
  unmask();
  here = history.state?.__TSR_index ?? 0;

  const onPop = (e: PopStateEvent) => {
    const index: unknown = history.state?.__TSR_index;
    if (!concealed) {
      unmask();
      if (typeof index === "number") here = index;
      return;
    }
    e.stopImmediatePropagation();
    if (typeof index !== "number") return;
    if (index === here) mask();
    else history.go(here - index);
  };
  const onKey = (e: KeyboardEvent) => {
    if (isShortcut(e)) {
      e.preventDefault();
      conceal();
    }
    if (!concealed) return;
    e.stopImmediatePropagation();
    if (e.key === "Escape") e.preventDefault();
  };
  // A page the browser keeps for Back must never return uncovered.
  const onHide = (e: PageTransitionEvent) => {
    if (e.persisted) cover(true);
  };
  const onShow = (e: PageTransitionEvent) => {
    if (!e.persisted) return;
    if (flag.get()) conceal();
    else if (!concealed) cover(false);
  };

  window.addEventListener("popstate", onPop, true);
  window.addEventListener("keydown", onKey, true);
  window.addEventListener("pagehide", onHide);
  window.addEventListener("pageshow", onShow);
  return () => {
    window.removeEventListener("popstate", onPop, true);
    window.removeEventListener("keydown", onKey, true);
    window.removeEventListener("pagehide", onHide);
    window.removeEventListener("pageshow", onShow);
    Object.assign(history, { pushState, replaceState });
    concealed = false;
    here = 0;
    place = undefined;
    cover(false);
  };
}
