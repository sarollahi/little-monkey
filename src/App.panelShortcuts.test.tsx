// @vitest-environment jsdom
/**
 * The panel shortcuts are toggles: the press that opened a panel, repeated,
 * closes it again.
 *
 * That only shows up through the real shell, because the bug it guards against
 * was in how the window-level key handler was wired to the panel state — each
 * half is fine by itself. Everything the shell would load around the strip is
 * stubbed out.
 */
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  // Never answers: the stores' start-up requests stay pending, so none of them
  // has to be given a believable reply here.
  invoke: vi.fn(() => new Promise(() => {})),
  isTauri: () => false,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
  emit: vi.fn(async () => {}),
}));
vi.mock("./app/lazyComponents", async (importOriginal) => {
  const actual = await importOriginal<Record<string, unknown>>();
  return Object.fromEntries(Object.keys(actual).map((name) => [name, () => null]));
});
vi.mock("./components/Chat/ChatWindow", () => ({ default: () => null }));
vi.mock("./components/Chat/ChatSessionList", () => ({ default: () => null }));

import App from "./App";
import { useArtifactStore } from "./store/artifactStore";
import { useTerminalStore } from "./store/terminalStore";
import { useBrowserPaneStore } from "./store/browserPaneStore";

const tab = (kind: string) => document.querySelector(`[data-right-tab="${kind}"]`);

describe("panel shortcuts", () => {
  beforeEach(() => {
    localStorage.clear();
    Element.prototype.scrollIntoView = vi.fn();
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    window.matchMedia ??= ((query: string) => ({
      matches: false,
      media: query,
      addEventListener: () => {},
      removeEventListener: () => {},
    })) as unknown as typeof window.matchMedia;
    useTerminalStore.setState({ dock: "right" });
    useArtifactStore.setState({ active: null });
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("brings the browser to the front for a page, also from behind another panel", async () => {
    await act(async () => {
      render(<App />);
    });
    const front = () =>
      [...document.querySelectorAll<HTMLElement>("[data-right-tab]")].find((each) => each.classList.contains("bg-surface-2"))
        ?.dataset.rightTab;
    const show = () => act(async () => useBrowserPaneStore.getState().showPage("http://localhost:5173/"));

    await show();
    expect(front()).toBe("browser");
    await act(async () => {
      fireEvent.keyDown(window, { key: "`", code: "Backquote", ctrlKey: true });
    });
    expect(front()).toBe("terminal");
    await show();
    expect(front()).toBe("browser");
    useBrowserPaneStore.setState({ open: false, tabs: [], activeId: null, shown: 0, error: null });
  });

  it.each([
    ["terminal", { key: "`", code: "Backquote", ctrlKey: true }],
    ["browser", { key: "t", code: "KeyT", ctrlKey: true }],
    ["sideTasks", { key: "s", code: "KeyS", ctrlKey: true, altKey: true }],
  ])("opens the %s panel, then closes it on the second press", async (kind, press) => {
    await act(async () => {
      render(<App />);
    });
    expect(tab(kind)).toBeNull();

    await act(async () => {
      fireEvent.keyDown(window, press);
    });
    expect(tab(kind)).not.toBeNull();

    await act(async () => {
      fireEvent.keyDown(window, press);
    });
    expect(tab(kind)).toBeNull();
  });

  // The preview lives in the files panel, which is closed until asked for.
  it("opens the files panel when a code block is previewed", async () => {
    await act(async () => {
      render(<App />);
    });
    expect(tab("files")).toBeNull();

    await act(async () => {
      useArtifactStore.getState().open("a-chat", { messageIndex: 1, blockIndex: 0, fingerprint: "x" });
    });
    expect(tab("files")).not.toBeNull();
  });
});
