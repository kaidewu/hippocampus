import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { conceal, isConcealed, restorePlace, resumePrivacy, reveal, startPrivacy } from "./privacy";

let stop: () => void;
const hidden = () => document.documentElement.hasAttribute("data-concealed");
const press = (init: KeyboardEventInit, target: EventTarget = document.body) => {
  const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(event);
  return event;
};
const shortcut = { altKey: true, shiftKey: true, code: "KeyH" };
const path = () => location.pathname + location.search;
const transition = (name: string) => window.dispatchEvent(Object.assign(new Event(name), { persisted: true }));

beforeEach(() => {
  vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  History.prototype.replaceState.call(history, { __TSR_index: 0 }, "", "/persona");
  stop = startPrivacy();
});

afterEach(() => {
  stop();
  vi.restoreAllMocks();
  document.body.innerHTML = "";
});

describe("privacy", () => {
  it("hides in the same task, from a text field, and never toggles back", () => {
    const field = document.body.appendChild(document.createElement("input"));
    field.focus();
    const event = press(shortcut, field);
    expect(hidden()).toBe(true);
    expect(event.defaultPrevented).toBe(true);
    press(shortcut, field);
    expect(isConcealed()).toBe(true);
  });

  it("ignores other combinations", () => {
    press({ ...shortcut, ctrlKey: true });
    press({ ...shortcut, metaKey: true });
    press({ altKey: true, code: "KeyH" });
    expect(hidden()).toBe(false);
  });

  it("keeps every key, Escape included, from the page while hidden", () => {
    const heard = vi.fn();
    document.addEventListener("keydown", heard);
    conceal();
    const escape = press({ key: "Escape" });
    press({ key: "a" });
    expect(escape.defaultPrevented).toBe(true);
    expect(press({ key: "Tab" }).defaultPrevented).toBe(false);
    expect(heard).not.toHaveBeenCalled();
    reveal();
    press({ key: "a" });
    expect(heard).toHaveBeenCalledOnce();
    document.removeEventListener("keydown", heard);
  });

  it("masks the address, keeps what is written meanwhile and puts the real one back", () => {
    conceal();
    expect(path()).toBe("/");
    history.replaceState({ __TSR_index: 0 }, "", "/search?q=quorin");
    expect(path()).toBe("/");
    history.replaceState({ __TSR_index: 0 }, "");
    expect(history.state.concealedHref).toBe("/search?q=quorin");
    reveal();
    expect(path()).toBe("/search?q=quorin");
    expect(history.state.concealedHref).toBeUndefined();
  });

  it("starts hidden with the flag set, and a kept page is covered again", () => {
    sessionStorage.setItem("hippocampus:concealed", "1");
    resumePrivacy();
    expect(hidden()).toBe(true);
    reveal();
    sessionStorage.setItem("hippocampus:concealed", "1");
    transition("pageshow");
    expect(hidden()).toBe(true);
    reveal();
    transition("pagehide");
    expect(hidden()).toBe(true);
    transition("pageshow");
    expect(hidden()).toBe(false);
  });

  it("still hides when storage is blocked", () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    conceal();
    expect(hidden()).toBe(true);
  });

  it("falls back without an error when the focused element is gone", () => {
    const header = document.body.appendChild(document.createElement("header"));
    header.className = "wiki-header";
    const fallback = header.appendChild(document.createElement("button"));
    fallback.className = "privacy-button";
    const gone = document.body.appendChild(document.createElement("button"));
    gone.focus();
    conceal();
    gone.remove();
    reveal();
    restorePlace();
    expect(fallback).toHaveFocus();
  });
});
