/**
 * The invariant this whole architecture exists for, from the surface's side:
 * a Send becomes a durable ingress turn before any agent runs, and the app
 * process never runs one itself while a resident runner exists.
 *
 * The two cases here are the ones that used to be exceptions. A turn the loop
 * classifies as workspace-mutating stayed in this process because only this
 * process could tell whether a file changed; a resumed frozen turn stayed
 * because its image was written here. Both are now durable turns owned by the
 * backend, and the way to prove it is to watch what a Send touches: the bridge,
 * and never `streamChat`.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
  isTauri: () => true,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("@tauri-apps/api/window", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/window")>()),
  getCurrentWindow: () => ({ label: "main" }),
}));

/** Every in-process model round trip. This must stay empty. */
const streamed: unknown[] = [];
vi.mock("./llamaClient", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./llamaClient")>();
  return {
    ...actual,
    streamChat: async function* streamChat(...args: unknown[]) {
      streamed.push(args);
      yield { type: "delta", content: "answered in the webview" };
      yield { type: "done" };
    },
  };
});

const mocks = vi.hoisted(() => ({
  submitDaemonDesktopTurn: vi.fn(),
  watchDaemonDesktopTurn: vi.fn(),
  ingressTurnResume: vi.fn(),
  recoverableDesktopTurns: vi.fn(),
}));

vi.mock("./daemonDesktopTurn", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./daemonDesktopTurn")>()),
  submitDaemonDesktopTurn: mocks.submitDaemonDesktopTurn,
  watchDaemonDesktopTurn: mocks.watchDaemonDesktopTurn,
}));

vi.mock("./ingressClient", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ingressClient")>()),
  ingressTurnResume: mocks.ingressTurnResume,
  recoverableDesktopTurns: mocks.recoverableDesktopTurns,
}));

import { isCheckpointNotice, observeRecoveredDesktopTurn, parseCheckpointNotice, runAgentTurn } from "./agentLoop";
import { recoverDaemonDesktopTurns } from "./daemonTurnRecovery";
import { providerModelTargetKey } from "./modelTargets";
import type { RunApproval } from "./runApproval";
import { onTurnWaiting } from "./turnEnd";
import { useCostControlStore } from "../store/costControlStore";
import { useModelStore } from "../store/modelStore";
import { usePermissionStore } from "../store/permissionStore";
import { useRunApprovalStore } from "../store/runApprovalStore";
import { useSessionStore, type ChatSession } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { useUsageStore } from "../store/usageStore";
import { useWorkspaceStore } from "../store/workspaceStore";

const HEALTHY_DAEMON = {
  installed: true,
  serviceRunning: true,
  heartbeatFresh: true,
  killSwitch: false,
  queued: 0,
  active: 0,
};

const WORKSPACE = "/workspace/project";

function seedSession(sessionId: string): void {
  const session: ChatSession = {
    id: sessionId,
    title: "Durable ingress",
    messages: [],
    createdAt: 0,
    updatedAt: 0,
    pinned: false,
    unread: false,
    archived: false,
    groupId: null,
    modelTarget: null,
    comparisonBranch: null,
    workspacePath: WORKSPACE,
    personaId: null,
    attachedStackIds: [],
    docChatMode: false,
    subagentRuns: {},
  };
  useSessionStore.setState({
    sessions: [session],
    activeSessionId: sessionId,
    messages: [],
    runningTurns: {},
  });
}

/** One resident Ollama model, so a target can actually be frozen. Local rather
 * than a cloud provider on purpose: the Privacy Firewall gate on the cloud path
 * is a separate concern with its own tests, and nothing here is about egress. */
function seedTarget(): void {
  useModelStore.setState({
    installed: [],
    active: null,
    llamaStatus: "stopped",
    ollamaModels: [{
      name: "qwen2.5:7b",
      size_bytes: 1,
      is_cloud: false,
      tool_calling: true,
      vision: false,
      modified_at: "now",
    }],
    ollamaReachable: true,
    providers: [],
    providerModels: {},
    activeProvider: "ollama",
    activeOllamaModel: "qwen2.5:7b",
  });
}

interface SubmittedRecipe {
  max_iterations: number;
  desktop_turn: {
    workspace_mutation_required: boolean;
    turn_id: string;
    session_id: string;
    history: Array<{ role: string; content: string }>;
    context_policy: Record<string, unknown>;
    tool_profile: Record<string, unknown>;
    target: Record<string, unknown>;
    stand_ins?: unknown[];
  };
}

beforeEach(() => {
  streamed.length = 0;
  mocks.submitDaemonDesktopTurn.mockReset();
  mocks.watchDaemonDesktopTurn.mockReset();
  mocks.ingressTurnResume.mockReset();
  mocks.recoverableDesktopTurns.mockReset();
  mocks.submitDaemonDesktopTurn.mockResolvedValue({ job_id: "job-1", run_id: "run-1", state: "queued" });
  mocks.watchDaemonDesktopTurn.mockResolvedValue({
    output: "the resident runner answered",
    status: "done",
    terminal: true,
    terminalStatus: "succeeded",
    error: null,
    summary: null,
    lastSequence: 3,
  });
  mocks.ingressTurnResume.mockResolvedValue({
    ingress_id: "ingr-2",
    parent_ingress_id: "ingr-1",
    job_id: "job-2",
    run_id: "run-2",
  });
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (command: string) => {
    if (command === "daemon_desktop_status") return HEALTHY_DAEMON;
    if (command === "process_admit") return { processId: "p-1" };
    if (command === "rules_list") return [];
    if (command === "workspace_list_roots") {
      return [{ id: "root-1", path: WORKSPACE, label: "project", is_primary: true }];
    }
    return undefined;
  });
  useWorkspaceStore.setState({
    roots: [{ id: "root-1", path: WORKSPACE, label: "project", is_primary: true }],
  });
  useSettingsStore.setState({ webToolsEnabled: false, memoryEnabled: false });
  usePermissionStore.setState({ mode: "acceptEdits" });
  seedTarget();
  seedSession("s-1");
});

/** The recipe the bridge was handed, whatever the surface built. */
function submittedRecipe(): SubmittedRecipe {
  expect(mocks.submitDaemonDesktopTurn).toHaveBeenCalledTimes(1);
  return mocks.submitDaemonDesktopTurn.mock.calls[0][1] as SubmittedRecipe;
}

describe("what a background turn spends", () => {
  const run = (provider_id: string) => ({
    status: "running",
    spec: { run_id: "run-1", workspace: null, target: { kind: "provider", provider_id, model: "big" } },
  });
  const usage = { input_tokens: 2_000_000, output_tokens: 0, cached_input_tokens: 0, model_calls: 1, tool_calls: 0, cost_micros: null };
  /** Runs a turn that reports `usage`, and says whether it was stopped for it. */
  const spend = async (provider_id: string) => {
    let stopped = false;
    mocks.watchDaemonDesktopTurn.mockImplementation(async (_link, signal: AbortSignal, callbacks) => {
      callbacks.onUsage(run(provider_id), usage, Date.now());
      stopped = signal.aborted;
      return { output: "Hi", steps: [], status: "done", terminal: true, terminalStatus: stopped ? "cancelled" : "succeeded", error: null, summary: null, lastSequence: 3 };
    });
    await runAgentTurn("s-1", "What is in here?");
    return stopped;
  };
  const initial = useCostControlStore.getState();
  beforeEach(() => {
    useCostControlStore.setState({ entries: [] });
    initial.setRate(providerModelTargetKey("acme", "big"), { inputPerMillionUsd: 1, outputPerMillionUsd: 1 });
    initial.setPolicy({ enabled: true, dailyBudgetUsd: 1, enforcement: "pause" });
  });
  afterEach(() => initial.setPolicy(initial.policy));

  it("counts towards the budget, which stops the turn when it says so", async () => {
    expect(await spend("acme")).toBe(true);
    expect(useCostControlStore.getState().entries).toMatchObject([{ runId: "run-1", sessionId: "s-1", costUsd: 2 }]);
    const last = useSessionStore.getState().sessions[0].messages.slice(-1)[0];
    expect(last.role).toBe("system");
    expect(last.content).toMatch(/budget/i);
  });

  it("only warns when the budget is set to warn", async () => {
    initial.setPolicy({ enforcement: "warn" });
    expect(await spend("acme")).toBe(false);
    expect(useCostControlStore.getState().entries).toHaveLength(1);
  });

  it("does not stop a model on this computer", async () => {
    useCostControlStore.setState({ entries: [{ id: "e", occurredAtMs: Date.now(), targetKey: "k", targetLabel: "k", sessionId: "x", runId: "x", costUsd: 5, usage: { promptTokens: 1, completionTokens: 1, totalTokens: 2 } }] });
    expect(await spend("local-openai-compatible")).toBe(false);
  });
});

describe("a provider that may fail", () => {
  const provider = (id: string, label: string) =>
    ({ id, label, base_url: `https://${id}.example`, is_custom: false, has_key: true, is_extension: false });
  const initial = useSettingsStore.getState().autoFailoverEnabled;
  afterEach(() => useSettingsStore.setState({ autoFailoverEnabled: initial }));

  /** Sends one turn to the first provider and returns what the runner was given. */
  const send = async (autoFailoverEnabled: boolean) => {
    const answer = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command: string, args: { content: string }) =>
      command === "privacy_firewall_preview"
        ? { verdict: "allow", findings: [], redactedPreview: args.content }
        : answer(command, args));
    useModelStore.setState({
      providers: [provider("openai", "OpenAI"), provider("groq", "Groq")],
      providerModels: { openai: [{ id: "gpt" }], groq: [{ id: "llama", context_length: 64_000, vision: false }] },
      activeProvider: "provider", activeProviderId: "openai", activeProviderModel: "gpt",
    });
    useSettingsStore.setState({ autoFailoverEnabled });
    await runAgentTurn("s-1", "explain what this project does");
    return submittedRecipe().desktop_turn;
  };

  it("sends the other providers along, which the runner cannot look up", async () => {
    const turn = await send(true);
    expect(turn.target).toMatchObject({ kind: "provider", provider_id: "openai", model: "gpt" });
    expect(turn.stand_ins).toEqual([{
      target: expect.objectContaining({ kind: "provider", provider_id: "groq", model: "llama", endpoint: "https://groq.example" }),
      pictures: false, effort: null, limit_tokens: 64_000,
    }]);
    // The model that is selected in the app is still the same.
    expect(useModelStore.getState()).toMatchObject({ activeProviderId: "openai", activeProviderModel: "gpt" });
  });

  it("sends nobody along while the setting is off", async () => {
    expect(await send(false)).not.toHaveProperty("stand_ins");
  });
});

describe("lost first-save session safety", () => {
  it("refuses a new model turn from a read-only recovered shell", async () => {
    seedSession("recovered-1");
    useSessionStore.setState((state) => ({
      sessions: state.sessions.map(s =>
        s.id === "recovered-1" ? { ...s, recoveryOnly: true } : s
      ),
    }));
    await expect(runAgentTurn("recovered-1", "continue writing files"))
      .rejects.toThrow(/without its original transcript/i);
    expect(mocks.submitDaemonDesktopTurn).not.toHaveBeenCalled();
    expect(mocks.watchDaemonDesktopTurn).not.toHaveBeenCalled();
    expect(streamed).toEqual([]);
  });
});

describe("long turns and long chats", () => {
  const lastContent = () => useSessionStore.getState().sessions[0].messages.slice(-1)[0].content;

  afterEach(() => {
    useUsageStore.setState({ contextLimit: null });
    useSettingsStore.setState({ maxToolRounds: 100, contextTrimEnabled: true, contextTrimStrategy: "summarize" });
  });

  it("freezes the round limit and the context settings into the turn", async () => {
    useSettingsStore.setState({ maxToolRounds: 40, contextTrimStrategy: "trim", contextTrimThreshold: 70 });
    useUsageStore.setState({ contextLimit: 32_768 });
    await runAgentTurn("s-1", "explain what this project does");
    const recipe = submittedRecipe();
    expect(recipe.max_iterations).toBe(40);
    expect(recipe.desktop_turn.context_policy).toEqual({
      enabled: true, threshold_percent: 70, summarize: false, limit_tokens: 32_768,
    });
    useSettingsStore.setState({ contextTrimThreshold: 85 });
  });

  it("lets only a turn sent at this window look into older chats, and only when allowed", async () => {
    const allowed = async (origin: "desktop" | "voice" = "desktop") => {
      mocks.submitDaemonDesktopTurn.mockClear();
      await runAgentTurn("s-1", "what did we decide?", [], undefined, undefined, [], [], false, null, origin);
      return "chat_search_enabled" in submittedRecipe().desktop_turn.tool_profile;
    };
    expect(await allowed()).toBe(false);
    useSettingsStore.setState({ chatSearchEnabled: true });
    expect(await allowed()).toBe(true);
    expect(await allowed("voice")).toBe(false);
    useSettingsStore.setState({ chatSearchEnabled: false });
  });

  it("tells the runner whether the model can see a picture of a page", async () => {
    const pictures = async () => {
      mocks.submitDaemonDesktopTurn.mockClear();
      await runAgentTurn("s-1", "how does the page look?");
      return "pictures_enabled" in submittedRecipe().desktop_turn.tool_profile;
    };
    expect(await pictures()).toBe(false);
    useSettingsStore.setState({ visionOverrides: { "ollama:qwen2.5:7b": true } });
    expect(await pictures()).toBe(true);
    useSettingsStore.setState({ visionOverrides: {} });
  });

  it("has the page checked after edits unless the user turned that off", async () => {
    const checks = async () => {
      mocks.submitDaemonDesktopTurn.mockClear();
      await runAgentTurn("s-1", "make the button blue");
      return "page_check_enabled" in submittedRecipe().desktop_turn.tool_profile;
    };
    expect(await checks()).toBe(true);
    useSettingsStore.setState({ pageCheckEnabled: false });
    expect(await checks()).toBe(false);
    useSettingsStore.setState({ pageCheckEnabled: true });
  });

  it("files what the turn changes under the chat, whole characters only", async () => {
    useSettingsStore.setState({ checkpointRetention: 7 });
    seedSession("s-1");
    useSessionStore.getState().addMessage("s-1", { role: "user", content: "earlier" });
    const text = `${"a".repeat(119)}\u{1F412} and more`;
    await runAgentTurn("s-1", text, []);

    expect(submittedRecipe().desktop_turn).toMatchObject({
      checkpoint: { anchor_index: 1, label: `${"a".repeat(119)}\u{1F412}`, max_keep: 7 },
    });
  });

  it("does not tell the model about the offer to revert", async () => {
    seedSession("s-1");
    const store = useSessionStore.getState();
    store.addMessage("s-1", { role: "user", content: "write it" });
    store.addMessage("s-1", { role: "assistant", content: "Done." });
    store.addMessage("s-1", { role: "system", content: '[Checkpoint] {"id":"c-1","files":["/a"],"anchorIndex":0,"label":"x","shellRan":false}' });
    await runAgentTurn("s-1", "and now?", []);

    const { history } = submittedRecipe().desktop_turn;
    expect(history).toEqual([
      expect.objectContaining({ role: "user", content: "write it" }),
      expect.objectContaining({ role: "assistant", content: "Done." }),
      expect.objectContaining({ role: "user" }),
    ]);
  });

  it("offers once to take back what an ended turn changed", async () => {
    const answered = await mocks.watchDaemonDesktopTurn();
    mocks.watchDaemonDesktopTurn.mockResolvedValue({ ...answered, terminalStatus: "cancelled", checkpoints: ["c-1", "c-2"] });
    const plain = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command: string, args?: { id?: string }) => {
      if (command === "checkpoint_list") return [];
      if (command !== "checkpoint_finished") return plain(command, args);
      // The second run of the turn changed nothing.
      return args?.id === "c-1"
        ? { id: "c-1", files: ["/workspace/project/a.txt"], anchorIndex: 0, label: "write it", shellRan: false }
        : null;
    });
    const notices = () => useSessionStore.getState().sessions[0].messages.filter(isCheckpointNotice).map(parseCheckpointNotice);

    await runAgentTurn("s-1", "write it", []);
    expect(notices()).toEqual([
      { id: "c-1", files: ["/workspace/project/a.txt"], anchorIndex: 0, label: "write it", shellRan: false },
    ]);

    // Watched again after a restart, and once more when the chat has gone on.
    const link = { sessionId: "s-1", turnId: "t", runId: "run-1", assistantIndex: 1, lastSequence: 0, output: "" };
    const again = () => new Promise<void>((resolve) => { observeRecoveredDesktopTurn(link, undefined, resolve); });
    await again();
    expect(notices()).toHaveLength(1);
    useSessionStore.getState().truncateFromIndex("s-1", 2);
    useSessionStore.getState().addMessage("s-1", { role: "user", content: "next" });
    await again();
    expect(notices()).toEqual([]);
  });

  it("shows a stopped turn's notice and progress report once, not as a run error", async () => {
    const notice = "Stopped after reaching the safety limit of 100 tool-calling iterations without a final answer.";
    const finished = {
      status: "done", terminal: true, terminalStatus: "failed", summary: null, lastSequence: 3,
      error: `${notice}\n\nRead three files.`,
    };
    mocks.watchDaemonDesktopTurn.mockResolvedValue({
      ...finished, output: `Looking.\n\n${notice}\n\nRead three files.`,
    });
    await runAgentTurn("s-1", "explain what this project does");
    expect(lastContent()).toBe(`Looking.\n\n${notice}\n\nRead three files.`);

    // An observer that missed the stream still gets the whole message.
    seedSession("s-1");
    mocks.watchDaemonDesktopTurn.mockResolvedValue({ ...finished, output: "Looking." });
    await runAgentTurn("s-1", "explain what this project does");
    expect(lastContent()).toBe(`Looking.\n\n${notice}\n\nRead three files.`);
  });

  it("compacts a long transcript once, for this turn and the ones after it", async () => {
    const old = Array.from({ length: 6 }, (_, index) => [
      { role: "user" as const, content: `question ${index} ${"q".repeat(4_000)}` },
      { role: "assistant" as const, content: `answer ${index} ${"a".repeat(4_000)}` },
    ]).flat();
    useSessionStore.getState().replaceMessages("s-1", old);
    useUsageStore.setState({ contextLimit: 8_192 });

    await runAgentTurn("s-1", "and what about the tests?");

    const { history } = submittedRecipe().desktop_turn;
    expect(streamed).toHaveLength(1);
    expect(JSON.stringify(history)).toContain("answered in the webview");
    expect(JSON.stringify(history)).not.toContain("question 0");
    expect(history[history.length - 1]).toMatchObject({ role: "user", content: "and what about the tests?" });

    await runAgentTurn("s-1", "thanks");
    expect(streamed).toHaveLength(1);
  });

  it("sends the transcript whole when compaction is turned off", async () => {
    useSessionStore.getState().replaceMessages("s-1", [
      { role: "user", content: "q".repeat(40_000) },
      { role: "assistant", content: "a" },
    ]);
    useUsageStore.setState({ contextLimit: 8_192 });
    useSettingsStore.setState({ contextTrimEnabled: false });
    await runAgentTurn("s-1", "go on");
    expect(streamed).toEqual([]);
    expect(submittedRecipe().desktop_turn.context_policy).toMatchObject({ enabled: false });
  });
});

describe("a turn that waits for an approval", () => {
  const approval: RunApproval = {
    runId: "run-1", requestId: "1", operationSha256: "sha", expiresAtMs: Date.now() + 60_000, tool: "remember", args: "{}", sensitive: false,
  };
  const waiting = () => useRunApprovalStore.getState().waiting;
  const seen: unknown[] = [];
  const stop = vi.fn();
  /** Looks at the run twice while it waits, and then the watch ends like this. */
  const waits = (end: () => Promise<unknown>) =>
    mocks.watchDaemonDesktopTurn.mockImplementation(async (_link, _signal, { onProjection }) => {
      const now = { output: "Hm.", steps: [], status: "Waiting for approval: remember", terminal: false, terminalStatus: null, lastSequence: 3, approval };
      onProjection(now);
      onProjection({ ...now });
      seen.push(waiting(), useSessionStore.getState().sessions[0].messages.slice(-1)[0].content);
      return end();
    });
  beforeEach(() => {
    seen.length = 0;
    stop.mockReset();
  });

  it("notifies once, and leaves nothing behind when it ends", async () => {
    waits(async () => ({ output: "Hm. Done.", steps: [], status: "done", terminal: true, terminalStatus: "succeeded", lastSequence: 4 }));
    const off = onTurnWaiting(stop);
    await runAgentTurn("s-1", "remember this");
    off();
    expect(seen).toEqual([{ "s-1": approval }, "Hm."]);
    expect(stop).toHaveBeenCalledExactlyOnceWith("s-1");
    expect(waiting()).toEqual({});
  });

  it("leaves nothing behind when the run is lost", async () => {
    waits(() => Promise.reject(new Error("gone")));
    await expect(runAgentTurn("s-1", "remember this")).rejects.toThrow("gone");
    expect(seen[0]).toEqual({ "s-1": approval });
    expect(waiting()).toEqual({});
  });
});

describe("every desktop send is a durable ingress turn", () => {
  it("hands a workspace-mutating send to the resident runner with its contract frozen", async () => {
    await runAgentTurn("s-1", "fix the failing test in src/lib/a.ts");

    const recipe = submittedRecipe();
    expect(recipe.desktop_turn.workspace_mutation_required).toBe(true);
    expect(recipe.desktop_turn.session_id).toBe("s-1");
    // The one assertion the removed bypass is about: no model round trip
    // happened in this process, for a turn that asks for a file to change.
    expect(streamed).toEqual([]);
    expect(mocks.watchDaemonDesktopTurn).toHaveBeenCalledTimes(1);
  });

  it("hands a read-only send to the same path, promising nothing", async () => {
    await runAgentTurn("s-1", "explain what this project does");

    expect(submittedRecipe().desktop_turn.workspace_mutation_required).toBe(false);
    expect(streamed).toEqual([]);
  });

  it("keeps the submitted turn id as the durable identity a retry lands on", async () => {
    await runAgentTurn("s-1", "add a dark mode toggle to the settings panel");

    const [turnId, recipe] = mocks.submitDaemonDesktopTurn.mock.calls[0] as [string, SubmittedRecipe];
    expect(recipe.desktop_turn.turn_id).toBe(turnId);
    expect(turnId).toMatch(/[0-9a-f-]{36}/);
  });

  it("watches the continuation a resume was already accepted as, under the turn it belongs to", async () => {
    await runAgentTurn("s-1", "", [], undefined, undefined, [], [], false, {
      resumedFromCheckpointId: "ckpt-1",
      determinismCaveats: ["Tool output is not replayed."],
      parentTurnId: "turn-original",
      accepted: {
        ingressId: "ingr-2",
        parentIngressId: "ingr-1",
        jobId: "job-2",
        runId: "run-2",
      },
    });

    // A resume is not a new send, and it is not a webview execution either.
    expect(mocks.submitDaemonDesktopTurn).not.toHaveBeenCalled();
    expect(streamed).toEqual([]);
    expect(mocks.watchDaemonDesktopTurn).toHaveBeenCalledTimes(1);
    // The link reconnects by the *accepted turn*, not the continuation: that is
    // the identity a later restart can still ask about.
    const link = mocks.watchDaemonDesktopTurn.mock.calls[0][0] as {
      turnId: string;
      runId: string;
    };
    expect(link).toMatchObject({ turnId: "turn-original", runId: "run-2" });
    const caveat = useSessionStore
      .getState()
      .sessions[0].messages.find((message) => message.role === "system");
    expect(caveat?.content).toContain("Tool output is not replayed.");
  });

  /**
   * The ownership boundary, stated as an absence: this loop cannot submit a
   * Resume, so it cannot be the thing a frozen image has to be destroyed to
   * reach. `frozenTurn.ts` submits, and only hands a `ResumedTurn` here once the
   * backend already holds the continuation.
   */
  it("never submits a resume of its own — it is handed one already accepted", async () => {
    await runAgentTurn("s-1", "", [], undefined, undefined, [], [], false, {
      resumedFromCheckpointId: "ckpt-1",
      determinismCaveats: [],
      parentTurnId: "turn-original",
      accepted: {
        ingressId: "ingr-2",
        parentIngressId: "ingr-1",
        jobId: "job-2",
        runId: "run-2",
      },
    });

    expect(mocks.ingressTurnResume).not.toHaveBeenCalled();
    expect(streamed).toEqual([]);
  });

  /** Every way the resident runner can be unusable. None of them is permission
   * to execute the turn here instead: the app refuses, and says which state the
   * runner is in — repairable in place for the first three, deliberate for the
   * kill switch. */
  const unusable = [
    ["is not installed", { installed: false }, /isn't installed/i],
    ["is installed but stopped", { serviceRunning: false }, /not healthy/i],
    ["has a stale heartbeat", { heartbeatFresh: false }, /not healthy/i],
    ["is kill-switched", { killSwitch: true }, /kill switch/i],
  ] as const;

  for (const [description, patch, message] of unusable) {
    it(`refuses a send when the runner ${description}, rather than running it here`, async () => {
      invokeMock.mockImplementation(async (command: string) => {
        if (command === "daemon_desktop_status") return { ...HEALTHY_DAEMON, ...patch };
        if (command === "process_admit") return { processId: "p-1" };
        if (command === "rules_list") return [];
        if (command === "workspace_list_roots") {
          return [{ id: "root-1", path: WORKSPACE, label: "project", is_primary: true }];
        }
        return undefined;
      });

      await expect(runAgentTurn("s-1", "fix the failing test in src/lib/a.ts")).rejects.toThrow(message);

      // Nothing ran, and nothing was invented: no model round trip, no ingress
      // row, no run, and no assistant message pretending a turn happened.
      expect(streamed).toEqual([]);
      expect(mocks.submitDaemonDesktopTurn).not.toHaveBeenCalled();
      expect(mocks.watchDaemonDesktopTurn).not.toHaveBeenCalled();
      expect(useSessionStore.getState().sessions[0].messages).toEqual([]);
    });
  }

  it("still refuses a mutating send with no open workspace, before anything is submitted", async () => {
    useWorkspaceStore.setState({ roots: [] });
    await runAgentTurn("s-1", "fix the failing test in src/lib/a.ts");

    expect(mocks.submitDaemonDesktopTurn).not.toHaveBeenCalled();
    expect(streamed).toEqual([]);
    const messages = useSessionStore.getState().sessions[0].messages;
    expect(messages[messages.length - 1].content).toContain("No files changed");
  });
});

describe("long-lived cross-window daemon observation", () => {
  it("repairs a stale cached message index without overwriting a different message", async () => {
    vi.useFakeTimers();
    const storage = new Map<string, string>();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => { storage.set(key, value); },
    });
    seedSession("s-1");
    useSessionStore.getState().addMessage("s-1", {
      role: "user", content: "keep this message",
    }, true);
    const { saveActiveDaemonTurn } = await import("./daemonDesktopTurn");
    saveActiveDaemonTurn({
      sessionId: "s-1", turnId: "turn-cache", runId: "run-cache",
      assistantIndex: 0, lastSequence: 10, output: "incomplete prefix",
    });
    mocks.recoverableDesktopTurns.mockRejectedValue(new Error("daemon restarting"));
    let dispose: (() => void) | undefined;
    try {
      dispose = recoverDaemonDesktopTurns();
      await vi.advanceTimersByTimeAsync(1);
      const observed = mocks.watchDaemonDesktopTurn.mock.calls[0][0];
      expect(observed).toMatchObject({
        runId: "run-cache", assistantIndex: 1,
        lastSequence: 0, output: "",
      });
      const session = useSessionStore.getState().sessions.find(s => s.id === "s-1")!;
      expect(session.messages[0].content).toBe("keep this message");
      expect(session.messages[1].durableTurn?.runId).toBe("run-cache");
    } finally {
      dispose?.();
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  it("unmount detaches its observers but never cancels daemon execution", async () => {
    vi.useFakeTimers();
    mocks.recoverableDesktopTurns.mockResolvedValue({
      turns: [{
        ingress_id: "ing-live", source: "desktop",
        source_account_id: "s-1", source_event_id: "turn-live",
        state: "queued", created_at_ms: 10, run_id: "run-live",
        job_id: "job-live", run_state: "running", execution_version: 1,
      }],
    });
    mocks.watchDaemonDesktopTurn.mockImplementation((_link: unknown, signal: AbortSignal) =>
      new Promise(resolve => {
        signal.addEventListener("abort", () => resolve({
          output: "", status: "detached", terminal: false,
          terminalStatus: null, lastSequence: 0,
        }), { once: true });
      }));
    let dispose: (() => void) | undefined;
    try {
      dispose = recoverDaemonDesktopTurns();
      await vi.advanceTimersByTimeAsync(1);
      expect(mocks.watchDaemonDesktopTurn).toHaveBeenCalledTimes(1);
      const signal = mocks.watchDaemonDesktopTurn.mock.calls[0][1] as AbortSignal;
      expect(signal.aborted).toBe(false);
      expect(mocks.watchDaemonDesktopTurn.mock.calls[0][3]).toBe(false);
      dispose();
      expect(signal.aborted).toBe(true);
      await vi.advanceTimersByTimeAsync(6_000);
      expect(mocks.watchDaemonDesktopTurn).toHaveBeenCalledTimes(1);
    } finally {
      dispose?.();
      vi.useRealTimers();
    }
  });

  it("leaves an answer away that the person took back", async () => {
    vi.useFakeTimers();
    const store = useSessionStore.getState();
    store.addMessage("s-1", { role: "user", content: "write it" });
    store.addMessage("s-1", { role: "assistant", content: "Done.", durableTurn: { turnId: "t", runId: "taken-back" } });
    store.truncateFromIndex("s-1", 0);
    mocks.recoverableDesktopTurns.mockResolvedValue({ turns: [{
      ingress_id: "ing", source: "desktop", source_account_id: "s-1", source_event_id: "t", state: "queued",
      created_at_ms: 1, run_id: "taken-back", job_id: "job", run_state: "succeeded", execution_version: 1,
    }] });
    const dispose = recoverDaemonDesktopTurns();
    try {
      await vi.advanceTimersByTimeAsync(6_000);
      expect(useSessionStore.getState().sessions[0].messages).toEqual([]);
      expect(mocks.watchDaemonDesktopTurn).not.toHaveBeenCalled();
    } finally {
      dispose();
      vi.useRealTimers();
    }
  });

  it("discovers a newer run after the previous run was already observed as terminal", async () => {
    vi.useFakeTimers();
    const sample = (run: string, created: number) => ({
      ingress_id: "ing-" + run,
      source: "desktop", source_account_id: "s-1",
      source_event_id: "turn-" + run, state: "queued",
      created_at_ms: created, run_id: run, job_id: "job-" + run,
      run_state: "succeeded", execution_version: 1,
    });
    const oldRun = sample("older", 100);
    const newRun = sample("newer", 200);
    mocks.recoverableDesktopTurns
      .mockResolvedValueOnce({ turns: [oldRun] })
      .mockResolvedValue({ turns: [newRun, oldRun] });
    let dispose: (() => void) | undefined;
    try {
      dispose = recoverDaemonDesktopTurns();
      await vi.advanceTimersByTimeAsync(1);
      expect(mocks.watchDaemonDesktopTurn).toHaveBeenCalledTimes(1);
      expect(mocks.watchDaemonDesktopTurn.mock.calls[0][0].runId).toBe("older");
      await vi.advanceTimersByTimeAsync(5_100);
      expect(mocks.watchDaemonDesktopTurn).toHaveBeenCalledTimes(2);
      expect(mocks.watchDaemonDesktopTurn.mock.calls[1][0].runId).toBe("newer");
      // An already completed run is read back once, not on every 5s poll.
      await vi.advanceTimersByTimeAsync(10_000);
      expect(mocks.watchDaemonDesktopTurn).toHaveBeenCalledTimes(2);
    } finally {
      dispose?.();
      vi.useRealTimers();
    }
  });
});
