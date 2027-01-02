/** Whole turns of several chats, each on the model of its own chat: first as the
 * installed app runs them, then in the in-process loop of a development build. */
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  installed: true, invoke: vi.fn(), submit: vi.fn(), watch: vi.fn(), attemptStream: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mocks.invoke(...args),
  isTauri: () => mocks.installed,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("@tauri-apps/api/window", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/window")>()),
  getCurrentWindow: () => ({ label: "main" }),
}));
vi.mock("./daemonDesktopTurn", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./daemonDesktopTurn")>()),
  submitDaemonDesktopTurn: mocks.submit,
  watchDaemonDesktopTurn: mocks.watch,
}));
vi.mock("./turnEngine", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./turnEngine")>()),
  attemptStream: (...args: unknown[]) => mocks.attemptStream(...args),
}));
vi.mock("./durableRun", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./durableRun")>()),
  beginDurableRun: async () => null,
}));

import { compactSessionNow, runAgentTurn } from "./agentLoop";
import { chooseModel, ownModelOf, type ModelChoice } from "./sessionModel";
import { onTurnEnd } from "./turnEnd";
import type { ResolvedTarget } from "./turnEngine";
import { useModelStore } from "../store/modelStore";
import { usePermissionStore } from "../store/permissionStore";
import { useRoutingPolicyStore } from "../store/routingPolicyStore";
import { useSessionStore, type ChatSession } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { useWorkspaceStore } from "../store/workspaceStore";

const chat = (id: string): ChatSession => ({
  id, title: id, messages: [], createdAt: 0, updatedAt: 0, pinned: false, unread: false, archived: false, groupId: null, modelTarget: null,
  comparisonBranch: null, workspacePath: null, personaId: null, attachedStackIds: [], docChatMode: false, subagentRuns: {},
});
const provider = (id: string) => ({ id, label: id, base_url: `https://${id}.example`, is_custom: false, has_key: true, is_extension: false });
const on = (providerId: string, model: string): ModelChoice => ({ kind: "provider", providerId, model });
const local = (id: string) => ({ id, name: id, path: `/models/${id}.gguf`, kind: "chat", installed: true, size_gb: 1, tool_calling: true, is_external: false }) as never;

const selection = () => {
  const { activeProvider, active, activeOllamaModel, activeProviderId, activeProviderModel } = useModelStore.getState();
  return { activeProvider, active, activeOllamaModel, activeProviderId, activeProviderModel };
};
const notices = (id: string) => useSessionStore.getState().sessions.find((session) => session.id === id)!.messages
  .filter(({ role }) => role === "system").map(({ content }) => String(content));

/** What `llama_serve` does in a test, and the models that are held. */
let serve: (path: string) => unknown;
let held: string[][];

beforeEach(() => {
  mocks.installed = true;
  held = [];
  serve = () => { throw new Error("not expected"); };
  mocks.invoke.mockReset().mockImplementation(async (command: string, args: Record<string, unknown> = {}) => {
    if (command === "daemon_desktop_status") return { installed: true, serviceRunning: true, heartbeatFresh: true, killSwitch: false, queued: 0, active: 0 };
    if (command === "process_admit") return { processId: "p-1" };
    if (command === "privacy_firewall_preview") return { verdict: "allow", findings: [], redactedPreview: args.content };
    if (command === "checkpoint_begin") return "checkpoint-1";
    if (command === "checkpoint_end" || command === "llama_serving") return null;
    if (command === "llama_serve") return serve(args.modelPath as string);
    if (command === "local_models_hold") { held.push(args.paths as string[]); return null; }
    if (command === "rules_list" || command === "workspace_list_roots") return [];
    return undefined;
  });
  let jobs = 0;
  mocks.submit.mockReset().mockImplementation(async () => { jobs += 1; return { job_id: `job-${jobs}`, run_id: `run-${jobs}`, state: "queued" }; });
  mocks.watch.mockReset().mockResolvedValue({ output: "Done.", status: "done", terminal: true, terminalStatus: "succeeded", error: null, summary: null, lastSequence: 1 });
  mocks.attemptStream.mockReset().mockResolvedValue({ content: "Done.", toolCalls: [], streamError: null, contentStarted: true });
  useModelStore.setState({
    installed: [local("qwen"), local("phi")], active: null, llamaStatus: "stopped", servedLocal: {}, mlxChat: null, effortByTarget: {},
    ollamaModels: [{ name: "llama3", size_bytes: 1, is_cloud: false, tool_calling: true, vision: false, modified_at: "" }], ollamaReachable: true, activeOllamaModel: null,
    providers: [provider("one"), provider("two"), provider("eyes")],
    providerModels: { one: [{ id: "gpt" }], two: [{ id: "llama" }], eyes: [{ id: "gpt-4o" }] }, lastModelForProvider: {},
    activeProvider: "provider", activeProviderId: "one", activeProviderModel: "gpt", loadOllamaContextLimit: async () => undefined,
  } as never);
  useSessionStore.setState({ sessions: [chat("a"), chat("b")], activeSessionId: "a", messages: [], runningTurns: {} });
  useRoutingPolicyStore.setState({ policies: [], lastDecision: null });
  useWorkspaceStore.setState({ roots: [] });
  usePermissionStore.setState({ mode: "auto" });
  useSettingsStore.setState({ webToolsEnabled: false, memoryEnabled: false, autoFailoverEnabled: true, autoVisionSwitchEnabled: true, contextTrimEnabled: false });
});

type Recipe = { desktop_turn: { session_id: string; target: Record<string, unknown>; effort?: string } };
const submitted = () => Object.fromEntries(mocks.submit.mock.calls.map(([, recipe]) => [(recipe as Recipe).desktop_turn.session_id, (recipe as Recipe).desktop_turn]));

describe("installed turns", () => {
  it("run at the same time on two models, and the app's stays as it is", async () => {
    const before = selection();
    await chooseModel("a", { kind: "ollama", model: "llama3" });
    await chooseModel("b", on("two", "llama"));
    let release = () => {};
    const both = new Promise<void>((resolve) => { release = resolve; });
    mocks.watch.mockImplementation(async () => {
      if (mocks.watch.mock.calls.length === 2) release();
      await both;
      return { output: "Done.", status: "done", terminal: true, terminalStatus: "succeeded", error: null, summary: null, lastSequence: 1 };
    });
    await Promise.all([runAgentTurn("a", "Explain this"), runAgentTurn("b", "Explain that")]);
    expect(submitted().a.target).toMatchObject({ kind: "ollama", model: "llama3" });
    expect(submitted().b.target).toMatchObject({ kind: "provider", provider_id: "two", model: "llama" });
    expect(selection()).toEqual(before);
  });

  it("keep the model that they started with", async () => {
    await chooseModel("a", on("two", "llama"));
    const ended = vi.fn();
    const stop = onTurnEnd(ended);
    mocks.watch.mockImplementation(async () => {
      await chooseModel("a", on("one", "gpt"));
      return { output: "Done.", status: "done", terminal: true, terminalStatus: "succeeded", error: null, summary: null, lastSequence: 1 };
    });
    await runAgentTurn("a", "Explain this");
    stop();
    expect(submitted().a.target).toMatchObject({ provider_id: "two" });
    // Its title goes to the model that answered.
    expect(ended).toHaveBeenCalledWith("a", "done", expect.objectContaining({ providerId: "two", model: "llama" }));
    await runAgentTurn("a", "And now?");
    expect((mocks.submit.mock.calls[1][1] as Recipe).desktop_turn.target).toMatchObject({ provider_id: "one" });
  });

  it("go on with the local model of the chat, which is held until they end", async () => {
    serve = (path) => ({ port: path.includes("qwen") ? 9001 : 9002, ctx_size: 4096, vision_enabled: false });
    await Promise.all([chooseModel("a", { kind: "local", model: local("qwen") }), chooseModel("b", { kind: "local", model: local("phi") })]);
    await Promise.all([runAgentTurn("a", "Explain this"), runAgentTurn("b", "Explain that")]);
    expect(submitted().a.target).toMatchObject({ kind: "managed_llama", model_path: "/models/qwen.gguf" });
    expect(submitted().b.target).toMatchObject({ kind: "managed_llama", model_path: "/models/phi.gguf" });
    expect(JSON.stringify(submitted().a)).toContain("http://127.0.0.1:9001");
    expect(JSON.stringify(submitted().a)).not.toContain("9002");
    expect(held.some((paths) => paths.length === 2)).toBe(true);
    expect(held[held.length - 1]).toEqual([]);
  });

  it("do not begin when that local model cannot be loaded", async () => {
    useModelStore.setState({ activeProvider: "local", active: local("phi"), llamaStatus: "ready" });
    serve = () => { throw "There is not enough memory for this model next to the ones that are in use."; };
    await chooseModel("a", { kind: "local", model: local("qwen") }).catch(() => {});
    await expect(runAgentTurn("a", "Explain this")).rejects.toThrow(/qwen[\s\S]*not enough memory/);
    expect(mocks.submit).not.toHaveBeenCalled();
    expect(ownModelOf("a")).toMatchObject({ modelId: "qwen" });
    expect(held[held.length - 1]).toEqual([]);
  });

  it("move only their own chat for a picture", async () => {
    const before = selection();
    await runAgentTurn("a", "What is this?", [{ path: "shot.png", isDir: false, kind: "image", dataUrl: "data:image/png;base64,AAAA" }]);
    expect(submitted().a.target).toMatchObject({ provider_id: "eyes", model: "gpt-4o" });
    expect(ownModelOf("a")).toMatchObject({ providerId: "eyes" });
    expect(notices("a").join()).toContain("it can see images");
    await runAgentTurn("b", "Explain that");
    expect(submitted().b.target).toMatchObject({ provider_id: "one" });
    expect(ownModelOf("b")).toBeNull();
    expect(selection()).toEqual(before);
  });

  it("move only their own chat for a dispatch policy, which wins over the choice", async () => {
    const before = selection();
    await chooseModel("a", on("two", "llama"));
    useRoutingPolicyStore.getState().addPolicy({ name: "Here only", enabled: true, sensitivity: "local_only" });
    await runAgentTurn("a", "Explain this");
    expect(submitted().a.target).toMatchObject({ kind: "ollama", model: "llama3" });
    expect(ownModelOf("a")).toMatchObject({ kind: "ollama" });
    expect(ownModelOf("b")).toBeNull();
    expect(selection()).toEqual(before);
  });
});

describe("turns in a development build", () => {
  const targets = () => mocks.attemptStream.mock.calls.map(([target]) => target as ResolvedTarget);

  it("fail over in one chat and leave the other alone", async () => {
    mocks.installed = false;
    const before = selection();
    await chooseModel("b", on("two", "llama"));
    mocks.attemptStream.mockImplementation(async (target: { providerId: string }) => target.providerId === "one"
      ? { content: "", toolCalls: [], streamError: "HTTP 503", contentStarted: false }
      : { content: "Done.", toolCalls: [], streamError: null, contentStarted: true });
    await Promise.all([runAgentTurn("a", "Explain this"), runAgentTurn("b", "Explain that")]);
    expect(targets().filter((target) => target.kind === "provider" && target.providerId === "one")).not.toHaveLength(0);
    const after = ownModelOf("a");
    expect(after).toMatchObject({ kind: "provider", providerId: "two" });
    expect(notices("a").join()).toContain("[Model switch]");
    expect(ownModelOf("b")).toMatchObject({ providerId: "two", model: "llama" });
    expect(notices("b")).toEqual([]);
    expect(selection()).toEqual(before);
  });

  it("summarise a chat with its own model", async () => {
    mocks.installed = false;
    await chooseModel("a", { kind: "ollama", model: "llama3" });
    const messages = Array.from({ length: 12 }, (_, at) => ({ role: at % 2 ? "assistant" as const : "user" as const, content: "word ".repeat(400) }));
    useSessionStore.setState((state) => ({ sessions: state.sessions.map((session) => session.id === "a" ? { ...session, messages } : session) }));
    useSettingsStore.setState({ contextTrimStrategy: "summarize" });
    await compactSessionNow("a");
    expect(targets().length).toBeGreaterThan(0);
    for (const target of targets()) expect(target).toMatchObject({ kind: "ollama", model: "llama3" });
  });
});
