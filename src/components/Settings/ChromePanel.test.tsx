// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { ChromePanel } from "./ChromePanel";
import firefoxManifest from "../../../extensions/little-monkey-chrome/manifest.firefox.json";

const none = { folder: null, firefox_folder: null, safari: false, browsers: ["Google Chrome", "Brave"], connected: false, control: false };
const added = { ...none, folder: "/data/chrome/extension" };
let answers: Record<string, unknown>;

beforeEach(() => {
  answers = { chrome_paired_browsers: [], chrome_extension_view: none, chrome_extension_set_up: added, chrome_extension_remove: none };
  invoke.mockReset().mockImplementation((command: string) =>
    answers[command] instanceof Error ? Promise.reject(answers[command]) : Promise.resolve(answers[command]));
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it("sets the extension up, says how to add it, and takes it away again", async () => {
  render(<ChromePanel />);
  expect(await screen.findByText("Found: Google Chrome, Brave")).toBeTruthy();
  expect(screen.queryByText("chrome://extensions")).toBeNull();

  fireEvent.click(screen.getByRole("button", { name: "Set up" }));
  expect(await screen.findByText("/data/chrome/extension")).toBeTruthy();
  expect(screen.getByText("chrome://extensions")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Show folder" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("reveal_in_finder", { path: "/data/chrome/extension" }));

  fireEvent.click(screen.getByRole("button", { name: "Remove" }));
  expect(await screen.findByRole("button", { name: "Set up" })).toBeTruthy();
});

it("gives the agent mouse and keyboard only when the user asks for it", async () => {
  answers.chrome_extension_view = added;
  answers.chrome_extension_set_control = { ...added, control: true };
  render(<ChromePanel />);
  const box = await screen.findByRole("checkbox", { name: /mouse and keyboard/ });
  expect((box as HTMLInputElement).checked).toBe(false);
  answers.chrome_extension_view = answers.chrome_extension_set_control;
  fireEvent.click(box);
  await waitFor(() => expect((box as HTMLInputElement).checked).toBe(true));
  expect(invoke).toHaveBeenCalledWith("chrome_extension_set_control", { on: true });
});

it("says how to add it to Firefox, with or without a Chrome", async () => {
  answers.chrome_extension_view = { ...none, browsers: ["Firefox"], firefox_folder: "/data/chrome/firefox" };
  const { unmount } = render(<ChromePanel />);
  expect(await screen.findByText("/data/chrome/firefox")).toBeTruthy();
  // The store finds the extension by this ID, whatever its page is called.
  const { id } = firefoxManifest.browser_specific_settings.gecko;
  expect(screen.getByText(`https://addons.mozilla.org/firefox/addon/${id}/`).closest("details")).toBeNull();
  // Loading it by hand is for when the store has no such page.
  const byHand = screen.getByText("about:debugging#/runtime/this-firefox").closest("details");
  expect(byHand?.open).toBe(false);
  expect(byHand?.contains(screen.getByText("/data/chrome/firefox"))).toBe(true);
  expect(screen.queryByText("chrome://extensions")).toBeNull();
  expect(screen.queryByRole("checkbox")).toBeNull();
  expect(screen.queryByRole("button", { name: "Set up" })).toBeNull();
  unmount();

  answers.chrome_extension_view = { ...added, firefox_folder: "/data/chrome/firefox" };
  render(<ChromePanel />);
  expect(await screen.findByText("/data/chrome/firefox")).toBeTruthy();
  expect(screen.getByText("chrome://extensions")).toBeTruthy();
  expect(screen.getAllByRole("button", { name: "Remove" })).toHaveLength(1);
});

it("opens Safari's settings, where the user turns it on", async () => {
  answers.chrome_extension_view = { ...none, browsers: ["Safari"], safari: true };
  answers.chrome_extension_show_in_safari = null;
  render(<ChromePanel />);
  fireEvent.click(await screen.findByRole("button", { name: "Open Safari’s settings" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("chrome_extension_show_in_safari"));
  expect(screen.queryByText("chrome://extensions")).toBeNull();
  expect(screen.queryByRole("button", { name: "Set up" })).toBeNull();
  expect(screen.getByRole("button", { name: "Remove" })).toBeTruthy();

  answers.chrome_extension_show_in_safari = new Error("Safari did not answer");
  fireEvent.click(screen.getByRole("button", { name: "Open Safari’s settings" }));
  expect((await screen.findByRole("alert")).textContent).toContain("did not answer");
});

it("notices when the browser connects", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  answers.chrome_extension_view = added;
  render(<ChromePanel />);
  expect(await screen.findByText("The browser is not connected.")).toBeTruthy();
  answers.chrome_extension_view = { ...added, connected: true };
  vi.advanceTimersByTime(2000);
  expect(await screen.findByText("The browser is connected.")).toBeTruthy();
});

it("says when there is no such browser, or when it could not be set up", async () => {
  answers.chrome_extension_view = { ...none, browsers: [] };
  const { unmount } = render(<ChromePanel />);
  expect(await screen.findByText(/^No Chrome, Edge, Brave/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Set up" })).toBeNull();
  unmount();

  answers.chrome_extension_view = none;
  answers.chrome_extension_set_up = new Error("Brave could not be set up: read-only");
  render(<ChromePanel />);
  fireEvent.click(await screen.findByRole("button", { name: "Set up" }));
  expect((await screen.findByRole("alert")).textContent).toContain("read-only");
});

it("shows a code to pair a browser with, until one was", async () => {
  answers.chrome_extension_view = added;
  answers.chrome_pairing_code = "ABCDEFGH";
  render(<ChromePanel />);
  fireEvent.click(await screen.findByRole("button", { name: "Show code" }));
  expect(await screen.findByText("ABCD-EFGH")).toBeTruthy();

  answers.chrome_paired_browsers = [{ name: "Google Chrome", since_ms: 1 }];
  expect(await screen.findByText("Paired: Google Chrome", {}, { timeout: 4000 })).toBeTruthy();
  expect(screen.queryByText("ABCD-EFGH")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Unpair all" }));
  await waitFor(() => expect(screen.queryByText("Paired: Google Chrome")).toBeNull());
  expect(invoke).toHaveBeenCalledWith("chrome_unpair_browsers");
});
