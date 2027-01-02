// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("./approval.js", () => ({ mountApproval: async () => () => {} }));
vi.mock("./workflow.js", () => ({ mountWorkflow: () => () => {} }));
vi.mock("./last-chat.js", () => ({ lastChat: async () => null, rememberChat: async () => {}, forgetChat: async () => {} }));
vi.mock("./tab-session.js", () => ({
  mountBinding: async () => ({ connected: () => false, connectAllowed: async () => {}, scope: async () => null, tabs: () => [], detach: async () => {} }),
}));

const html = readFileSync("extensions/little-monkey-chrome/panel.html", "utf8");
const find = (id) => document.getElementById(id);
const settle = () => new Promise((done) => setTimeout(done));
const listener = { addListener: () => {} };
const CHOICE = {
  models: [{ key: "one", name: "One", where: "cloud", group: "" }, { key: "two", name: "Two", where: "local", group: "" }],
  model: "one", loading: false, efforts: [], effort: null,
};

/** The steps that the panel has passed on. Each waits for the test to answer it. */
let steps;
let fromApp;

beforeEach(async () => {
  steps = [];
  document.documentElement.innerHTML = /<html[^>]*>([\s\S]*)<\/html>/.exec(html)[1];
  const session = {};
  vi.stubGlobal("chrome", {
    i18n: { getMessage: (key) => key, getUILanguage: () => "en" },
    windows: { getCurrent: async () => ({ id: 1 }) },
    storage: { session: { get: async () => session, set: async (what) => void Object.assign(session, what), remove: async () => {} } },
    tabs: { query: async () => [], onActivated: listener, onUpdated: listener },
    permissions: { onAdded: listener, onRemoved: listener },
    runtime: {
      id: "x",
      onMessage: listener,
      connect: () => ({ onMessage: { addListener: (hear) => { fromApp = hear; } }, onDisconnect: listener }),
      sendMessage: (message) => message.type === "status" ? Promise.resolve({ connected: true })
        : new Promise((done, failed) => steps.push({ ...message.step, done, failed })),
    },
  });
  // It asks the app again every few seconds, which would be steps of its own here.
  vi.stubGlobal("setInterval", () => 0);
  vi.resetModules();
  const opened = import("./panel.js");
  await vi.waitFor(() => expect(steps.map(({ op }) => op)).toEqual(["open"]));
  steps[0].done({});
  await opened;
  fromApp({ connected: true, view: { chat: null, failed: null, choice: CHOICE } });
});
afterEach(() => vi.unstubAllGlobals());

async function chooseAndSend() {
  find("model").value = "two";
  find("model").dispatchEvent(new Event("change"));
  find("text").value = "What is this?";
  find("write").requestSubmit();
  await settle();
}

it("holds a message back until the app has taken the model for it", async () => {
  await chooseAndSend();
  expect(steps.slice(1).map(({ op, choice }) => [op, choice])).toEqual([["model", "two"]]);
  steps[1].done({});
  await settle();
  expect(steps.at(-1)).toMatchObject({ op: "send", text: "What is this?", chat: null });
  steps.at(-1).done({});
  await settle();
  expect(find("text").value).toBe("");
});

it("goes on after a step that nobody answered", async () => {
  find("text").value = "What is this?";
  find("write").requestSubmit();
  await settle();
  steps.at(-1).failed(new Error("The message port closed"));
  await settle();
  expect(find("wrong").textContent).toBe("The message port closed");
  expect(find("text").value).toBe("What is this?");
  find("write").requestSubmit();
  await settle();
  expect(steps.slice(1).map(({ op }) => op)).toEqual(["send", "send"]);
});
