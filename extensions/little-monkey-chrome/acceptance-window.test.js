// @vitest-environment jsdom
/**
 * `scripts/browser-acceptance.mjs` runs the extension in real browsers, and has a
 * stand-in for the app's window, `Panels` in appWindow.mjs. Here the app's own code
 * does the same steps, so that the suite never agrees with a window that is not
 * there any more.
 */
import { readFileSync } from "node:fs";

import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => ({ hear: null, views: {}, bound: [], refuse: null }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (name, handler) => {
    if (name === "chrome://panel") tauri.hear = handler;
    return Promise.resolve(() => {});
  },
  emit: () => Promise.resolve(),
}));
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...await original(),
  invoke: (command, args) => {
    if (command === "chrome_panels_show") tauri.views = args.views;
    if (command === "chrome_bind_chat" && tauri.refuse) return Promise.reject(tauri.refuse);
    if (command === "chrome_bind_chat") tauri.bound.push(args.scope);
    if (command === "chrome_unbind_chat") tauri.bound.push("end");
    return Promise.resolve(null);
  },
}));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ label: "main" }) }));
vi.mock("../../src/lib/messageQueue", () => ({ sendNextQueued: () => Promise.resolve() }));

import { useBrowserPanels } from "../../src/lib/browserPanel";
import { useMessageQueueStore } from "../../src/store/messageQueueStore";
import { useModelStore } from "../../src/store/modelStore";
import { useSessionStore } from "../../src/store/sessionStore";
import { MODELS, Panels, hasOwnModels } from "../../scripts/lib/browserAcceptance/appWindow.mjs";

const SCOPE = { id: "6f1c1a5e-3d0e-4a53-9f0c-0f5f3a1b2c3d", tab: 7 };

/** Whether the app keeps a model for each chat, as the suite finds it out. */
const OWN = hasOwnModels(readFileSync("src/lib/chatModels.ts", "utf8"));

/** The stand-in, with the same answers to `bind`. */
let standIn;
const bound = [];

beforeEach(async () => {
  vi.useFakeTimers();
  Object.assign(tauri, { views: {}, bound: [], refuse: null });
  bound.length = 0;
  useMessageQueueStore.setState({ queues: {}, dispatching: {}, failures: {} });
  useModelStore.setState({
    installed: [],
    ollamaModels: [{ name: "first", is_cloud: false }, { name: "second", is_cloud: false }],
    activeProvider: "ollama", activeOllamaModel: "first",
    providers: [{ id: "openai", label: "OpenAI", base_url: "", has_key: true, is_custom: false }],
    providerModels: { openai: [{ id: "third" }] },
    selectedProviderModels: { openai: ["third"] },
    activeProviderId: null, activeProviderModel: null, effortByTarget: {},
  });
  useSessionStore.getState().newSession();
  renderHook(() => useBrowserPanels(() => {}));
  await act(async () => {});
  standIn = new Panels({
    models: MODELS,
    ownModels: OWN,
    bind: (_, scope) => {
      if (tauri.refuse) throw new Error(tauri.refuse);
      bound.push(scope);
    },
    unbind: () => bound.push("end"),
    send: () => {},
  });
});
afterEach(async () => {
  // The app's list of panels outlives a test.
  for (const panel of ["p", "q"]) tauri.hear({ payload: { panel, op: "close" } });
  await vi.advanceTimersByTimeAsync(300);
  cleanup();
  vi.useRealTimers();
});

const chats = () => ({ real: tauri.views.p?.chat ?? null, other: standIn.views().p?.chat ?? null });

/** Both take the step, each with its own id of the chat, and show the same then. */
async function both(step) {
  const { real, other } = chats();
  await act(async () => {
    tauri.hear({ payload: { panel: "p", chat: step.op === "open" ? null : real, ...step } });
    await vi.advanceTimersByTimeAsync(300);
  });
  standIn.carryOut({ panel: "p", chat: step.op === "open" ? null : other, ...step });
  same();
}

/** The ids are their own, and the app may call a new chat what it wants. */
function same() {
  const plain = (views) => Object.fromEntries(Object.entries(views).map(([panel, { chat, title, ...view }]) =>
    [panel, { ...view, chat: typeof chat, title: typeof title }]));
  expect(plain(standIn.views())).toEqual(plain(tauri.views));
}

it("offers the same models, and takes a choice in the same way", async () => {
  await both({ op: "open" });
  expect(tauri.views.p.choice.models).toHaveLength(3);
  // Without that, the suite would leave scenarios out that it can try.
  expect("own" in tauri.views.p.choice).toBe(OWN);
  await both({ op: "model", choice: "ollama:second" });
  await both({ op: "model", choice: "provider:openai:third" });
  await both({ op: "effort", choice: "high" });
  expect(tauri.views.p.choice).toMatchObject({ model: "provider:openai:third", effort: "high" });
  await both({ op: "effort", choice: "endless" });
  await both({ op: "model", choice: "ollama:first" });
  expect(tauri.views.p.choice).toMatchObject({ model: "ollama:first", efforts: [] });
  await both({ op: "model", choice: "ollama:gone" });
  expect(tauri.views.p.failed).toBeTruthy();
});

it.skipIf(OWN)("has one choice for the chats of all panels", async () => {
  await both({ op: "open" });
  await both({ op: "send", text: "apple" });
  await both({ op: "open", panel: "q" });
  await both({ op: "model", panel: "q", chat: null, choice: "ollama:second" });
  expect(tauri.views.p.choice.model).toBe("ollama:second");
  expect(tauri.views.q.choice.model).toBe("ollama:second");
});

it.runIf(OWN)("keeps a choice for each chat, also before the chat has begun", async () => {
  await both({ op: "open" });
  await both({ op: "open", panel: "q" });
  await both({ op: "model", choice: "ollama:second" });
  await both({ op: "send", text: "apple" });
  expect(tauri.views.p.choice).toMatchObject({ model: "ollama:second", own: true });
  expect(tauri.views.q.choice).toMatchObject({ model: "ollama:first", own: false });
  await both({ op: "model", panel: "q", chat: null, choice: "provider:openai:third" });
  await both({ op: "effort", panel: "q", chat: null, choice: "high" });
  expect(tauri.views.p.choice).toMatchObject({ model: "ollama:second", effort: null });
  // Why a choice did not work is told where it was made.
  await both({ op: "model", choice: "ollama:gone" });
  expect(tauri.views.p.failed).toBeTruthy();
  expect(tauri.views.q.failed).toBe(null);
  await both({ op: "close", panel: "q" });
  await both({ op: "open", panel: "q" });
  expect(tauri.views.q.choice.own).toBe(false);
});

it.runIf(OWN)("follows the app until a chat has its own choice, and again once that is taken back", async () => {
  await both({ op: "send", text: "apple" });
  const app = async (key, name) => {
    await act(async () => {
      useModelStore.setState({ activeOllamaModel: name });
      await vi.advanceTimersByTimeAsync(300);
    });
    standIn.chooseInApp(key);
    same();
  };
  await app("ollama:second", "second");
  expect(tauri.views.p.choice).toMatchObject({ model: "ollama:second", own: false });
  await both({ op: "model", choice: "ollama:second" });
  await app("ollama:first", "first");
  expect(tauri.views.p.choice).toMatchObject({ model: "ollama:second", own: true, app: { name: "first", where: "local" } });
  await both({ op: "model", choice: null });
  expect(tauri.views.p.choice).toMatchObject({ model: "ollama:first", own: false });
});

it("begins a chat with a message, and connects it to the tab first", async () => {
  await both({ op: "open" });
  await both({ op: "send", text: " apple ", scope: SCOPE });
  expect(tauri.views.p.messages).toEqual([{ role: "user", text: "apple" }]);
  expect(tauri.bound).toEqual([SCOPE]);
  await both({ op: "detach" });
  await both({ op: "close" });
  expect(tauri.views).toEqual({});
  expect(bound).toEqual(tauri.bound);
});

it("keeps the chat of a panel that has not heard of it yet", async () => {
  await both({ op: "open" });
  await both({ op: "send", text: "apple", chat: null });
  await both({ op: "open", chat: null });
  await both({ op: "model", chat: null, choice: "ollama:second" });
  expect(tauri.views.p).toMatchObject({ messages: [{ role: "user", text: "apple" }], choice: { model: "ollama:second" } });
  await both({ op: "close" });
  await both({ op: "open", chat: null });
  expect(tauri.views.p.chat).toBe(null);
});

it("keeps a message that it could not connect, and says why", async () => {
  tauri.refuse = "Browser session disconnected";
  await both({ op: "send", text: "apple", scope: SCOPE });
  expect(tauri.views.p).toMatchObject({ failed: tauri.refuse, messages: [{ role: "user", text: "apple" }] });
});

it("shows an answer in the same way", async () => {
  await both({ op: "send", text: "apple" });
  const { real, other } = chats();
  await act(async () => {
    const { addMessage } = useSessionStore.getState();
    useMessageQueueStore.setState({ queues: {} });
    addMessage(real, { role: "user", content: "apple" });
    addMessage(real, { role: "assistant", content: "Done with apple" });
    await vi.advanceTimersByTimeAsync(300);
  });
  standIn.chats.get(other).messages.push({ role: "assistant", text: "Done with apple" });
  same();
});

it("tells a panel that its chat is not there any more", async () => {
  await both({ op: "open", chat: "gone" });
  expect(tauri.views.p).toMatchObject({ chat: "gone", gone: true });
});
