import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { forgetChat, lastChat, rememberChat } from "./last-chat.js";

let kept;
beforeEach(() => {
  kept = {};
  vi.stubGlobal("chrome", { storage: { local: {
    get: async (key) => (key in kept ? { [key]: kept[key] } : {}),
    set: async (more) => { Object.assign(kept, more); },
    remove: async (key) => { delete kept[key]; },
  } } });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("offers the last connected chat for a week", async () => {
  vi.useFakeTimers();
  await rememberChat("c", "Shop", [{ url: "https://shop.test/a" }]);
  expect(await lastChat()).toMatchObject({ chat: "c", title: "Shop", urls: ["https://shop.test/a"] });
  await forgetChat("another");
  expect(await lastChat()).not.toBeNull();
  vi.advanceTimersByTime(8 * 24 * 60 * 60 * 1000);
  expect(await lastChat()).toBeNull();
});

it("keeps nothing of a private window, and nothing of a chat without a tab", async () => {
  await rememberChat("c", "Shop", [{ url: "https://shop.test/a", incognito: true }]);
  await rememberChat("c", "Shop", []);
  await rememberChat(null, "", [{ url: "https://shop.test/a" }]);
  expect(kept).toEqual({});
});
