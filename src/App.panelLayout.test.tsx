// @vitest-environment jsdom
/** Two panels of the right sidebar at once, through the real shell. What each
 * panel shows is stubbed with something that counts how often it was mounted:
 * a panel that is moved must keep what is running in it. */
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useEffect } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const mounted = vi.hoisted(() => ({ count: {} as Record<string, number> }));
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke: vi.fn(() => new Promise(() => {})),
  isTauri: () => false,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}), emit: vi.fn(async () => {}) }));
vi.mock("./app/lazyComponents", async (importOriginal) => {
  const actual = await importOriginal<Record<string, unknown>>();
  const stub = (name: string) => function Stub() {
    useEffect(() => {
      mounted.count[name] = (mounted.count[name] ?? 0) + 1;
    }, []);
    return <p>{name}</p>;
  };
  return Object.fromEntries(Object.keys(actual).map((name) => [name, stub(name)]));
});
vi.mock("./components/Chat/ChatWindow", () => ({ default: () => null }));
vi.mock("./components/Chat/ChatSessionList", () => ({ default: () => null }));

import App from "./App";
import { useSideTaskStore } from "./store/sideTaskStore";
import { useTerminalStore } from "./store/terminalStore";

const tabs = () => [...document.querySelectorAll<HTMLElement>("[data-right-tab]")].map((tab) => tab.dataset.rightTab);
const area = (name: string) => screen.getByText(name).closest<HTMLElement>(".absolute")!;
const shown = (name: string) => !area(name).classList.contains("hidden");
const press = (init: KeyboardEventInit) => act(async () => void fireEvent.keyDown(window, init));
const choose = async (item: string) => {
  fireEvent.click(screen.getByRole("button", { name: "Panel layout" }));
  await act(async () => void fireEvent.click(screen.getByRole("menuitem", { name: item })));
};

beforeEach(async () => {
  localStorage.clear();
  mounted.count = {};
  Element.prototype.scrollIntoView = vi.fn();
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  window.matchMedia ??= ((media: string) => ({
    matches: false, media, addEventListener: () => {}, removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  useTerminalStore.setState({ dock: "right" });
  useSideTaskStore.setState({ paneOpen: false });
  await act(async () => void render(<App />));
  await press({ key: "`", code: "Backquote", ctrlKey: true });
  await press({ key: "s", code: "KeyS", ctrlKey: true, altKey: true });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("shows a second panel below the first and takes it back, without starting either again", async () => {
  expect(tabs()).toEqual(["terminal", "sideTasks"]);
  expect([shown("TerminalPanel"), shown("SideTaskPane")]).toEqual([false, true]);

  await choose("Show below");
  expect(tabs()).toEqual(["terminal"]);
  expect([shown("TerminalPanel"), shown("SideTaskPane")]).toEqual([true, true]);
  expect(area("TerminalPanel").style.bottom).toBe("50%");
  expect(area("SideTaskPane").style.top).toBe("50%");

  fireEvent.keyDown(screen.getByRole("separator", { name: "Resize the two panels" }), { key: "ArrowUp" });
  expect(area("SideTaskPane").style.top).toBe("45%");

  fireEvent.click(screen.getByRole("button", { name: "Back to the tabs" }));
  expect(tabs()).toEqual(["terminal", "sideTasks"]);
  expect([shown("TerminalPanel"), shown("SideTaskPane")]).toEqual([false, true]);
  expect(mounted.count).toMatchObject({ TerminalPanel: 1, SideTaskPane: 1 });
});

it("keeps the strip's buttons out of the part that scrolls", () => {
  const scrolling = document.querySelector("[data-panel-strip] .overflow-x-auto")!;
  expect(scrolling.querySelectorAll("[data-right-tab]")).toHaveLength(2);
  for (const name of ["Open the right sidebar", "Panel layout"]) {
    expect(scrolling.contains(screen.getByRole("button", { name }))).toBe(false);
  }
});

it("closes a second panel with its own shortcut, and fills the sidebar with the one left", async () => {
  await choose("Show side by side");
  expect(area("SideTaskPane").style.left).toBe("50%");
  await press({ key: "`", code: "Backquote", ctrlKey: true });
  expect(tabs()).toEqual(["sideTasks"]);
  expect(area("SideTaskPane").style.left).toBe("");
});

it("moves a tab by dragging it, and leaves it on Escape", async () => {
  const box = (left: number, top: number, right: number, bottom: number) => () =>
    ({ left, top, right, bottom, width: right - left, height: bottom - top }) as DOMRect;
  const query = (selector: string) => document.querySelector<HTMLElement>(selector)!;
  query("[data-panel-strip]").getBoundingClientRect = box(0, 0, 400, 40);
  query("[data-panel-body]").getBoundingClientRect = box(0, 40, 400, 640);
  query('[data-right-tab="terminal"]').getBoundingClientRect = box(0, 0, 100, 40);
  query('[data-right-tab="sideTasks"]').getBoundingClientRect = box(100, 0, 200, 40);
  const drag = async (from: number, to: [number, number], end: "drop" | "escape") => {
    // jsdom has no pointer events of its own.
    const pointer = (type: string, x: number, y: number) =>
      new MouseEvent(type, { bubbles: true, button: 0, clientX: x, clientY: y });
    await act(async () => {
      query('[data-right-tab="sideTasks"] button').dispatchEvent(pointer("pointerdown", from, 20));
      window.dispatchEvent(pointer("pointermove", ...to));
    });
    await act(async () => {
      if (end === "escape") fireEvent.keyDown(window, { key: "Escape" });
      window.dispatchEvent(pointer("pointerup", ...to));
    });
  };

  await drag(150, [20, 20], "escape");
  expect(tabs()).toEqual(["terminal", "sideTasks"]);
  await drag(150, [152, 21], "drop");
  expect(tabs()).toEqual(["terminal", "sideTasks"]);
  await drag(150, [20, 20], "drop");
  expect(tabs()).toEqual(["sideTasks", "terminal"]);
  await drag(150, [200, 600], "drop");
  expect(tabs()).toEqual(["terminal"]);
  expect([shown("TerminalPanel"), shown("SideTaskPane")]).toEqual([true, true]);
});
