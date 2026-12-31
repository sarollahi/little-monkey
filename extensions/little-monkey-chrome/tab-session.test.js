import { afterEach, expect, it, vi } from "vitest";
import { resolveSession } from "./tab-session.js";

const scope = { id: "owned", tab: 4 };
function setup({ url = "https://app.test/dashboard", allowed = ["https://app.test/*"] } = {}) {
  vi.stubGlobal("chrome", {
    storage: { session: { get: async (key) => (key === "binding:owned" ? { [key]: { tab: 4 } } : {}) } },
    permissions: { contains: async ({ origins }) => origins.every((origin) => allowed.includes(origin)) },
    tabs: { get: async (id) => ({ id, url, title: "Dashboard" }) },
  });
}
afterEach(() => vi.unstubAllGlobals());

it("keeps every step on the connected tab", async () => {
  setup();
  expect(await resolveSession(scope, { action: "read" })).toEqual({ action: "read", tab: 4 });
  // Without a tab, a page would open somewhere the user did not point at.
  expect(await resolveSession(scope, { action: "open", url: "https://app.test/a" })).toMatchObject({ tab: 4 });
  await expect(resolveSession(scope, { action: "click", tab: 8 })).rejects.toThrow("Tab 8 is not connected");
});

it("ends with the connection, and cannot be talked into another tab", async () => {
  setup();
  await expect(resolveSession({ ...scope, id: "gone" }, { action: "read" })).rejects.toThrow("Browser session disconnected");
  await expect(resolveSession({ ...scope, tab: 8 }, { action: "read" })).rejects.toThrow("Browser session disconnected");
});

it("goes along to another site only when the user allowed that one, too", async () => {
  setup({ url: "https://other.test/", allowed: ["https://app.test/*", "https://other.test/*"] });
  expect(await resolveSession(scope, { action: "tabs" })).toEqual({ tabs: [{ tab: 4, title: "Dashboard", url: "https://other.test/" }] });
  setup({ url: "https://other.test/" });
  expect(await resolveSession(scope, { action: "tabs" })).toEqual({ tabs: [] });
});
