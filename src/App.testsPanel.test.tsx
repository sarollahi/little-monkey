// @vitest-environment jsdom
/** The Tests panel in the real shell: a tab of the right sidebar, from which a
 * failed line opens in the Files tab. */
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke: vi.fn(() => new Promise(() => {})),
  isTauri: () => false,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}), emit: vi.fn(async () => {}) }));
vi.mock("./app/lazyComponents", async (importOriginal) => {
  const actual = await importOriginal<Record<string, unknown>>();
  return Object.fromEntries(Object.keys(actual).map((name) => [name, () => <p>{name}</p>]));
});
vi.mock("./components/Chat/ChatWindow", () => ({ default: () => null }));
vi.mock("./components/Chat/ChatSessionList", () => ({ default: () => null }));

import App from "./App";
import { useFilePlaceStore } from "./store/filePlaceStore";
import { useSideTaskStore } from "./store/sideTaskStore";
import { useTerminalStore } from "./store/terminalStore";

const shown = (name: string) => !screen.getByText(name).closest(".absolute")!.classList.contains("hidden");

beforeEach(async () => {
  localStorage.clear();
  Element.prototype.scrollIntoView = vi.fn();
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  window.matchMedia ??= ((media: string) => ({
    matches: false, media, addEventListener: () => {}, removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  useTerminalStore.setState({ dock: "right" });
  useSideTaskStore.setState({ paneOpen: false });
  await act(async () => void render(<App />));
  await act(async () => void fireEvent.keyDown(window, { key: "`", code: "Backquote", ctrlKey: true }));
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("opens from the list of panels and hands a line over to the Files tab", async () => {
  fireEvent.click(screen.getByRole("button", { name: "Open the right sidebar" }));
  await act(async () => void fireEvent.click(screen.getByRole("button", { name: "Tests" })));
  expect(shown("TestsPanel")).toBe(true);
  expect(screen.queryByText("FileTree")).toBeNull();

  await act(async () => useFilePlaceStore.getState().show({ path: "a.test.ts", line: 3 }));
  expect(shown("FileTree")).toBe(true);
  expect(shown("TestsPanel")).toBe(false);
  // The Files tab takes it once it is there.
  expect(useFilePlaceStore.getState().place).toEqual({ path: "a.test.ts", line: 3 });
});
