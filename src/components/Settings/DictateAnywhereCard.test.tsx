// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));

import { DictateAnywhereCard } from "./DictateAnywhereCard";

let settings = { enabled: false, shortcut: "Alt+Shift+D", needsCommand: false, command: "little-monkey --dictate" };
let refused: object[] = [];
const saved = () => invoke.mock.calls.filter(([name]) => name === "dictate_anywhere_save").map(([, args]) => args.config);

beforeEach(() => {
  settings = { ...settings, enabled: false, shortcut: "Alt+Shift+D", needsCommand: false };
  refused = [];
  invoke.mockReset().mockImplementation(async (name: string, args?: { config: object }) =>
    name === "refused_shortcuts" ? refused : name === "dictate_anywhere_save" ? (settings = { ...settings, ...args?.config }) : settings);
});
afterEach(cleanup);

it("turns dictation on and changes its key", async () => {
  render(<DictateAnywhereCard />);
  const box = await screen.findByRole<HTMLInputElement>("checkbox");
  expect(box.checked).toBe(false);
  await act(async () => { fireEvent.click(box); });
  expect(box.checked).toBe(true);
  const keys = screen.getByLabelText("Key combination");
  fireEvent.change(keys, { target: { value: " Alt+Shift+M " } });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save" })); });
  expect(saved()).toEqual([
    { enabled: true, shortcut: "Alt+Shift+D" },
    { enabled: true, shortcut: "Alt+Shift+M" },
  ]);
});

it("keeps the old key when the new one is taken", async () => {
  render(<DictateAnywhereCard />);
  fireEvent.change(await screen.findByLabelText("Key combination"), { target: { value: "F5" } });
  invoke.mockRejectedValueOnce("F5 could not be reserved: already registered");
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save" })); });
  expect(screen.getByRole("alert").textContent).toContain("could not be reserved");
  expect(settings.shortcut).toBe("Alt+Shift+D");
});

it("says that the key does nothing when the system refused it at the start", async () => {
  refused = [{ purpose: "dictation", keys: "Alt+Shift+D", taken: true, reason: "" }];
  render(<DictateAnywhereCard />);
  expect((await screen.findByRole("alert")).textContent).toContain("Another program already uses");
});

it("names the command where the app cannot reserve a key", async () => {
  settings = { ...settings, needsCommand: true };
  render(<DictateAnywhereCard />);
  await screen.findByText("little-monkey --dictate");
  expect(screen.queryByLabelText("Key combination")).toBeNull();
});
