// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { RefusedShortcut } from "../../lib/refusedShortcuts";

const invoke = vi.hoisted(() => vi.fn());
const listeners = vi.hoisted(() => new Map<string, ((event: { payload: unknown }) => void)[]>());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (name: string, listener: (event: { payload: unknown }) => void) => {
    listeners.set(name, [...(listeners.get(name) ?? []), listener]);
    return Promise.resolve(() => {});
  },
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("./TrayCard", () => ({ TrayCard: () => null }));
vi.mock("./VoiceSettingsSection", () => ({ VoiceSettingsSection: () => null }));
vi.mock("../../lib/shortcuts", async (original) => ({
  ...(await original<typeof import("../../lib/shortcuts")>()),
  detectShortcutPlatform: () => "linux",
}));

import { CompanionOverlay } from "../Companion/CompanionOverlay";
import { CompanionPanel } from "./CompanionPanel";
import { DesktopControlPanel } from "./DesktopControlPanel";
import { KeyboardShortcutsPanel } from "./KeyboardShortcutsPanel";
import { useSettingsStore } from "../../store/settingsStore";

const TAKEN = { taken: true, reason: "HotKey already registered: HotKey { .. }" };
const STOP: RefusedShortcut = { purpose: "emergencyStop", keys: "CommandOrControl+Shift+Escape", ...TAKEN };
const PALETTE: RefusedShortcut = { purpose: "commandPalette", keys: "CommandOrControl+Shift+K", ...TAKEN };
const COMPANION: RefusedShortcut = { purpose: "companion", keys: "CommandOrControl+Shift+Space", ...TAKEN };

/** What the system refuses at the moment. */
let refused: RefusedShortcut[] = [];
const SESSION = { sessionId: "s", allowedApplications: ["Notes"], active: true, paused: false, approvedBatch: false };

beforeEach(() => {
  refused = [STOP, PALETTE, COMPANION];
  listeners.clear();
  invoke.mockReset().mockImplementation(async (command: string, args?: { config: unknown }) => {
    switch (command) {
      case "refused_shortcuts": return refused;
      case "palette_config_get": return { schemaVersion: 1, shortcut: PALETTE.keys };
      case "m7_config_get": return { overlayShortcut: COMPANION.keys, voice: {}, imageEndpoints: [] };
      case "palette_config_save":
      case "m7_config_save": return args?.config;
      case "desktop_control_sessions": return [SESSION];
      case "dictate_anywhere_settings": return { enabled: false, shortcut: "Alt+Shift+D", needsCommand: false, command: "" };
      default: return [];
    }
  });
});
afterEach(cleanup);

const show = async (panel: React.ReactElement) => {
  render(panel);
  await act(async () => {});
};
const emit = (name: string, payload: unknown) => act(async () => {
  for (const listener of listeners.get(name) ?? []) listener({ payload });
});
/** Rust says so whenever the list changes. */
const announce = (list: RefusedShortcut[]) => {
  refused = list;
  return emit("global-shortcuts://refused", list);
};
const notices = () => screen.queryAllByRole("alert").map((notice) => notice.textContent);

describe("a shortcut that the system refused", () => {
  it("is shown where the palette's keys are chosen until others are accepted", async () => {
    await show(<KeyboardShortcutsPanel />);
    expect(notices()).toEqual([
      "Another program already uses Ctrl+Shift+K, so it does nothing in Little Monkey."
      + "Choose another combination. Or close the program that uses this one and come back here.",
    ]);
    fireEvent.change(screen.getByDisplayValue(PALETTE.keys), { target: { value: "Alt+K" } });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save shortcut" })); });
    await announce([STOP]);
    expect(notices()).toEqual([]);
  });

  it("is shown for the companion, and is not called active after saving", async () => {
    await show(<CompanionPanel />);
    expect(notices()).toHaveLength(1);
    expect(notices()[0]).toContain("Ctrl+Shift+Space");
    const save = () => act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save shortcut" })); });
    await save();
    expect(screen.getByRole("status").textContent).toBe("Companion settings saved.");
    await announce([]);
    expect(notices()).toEqual([]);
    await save();
    expect(screen.getByRole("status").textContent).toBe("Companion shortcut updated and active.");
  });

  it("ends when the user closed the other program and came back", async () => {
    await show(<KeyboardShortcutsPanel />);
    expect(notices()).toHaveLength(1);
    refused = [];
    await act(async () => { fireEvent.focus(window); });
    expect(notices()).toEqual([]);
  });

  it("gives the answer of the system when no other program has it", async () => {
    refused = [{ ...PALETTE, taken: false, reason: "no display" }];
    await show(<KeyboardShortcutsPanel />);
    expect(notices()[0]).toContain("The system did not give Ctrl+Shift+K to Little Monkey, so it does nothing here. Reason: no display");
  });
});

describe("a refused emergency stop", () => {
  it("names the button where desktop control is granted", async () => {
    useSettingsStore.setState({ desktopControlEnabled: false });
    await show(<DesktopControlPanel />);
    expect(notices()).toEqual([]);
    await act(async () => { useSettingsStore.setState({ desktopControlEnabled: true }); });
    expect(notices()).toEqual([
      "Another program already uses Ctrl+Shift+Esc, so it does nothing in Little Monkey."
      + "Ctrl+Shift+Esc is the emergency stop. While it does not work, end desktop control with the “Emergency stop” button on this page or in the companion window.",
    ]);
    expect(screen.getByRole("button", { name: "Emergency stop" })).toBeTruthy();
    await announce([PALETTE]);
    expect(notices()).toEqual([]);
  });

  it("names the button in the indicator while an agent has control", async () => {
    await show(<CompanionOverlay />);
    expect(notices()).toHaveLength(1);
    expect(notices()[0]).toContain("end desktop control with the “Emergency stop” button.");
    await emit("desktop-control://session-state", [{ ...SESSION, active: false }]);
    expect(notices()).toEqual([]);
  });
});
