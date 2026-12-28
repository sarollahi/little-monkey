import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));

import { useBrowserPaneStore } from "./browserPaneStore";

describe("clearData", () => {
  beforeEach(() => {
    invoke.mockReset();
    const tab = { id: "browser-pane-1", url: "https://example.com/", title: "", loading: false, favicon: null };
    useBrowserPaneStore.setState({ tabs: [tab], activeId: tab.id, error: null, clearing: false });
  });
  const state = () => useBrowserPaneStore.getState();

  it("starts over with one empty tab, and runs once at a time", async () => {
    let finish = () => {};
    invoke.mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
    const first = state().clearData();
    expect(state().clearing).toBe(true);
    await state().clearData();
    finish();
    await first;
    expect(invoke.mock.calls.filter(([command]) => command === "browser_pane_clear_data")).toHaveLength(1);
    expect(state().tabs).toMatchObject([{ url: "" }]);
    expect(state().activeId).toBe(state().tabs[0].id);
    expect(state().clearing).toBe(false);
  });

  it("keeps the tabs and says why when it did not work", async () => {
    invoke.mockRejectedValueOnce("Clearing the browser panel needs macOS 14 or later");
    await state().clearData();
    expect(state()).toMatchObject({ activeId: "browser-pane-1", clearing: false });
    expect(state().error).toContain("macOS 14");
  });
});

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

  it("stays in the tab in front when that is on the site too", async () => {
    await state().showPage("http://localhost:5173/");
    await state().openTab("http://localhost:5173/");
    expect(state().activeId).toBe("browser-pane-2");
    await state().showPage("http://localhost:5173/");
    expect(state().activeId).toBe("browser-pane-2");
  });

  it("does not take a new tab for the site", async () => {
    await state().openTab();
    await state().showPage("http://localhost:5173/");
    expect(addresses()).toEqual(["", "http://localhost:5173/"]);
  });
});

describe("a question about a site", () => {
  const question = { id: "q-1", chat: "s-1", site: "example.com", url: "https://example.com/cart" };
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockResolvedValue(null);
    useBrowserPaneStore.setState({ open: false, shown: 0, error: null, siteQuestions: [] });
  });
  const state = () => useBrowserPaneStore.getState();

  it("brings the pane to the front and waits behind an older one", () => {
    state().askForSite(question);
    state().askForSite({ ...question, id: "q-2" });
    expect(state()).toMatchObject({ open: true, shown: 2 });
    expect(state().siteQuestions.map(({ id }) => id)).toEqual(["q-1", "q-2"]);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("is gone once it is answered, or once nobody waits any more", async () => {
    state().askForSite(question);
    state().askForSite({ ...question, id: "q-2" });
    await state().answerSite("q-1", false);
    expect(invoke).toHaveBeenCalledWith("browser_pane_answer_site", { id: "q-1", allow: false });
    state().dropSiteQuestion("q-2");
    expect(state().siteQuestions).toEqual([]);
    expect(invoke).toHaveBeenCalledTimes(1);
  });
});
