import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { UnauthorizedError } from "../api/client";
import { App } from "../App";
import { isConcealed, resumePrivacy, reveal, startPrivacy, subscribePrivacy } from "../lib/privacy";
import { createApp } from "../router";

const api = vi.hoisted(() => ({ getSession: vi.fn(), login: vi.fn(), logout: vi.fn() }));
vi.mock("../api/session", () => api);

const SECRET = "An invented printmaker by the harbour.";
const persona = { sections: [{ section: "identity", content: SECRET, updated_by: null, updated_at: null }] };
const json = (body: unknown, status = 200) => Promise.resolve(new Response(JSON.stringify(body), { status }));
const fetchMock = vi.fn();
const path = () => location.pathname + location.search;
const shield = () => screen.queryByRole("heading", { name: "The wiki is hidden" });
const shortcut = () => act(() => void fireEvent.keyDown(document.body, { altKey: true, shiftKey: true, code: "KeyH" }));
const show = () => screen.getByRole("button", { name: /Show the wiki|Checking/ });
const press = () => act(async () => void fireEvent.click(show()));
const gate = <T,>() => {
  let release: (value: T) => void = () => {};
  const held = new Promise<T>((resolve) => (release = resolve));
  return { held, release };
};

let stop: (() => void) | undefined;
let app: ReturnType<typeof createApp> | undefined;
let style: HTMLStyleElement;

function boot(at: string) {
  History.prototype.replaceState.call(history, null, "", at);
  stop = startPrivacy();
  app = createApp();
  resumePrivacy();
  render(<App {...app} />);
  return app;
}
const content = () => screen.findByText(SECRET);

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  fetchMock.mockImplementation((url: string) => {
    if (url === "/api/persona") return json(persona);
    if (url.startsWith("/api/library/nodes")) return json({ items: [], total: 0, next: null, prev: null });
    return json({}, 404);
  });
  vi.stubGlobal("fetch", fetchMock);
  vi.stubGlobal("scrollTo", vi.fn());
  style = document.head.appendChild(document.createElement("style"));
  style.textContent = readFileSync("src/styles/wiki.css", "utf8");
});

afterEach(() => {
  vi.useRealTimers();
  cleanup();
  app?.router.history.destroy();
  stop?.();
  app = stop = undefined;
  style.remove();
  vi.unstubAllGlobals();
});

describe("PrivacyScreen", () => {
  it("leaves only the cover to role queries, even for late content and later popovers", async () => {
    const answer = gate<Response>();
    const usual = fetchMock.getMockImplementation()!;
    fetchMock.mockImplementation((url: string) => (url === "/api/persona" ? answer.held : usual(url)));
    boot("/persona");
    await screen.findByRole("link", { name: "Hippocampus home" });
    shortcut();
    expect(shield()).toHaveFocus();
    await act(async () => answer.release(await json(persona)));
    await waitFor(() => expect(document.body).toHaveTextContent(SECRET));
    document.body.insertAdjacentHTML("beforeend", '<div id="late" popover="manual"><button style="visibility: visible">Late</button></div>');
    expect(screen.getAllByRole("heading")).toHaveLength(1);
    expect(screen.getAllByRole("button")).toEqual([show()]);
    expect(screen.queryByRole("link")).toBeNull();
    expect(screen.queryByRole("combobox")).toBeNull();
    document.getElementById("late")!.remove();
  });

  it("shows / through router navigation and gives every entry its address back", async () => {
    const { router } = boot("/persona");
    await content();
    await act(() => router.navigate({ to: "/search", search: { q: "first" } }));
    await waitFor(() => expect(path()).toBe("/search?q=first"));
    shortcut();
    expect(path()).toBe("/");
    await act(() => router.navigate({ to: "/search", search: { q: "second" }, replace: true }));
    await act(() => router.navigate({ to: "/search", search: { q: "third" } }));
    await act(async () => {});
    expect(path()).toBe("/");
    await press();
    await waitFor(() => expect(shield()).toBeNull());
    expect(path()).toBe("/search?q=third");
    act(() => history.back());
    await waitFor(() => expect(router.state.location.href).toBe("/search?q=second"));
    expect(path()).toBe("/search?q=second");
  });

  it("undoes Back and Forward while hidden", async () => {
    const { router } = boot("/persona");
    await content();
    await act(() => router.navigate({ to: "/search", search: { q: "first" } }));
    await act(() => router.navigate({ to: "/search", search: { q: "second" } }));
    await waitFor(() => expect(path()).toBe("/search?q=second"));
    act(() => history.back());
    await waitFor(() => expect(path()).toBe("/search?q=first"));
    shortcut();
    for (const go of [() => history.back(), () => history.forward()]) {
      const undone = vi.spyOn(history, "go");
      act(go);
      await act(() => new Promise((resolve) => setTimeout(resolve, 100)));
      expect(undone).toHaveBeenCalledOnce();
      undone.mockRestore();
      expect(router.state.location.href).toBe("/search?q=first");
      expect(path()).toBe("/");
    }
    await press();
    await waitFor(() => expect(path()).toBe("/search?q=first"));
  });

  it("asks the server once, then restores focus and scroll", async () => {
    boot("/persona");
    await content();
    const link = screen.getByRole("link", { name: "Settings" });
    link.focus();
    vi.stubGlobal("scrollY", 240);
    shortcut();
    api.getSession.mockClear();
    await press();
    expect(api.getSession).toHaveBeenCalledOnce();
    expect(document.documentElement).not.toHaveAttribute("data-concealed");
    expect(link).toHaveFocus();
    expect(window.scrollTo).toHaveBeenCalledWith({ left: 0, top: 240, behavior: "instant" });
  });

  it.each([["server error", new Error("500")], ["network", new TypeError("offline")]])(
    "stays hidden on a %s and can be retried",
    async (_, error) => {
      boot("/persona");
      await content();
      shortcut();
      api.getSession.mockRejectedValueOnce(error);
      await press();
      expect(screen.getByRole("alert")).toHaveTextContent("Could not confirm your session.");
      expect(isConcealed()).toBe(true);
      await press();
      expect(shield()).toBeNull();
    },
  );

  it("gives up after 10 seconds and ignores the late answer", async () => {
    boot("/persona");
    await content();
    shortcut();
    const answer = gate<{ expires_in_secs: number }>();
    api.getSession.mockReturnValueOnce(answer.held);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    await press();
    expect(show()).toHaveAttribute("aria-busy", "true");
    await press();
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(screen.getByRole("alert")).toBeInTheDocument();
    await act(async () => answer.release({ expires_in_secs: 100 }));
    expect(isConcealed()).toBe(true);
  });

  it("lets the shortcut cancel a check", async () => {
    boot("/persona");
    await content();
    shortcut();
    const answer = gate<{ expires_in_secs: number }>();
    api.getSession.mockReturnValueOnce(answer.held);
    await press();
    shortcut();
    expect(show()).not.toHaveAttribute("aria-busy");
    await act(async () => answer.release({ expires_in_secs: 100 }));
    expect(isConcealed()).toBe(true);
    expect(shield()).not.toBeNull();
  });

  it("goes to login on expiry without showing the cached text or `next`", async () => {
    const { router, queryClient } = boot("/persona");
    await content();
    shortcut();
    api.getSession.mockRejectedValue(new UnauthorizedError(null));
    fetchMock.mockImplementation(() => json({}, 401));
    const atReveal: (string | null)[] = [];
    const unsubscribe = subscribePrivacy(() => {
      if (!isConcealed()) atReveal.push(document.body.textContent);
    });
    await press();
    await waitFor(() => expect(shield()).toBeNull());
    unsubscribe();
    expect(atReveal).toHaveLength(1);
    expect(atReveal[0]).not.toContain(SECRET);
    expect(router.state.location.pathname).toBe("/login");
    expect(router.state.location.search).toEqual({ next: "/persona" });
    expect(path()).toBe("/login");
    expect(queryClient.getQueryData(["persona"])).toBeUndefined();
    expect(screen.getByLabelText("Admin password")).toHaveFocus();
  });

  it("does not leave the page for a background 401 while hidden", async () => {
    const { router, queryClient } = boot("/persona");
    await content();
    shortcut();
    const read = () => Promise.reject(new UnauthorizedError(null));
    await act(() => queryClient.fetchQuery({ queryKey: ["late"], queryFn: read, retry: false }).catch(() => {}));
    await act(async () => {});
    expect(router.state.location.pathname).toBe("/persona");
    act(() => reveal());
    api.getSession.mockRejectedValue(new UnauthorizedError(null));
    await act(() => queryClient.fetchQuery({ queryKey: ["later"], queryFn: read, retry: false }).catch(() => {}));
    await waitFor(() => expect(router.state.location.pathname).toBe("/login"));
  });

  it("is hidden from the first render when the flag is set, and restores after a reload", async () => {
    sessionStorage.setItem("hippocampus:concealed", "1");
    boot("/persona");
    expect(isConcealed()).toBe(true);
    expect(path()).toBe("/");
    expect(shield()).not.toBeNull();
    await press();
    await content();
    expect(path()).toBe("/persona");
  });

  it("still undoes Back after a reload further along the history", async () => {
    const first = boot("/persona");
    await content();
    await act(() => first.router.navigate({ to: "/search", search: { q: "first" } }));
    await act(() => first.router.navigate({ to: "/search", search: { q: "second" } }));
    await waitFor(() => expect(path()).toBe("/search?q=second"));
    shortcut();
    cleanup();
    first.router.history.destroy();
    stop!();

    stop = startPrivacy();
    app = createApp();
    resumePrivacy();
    render(<App {...app} />);
    const undone = vi.spyOn(history, "go");
    act(() => history.back());
    await waitFor(() => expect(undone).toHaveBeenCalledWith(1));
    await act(() => new Promise((resolve) => setTimeout(resolve, 100)));
    undone.mockRestore();
    expect(path()).toBe("/");
    await press();
    await waitFor(() => expect(path()).toBe("/search?q=second"));
  });

  // Last: the real entry cannot be torn down.
  it("boots the real entry so that a hidden reload returns to the same page", async () => {
    History.prototype.replaceState.call(history, { __TSR_index: 0, concealedHref: "/persona" }, "", "/");
    sessionStorage.setItem("hippocampus:concealed", "1");
    document.body.innerHTML = '<div id="root"></div>';
    await act(() => import("../main"));
    expect(path()).toBe("/");
    await press();
    await content();
    expect(path()).toBe("/persona");
  });
});
