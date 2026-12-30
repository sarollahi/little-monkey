import { afterEach, expect, it, vi } from "vitest";
import { resolveSession } from "./tab-session.js";

const scope = { id: "owned", tab: 4 };
function setup(url = "https://app.test/dashboard", allowed = true) {
  vi.stubGlobal("chrome", {
    storage: { session: { get: async () => ({ "binding:owned": { tab: 4, origin: "https://app.test" } }) } },
    permissions: { contains: async () => allowed },
    tabs: { get: async () => ({ url, title: "Dashboard" }) },
  });
}
afterEach(() => vi.unstubAllGlobals());
it("routes a read to the attached tab and refuses unrelated tabs", async () => {
  setup();
  expect(await resolveSession(scope, { action: "read" })).toEqual({ action: "read", tab: 4 });
  await expect(resolveSession(scope, { action: "click", tab: 8 })).rejects.toThrow();
  await expect(resolveSession({ ...scope, id: "gone" }, { action: "read" })).rejects.toThrow();
  await expect(resolveSession(scope, { action: "open", url: "https://other.test" })).rejects.toThrow();
});
it("fails closed after navigation or revocation", async () => {
  setup("https://other.test");
  await expect(resolveSession(scope, { action: "read" })).rejects.toThrow();
  setup(undefined, false);
  await expect(resolveSession(scope, { action: "tabs" })).rejects.toThrow();
});
