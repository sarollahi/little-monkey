// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const app = vi.hoisted(() => {
  const windows: { label: string; isFocused: () => Promise<boolean>; listen: (...args: unknown[]) => Promise<() => void> }[] = [];
  return { tauri: false, invoke: vi.fn(), focused: new Set<string>(), label: "main", windows, open: (_: string) => undefined as void };
});
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  isTauri: () => app.tauri,
  invoke: app.invoke,
}));
vi.mock("@tauri-apps/api/window", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/window")>()),
  getAllWindows: async () => app.windows,
  getCurrentWindow: () => app.windows.find(({ label }) => label === app.label),
}));

import { formatPlanNotice } from "./agentLoop";
import { announceTurnEnd, noteTurnWaiting, type TurnEnd } from "./turnEnd";
import { roundLimitMessage } from "./turnLimits";
import { SETTLE_MS, startTurnNotifications } from "./turnNotifications";
import { useMessageQueueStore } from "../store/messageQueueStore";
import { usePermissionStore, type PermissionRequest } from "../store/permissionStore";
import { useSessionStore } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";

const store = () => useSessionStore.getState();
const settle = () => vi.advanceTimersByTimeAsync(SETTLE_MS + 1);
const shown = () => app.invoke.mock.calls
  .filter(([command]) => command === "turn_notification_show")
  .map(([, { notification }]) => notification as { sessionId: string | null; title: string; body: string });

let id = "";
let stop = () => undefined as void;

function start(label = "main") {
  app.label = label;
  stop = startTurnNotifications();
}

async function end(how: TurnEnd = "done", answer = "All done.") {
  store().addMessage(id, { role: "assistant", content: answer });
  store().markTurnRunning(id, false);
  announceTurnEnd(id, how);
  await settle();
}

function ask(request: Partial<PermissionRequest> = {}) {
  const full = { id: "r1", tool: "run_shell", detail: "rm -rf build", ...request };
  usePermissionStore.setState((state) => ({ queue: [...state.queue, full], pending: state.pending ?? full }));
}

beforeEach(() => {
  vi.useFakeTimers();
  app.invoke.mockReset().mockResolvedValue(undefined);
  app.focused.clear();
  app.windows = ["main", "session-1"].map((label) => ({
    label,
    isFocused: async () => app.focused.has(label),
    listen: async (_event: unknown, handler: unknown) => {
      if (label === app.label) app.open = (payload) => (handler as (event: { payload: string }) => void)({ payload });
      return () => { app.open = () => undefined; };
    },
  }));
  app.tauri = true;
  useSettingsStore.setState({ turnNotifications: true });
  usePermissionStore.setState({ queue: [], pending: null });
  useMessageQueueStore.setState({ queues: {}, dispatching: {}, failures: {} });
  store().newSession();
  id = store().activeSessionId;
  store().addMessage(id, { role: "user", content: "Fix the login page" });
  store().renameSession(id, "Login page");
  store().markTurnRunning(id, true);
});

afterEach(() => {
  stop();
  app.tauri = false;
  vi.useRealTimers();
});

describe("a finished turn", () => {
  it("is reported when the app is out of sight, without a word from the chat", async () => {
    start();
    await end("done", "The password is hunter2.");
    expect(shown()).toEqual([{ sessionId: id, title: "Login page", body: "Finished." }]);
  });

  it("is not reported to somebody who is looking at the chat", async () => {
    start();
    app.focused.add("main");
    await end();
    expect(shown()).toEqual([]);
  });

  it("is reported when another chat is on screen", async () => {
    start();
    app.focused.add("main");
    store().newSession();
    await end();
    expect(shown()).toHaveLength(1);
  });

  it("says what the chat needs", async () => {
    start();
    const cases: [TurnEnd, string, string][] = [
      ["error", "Half an answer", "Stopped with an error."],
      ["done", "[Background run error: no model]", "Stopped with an error."],
      ["done", "Which one?\n\n```question\nWhich?\n- A: one\n- B: two\n```", "Asks you a question."],
      ["done", roundLimitMessage(100), "Reached its limit. You can let it continue."],
    ];
    for (const [how, answer, body] of cases) {
      app.invoke.mockClear();
      await end(how, answer);
      expect(shown().map((notification) => notification.body)).toEqual([body]);
    }
  });

  it("asks for a plan to be approved", async () => {
    start();
    store().addMessage(id, { role: "system", content: formatPlanNotice({ id: "p", title: "Plan", plan: "1. Read the code", status: "proposed" }) });
    store().markTurnRunning(id, false);
    announceTurnEnd(id, "done");
    await settle();
    expect(shown().map(({ body }) => body)).toEqual(["Has a plan for you to approve."]);
  });

  it("is not reported after Stop, or with notifications turned off", async () => {
    start();
    await end("cancelled");
    useSettingsStore.setState({ turnNotifications: false });
    await end();
    expect(shown()).toEqual([]);
  });

  it("is not reported while the next queued message is on its way", async () => {
    start();
    store().markTurnRunning(id, false);
    announceTurnEnd(id, "done");
    // First its instructions are prepared, then it runs.
    useMessageQueueStore.getState().setDispatching(id, "next");
    await settle();
    useMessageQueueStore.getState().setDispatching(id, null);
    announceTurnEnd(id, "done");
    store().markTurnRunning(id, true);
    await settle();
    expect(shown()).toEqual([]);
  });
});

describe("a permission request", () => {
  it("names the chat it holds up", async () => {
    start();
    store().markTurnSession("turn-1", id);
    ask({ turn_id: "turn-1" });
    await settle();
    expect(shown()).toEqual([{ sessionId: id, title: "Login page", body: "Waits for your permission." }]);
  });

  it("is reported without a chat too, but only once per request", async () => {
    start();
    ask();
    await settle();
    ask({ id: "r2" });
    await settle();
    expect(shown().map(({ sessionId, title }) => [sessionId, title])).toEqual([[null, "Little Monkey"], [null, "Little Monkey"]]);
  });

  it("is left to the main window", async () => {
    start("session-1");
    ask();
    await settle();
    expect(shown()).toEqual([]);
  });

  it("is not reported when any window has the focus, or when it was answered at once", async () => {
    start();
    app.focused.add("session-1");
    ask();
    await settle();
    app.focused.clear();
    ask({ id: "r2" });
    usePermissionStore.setState({ queue: [], pending: null });
    await settle();
    expect(shown()).toEqual([]);
  });
});

describe("a background turn", () => {
  it("is reported once each time it starts to wait for an approval", async () => {
    start();
    noteTurnWaiting(id, true);
    noteTurnWaiting(id, true);
    await settle();
    expect(shown().map(({ body }) => body)).toEqual(["Waits for your permission."]);
    noteTurnWaiting(id, false);
    noteTurnWaiting(id, true);
    await settle();
    expect(shown()).toHaveLength(2);
  });
});

describe("a click on the notification", () => {
  it("opens the chat, if it still exists", async () => {
    start();
    store().newSession();
    const other = store().activeSessionId;
    app.open("deleted");
    expect(store().activeSessionId).toBe(other);
    app.open(id);
    expect(store().activeSessionId).toBe(id);
  });
});
