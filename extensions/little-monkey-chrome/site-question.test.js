import { afterEach, beforeEach, expect, it, vi } from "vitest";

const event = () => {
  const listeners = new Set();
  return { addListener: (tell) => listeners.add(tell), removeListener: (tell) => listeners.delete(tell), tell: (...what) => listeners.forEach((one) => one(...what)) };
};

let browser;
let answers;
let step;

/** A Firefox with a tab of shop.example in front, and one of docs.example. */
async function start({ allowed = [], last = 1, focused = false, others = [], openPopup = null } = {}) {
  const session = {};
  const fromApp = event();
  answers = new Map();
  const tabs = [
    { id: 1, windowId: 1, active: false, status: "complete", site: "docs.example" },
    { id: 2, windowId: 1, active: true, status: "complete", site: "shop.example", lastAccessed: 9 },
    ...others,
  ];
  const isAllowed = (host) => allowed.includes(host) || allowed.includes("*");
  const seen = (tab) => ({ ...tab, ...(isAllowed(tab.site) ? { url: `https://${tab.site}/`, title: tab.site } : {}) });
  browser = {
    allow: (host) => allowed.push(host),
    badge: "",
    runtime: {
      id: "x",
      getURL: () => "moz-extension://1234/",
      getManifest: () => ({ version: "1" }),
      connectNative: () => ({ postMessage: (message) => answers.get(message.id)?.(message), onMessage: fromApp, onDisconnect: event() }),
      onMessage: event(), onConnect: event(), onStartup: event(), onInstalled: event(),
    },
    storage: {
      local: { get: async () => ({}), set: async () => {}, remove: async () => {} },
      session: { get: async () => ({ ...session }), set: async (what) => void Object.assign(session, what), remove: async () => {} },
    },
    alarms: { create: () => {}, onAlarm: event() },
    permissions: { contains: async ({ origins }) => origins.every((origin) => isAllowed(new URL(origin.replace("/*", "/")).hostname)) },
    action: { setBadgeText: async ({ text }) => { browser.badge = text; }, openPopup },
    windows: { getLastFocused: async () => ({ id: last, focused }), create: vi.fn(async () => ({ id: 77 })), remove: vi.fn(async () => {}), onRemoved: event() },
    tabs: {
      get: async (id) => seen(tabs.find((tab) => tab.id === id)),
      query: async ({ active }) => tabs.filter((tab) => !active || tab.active).map(seen),
      create: async ({ url }) => {
        tabs.push({ id: 3, windowId: 1, active: false, status: "complete", site: new URL(url).hostname });
        return { id: 3 };
      },
      onCreated: event(), onRemoved: event(),
    },
    scripting: { executeScript: async ({ target }) => [{ result: { text: `Page ${target.tabId}` } }] },
  };
  vi.stubGlobal("chrome", browser);
  vi.stubGlobal("navigator", { userAgent: "Gecko Firefox/150.0" });
  vi.resetModules();
  await import("./background.js");
  step = (action) => new Promise((done) => {
    answers.set(action.action, ({ ok, error }) => done(error ?? ok));
    fromApp.tell({ id: action.action, action });
  });
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

const later = (ms) => vi.advanceTimersByTimeAsync(ms);
const open = () => step({ action: "open", url: "https://new.example/" });

it("asks in a window of its own while the user is in the app, and goes on after a yes", async () => {
  // Firefox would open the popup, but behind the app.
  await start({ openPopup: async () => {} });
  const opened = open();
  await later(1000);
  expect(browser.badge).toBe("!");
  expect(browser.windows.create).toHaveBeenCalledWith(expect.objectContaining({ url: "popup.html?asks", type: "popup", focused: true }));
  browser.allow("new.example");
  await later(1000);
  expect(await opened).toEqual({ tab: 3, text: "Page 3" });
  expect(browser.windows.remove).toHaveBeenCalledWith(77);
  expect(browser.badge).toBe("");
});

it("asks in a window too where the popup needs a click or does not exist", async () => {
  for (const openPopup of [async () => { throw new Error("needs a click"); }, null]) {
    await start({ focused: true, openPopup });
    void open();
    await later(1000);
    expect(browser.windows.create).toHaveBeenCalledTimes(1);
  }
});

it("asks in the popup alone while the user is in the browser", async () => {
  await start({ focused: true, openPopup: async () => {} });
  const opened = open();
  await later(1000);
  expect(browser.windows.create).not.toHaveBeenCalled();
  browser.allow("new.example");
  await later(1000);
  expect(await opened).toMatchObject({ tab: 3 });
});

it("takes a closed question for a no at once, and names the browser that it is in", async () => {
  await start();
  const opened = open();
  await later(1000);
  browser.windows.onRemoved.tell(77);
  await later(1000);
  expect(await opened).toBe("The user does not allow new.example in Firefox. Do without it, and do not ask again.");
});

it("tells the agent to stop when nobody answers", async () => {
  await start();
  const opened = open();
  await later(121_000);
  expect(await opened).toMatch(/^The user has not allowed new\.example yet\. Do not try again now\..*icon in Firefox/);
  expect(browser.windows.remove).toHaveBeenCalledWith(77);
});

it("reads the page the user is looking at when the agent names none", async () => {
  await start({ allowed: ["*"] });
  // Even after a chat has used another one.
  expect(await step({ action: "read", tab: 1 })).toMatchObject({ tab: 1 });
  expect(await step({ action: "read" })).toEqual({ tab: 2, text: "Page 2" });
  expect(await step({ action: "tabs" })).toEqual({
    browser: "Firefox",
    tabs: [
      { tab: 1, title: "docs.example", url: "https://docs.example/" },
      { tab: 2, title: "shop.example", url: "https://shop.example/", in_front: true, used_last: true },
    ],
    tabs_of_sites_that_are_not_allowed: 0,
  });
});

it("takes the page used last when a small window of our own is in front", async () => {
  await start({
    allowed: ["*"], last: 5,
    others: [{ id: 4, windowId: 2, active: true, status: "complete", site: "old.example", lastAccessed: 3 }],
  });
  expect(await step({ action: "read" })).toMatchObject({ tab: 2 });
});

it("says what the user has to do when the page in front is not allowed", async () => {
  await start({ allowed: ["docs.example"] });
  const answer = await step({ action: "tabs" });
  expect(answer).toMatchObject({ tabs: [{ tab: 1 }], tabs_of_sites_that_are_not_allowed: 1 });
  expect(answer.tab_in_front).toMatch(/click the Little Monkey icon/);
  expect(await step({ action: "read" })).toMatch(/^The tab in front shows a page that you may not see yet\..*in Firefox/);
});
