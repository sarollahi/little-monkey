// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";

const model = vi.hoisted(() => ({ attemptStream: vi.fn() }));
vi.mock("./turnEngine", async (original) => ({ ...(await original<object>()), attemptStream: model.attemptStream }));

import { useMessageQueueStore } from "../store/messageQueueStore";
import { useSessionStore } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { readSuggestion, useNextPrompt } from "./nextPrompt";
import { announceTurnEnd, noteTurnTarget, type TurnEnd } from "./turnEnd";
import type { ResolvedTarget } from "./turnEngine";

const target: ResolvedTarget = { kind: "ollama", baseUrl: "http://localhost", model: "m" };
function endTurn(end: TurnEnd): void {
  noteTurnTarget(id, target);
  announceTurnEnd(id, end);
}

let id = "";
const reply = (content: string) => ({ content, toolCalls: [], streamError: null, usage: null });
const settle = () => act(async () => { await new Promise((done) => setTimeout(done, 20)); });

beforeEach(() => {
  cleanup();
  model.attemptStream.mockReset().mockResolvedValue(reply('"Run the tests"'));
  useSettingsStore.getState().setSuggestNextPrompt(true);
  useMessageQueueStore.setState({ queues: {}, dispatching: {}, failures: {} });
  useSessionStore.getState().newSession();
  id = useSessionStore.getState().activeSessionId;
  useSessionStore.getState().replaceMessages(id, [
    { role: "user", content: "Fix the bug" },
    { role: "assistant", content: "Fixed it in a.ts." },
  ]);
});

describe("a suggested next message", () => {
  it("appears after an answer and goes when the chat moves on", async () => {
    const { result } = renderHook(() => useNextPrompt(id));
    act(() => endTurn("done"));
    await waitFor(() => expect(result.current).toBe("Run the tests"));
    act(() => useSessionStore.getState().addMessage(id, { role: "user", content: "no" }));
    expect(result.current).toBeNull();
  });

  it("asks the model that answered, and nobody else", async () => {
    endTurn("done");
    await waitFor(() => expect(model.attemptStream).toHaveBeenCalledTimes(1));
    expect(model.attemptStream.mock.calls[0][0]).toBe(target);
    expect(model.attemptStream.mock.calls[0][11]).toEqual({ unattended: true });
    await settle();
    // The note belongs to that turn alone.
    announceTurnEnd(id, "done");
    await settle();
    expect(model.attemptStream).toHaveBeenCalledTimes(1);
  });

  it("costs nothing unless it is turned on", async () => {
    useSettingsStore.getState().setSuggestNextPrompt(false);
    endTurn("done");
    await settle();
    expect(model.attemptStream).not.toHaveBeenCalled();
  });

  it("is not asked for after a stop, a failure, or with messages queued", async () => {
    endTurn("cancelled");
    endTurn("error");
    useMessageQueueStore.setState({ dispatching: { [id]: "x" }, queues: { [id]: [{ id: "x" } as never] } });
    endTurn("done");
    await settle();
    expect(model.attemptStream).not.toHaveBeenCalled();
  });

  it("gives way to the next turn", async () => {
    let signal: AbortSignal | undefined;
    model.attemptStream.mockImplementation((_target, _messages, _tools, given: AbortSignal) => {
      signal = given;
      return new Promise(() => undefined);
    });
    endTurn("done");
    await waitFor(() => expect(signal).toBeDefined());
    act(() => useSessionStore.getState().markTurnRunning(id, true));
    expect(signal?.aborted).toBe(true);
    useSessionStore.getState().markTurnRunning(id, false);
  });
});

describe("readSuggestion", () => {
  it.each([
    ["Commit this", "Commit this"], ["“Commit this”\n", "Commit this"],
    ["NONE", null], ["", null], ["one\ntwo", null], ["x".repeat(200), null], ["/clear", null],
  ])("%j", (text, expected) => expect(readSuggestion(text)).toBe(expected));
});
