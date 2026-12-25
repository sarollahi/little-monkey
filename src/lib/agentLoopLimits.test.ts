/**
 * The in-process loop's limits: running out of rounds, going in circles, and
 * outgrowing the model's context window mid-turn. Its own file because it mocks
 * `./turnEngine`, for the reason `agentLoopPause.test.ts` gives.
 */
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), attemptStream: vi.fn(), executeToolCall: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mocks.invoke(...args),
  isTauri: () => false,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("./turnEngine", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./turnEngine")>()),
  attemptStream: (...args: unknown[]) => mocks.attemptStream(...args),
  executeToolCall: (...args: unknown[]) => mocks.executeToolCall(...args),
}));
vi.mock("./durableRun", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./durableRun")>()),
  beginDurableRun: async () => null,
}));

import { runAgentTurn } from "./agentLoop";
import { isCompactionMarker } from "./contextTrimmer";
import type { ChatMessage, ToolCall } from "./llamaClient";
import type { AttemptResult } from "./turnEngine";
import { onTurnEnd } from "./turnEnd";
import { REPEAT_MESSAGE, REPEAT_WARNING, roundLimitMessage } from "./turnLimits";
import { useModelStore } from "../store/modelStore";
import { usePermissionStore } from "../store/permissionStore";
import { useSessionStore, type ChatSession } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { useUsageStore } from "../store/usageStore";
import { useWorkspaceStore } from "../store/workspaceStore";

const SESSION_ID = "limits-session";
let calls = 0;

function result(content: string, toolCalls: ToolCall[] = [], streamError: string | null = null): AttemptResult {
  return { content, toolCalls, streamError, contentStarted: content.length > 0 || toolCalls.length > 0, usage: undefined };
}

function read(path: string): AttemptResult {
  calls += 1;
  return result("", [{ id: `call-${calls}`, type: "function", function: { name: "read_file", arguments: JSON.stringify({ path }) } }]);
}

function answer(args: unknown[], content: string): AttemptResult {
  (args[6] as ((chunk: string) => void) | undefined)?.(content);
  return result(content);
}

/** The messages of the `index`-th model request. */
const request = (index: number) => mocks.attemptStream.mock.calls[index][1] as ChatMessage[];
const transcript = () => useSessionStore.getState().sessions[0].messages;
const lastMessage = () => transcript()[transcript().length - 1];

beforeEach(() => {
  calls = 0;
  mocks.invoke.mockReset();
  mocks.invoke.mockImplementation(async (command: string) => (command === "checkpoint_begin" ? "checkpoint-1" : command === "checkpoint_end" ? null : []));
  mocks.attemptStream.mockReset();
  mocks.executeToolCall.mockReset();
  mocks.executeToolCall.mockResolvedValue("file contents");
  useSessionStore.setState({
    sessions: [{
      id: SESSION_ID, title: "Limits", messages: [], createdAt: 0, updatedAt: 0, pinned: false, unread: false,
      archived: false, groupId: null, modelTarget: null, comparisonBranch: null, workspacePath: null,
      personaId: null, attachedStackIds: [], docChatMode: false, subagentRuns: {},
    } satisfies ChatSession],
    activeSessionId: SESSION_ID, messages: [], runningTurns: {},
  });
  useModelStore.setState({ activeProvider: "ollama", activeOllamaModel: "limits-model:latest", ollamaReachable: true });
  useWorkspaceStore.setState({ roots: [] });
  usePermissionStore.setState({ mode: "auto" });
  useSettingsStore.setState({ contextTrimEnabled: false, contextTrimStrategy: "summarize", verifyMaxRounds: 0, maxToolRounds: 100 });
  useUsageStore.setState({ contextLimit: null });
});

afterEach(async () => {
  useUsageStore.setState({ contextLimit: null });
  await new Promise((resolve) => setTimeout(resolve, 425));
});

it("stops at the configured number of rounds", async () => {
  useSettingsStore.setState({ maxToolRounds: 7 });
  mocks.attemptStream.mockImplementation(async () => read(`file-${calls}`));
  await runAgentTurn(SESSION_ID, "Explain this");
  expect(mocks.attemptStream).toHaveBeenCalledTimes(7);
  expect(lastMessage()).toMatchObject({ role: "assistant", content: roundLimitMessage(7) });
});

it("tells listeners which model answered, even if another is selected by then", async () => {
  mocks.attemptStream.mockImplementation(async (...args: unknown[]) => {
    useModelStore.setState({ activeOllamaModel: "picked-meanwhile" });
    return answer(args, "Done.");
  });
  const ended = vi.fn();
  const stop = onTurnEnd(ended);
  await runAgentTurn(SESSION_ID, "Explain this");
  stop();
  expect(ended).toHaveBeenCalledTimes(1);
  expect(ended).toHaveBeenCalledWith(SESSION_ID, "done", expect.objectContaining({ kind: "ollama", model: "limits-model:latest" }));
});

it("tells a model that repeats itself, then stops it", async () => {
  mocks.attemptStream.mockImplementation(async () => read("same"));
  await runAgentTurn(SESSION_ID, "Explain this");
  expect(mocks.attemptStream).toHaveBeenCalledTimes(6);
  expect(lastMessage().content).toBe(REPEAT_MESSAGE);
  // The warning is for the model: in the one request after the third round, and
  // never in the transcript.
  const warned = [0, 1, 2, 3, 4, 5].filter((index) => request(index).some((message) => message.content === REPEAT_WARNING));
  expect(warned).toEqual([3]);
  expect(transcript().some((message) => message.content === REPEAT_WARNING)).toBe(false);
});

it("compacts and asks once more when the endpoint refuses the request for its length", async () => {
  useSettingsStore.setState({ contextTrimEnabled: true });
  mocks.executeToolCall.mockResolvedValue("x".repeat(4_000));
  let refused = false;
  mocks.attemptStream.mockImplementation(async (...args: unknown[]) => {
    if ((args[2] as unknown[]).length === 0) return result("SUMMARY of the work");
    if (refused) return answer(args, "Done.");
    if (calls < 4) return read(`file-${calls}`);
    refused = true;
    return result("", [], "HTTP 400: context_length_exceeded");
  });
  await runAgentTurn(SESSION_ID, "THE TASK");

  expect(lastMessage()).toMatchObject({ role: "assistant", content: "Done." });
  expect(transcript().filter(isCompactionMarker)).toHaveLength(1);
  const retried = request(mocks.attemptStream.mock.calls.length - 1);
  expect(retried.some((message) => message.role === "user" && message.content === "THE TASK")).toBe(true);
  expect(JSON.stringify(retried)).toContain("SUMMARY of the work");
  expect(JSON.stringify(retried)).not.toContain("file-0");
});

it("gives up, in the endpoint's own words, when a shorter request is refused too", async () => {
  useSettingsStore.setState({ contextTrimEnabled: true, contextTrimStrategy: "trim" });
  mocks.attemptStream.mockImplementation(async () =>
    calls < 4 ? read(`file-${calls}`) : result("", [], "HTTP 400: context_length_exceeded"));
  await runAgentTurn(SESSION_ID, "THE TASK");
  expect(mocks.attemptStream).toHaveBeenCalledTimes(6);
  expect(lastMessage().content).toContain("context_length_exceeded");
});

it("says so, without asking the model, when even a compacted request cannot fit", async () => {
  useSettingsStore.setState({ contextTrimEnabled: true, contextTrimStrategy: "trim" });
  useUsageStore.setState({ contextLimit: 300 });
  await expect(runAgentTurn(SESSION_ID, "THE TASK")).rejects.toThrow("exceed this model’s context budget");
  expect(mocks.attemptStream).not.toHaveBeenCalled();
});
