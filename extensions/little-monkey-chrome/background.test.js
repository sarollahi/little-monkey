import { afterEach, expect, it, vi } from "vitest";

const event = () => {
  const listeners = new Set();
  return {
    addListener: (tell) => listeners.add(tell),
    removeListener: (tell) => listeners.delete(tell),
    tell: (...what) => listeners.forEach((one) => one(...what)),
  };
};
const store = () => ({ get: async () => ({}), set: async () => {}, remove: async () => {} });

afterEach(() => vi.unstubAllGlobals());

it("tells the agent in Safari which tabs its click opened, though Safari does not say who opened them", async () => {
  const onCreated = event();
  const answered = Promise.withResolvers();
  const steps = [JSON.stringify({ id: "a", action: { action: "click", tab: 7, element: 1 } })];
  const port = () => ({ postMessage: () => {}, disconnect: () => {}, onDisconnect: event() });
  vi.stubGlobal("chrome", {
    runtime: {
      id: "x",
      getURL: () => "safari-web-extension://1234/",
      getManifest: () => ({ version: "1" }),
      connectNative: port,
      sendNativeMessage: async (_, { step, message }) => {
        if (step === "send" && JSON.parse(message).id === "a") answered.resolve(JSON.parse(message));
        if (step !== "wait") return {};
        return steps.length ? { messages: steps.splice(0) } : new Promise(() => {});
      },
      onMessage: event(), onConnect: event(), onStartup: event(), onInstalled: event(),
    },
    storage: { local: store(), session: store() },
    alarms: { create: () => {}, onAlarm: event() },
    permissions: { contains: async () => true },
    tabs: {
      get: async (id) => ({ id, windowId: 1, status: "complete", url: "https://example.com/" }),
      query: async () => [{ id: 7 }],
      onCreated,
      onRemoved: event(),
    },
    scripting: {
      executeScript: async ({ func }) => {
        if (func.name !== "clickElement") return [{ result: { text: "The page" } }];
        onCreated.tell({ id: 8, windowId: 1 });
        // The user opened this one somewhere else.
        onCreated.tell({ id: 9, windowId: 2 });
        return [{ result: null }];
      },
    },
  });
  vi.resetModules();
  await import("./background.js");
  expect(await answered.promise).toEqual({ id: "a", ok: { opened_tabs: [8], tab: 7, text: "The page" } });
});
