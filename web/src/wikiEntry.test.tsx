import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { UnauthorizedError } from "./api/client";
import { createApp } from "./router";

const api = vi.hoisted(() => ({ getSession: vi.fn(), login: vi.fn(), logout: vi.fn() }));
const graphLoaded = vi.hoisted(() => vi.fn());
vi.mock("./api/session", () => api);
vi.mock("force-graph", () => {
  graphLoaded();
  return { default: vi.fn() };
});

const searchBody = {
  nodes: [{ handle: "n:7kq2m9", name: "Marta Vega", node_type: "Person", aliases: [], summary: "Potter." }],
  docs: [],
  beyond_caps: 0,
  semantic: "on",
};
const json = (body: unknown, status = 200) => Promise.resolve(new Response(JSON.stringify(body), { status }));

const suggestBody = { pages: [{ handle: "n:7kq2m9", name: "Marta Vega", node_type: "Person", alias: null }] };
const fetchMock = vi.fn();
const calls = (needle: string) => fetchMock.mock.calls.filter(([url]) => String(url).startsWith(needle)).length;

function mount(path: string) {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(
    <QueryClientProvider client={app.queryClient}>
      <RouterProvider router={app.router} />
    </QueryClientProvider>,
  );
  return app;
}

const field = () => screen.findByRole("combobox", { name: "Search pages and memories" });
const here = (app: ReturnType<typeof mount>) => app.router.state.location.href;

beforeEach(() => {
  vi.resetAllMocks();
  fetchMock.mockReset();
  fetchMock.mockImplementation((url: string) => {
    if (url.startsWith("/api/search/facets")) return json({ clients: [], langs: [] });
    if (url.startsWith("/api/search")) return json(searchBody);
    if (url.startsWith("/api/suggest")) return json(suggestBody);
    return json({}, 404);
  });
  vi.stubGlobal("fetch", fetchMock);
  graphLoaded.mockClear();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
});

afterEach(() => {
  vi.useRealTimers();
});

function timedUser() {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  return userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
}
const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

describe("home privacy", () => {
  it("idle home makes no data requests and loads no graph chunk", async () => {
    const app = mount("/");
    await field();
    expect(api.getSession).toHaveBeenCalledTimes(1);
    expect(fetchMock).not.toHaveBeenCalled();
    expect(graphLoaded).not.toHaveBeenCalled();
    expect(here(app)).toBe("/");
  });

  it("shows only the entry controls", async () => {
    mount("/");
    await field();
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Hippocampus");
    expect(screen.getByRole("link", { name: "Index" })).toHaveAttribute("href", "/library");
    expect(screen.getByRole("link", { name: "Graph" })).toHaveAttribute("href", "/graph");
    expect(screen.getByRole("link", { name: "Settings" })).toHaveAttribute("href", "/settings");
    const more = document.querySelector("[popover]") as HTMLElement;
    expect(within(more).getByRole("link", { name: "Living Persona", hidden: true })).toHaveAttribute("href", "/persona");
    expect(within(more).getByRole("link", { name: "Conversations", hidden: true })).toBeInTheDocument();
    expect(within(more).getByRole("link", { name: "Activity", hidden: true })).toBeInTheDocument();
    expect(within(more).getByRole("button", { name: "Sign out", hidden: true })).toBeInTheDocument();
    expect(screen.queryByRole("main")).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    const outside = screen.queryAllByRole("listitem").filter((el) => !more.contains(el));
    expect(outside).toHaveLength(0);
    const words = Array.from(document.body.querySelectorAll("a, button, label, kbd"))
      .map((el) => el.textContent?.trim())
      .filter(Boolean);
    expect(words).toEqual([
      "Hippocampus",
      "Search pages and memories",
      expect.stringMatching(/^(⌘ K|Ctrl K)$/),
      "Index",
      "Graph",
      "More",
      "Living Persona",
      "Personal Dictionary",
      "Memory Timeline",
      "Conversations",
      "Activity",
      "Sign out",
    ]);
  });

  it("appearance toggle cycles without requests", async () => {
    mount("/");
    await field();
    const toggle = screen.getByRole("button", { name: /^Appearance: System\. Switch to Light$/ });
    await userEvent.click(toggle);
    await userEvent.click(toggle);
    await userEvent.click(toggle);
    expect(toggle).toHaveAccessibleName("Appearance: System. Switch to Light");
    expect(api.getSession).toHaveBeenCalledTimes(1);
    expect(fetchMock).not.toHaveBeenCalled();
    expect(graphLoaded).not.toHaveBeenCalled();
  });

  it("focus, Cmd+K and Ctrl+K stay request-free", async () => {
    const user = timedUser();
    mount("/");
    const input = await field();
    await user.click(input);
    await user.keyboard("{Meta>}k{/Meta}");
    expect(input).toHaveFocus();
    await user.tab();
    expect(input).not.toHaveFocus();
    await user.keyboard("{Control>}k{/Control}");
    expect(input).toHaveFocus();
    await wait(300);
    expect(api.getSession).toHaveBeenCalledTimes(1);
    expect(fetchMock).not.toHaveBeenCalled();
    expect(graphLoaded).not.toHaveBeenCalled();
  });

  it("typing makes one suggestion lookup and no search", async () => {
    const user = timedUser();
    mount("/");
    await user.type(await field(), "Marta");
    await screen.findByRole("option", { name: /Marta Vega/ });
    expect(calls("/api/suggest")).toBe(1);
    expect(calls("/api/search")).toBe(0);
    expect(graphLoaded).not.toHaveBeenCalled();
  });

  it("blank and whitespace submit do nothing", async () => {
    const app = mount("/");
    const input = await field();
    await userEvent.type(input, "{Enter}");
    await userEvent.type(input, "   {Enter}");
    expect(here(app)).toBe("/");
    expect(input).toHaveFocus();
    expect(fetchMock).not.toHaveBeenCalled();
    expect(graphLoaded).not.toHaveBeenCalled();
  });

  it("blank /search lands on home without requests", async () => {
    const app = mount("/search");
    await field();
    await waitFor(() => expect(here(app)).toBe("/"));
    expect(api.getSession).toHaveBeenCalledTimes(1);
    expect(fetchMock).not.toHaveBeenCalled();
  });
});

describe("search from home", () => {
  it("Enter opens results with one search and one facets request, then wordmark returns home", async () => {
    const app = mount("/");
    const input = await field();
    await userEvent.type(input, "Marta Vega{Enter}");
    await screen.findByRole("heading", { name: "Search" });
    expect(here(app)).toBe("/search?q=Marta+Vega");
    expect(calls("/api/search?")).toBe(1);
    expect(calls("/api/search/facets")).toBe(1);
    expect(api.getSession).toHaveBeenCalledTimes(1);
    expect(graphLoaded).not.toHaveBeenCalled();
    const before = fetchMock.mock.calls.length;
    await userEvent.click(screen.getByRole("link", { name: "Hippocampus home" }));
    await waitFor(() => expect(here(app)).toBe("/"));
    expect(await field()).toHaveValue("");
    expect(fetchMock.mock.calls.length).toBe(before);
  });

  it("an exact page name still opens results, never the page", async () => {
    const app = mount("/");
    await userEvent.type(await field(), "Marta Vega{Enter}");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/search"));
    expect(app.router.state.location.pathname).not.toMatch(/^\/nodes/);
  });

  it("wordmark on home clears typed text without a request", async () => {
    const user = timedUser();
    mount("/");
    const input = await field();
    await user.type(input, "kiln");
    await user.click(screen.getByRole("link", { name: "Hippocampus home" }));
    await waitFor(() => expect(input).toHaveValue(""));
    await wait(300);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("submit from results keeps filters; submit from library drops library params", async () => {
    const app = mount("/search?q=horno&type=Person");
    const input = await field();
    await userEvent.clear(input);
    await userEvent.type(input, "kiln{Enter}");
    await waitFor(() => expect(here(app)).toBe("/search?q=kiln&type=Person"));
    app.router.history.push("/library?view=documents&kind=journal");
    await screen.findByRole("heading", { name: "Index" });
    await userEvent.type(await field(), "wheel{Enter}");
    await waitFor(() => expect(here(app)).toBe("/search?q=wheel"));
  });
});

describe("suggestions", () => {
  it("choosing one opens the page and clears the field without a search", async () => {
    const app = mount("/");
    const input = await field();
    await userEvent.type(input, "mar");
    await userEvent.click(await screen.findByRole("option", { name: /Marta Vega/ }));
    await waitFor(() => expect(here(app)).toBe("/nodes/7kq2m9"));
    expect(await field()).toHaveValue("");
    expect(await field()).not.toHaveFocus();
    expect(app.router.state.location.state).not.toHaveProperty("trail");
    expect(calls("/api/search")).toBe(0);
  });

  it("a forgotten name does not come back from the cache", async () => {
    mount("/");
    const input = await field();
    await userEvent.type(input, "mar");
    await screen.findByRole("option", { name: /Marta Vega/ });
    await userEvent.keyboard("{Escape}");
    fetchMock.mockImplementation(() => new Promise(() => {}));
    await userEvent.clear(input);
    await userEvent.type(input, "mar");
    await waitFor(() => expect(calls("/api/suggest")).toBe(2));
    expect(screen.queryByText(/Marta Vega/)).toBeNull();
  });

  it("a 401 lookup sends the user to login", async () => {
    fetchMock.mockImplementation(() => {
      api.getSession.mockRejectedValue(new UnauthorizedError(null));
      return json({ error: "unauthorized" }, 401);
    });
    const app = mount("/");
    await userEvent.type(await field(), "mar");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/login"));
  });
});

describe("session", () => {
  it("login without next lands on home with the expected counts", async () => {
    api.getSession.mockRejectedValueOnce(new UnauthorizedError(null)).mockResolvedValue({ expires_in_secs: 100 });
    api.login.mockResolvedValue({ expires_in_secs: 100 });
    const app = mount("/login");
    await userEvent.type(await screen.findByLabelText("Admin password"), "invented-pass");
    await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
    await field();
    expect(here(app)).toBe("/");
    expect(api.getSession).toHaveBeenCalledTimes(2);
    expect(api.login).toHaveBeenCalledTimes(1);
    expect(fetchMock).not.toHaveBeenCalled();
    expect(graphLoaded).not.toHaveBeenCalled();
  });

  it("login with next lands on that page", async () => {
    api.getSession.mockRejectedValueOnce(new UnauthorizedError(null)).mockResolvedValue({ expires_in_secs: 100 });
    api.login.mockResolvedValue({ expires_in_secs: 100 });
    const app = mount("/login?next=%2Fnodes%2F7kq2m9");
    await userEvent.type(await screen.findByLabelText("Admin password"), "invented-pass");
    await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/nodes/7kq2m9"));
  });

  it("unauthenticated deep link redirects to login with next", async () => {
    api.getSession.mockRejectedValue(new UnauthorizedError(null));
    const app = mount("/nodes/7kq2m9");
    await waitFor(() => expect(here(app)).toBe("/login?next=%2Fnodes%2F7kq2m9"));
  });

  it("a 401 on search sends the user to login with the current href", async () => {
    fetchMock.mockImplementation((url: string) => {
      if (url.startsWith("/api/search/facets")) return json({ clients: [], langs: [] });
      api.getSession.mockRejectedValue(new UnauthorizedError(null));
      return json({ error: "unauthorized" }, 401);
    });
    const app = mount("/search?q=kiln");
    await waitFor(() => expect(here(app)).toBe("/login?next=%2Fsearch%3Fq%3Dkiln"));
  });

  it("sign out from More logs out once and lands on login", async () => {
    api.logout.mockImplementation(async () => {
      api.getSession.mockRejectedValue(new UnauthorizedError(null));
    });
    const app = mount("/");
    await field();
    await userEvent.click(screen.getByRole("button", { name: "Sign out", hidden: true }));
    await waitFor(() => expect(here(app)).toBe("/login"));
    expect(api.logout).toHaveBeenCalledTimes(1);
    expect(app.queryClient.getQueryData(["session"])).toBeUndefined();
  });

  it.each(["/", "/search?q=kiln", "/persona", "/settings", "/activity"])("has one hide control in the header on %s", async (path) => {
    mount(path);
    await screen.findByRole("banner");
    const controls = screen.getAllByRole("button", { name: "Hide the wiki" });
    expect(controls).toHaveLength(1);
    expect(screen.getByRole("banner")).toContainElement(controls[0]!);
  });

  it("has no hide control on the login page", async () => {
    api.getSession.mockRejectedValue(new UnauthorizedError(null));
    mount("/login");
    await screen.findByLabelText("Admin password");
    expect(screen.queryByRole("button", { name: "Hide the wiki" })).toBeNull();
  });
});
