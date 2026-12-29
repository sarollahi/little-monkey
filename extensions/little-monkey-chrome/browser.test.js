import { afterEach, expect, it, vi } from "vitest";
import { openPanel as openFirefoxPanel } from "./open-panel.firefox.js";
import { openPanel } from "./open-panel.js";
import * as firefox from "./tools.firefox.js";

afterEach(() => vi.unstubAllGlobals());

it("opens the Firefox sidebar during the click and never requests Chrome controls", async () => {
  const open = vi.fn();
  vi.stubGlobal("browser", { sidebarAction: { open } });
  openFirefoxPanel();
  expect(open).toHaveBeenCalledOnce();
  expect(firefox.hasControl).toBe(false);
  expect(() => firefox.release(9)).not.toThrow();

  vi.stubGlobal("chrome", {});
  const tools = await import("./tools.js");
  expect(Object.keys(firefox).sort()).toEqual(Object.keys(tools).sort());
  for (const [name, action] of Object.entries(firefox)) {
    if (name !== "release" && name !== "hasControl") expect(() => action(9), name).toThrow(/Firefox/);
  }
});

it("opens the Chrome side panel or a separate window in Safari and Opera", () => {
  const open = vi.fn();
  const create = vi.fn();
  vi.stubGlobal("chrome", { sidePanel: { open }, windows: { create } });
  openPanel(7);
  expect(open).toHaveBeenCalledWith({ windowId: 7 });
  expect(create).not.toHaveBeenCalled();
  vi.stubGlobal("chrome", { windows: { create } });
  openPanel(8);
  expect(create).toHaveBeenCalledWith(expect.objectContaining({ url: "panel.html?beside=8", type: "popup" }));
});
