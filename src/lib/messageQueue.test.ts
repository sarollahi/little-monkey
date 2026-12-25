// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const loop = vi.hoisted(() => ({ run: vi.fn(), stop: vi.fn(), prepare: vi.fn() }));
vi.mock("./agentLoop", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./agentLoop")>()),
  runAgentTurn: loop.run,
  stopTurn: loop.stop,
}));
vi.mock("./turnInstructions", () => ({ prepareTurnInstructions: loop.prepare }));

import { formatPlanNotice } from "./agentLoop";
import { answered, sendFirst, sendNextQueued, sendQueuedNow } from "./messageQueue";
import { announceTurnEnd, type TurnEnd } from "./turnEnd";
import { roundLimitMessage } from "./turnLimits";
import { useMessageQueueStore } from "../store/messageQueueStore";
import { useSessionStore } from "../store/sessionStore";

const store = () => useSessionStore.getState();
const queue = () => useMessageQueueStore.getState();
let id = "";

const waiting = (sessionId = id) => (queue().queues[sessionId] ?? []).map((message) => message.text);
const sent = () => loop.run.mock.calls.map((call) => call[1]);
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

function add(text: string, sessionId = id) {
  queue().add(sessionId, { text, attachments: [], ultracode: false, draft: { input: text, attachments: [], pastedPlacements: [] } });
}

/** Ends the running turn the way `runAgentTurn` does. */
async function end(how: TurnEnd, answer = "Done.", sessionId = id) {
  store().addMessage(sessionId, { role: "assistant", content: answer });
  store().markTurnRunning(sessionId, false);
  announceTurnEnd(sessionId, how);
  await settle();
}

beforeEach(() => {
  loop.run.mockReset().mockImplementation(async (sessionId: string, text: string) => {
    store().addMessage(sessionId, { role: "user", content: text });
    store().markTurnRunning(sessionId, true);
  });
  loop.stop.mockReset();
  loop.prepare.mockReset().mockResolvedValue({ invocations: [], availableSkills: [] });
  store().newSession();
  id = store().activeSessionId;
  useMessageQueueStore.setState({ queues: {}, dispatching: {}, failures: {} });
  store().addMessage(id, { role: "user", content: "first" });
  store().markTurnRunning(id, true);
});

describe("queued messages", () => {
  it("are sent one per answered turn, in order", async () => {
    add("second");
    add("third");
    expect(sent()).toEqual([]);
    await end("done");
    expect(sent()).toEqual(["second"]);
    expect(waiting()).toEqual(["third"]);
    await end("done");
    expect(sent()).toEqual(["second", "third"]);
    expect(waiting()).toEqual([]);
  });

  it.each<[string, TurnEnd, string]>([
    ["was stopped", "cancelled", "Half an ans"],
    ["threw", "error", "x"],
    ["ended in a model error", "done", "Let me look.\n\n[Error: connection refused]"],
    ["failed in the background runner", "done", "[Background run error: out of memory\nat line 2]"],
    ["ran out of rounds", "done", roundLimitMessage(100)],
  ])("wait when the turn %s", async (_what, how, answer) => {
    add("second");
    await end(how, answer);
    expect(sent()).toEqual([]);
    expect(waiting()).toEqual(["second"]);
  });

  it("wait for a plan to be approved", async () => {
    add("second");
    store().addMessage(id, { role: "assistant", content: "Here is a plan." });
    store().addMessage(id, { role: "system", content: formatPlanNotice({ id: "p1", title: "P", plan: "1.", status: "proposed" }) });
    store().markTurnRunning(id, false);
    announceTurnEnd(id, "done");
    await settle();
    expect(sent()).toEqual([]);
  });

  it("keep going in a chat the user has left", async () => {
    add("second");
    const left = id;
    store().newSession();
    await end("done", "Done.", left);
    expect(loop.run.mock.calls[0].slice(0, 2)).toEqual([left, "second"]);
  });

  it("can be sent at once, which stops the running turn", async () => {
    add("second");
    add("urgent");
    sendQueuedNow(id, queue().queues[id][1].id);
    expect(loop.stop).toHaveBeenCalledWith(id);
    expect(sent()).toEqual([]);
    await end("cancelled");
    expect(sent()).toEqual(["urgent"]);
    expect(waiting()).toEqual(["second"]);
  });

  it("go back in the queue when nothing could be sent", async () => {
    loop.prepare.mockRejectedValueOnce(new Error("plugin not verified"));
    add("second");
    add("third");
    await end("done");
    expect(sent()).toEqual([]);
    expect(waiting()).toEqual(["second", "third"]);
    expect(queue().failures[id].reason).toEqual(new Error("plugin not verified"));
    expect(queue().dispatching).toEqual({});
  });

  it("are not sent twice when their turn fails after it started", async () => {
    loop.run.mockImplementationOnce(async (sessionId: string, text: string) => {
      store().addMessage(sessionId, { role: "user", content: text });
      announceTurnEnd(sessionId, "error");
      throw new Error("runner gone");
    });
    add("second");
    await end("done");
    expect(waiting()).toEqual([]);
    expect(queue().failures[id].reason).toEqual(new Error("runner gone"));
  });

  it("ignore a late rejection of a turn that was replaced", async () => {
    let reject = (_reason: Error) => {};
    loop.run.mockImplementationOnce((sessionId: string, text: string) => {
      store().addMessage(sessionId, { role: "user", content: text });
      store().markTurnRunning(sessionId, true);
      return new Promise<void>((_resolve, fail) => { reject = fail; });
    });
    add("second");
    await end("done");
    add("third");
    sendQueuedNow(id, queue().queues[id][0].id);
    await end("cancelled");
    reject(new Error("aborted"));
    await settle();
    expect(sent()).toEqual(["second", "third"]);
    expect(queue().failures).toEqual({});
    expect(queue().dispatching[id]).toBeDefined();
  });

  it("are not sent when taken back while being prepared", async () => {
    let ready = (_value: unknown) => {};
    loop.prepare.mockReturnValueOnce(new Promise((resolve) => { ready = resolve; }));
    add("second");
    await end("done");
    queue().remove(id, queue().queues[id][0].id);
    ready({ invocations: [], availableSkills: [] });
    await settle();
    expect(sent()).toEqual([]);
    expect(queue().dispatching).toEqual({});
  });

  it("are dropped with their chat", async () => {
    store().markTurnRunning(id, false);
    add("second", "gone");
    await sendNextQueued("gone");
    expect(sent()).toEqual([]);
    expect(waiting("gone")).toEqual([]);
  });

  it("may leave it to the agent whether files have to change", async () => {
    store().markTurnRunning(id, false);
    sendFirst(id, "Fix src/a.ts or say why not", true);
    await settle();
    expect(loop.run.mock.calls[0][1]).toBe("Fix src/a.ts or say why not");
    expect(loop.run.mock.calls[0][10]).toBe(true);
  });

  it("do not take an ordinary answer in brackets for a failure", () => {
    store().addMessage(id, { role: "assistant", content: "The log says [Error: timeout] twice." });
    expect(answered(id)).toBe(true);
  });
});
