import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));

import { useBrowserPaneStore } from "./browserPaneStore";

describe("showPage", () => {
  beforeEach(() => {
    let opened = 0;
    invoke.mockReset();
    invoke.mockImplementation(async (command: string) =>
      command === "browser_pane_open_tab" ? `browser-pane-${(opened += 1)}` : null,
    );
    useBrowserPaneStore.setState({ open: false, tabs: [], activeId: null, shown: 0, error: null });
  });
  const state = () => useBrowserPaneStore.getState();
  const addresses = () => state().tabs.map((tab) => tab.url);

  it("opens the page before the pane, which would start with a new tab otherwise", async () => {
    let paneWasOpen: boolean | null = null;
    invoke.mockImplementationOnce(async () => {
      paneWasOpen = state().open;
      return "browser-pane-1";
    });
    await state().showPage("http://localhost:5173/");
    expect(paneWasOpen).toBe(false);
    expect(state()).toMatchObject({ open: true, shown: 1, activeId: "browser-pane-1" });
  });

  it("goes back to the tab that is on the site, wherever it went there", async () => {
    await state().showPage("http://localhost:5173/");
    await state().showPage("http://localhost:3000/");
    state().applyTabEvent({ label: "browser-pane-1", url: "http://localhost:5173/settings" });
    await state().showPage("http://localhost:5173/");
    expect(addresses()).toEqual(["http://localhost:5173/settings", "http://localhost:3000/"]);
    expect(state()).toMatchObject({ activeId: "browser-pane-1", shown: 3 });
  });

  it("does not take a new tab for the site", async () => {
    await state().openTab();
    await state().showPage("http://localhost:5173/");
    expect(addresses()).toEqual(["", "http://localhost:5173/"]);
  });
});
