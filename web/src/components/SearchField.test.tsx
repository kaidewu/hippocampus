import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render as baseRender, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactElement, ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SearchField } from "./SearchField";

const fetchMock = vi.fn();
beforeEach(() => {
  fetchMock.mockReset();
  fetchMock.mockImplementation(() => answer([]));
  vi.stubGlobal("fetch", fetchMock);
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function render(ui: ReactElement) {
  const client = new QueryClient();
  return baseRender(ui, {
    wrapper: ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>,
  });
}

const field = () => screen.getByRole("combobox", { name: "Search pages and memories" });
const onOpen = vi.fn();
const element = (onSearch: (q: string) => void, props: Partial<Parameters<typeof SearchField>[0]> = {}) => (
  <SearchField query="" revision={0} place="/" onSearch={onSearch} onOpen={onOpen} {...props} />
);

function setup(query = "", revision = 0) {
  const onSearch = vi.fn();
  const view = render(element(onSearch, { query, revision }));
  return { onSearch, input: field(), ...view };
}

describe("SearchField", () => {
  it("exposes the search landmark, input and button names", () => {
    setup();
    expect(screen.getByRole("search")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Search" })).toHaveAttribute("type", "submit");
    expect(screen.getByRole("search")).toHaveAttribute("autocomplete", "off");
  });

  it("does not autofocus", () => {
    const { input } = setup();
    expect(input).not.toHaveFocus();
  });

  it("ignores blank and whitespace submits and keeps focus", async () => {
    const { onSearch, input } = setup();
    await userEvent.click(input);
    await userEvent.keyboard("{Enter}");
    await userEvent.type(input, "   {Enter}");
    await userEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(onSearch).not.toHaveBeenCalled();
  });

  it("submits trimmed text via Enter and via the button", async () => {
    const { onSearch, input } = setup();
    await userEvent.type(input, "  kiln glaze {Enter}");
    expect(onSearch).toHaveBeenLastCalledWith("kiln glaze");
    await userEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(onSearch).toHaveBeenCalledTimes(2);
  });

  it.each([
    ["{Meta>}k{/Meta}"],
    ["{Control>}k{/Control}"],
  ])("%s focuses and selects the input", async (keys) => {
    const { input } = setup("kiln");
    await userEvent.keyboard(keys);
    expect(input).toHaveFocus();
    expect((input as HTMLInputElement).selectionStart).toBe(0);
    expect((input as HTMLInputElement).selectionEnd).toBe(4);
  });

  it.each([["k"], ["{Alt>}{Meta>}k{/Meta}{/Alt}"], ["{Shift>}{Meta>}k{/Meta}{/Shift}"]])("%s does not focus", async (keys) => {
    const { input } = setup();
    await userEvent.keyboard(keys);
    expect(input).not.toHaveFocus();
  });

  it("resets text when query or revision changes and keeps focus", async () => {
    const onSearch = vi.fn();
    const { rerender } = render(element(onSearch));
    const input = field();
    await userEvent.type(input, "draft");
    rerender(element(onSearch, { revision: 1 }));
    expect(input).toHaveValue("");
    await userEvent.type(input, "again");
    rerender(element(onSearch, { query: "horno", revision: 1 }));
    expect(input).toHaveValue("horno");
    expect(input).toHaveFocus();
  });
});

const page = (key: string, name: string, alias: string | null = null) => ({ handle: `n:${key}`, name, node_type: "Person", alias });
const PAGES = [page("abc123", "Marta Vega", "Márt"), page("bea777", "Martin Bea")];
function answer(pages: unknown[], status = 200) {
  return Promise.resolve(new Response(JSON.stringify({ pages }), { status }));
}
function held() {
  let release!: (pages: unknown[]) => void;
  const promise = new Promise<Response>((resolve) => {
    release = (pages) => resolve(new Response(JSON.stringify({ pages })));
  });
  return { promise, release };
}
const asked = () => fetchMock.mock.calls.map(([url]) => new URL(String(url), "http://x").searchParams.get("q"));
// Two acts: React only starts the query once the first one flushes the timer's state update.
const wait = async (ms: number) => {
  await act(() => vi.advanceTimersByTimeAsync(ms));
  await act(() => vi.advanceTimersByTimeAsync(1));
};
const type = (value: string) => fireEvent.change(field(), { target: { value } });
const options = () => screen.queryAllByRole("option");
const names = () => options().map((o) => o.querySelector(".wiki-suggestion-name")?.textContent);

function start(props: Partial<Parameters<typeof SearchField>[0]> = {}) {
  vi.useFakeTimers();
  // Testing Library only drains fake timers when it sees Jest.
  vi.stubGlobal("jest", { advanceTimersByTime: (ms: number) => vi.advanceTimersByTime(ms) });
  const user = userEvent.setup({ delay: null });
  const onSearch = vi.fn();
  onOpen.mockReset();
  const view = render(element(onSearch, props));
  act(() => field().focus());
  return { user, onSearch, ...view };
}

async function openList(pages: unknown[] = PAGES) {
  fetchMock.mockImplementation(() => answer(pages));
  const context = start();
  type("mar");
  await wait(151);
  expect(options()).toHaveLength(pages.length);
  return context;
}

describe("SearchField suggestions", () => {
  it("never asks for focus, the shortcut, blanks or arrows before typing", async () => {
    const { user } = start({ query: "kiln" });
    await user.keyboard("{Control>}k{/Control}{ArrowDown}{ArrowUp}");
    type("   ");
    await wait(500);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("asks once for a burst, after the pause, and not again for a trailing space", async () => {
    start();
    for (const text of ["m", "ma", "mar"]) {
      type(text);
      await wait(100);
    }
    expect(fetchMock).not.toHaveBeenCalled();
    await wait(51);
    expect(asked()).toEqual(["mar"]);
    type("mar ");
    await wait(500);
    expect(asked()).toEqual(["mar"]);
  });

  it("shows only the newer of two answers that arrive in reverse order", async () => {
    const first = held();
    const second = held();
    fetchMock.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    start();
    type("mar");
    await wait(151);
    type("mart");
    await wait(151);
    second.release([page("bea777", "Newer")]);
    await wait(1);
    first.release([page("abc123", "Older")]);
    await wait(1);
    expect(names()).toEqual(["Newer"]);
  });

  it("drops the old list while the next answer is pending", async () => {
    await openList();
    fetchMock.mockReturnValue(held().promise);
    type("mart");
    expect(options()).toEqual([]);
    await wait(151);
    expect(options()).toEqual([]);
  });

  it.each([
    ["Escape", () => fireEvent.keyDown(field(), { key: "Escape" })],
    ["blur", () => act(() => field().blur())],
    ["submit", () => fireEvent.submit(screen.getByRole("search"))],
  ])("an answer arriving after %s shows nothing", async (_name, dismiss) => {
    const late = held();
    fetchMock.mockReturnValue(late.promise);
    start();
    type("mar");
    await wait(151);
    dismiss();
    late.release(PAGES);
    await wait(1);
    expect(options()).toEqual([]);
  });

  it.each([[{ place: "/library" }], [{ revision: 1 }], [{ query: "horno" }]])(
    "%o closes the list, ignores a late answer and never asks",
    async (change) => {
      const late = held();
      fetchMock.mockReturnValue(late.promise);
      const { rerender, onSearch } = start();
      type("mar");
      await wait(151);
      rerender(element(onSearch, change));
      late.release(PAGES);
      await wait(500);
      expect(options()).toEqual([]);
      expect(fetchMock).toHaveBeenCalledTimes(1);
      expect(field()).toHaveValue("place" in change ? "mar" : "query" in change ? "horno" : "");
    },
  );

  it.each([
    ["Escape", () => fireEvent.keyDown(field(), { key: "Escape" })],
    ["blur", () => act(() => field().blur())],
    ["submit", () => fireEvent.submit(screen.getByRole("search"))],
  ])("%s closes an open list", async (_name, dismiss) => {
    await openList();
    dismiss();
    expect(options()).toEqual([]);
  });

  it("a change of place closes an open list and keeps the draft", async () => {
    const { rerender, onSearch } = await openList();
    rerender(element(onSearch, { place: "/library" }));
    expect(options()).toEqual([]);
    expect(field()).toHaveValue("mar");
  });

  it("Escape cancels a pending lookup, and arrows after it ask nothing", async () => {
    const { user } = start();
    type("mar");
    fireEvent.keyDown(field(), { key: "Escape" });
    await user.keyboard("{ArrowDown}");
    await wait(500);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("Escape keeps text and focus, and is native once the list is closed", async () => {
    await openList();
    expect(fireEvent.keyDown(field(), { key: "Escape" })).toBe(false);
    expect(options()).toEqual([]);
    expect(field()).toHaveValue("mar");
    expect(field()).toHaveFocus();
    expect(fireEvent.keyDown(field(), { key: "Escape" })).toBe(true);
  });

  it("cycles with the arrows through none, and Enter opens the active option", async () => {
    const { user, onSearch } = await openList();
    const active = () => options().findIndex((o) => o.getAttribute("aria-selected") === "true");
    expect(active()).toBe(-1);
    for (const [key, index] of [["ArrowDown", 0], ["ArrowDown", 1], ["ArrowDown", -1], ["ArrowUp", 1], ["ArrowUp", 0]] as const) {
      await user.keyboard(`{${key}}`);
      expect(active()).toBe(index);
      expect(field().getAttribute("aria-activedescendant")).toBe(options()[index]?.id ?? null);
    }
    await user.keyboard("{Enter}");
    expect(onOpen).toHaveBeenCalledWith("n:abc123");
    expect(onSearch).not.toHaveBeenCalled();
    expect(field()).toHaveValue("");
    expect(field()).not.toHaveFocus();
    expect(options()).toEqual([]);
  });

  it("Enter with nothing active, hover and the button all run the full search", async () => {
    const { user, onSearch } = await openList();
    await user.hover(options()[0]!);
    expect(field()).not.toHaveAttribute("aria-activedescendant");
    await user.keyboard("{Enter}");
    type("mart");
    await wait(151);
    await user.keyboard("{ArrowDown}");
    await user.click(screen.getByRole("button", { name: "Search" }));
    expect(onSearch.mock.calls).toEqual([["mar"], ["mart"]]);
    expect(onOpen).not.toHaveBeenCalled();
  });

  it("opens a clicked option, and Tab selects nothing", async () => {
    const { user } = await openList();
    await user.click(options()[1]!);
    expect(onOpen).toHaveBeenCalledWith("n:bea777");
    act(() => field().focus());
    type("mar");
    await wait(151);
    await user.keyboard("{ArrowDown}");
    await user.tab();
    expect(options()).toEqual([]);
    expect(onOpen).toHaveBeenCalledTimes(1);
  });

  it("ignores composing keys and modified arrows", async () => {
    await openList();
    fireEvent.keyDown(field(), { key: "ArrowDown", isComposing: true });
    for (const mod of ["ctrlKey", "altKey", "metaKey", "shiftKey"]) fireEvent.keyDown(field(), { key: "ArrowDown", [mod]: true });
    fireEvent.keyDown(field(), { key: "Escape", isComposing: true });
    expect(field()).not.toHaveAttribute("aria-activedescendant");
    expect(options()).toHaveLength(2);
  });

  it.each([
    ["an empty answer", () => answer([])],
    ["a 500", () => answer([], 500)],
    ["a network failure", () => Promise.reject(new TypeError("offline"))],
  ])("%s shows no list or alert and Enter searches", async (_name, respond) => {
    fetchMock.mockImplementation(respond);
    const { user, onSearch } = start();
    type("mar");
    await wait(2000);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(field()).toHaveAttribute("aria-expanded", "false");
    await user.keyboard("{Enter}");
    expect(onSearch).toHaveBeenCalledWith("mar");
  });

  it("wires the ARIA references and announces the count", async () => {
    const live = () => document.querySelector("[aria-live]");
    fetchMock.mockImplementation(() => answer(PAGES));
    start();
    expect(field()).toHaveAttribute("aria-expanded", "false");
    expect(field()).not.toHaveAttribute("aria-controls");
    expect(live()).toBeEmptyDOMElement();
    type("mar");
    await wait(151);
    expect(field()).toHaveAttribute("aria-expanded", "true");
    expect(field().getAttribute("aria-controls")).toBe(screen.getByRole("listbox", { name: "Suggested pages" }).id);
    expect(live()).toHaveTextContent("2 suggested pages");
    expect(options()[0]).toHaveAccessibleName("Marta Vega also known as Márt Person");
    expect(options()[1]).not.toHaveTextContent("also known as");
  });

  it("does not ask for more than 200 characters", async () => {
    const { user, onSearch } = start();
    type("a".repeat(201));
    await wait(500);
    expect(fetchMock).not.toHaveBeenCalled();
    await user.keyboard("{Enter}");
    expect(onSearch).toHaveBeenCalledWith("a".repeat(201));
  });
});
