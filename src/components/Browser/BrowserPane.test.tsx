// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

import { BrowserPane } from "./BrowserPane";
import { useBrowserPaneStore } from "../../store/browserPaneStore";
import { useSessionStore, type ChatSession } from "../../store/sessionStore";

const question = { id: "q-1", chat: "s-1", site: "example.com", url: "https://example.com/cart" };
const tab = { id: "browser-pane-1", url: "http://localhost:3000/", title: "Shop", loading: false, favicon: null };
const visible = () => invoke.mock.calls.filter(([command]) => command === "browser_pane_set_visible").pop()?.[1].visible;

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  invoke.mockReset();
  invoke.mockResolvedValue(null);
  useSessionStore.setState({ sessions: [{ id: "s-1", title: "Compare prices" } as ChatSession] });
  useBrowserPaneStore.setState({ open: true, tabs: [tab], activeId: tab.id, siteQuestions: [] });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("asks about a site in place of the page, which could cover the question", () => {
  render(<BrowserPane />);
  expect(visible()).toBe(true);
  act(() => useBrowserPaneStore.getState().askForSite(question));
  expect(visible()).toBe(false);
  expect(screen.getByRole("alertdialog").textContent).toContain("example.com");
  expect(screen.getByRole("alertdialog").textContent).toContain("Compare prices");
  act(() => useBrowserPaneStore.getState().dropSiteQuestion("q-1"));
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(visible()).toBe(true);
});

it("does not take a click that came with the question for an answer", () => {
  render(<BrowserPane />);
  act(() => useBrowserPaneStore.getState().askForSite(question));
  const allow = () => fireEvent.click(screen.getByText("Allow in this chat"));
  const answers = () => invoke.mock.calls.filter(([command]) => command === "browser_pane_answer_site");
  allow();
  expect(answers()).toEqual([]);
  act(() => void vi.advanceTimersByTime(1_000));
  allow();
  expect(answers()).toEqual([["browser_pane_answer_site", { id: "q-1", allow: true }]]);
});
