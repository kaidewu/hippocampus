import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";
import { act, createEvent, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useEffect, useState, type ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ReferenceContext, ReferenceLink, useReferences } from "./ReferenceLink";

const BEA = "n:bea777";
const CED = "n:ced888";
const LINKED: ReadonlySet<string> = new Set([BEA, CED]);

const TRAIL = { epoch: "e1", steps: [{ handle: "n:abc123", name: "Alder" }] };

type Props = { article?: string; linked?: ReadonlySet<string> };

function Harness({ article = "abc123", linked = LINKED }: Props) {
  const { references, preview } = useReferences(article, linked);
  return (
    <ReferenceContext.Provider value={{ ...references, trail: TRAIL }}>
      <input aria-label="Find" />
      <p>
        <ReferenceLink handle={BEA} name="Bea" type="Person" />
        <ReferenceLink handle={CED} name="Ced" type="Person" />
      </p>
      <output>{references.active}</output>
      {preview && (
        <div role="tooltip" id={references.previewId} onPointerEnter={() => references.show(preview)}>
          card {preview.name}
        </div>
      )}
    </ReferenceContext.Provider>
  );
}

let setProps: (props: Props) => void = () => {};

async function mount(component = Harness as (props: Props) => ReactNode) {
  let current: Props = {};
  const listeners = new Set<() => void>();
  const Root = () => {
    const [, bump] = useState(0);
    useEffect(() => {
      const listener = () => bump((n) => n + 1);
      listeners.add(listener);
      return () => void listeners.delete(listener);
    }, []);
    const Component = component;
    return <Component {...current} />;
  };
  setProps = (props) => act(() => {
    current = props;
    listeners.forEach((l) => l());
  });
  const root = createRootRoute({ component: Root });
  const node = createRoute({ getParentRoute: () => root, path: "/nodes/$key" });
  const index = createRoute({ getParentRoute: () => root, path: "/" });
  const router = createRouter({ routeTree: root.addChildren([node, index]), history: createMemoryHistory({ initialEntries: ["/"] }) });
  await router.load();
  render(<RouterProvider router={router} />);
  await screen.findByRole("link", { name: "Bea" });
  vi.useFakeTimers();
  return router;
}

const bea = () => screen.getByRole("link", { name: "Bea" });
const ced = () => screen.getByRole("link", { name: "Ced" });
const card = () => screen.queryByRole("tooltip")?.textContent ?? null;
const active = () => screen.getByRole("status").textContent;
const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms));
// React derives enter and leave from over and out; pointerType is defined by hand for jsdom.
const EVENTS = { pointerEnter: "pointerOver", pointerLeave: "pointerOut", pointerDown: "pointerDown" } as const;
function pointer(kind: keyof typeof EVENTS, el: Element, pointerType = "mouse") {
  const event = createEvent[EVENTS[kind]](el);
  Object.defineProperty(event, "pointerType", { value: pointerType });
  fireEvent(el, event);
}
const focus = (el: HTMLElement) => act(() => el.focus());
const blur = (el: HTMLElement) => act(() => el.blur());

afterEach(() => vi.useRealTimers());

describe("ReferenceLink", () => {
  it("highlights at once and opens the card after 300ms", async () => {
    await mount();
    pointer("pointerEnter", bea());
    expect(active()).toBe(BEA);
    expect(bea()).toHaveAttribute("data-current");
    wait(299);
    expect(card()).toBeNull();
    expect(bea()).not.toHaveAttribute("aria-describedby");
    wait(1);
    expect(card()).toBe("card Bea");
    expect(bea()).toHaveAttribute("aria-describedby", screen.getByRole("tooltip").id);
    expect(ced()).not.toHaveAttribute("aria-describedby");
  });

  it("keeps the card through a short leave or a move onto it, then closes", async () => {
    await mount();
    pointer("pointerEnter", bea());
    wait(300);
    pointer("pointerLeave", bea());
    wait(149);
    pointer("pointerEnter", bea());
    wait(500);
    expect(card()).toBe("card Bea");
    pointer("pointerLeave", bea());
    wait(100);
    pointer("pointerEnter", screen.getByRole("tooltip"));
    wait(500);
    expect(card()).toBe("card Bea");
    pointer("pointerLeave", bea());
    wait(150);
    expect(card()).toBeNull();
    expect(active()).toBe("");
  });

  it("never opens a card for a pointer that left before the delay", async () => {
    await mount();
    pointer("pointerEnter", bea());
    wait(200);
    pointer("pointerLeave", bea());
    wait(100);
    expect(card()).toBeNull();
    wait(100);
    expect(active()).toBe("");
  });

  it("opens on keyboard focus and closes on blur", async () => {
    await mount();
    focus(bea());
    wait(300);
    expect(card()).toBe("card Bea");
    blur(bea());
    expect(card()).toBeNull();
    expect(active()).toBe("");
  });

  it("does not open for the focus of a mouse press or for touch and pen", async () => {
    await mount();
    pointer("pointerDown", bea());
    focus(bea());
    expect(active()).toBe("");
    blur(bea());
    for (const type of ["touch", "pen"]) {
      pointer("pointerEnter", ced(), type);
      expect(active()).toBe("");
      pointer("pointerDown", ced(), type);
      focus(ced());
      wait(500);
      expect(card()).toBeNull();
      expect(active()).toBe("");
      blur(ced());
    }
    focus(bea());
    expect(active()).toBe(BEA);
  });

  it("shows only the newest reference, whatever the old one reports late", async () => {
    await mount();
    pointer("pointerEnter", bea());
    wait(300);
    focus(ced());
    pointer("pointerLeave", bea());
    wait(300);
    expect(card()).toBe("card Ced");
    expect(active()).toBe(CED);
  });

  it("switches to another reference while the grace of the first one runs out", async () => {
    await mount();
    pointer("pointerEnter", bea());
    wait(300);
    pointer("pointerLeave", bea());
    wait(149);
    act(() => {
      pointer("pointerEnter", ced());
      vi.advanceTimersByTime(1);
    });
    expect(active()).toBe(CED);
  });

  it("takes Escape before a bubble listener on the document", async () => {
    await mount();
    const seen: boolean[] = [];
    const listener = (e: KeyboardEvent) => seen.push(e.defaultPrevented);
    document.addEventListener("keydown", listener);
    focus(bea());
    fireEvent.keyDown(bea(), { key: "Escape" });
    document.removeEventListener("keydown", listener);
    expect(seen).toEqual([true]);
  });

  it("dismisses on Escape, preventing it, and stays dismissed", async () => {
    await mount();
    focus(bea());
    wait(100);
    expect(fireEvent.keyDown(bea(), { key: "Escape" })).toBe(false);
    wait(500);
    expect(card()).toBeNull();
    expect(active()).toBe("");
    expect(fireEvent.keyDown(bea(), { key: "Escape" })).toBe(true);
  });

  it("leaves Escape from an input unprevented", async () => {
    await mount();
    pointer("pointerEnter", bea());
    wait(300);
    expect(fireEvent.keyDown(screen.getByRole("textbox"), { key: "Escape" })).toBe(true);
    expect(card()).toBeNull();
  });

  it("drops the interest when the article or its links change, without reviving it", async () => {
    await mount();
    pointer("pointerEnter", bea());
    wait(300);
    setProps({ article: "ced888" });
    expect(card()).toBeNull();
    setProps({});
    wait(500);
    expect(card()).toBeNull();
    pointer("pointerEnter", bea());
    wait(300);
    setProps({ linked: new Set([CED]) });
    expect(card()).toBeNull();
  });

  it("navigates on click and closes the card", async () => {
    const router = await mount();
    vi.useRealTimers();
    await userEvent.click(bea());
    await waitFor(() => expect(router.state.location.pathname).toBe("/nodes/bea777"));
    expect(router.state.location.state.trail).toEqual(TRAIL);
    expect(active()).toBe("");
  });

  it("is a plain link without a provider", async () => {
    await mount(() => <ReferenceLink handle={BEA} name="Bea" type="Person" />);
    pointer("pointerEnter", bea());
    wait(500);
    expect(bea()).toHaveAttribute("href", "/nodes/bea777");
    expect(bea()).not.toHaveAttribute("data-current");
    expect(bea()).not.toHaveAttribute("aria-describedby");
  });
});
