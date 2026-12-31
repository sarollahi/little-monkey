import { afterEach, expect, it, vi } from "vitest";
import { forgetTab, joinSession, resolveSession } from "./tab-session.js";

const scope = { id: "owned", tab: 4 };
let kept;
function setup({ url = "https://app.test/dashboard", allowed = ["https://app.test/*"], tabs = [4] } = {}) {
  kept = { "binding:owned": { tabs } };
  vi.stubGlobal("chrome", {
    storage: { session: {
      get: async (key) => (key === null ? kept : key in kept ? { [key]: kept[key] } : {}),
      set: async (more) => { Object.assign(kept, more); },
      remove: async (key) => { delete kept[key]; },
    } },
    permissions: { contains: async ({ origins }) => origins.every((origin) => allowed.includes(origin)) },
    tabs: { get: async (id) => ({ id, url, title: "Dashboard" }) },
  });
}
afterEach(() => vi.unstubAllGlobals());

it("keeps every step on the connected tabs", async () => {
  setup({ tabs: [4, 6] });
  expect(await resolveSession(scope, { action: "read" })).toEqual({ action: "read", tab: 4 });
  expect(await resolveSession(scope, { action: "read", tab: 6 })).toEqual({ action: "read", tab: 6 });
  // Without a tab, a page would open somewhere the user did not point at.
  expect(await resolveSession(scope, { action: "open", url: "https://app.test/a" })).toMatchObject({ tab: 4 });
  await expect(resolveSession(scope, { action: "click", tab: 8 })).rejects.toThrow("Tab 8 is not connected");
  await expect(resolveSession({ ...scope, id: "gone" }, { action: "read" })).rejects.toThrow("Browser session disconnected");
});

it("goes along to another site only when the user allowed that one, too", async () => {
  setup({ url: "https://other.test/", allowed: ["https://app.test/*", "https://other.test/*"] });
  expect(await resolveSession(scope, { action: "tabs" })).toEqual({ tabs: [{ tab: 4, title: "Dashboard", url: "https://other.test/" }] });
  setup({ url: "https://other.test/" });
  expect(await resolveSession(scope, { action: "tabs" })).toEqual({ tabs: [] });
});

it("takes in the tabs that a step opened, and ends with the last one", async () => {
  setup();
  await joinSession(scope, [7]);
  expect(await resolveSession(scope, { action: "read", tab: 7 })).toMatchObject({ tab: 7 });
  await forgetTab(4);
  expect(await resolveSession(scope, { action: "read" })).toMatchObject({ tab: 7 });
  await forgetTab(7);
  await expect(resolveSession(scope, { action: "read" })).rejects.toThrow("Browser session disconnected");
  // It cannot begin again by itself.
  await joinSession(scope, [9]);
  expect(kept).toEqual({});
});
