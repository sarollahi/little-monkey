// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => ({ invoke: vi.fn(), label: "main" }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke, isTauri: () => true }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ label: tauri.label }) }));

import { useTray, useTrayStore } from "../../lib/tray";
import { TrayCard } from "./TrayCard";

function Settings() {
  useTray();
  return <TrayCard />;
}
const open = async () => {
  render(<Settings />);
  await act(async () => {});
};
const box = (name: RegExp) => screen.getByRole<HTMLInputElement>("checkbox", { name });
const click = (name: RegExp) => act(async () => { fireEvent.click(box(name)); });
const sent = () => tauri.invoke.mock.lastCall?.[1].settings;

beforeEach(() => {
  localStorage.clear();
  tauri.label = "main";
  tauri.invoke.mockReset().mockResolvedValue(true);
  useTrayStore.setState({ showIcon: true, keepRunning: false, available: null, error: null });
});
afterEach(cleanup);

it("shows the icon from the start, and closing still quits", async () => {
  await open();
  expect(tauri.invoke.mock.calls).toEqual([["tray_configure", { settings: {
    showIcon: true, keepRunning: false, openLabel: "Open Little Monkey", askLabel: "Ask something…", quitLabel: "Quit",
  } }]]);
});

it("remembers a choice and passes it on", async () => {
  await open();
  await click(/Keep running/);
  expect(sent()).toMatchObject({ showIcon: true, keepRunning: true });
  expect(JSON.parse(localStorage.getItem("little-monkey-tray")!)).toEqual({ showIcon: true, keepRunning: true });
});

it("does not offer to keep running without an icon to quit with", async () => {
  await open();
  await click(/Keep running/);
  await click(/Show an icon/);
  expect(sent()).toMatchObject({ showIcon: false });
  expect(box(/Keep running/).disabled).toBe(true);
  expect(box(/Keep running/).checked).toBe(false);
});

it("says so when the desktop has no tray", async () => {
  tauri.invoke.mockResolvedValue(false);
  await open();
  expect(screen.getByText(/no system tray/)).toBeTruthy();
  expect(box(/Show an icon/).disabled).toBe(true);
});

it("shows why the icon could not be changed", async () => {
  tauri.invoke.mockRejectedValue("no menu");
  await open();
  expect(screen.getByRole("alert").textContent).toContain("no menu");
});

it("leaves the icon to the main window", async () => {
  tauri.label = "session-1";
  await open();
  expect(tauri.invoke).not.toHaveBeenCalled();
});
