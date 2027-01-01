import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  daemonCancel: vi.fn(async () => "ok"),
  daemonDesktopTurnSubmit: vi.fn(),
  loadRunEvents: vi.fn(),
  getRun: vi.fn(),
  ingressTurnShow: vi.fn(),
  daemonDecisions: vi.fn(async (): Promise<SchedulerDecision[]> => []),
}));

vi.mock("./daemonClient", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./daemonClient")>()),
  daemonCancel: mocks.daemonCancel,
  daemonDecisions: mocks.daemonDecisions,
  daemonDesktopTurnSubmit: mocks.daemonDesktopTurnSubmit,
}));

vi.mock("./runProtocol", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./runProtocol")>()),
  loadRunEvents: mocks.loadRunEvents,
  getRun: mocks.getRun,
}));

vi.mock("./ingressClient", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ingressClient")>()),
  ingressTurnShow: mocks.ingressTurnShow,
}));

import type { IngressTurn } from "./ingressClient";
import type { ChatMessage } from "./llamaClient";
import type { ModelTargetSnapshot } from "./modelTargets";
import type { SchedulerDecision } from "./daemonClient";
import type { RunEventEnvelopeWire, RunRecord } from "./runProtocol";
import {
  buildDaemonDesktopRecipe,
  daemonRouteFromStatus,
  historyForDaemonTarget,
  isExecutionServiceUnavailable,
  loadActiveDaemonTurns,
  projectDaemonTurnEvents,
  removeActiveDaemonTurn,
  saveActiveDaemonTurn,
  submitDaemonDesktopTurn,
  watchDaemonDesktopTurn,
  type ActiveDaemonDesktopTurn,
  type DaemonTurnProjection,
} from "./daemonDesktopTurn";

const capabilities = {
  toolCalling: { state: "yes" as const, evidence: "advertised" },
  vision: { state: "yes" as const, evidence: "advertised" },
};

const providerTarget: ModelTargetSnapshot = {
  kind: "provider",
  key: "provider:openai:gpt-test",
  label: "OpenAI",
  displayName: "gpt-test",
  providerId: "openai",
  endpoint: "https://api.example.test/v1",
  model: "gpt-test",
  credentialRefId: "credential:openai",
  capabilities,
  availability: { status: "available", evidence: "configured" },
};

describe("daemon desktop turn snapshot", () => {
  it("captures exact target, workspace, permission, history, and attachment content", async () => {
    const history: ChatMessage[] = [{ role: "user", content: "inspect the attached file" }];
    const recipe = await buildDaemonDesktopRecipe({
      sessionId: "session-one",
      turnId: "turn-one",
      submittedAtMs: 123,
      userText: "inspect the attached file",
      systemPrompt: "frozen system",
      history,
      resolvedTarget: { kind: "provider", providerId: "openai", model: "gpt-test" },
      targetSnapshot: providerTarget,
      roots: [{ id: "root-one", path: "/workspace/project", label: "project", is_primary: true }],
      permissionMode: "smart",
      allowNetwork: false,
      memoryEnabled: false,
      verifyEnabled: true,
      verifyMaxRounds: 2,
      maxToolRounds: 200,
      contextPolicy: { enabled: true, threshold_percent: 85, summarize: true, limit_tokens: 128_000 },
      subagentsEnabled: false,
      chatSearchEnabled: false,
      effort: "xhigh",
      mcpServers: [{
        id: "docs",
        label: "Docs",
        transport: { type: "stdio", command: "docs-server", args: ["--safe"], env: { TOKEN: "keychain-local" } },
        enabled: true,
        toolAllowlist: ["search", "read"],
        timeoutSecs: 30,
        status: "connected",
        error: null,
        tools: [],
        instructions: null,
        hasHttpToken: false,
        hasOauth: false,
      }],
      attachedStackIds: ["stack-one"],
      attachedStackNames: ["Docs"],
      attachments: [{ path: "/workspace/project/a.txt", kind: "file", mediaType: "text/plain", content: "exact bytes" }],
      workspaceMutationRequired: true,
    });

    expect(recipe.desktop_turn).toMatchObject({
      session_id: "session-one",
      turn_id: "turn-one",
      submitted_at_ms: 123,
      // The promise the turn was accepted with, frozen alongside everything
      // else it will execute under. The runtime checks this, not the prompt.
      workspace_mutation_required: true,
      history,
      target: { kind: "provider", endpoint: "https://api.example.test/v1", model: "gpt-test" },
      // Derived, not the raw root id: `WorkspaceRootInfo.id` is a path in
      // production and the protocol requires an id that starts and ends
      // alphanumeric. Shape-checked rather than pinned to a hash so the
      // derivation can change without a meaningless test edit.
      workspace: {
        primary_root_id: expect.stringMatching(/^[A-Za-z0-9][A-Za-z0-9_.:-]*[A-Za-z0-9]$/),
      },
      permission_policy: { mode: "smart", unattended: true, allow_network: false },
      generation: { effort: "xhigh", temperature: null, top_p: null },
      tool_profile: {
        memory_enabled: false,
        web_tools_enabled: false,
        verify_enabled: true,
        verify_max_rounds: 2,
        subagents_enabled: false,
      },
      context_policy: { enabled: true, threshold_percent: 85, summarize: true, limit_tokens: 128_000 },
      attached_stack_ids: ["stack-one"],
      attached_stack_names: ["Docs"],
      execution_roots: [{ canonical_path: "/workspace/project", is_primary: true }],
    });
    expect(recipe).toMatchObject({ max_iterations: 200, timeout_seconds: 4 * 60 * 60 });
    expect(recipe.desktop_turn.execution_roots[0].root_id)
      .toBe(recipe.desktop_turn.workspace?.roots[0]?.root_id);
    expect(recipe.desktop_turn.mcp_servers).toEqual([{
      id: "docs",
      config_sha256: "df5d5a0b8e06cffe7f147abe9e439633fb80c71bd4a831386fd6406dc1b2bf20",
      tool_allowlist: ["read", "search"],
    }]);
    expect(JSON.stringify(recipe)).not.toContain("keychain-local");
    expect(recipe.desktop_turn.attachments[0]).toMatchObject({
      content: "exact bytes",
      size_bytes: 11,
    });
    expect(recipe.desktop_turn.attachments[0].content_sha256).toMatch(/^[a-f0-9]{64}$/);
  });

  it("builds a durable chat-only snapshot without workspace roots", async () => {
    const recipe = await buildDaemonDesktopRecipe({
      sessionId: "chat-only",
      turnId: "turn-chat-only",
      submittedAtMs: 123,
      userText: "hello",
      systemPrompt: "frozen system",
      history: [{ role: "user", content: "hello" }],
      resolvedTarget: { kind: "provider", providerId: "openai", model: "gpt-test" },
      targetSnapshot: providerTarget,
      roots: [],
      permissionMode: "smart",
      allowNetwork: false,
      memoryEnabled: false,
      verifyEnabled: false,
      verifyMaxRounds: 0,
      maxToolRounds: 5,
      contextPolicy: { enabled: false, threshold_percent: 85, summarize: false, limit_tokens: null },
      subagentsEnabled: false,
      chatSearchEnabled: false,
      effort: null,
      mcpServers: [],
      attachedStackIds: [],
      attachedStackNames: [],
      attachments: [],
      workspaceMutationRequired: false,
    });

    expect(recipe.workspace).toBeNull();
    expect(recipe.desktop_turn.workspace).toBeNull();
    expect(recipe.desktop_turn.execution_roots).toEqual([]);
  });

  it("normalizes image and tool history for native Ollama without losing bytes", () => {
    const history: ChatMessage[] = [
      {
        role: "user",
        content: [
          { type: "text", text: "see image" },
          { type: "image_url", image_url: { url: "data:image/png;base64,AAAA" } },
        ],
      },
      {
        role: "assistant",
        content: "",
        tool_calls: [{ id: "call-1", type: "function", function: { name: "read_file", arguments: '{"path":"a"}' } }],
      },
      { role: "tool", tool_call_id: "call-1", content: "contents" },
      { role: "user", content: "continue" },
    ];
    expect(historyForDaemonTarget(history, { kind: "ollama", baseUrl: "http://127.0.0.1:11434", model: "qwen" })).toEqual([
      { role: "user", content: "see image", images: ["AAAA"] },
      { role: "assistant", content: "", tool_calls: [{ function: { name: "read_file", arguments: { path: "a" } } }] },
      { role: "tool", tool_name: "read_file", content: "contents" },
      { role: "user", content: "continue" },
    ]);
  });

  it("sends no system message at all, because the envelope carries the prompt itself", () => {
    // `mlx_lm.server` answers 404 {"error": "System message must be at the
    // beginning."} to a history holding one of this app's own notices, and in
    // this payload even a leading one is mid-conversation: the frozen turn
    // supplies `system` as its own field.
    const history: ChatMessage[] = [
      { role: "system", content: "[Model switch] switched to the local model" },
      { role: "user", content: "run it" },
      { role: "system", content: "[Mentions] Couldn't read @Mac" },
      { role: "user", content: "did you do it?" },
    ];
    for (const target of [
      { kind: "local" as const, baseUrl: "http://127.0.0.1:8090" },
      { kind: "ollama" as const, baseUrl: "http://127.0.0.1:11434", model: "qwen" },
    ]) {
      const wire = historyForDaemonTarget(history, target) as { role: string; content: string }[];
      expect(wire.map((message) => message.role)).toEqual(["user", "user", "user", "user"]);
      expect(wire[2].content).toBe("[Mentions] Couldn't read @Mac");
    }
  });
});

describe("daemon desktop routing and event replay", () => {
  const memory = new Map<string, string>();

  beforeEach(() => {
    memory.clear();
    mocks.daemonCancel.mockClear();
    mocks.loadRunEvents.mockReset();
    mocks.getRun.mockReset();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => memory.get(key) ?? null,
      setItem: (key: string, value: string) => { memory.set(key, value); },
      removeItem: (key: string) => { memory.delete(key); },
      clear: () => memory.clear(),
      key: () => null,
      length: 0,
    });
  });

  const healthy = {
    installed: true,
    serviceRunning: true,
    heartbeatFresh: true,
    pid: 1,
    killSwitch: false,
    queued: 0,
    active: 0,
    waitingApproval: 0,
    paused: 0,
    managedRunIds: [],
    platform: "macos",
  };

  it("routes to the runner or refuses — every unusable state fails closed", () => {
    // `healthy` carries no `backpressure` field, which is what an older daemon
    // sends: a missing signal must route normally rather than block the app.
    expect(daemonRouteFromStatus(healthy)).toBe("daemon");
    // A missing runner is a refusal, not a different place to execute. This is
    // the case that used to hand the turn back to the app process.
    expect(() => daemonRouteFromStatus({ ...healthy, installed: false })).toThrow(/isn't installed/i);
    expect(() => daemonRouteFromStatus({ ...healthy, serviceRunning: false })).toThrow(/not healthy/i);
    expect(() => daemonRouteFromStatus({ ...healthy, heartbeatFresh: false })).toThrow(/not healthy/i);
    expect(() => daemonRouteFromStatus({ ...healthy, killSwitch: true })).toThrow(/kill switch/i);
  });

  /** A missing or unhealthy service is the app's own runtime being broken, and
   * the surfaces offer to fix it in place. A kill switch and backpressure are
   * states somebody chose, so they must NOT come back repairable — reinstalling
   * the service is the wrong answer to both. */
  it("marks only the repairable faults as repairable", () => {
    const thrown = (patch: Partial<typeof healthy>) => {
      try {
        daemonRouteFromStatus({ ...healthy, ...patch });
      } catch (error) {
        return error;
      }
      return null;
    };
    expect(isExecutionServiceUnavailable(thrown({ installed: false }))).toBe(true);
    expect(isExecutionServiceUnavailable(thrown({ serviceRunning: false }))).toBe(true);
    expect(isExecutionServiceUnavailable(thrown({ heartbeatFresh: false }))).toBe(true);
    expect(isExecutionServiceUnavailable(thrown({ killSwitch: true }))).toBe(false);
  });

  it("refuses an interactive turn on closed backpressure and lets slow through", () => {
    const signal = (state: "accepting" | "slow" | "closed", detail: string, retry: number | null) => ({
      state, accepting: state !== "closed", reason: null, detail,
      retry_after_ms: retry, queue_depth: 1, queue_capacity: 128, queued: 1, held: 0,
    });

    // Closed: nothing is attempted, and the user reads the daemon's own
    // sentence plus its advisory retry hint rather than a generic enqueue error.
    expect(() => daemonRouteFromStatus({
      ...healthy,
      backpressure: signal("closed", "128 of 128 queue slots are in use; wait for a run or cancel one", 5_000),
    })).toThrow(/128 of 128 queue slots are in use.*about 5s/i);

    // Slow: a person is waiting on this turn. There is nothing to defer to, so
    // deferring would be a refusal they did not ask for.
    expect(daemonRouteFromStatus({
      ...healthy,
      backpressure: signal("slow", "103 of 128 queue slots are in use; slow down", 2_000),
    })).toBe("daemon");
    expect(daemonRouteFromStatus({ ...healthy, backpressure: signal("accepting", "", null) })).toBe("daemon");
  });

  it("replays ordered deltas once and projects terminal status", () => {
    const initial: DaemonTurnProjection = {
      output: "",
      steps: [],
      checkpoints: [],
      status: "queued",
      terminal: false,
      terminalStatus: null,
      error: null,
      summary: null,
      lastSequence: 0,
    };
    const events = [
      { sequence: 1, event: { type: "started", payload: { engine_id: "daemon" } } },
      { sequence: 2, event: { type: "model_delta", payload: { message_id: "a", channel: "assistant", text: "Hello " } } },
      { sequence: 3, event: { type: "model_delta", payload: { message_id: "a", channel: "assistant", text: "world" } } },
      { sequence: 4, event: { type: "completed", payload: { summary: "Hello world", result_artifact_ids: [], usage: {} } } },
    ] as RunEventEnvelopeWire[];
    const run = { status: "succeeded" } as RunRecord;
    const projected = projectDaemonTurnEvents(initial, events, run);
    expect(projected).toMatchObject({ output: "Hello world", terminal: true, terminalStatus: "succeeded", lastSequence: 4 });
    expect(projectDaemonTurnEvents(projected, events, run).output).toBe("Hello world");
  });

  it("records each tool where the reply had got to when it ran", () => {
    const at = (sequence: number, type: string, payload: object) => ({ sequence, event: { type, payload } });
    const projection = projectDaemonTurnEvents({
      output: "", checkpoints: [], steps: [], status: "", terminal: false, terminalStatus: null, error: null, summary: null, lastSequence: 0,
    }, [
      at(1, "model_delta", { message_id: "a", channel: "assistant", text: "Looking." }),
      at(2, "tool_proposed", { tool_call_id: "tool-1-1", tool_name: "read_file", arguments: { value: { path: "a.ts" }, redaction: "not_needed" } }),
      at(3, "tool_finished", { tool_call_id: "tool-1-1", outcome: "succeeded" }),
      at(4, "tool_proposed", { tool_call_id: "tool-2-1", tool_name: "run_shell", arguments: { value: { command: "[REDACTED]" }, redaction: "applied" } }),
    ] as RunEventEnvelopeWire[], { status: "cancelled" } as RunRecord);
    expect(projection.steps).toEqual([
      { id: "tool-1-1", name: "read_file", args: '{"path":"a.ts"}', at: 8, outcome: "succeeded" },
      { id: "tool-2-1", name: "run_shell", args: "{}", at: 8, outcome: "cancelled" },
    ]);
  });

  it("persists reconnect cursors and removes only the completed run link", () => {
    saveActiveDaemonTurn({ sessionId: "s", turnId: "t", runId: "r", assistantIndex: 2, lastSequence: 4, output: "hello" });
    saveActiveDaemonTurn({ sessionId: "s2", turnId: "t2", runId: "r2", assistantIndex: 1, lastSequence: 0, output: "" });
    expect(loadActiveDaemonTurns()).toHaveLength(2);
    expect(loadActiveDaemonTurns()[0]).toMatchObject({ runId: "r", lastSequence: 4, output: "hello" });
    removeActiveDaemonTurn("r");
    expect(loadActiveDaemonTurns()).toEqual([
      { sessionId: "s2", turnId: "t2", runId: "r2", assistantIndex: 1, lastSequence: 0, output: "" },
    ]);
  });

  it("says why a queued turn is still queued", async () => {
    // First poll: still sitting in the queue with nothing streamed yet.
    mocks.loadRunEvents.mockResolvedValueOnce([
      { sequence: 1, event: { type: "queued", payload: { queue: null } } },
    ] as RunEventEnvelopeWire[]);
    mocks.getRun.mockResolvedValueOnce({ status: "queued" } as RunRecord);
    mocks.daemonDecisions.mockResolvedValue([
      {
        decidedAtMs: 2,
        jobId: "job-1",
        outcome: "held",
        processClass: "interactive",
        effectiveClass: "interactive",
        workspace: null,
        passedOver: [],
        detail: "needs 13.5 GiB more system memory than is free",
        measurement: "available_ram_bytes",
        measuredValue: null,
        measuredAtMs: null,
      },
    ]);
    // Second poll: it got in and finished, so the loop returns. Terminality is
    // the run record's, which is what `projectDaemonTurnEvents` reads.
    mocks.loadRunEvents.mockResolvedValue([]);
    mocks.getRun.mockResolvedValue({ status: "succeeded" } as RunRecord);

    mocks.ingressTurnShow.mockResolvedValue(null);
    const projections: DaemonTurnProjection[] = [];
    await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", jobId: "job-1", assistantIndex: 1, lastSequence: 0, output: "" },
      new AbortController().signal,
      { onProjection: (projection) => projections.push(projection) },
    );
    // Waiting is legible: the placeholder carries the daemon's own reason
    // instead of a queue message that reads the same as a hang.
    expect(projections.map((projection) => projection.status)).toContain(
      "needs 13.5 GiB more system memory than is free",
    );
  });

  it("does not ask why once a turn is streaming", async () => {
    mocks.daemonDecisions.mockClear();
    mocks.loadRunEvents.mockResolvedValue([
      { sequence: 1, event: { type: "model_delta", payload: { message_id: "a", channel: "assistant", text: "Hi" } } },
    ] as RunEventEnvelopeWire[]);
    mocks.getRun.mockResolvedValue({ status: "succeeded" } as RunRecord);
    mocks.ingressTurnShow.mockResolvedValue(null);
    await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", jobId: "job-1", assistantIndex: 1, lastSequence: 0, output: "" },
      new AbortController().signal,
      { onProjection: () => undefined },
    );
    expect(mocks.daemonDecisions).not.toHaveBeenCalled();
  });

  it("reconnects after a lost read without re-submitting or duplicating events", async () => {
    mocks.loadRunEvents.mockRejectedValueOnce(new Error("daemon restarted"))
      .mockResolvedValue([{ sequence: 9, event: {
        type: "completed", payload: { summary: "existing result" },
      } }] as RunEventEnvelopeWire[]);
    mocks.getRun.mockResolvedValue({ status: "succeeded" } as RunRecord);
    mocks.ingressTurnShow.mockResolvedValue(null);
    const statuses: string[] = [];
    const result = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1, lastSequence: 8, output: "" },
      new AbortController().signal,
      { onProjection: p => statuses.push(p.status) },
      false,
    );
    expect(statuses.some(s => s.includes("Reconnecting to resident runner"))).toBe(true);
    expect(result).toMatchObject({ terminal: true, lastSequence: 9, summary: "existing result" });
    expect(mocks.loadRunEvents).toHaveBeenCalledTimes(2);
    expect(mocks.loadRunEvents).toHaveBeenCalledWith("r", 8, 1_000);
    expect(mocks.daemonCancel).not.toHaveBeenCalled();
  });

  it("reports the tokens a run has used, with the time they were measured", async () => {
    const usage = (input_tokens: number) => ({ input_tokens, output_tokens: 1, cached_input_tokens: 0, model_calls: 1, tool_calls: 0, cost_micros: null });
    mocks.loadRunEvents
      .mockResolvedValueOnce([
        { sequence: 1, occurred_at_ms: 10, event: { type: "usage_recorded", payload: { usage: usage(5), context: { messages_tokens: 5 } } } },
        { sequence: 2, occurred_at_ms: 20, event: { type: "usage_recorded", payload: { usage: usage(7) } } },
      ] as RunEventEnvelopeWire[])
      .mockResolvedValueOnce([
        { sequence: 3, occurred_at_ms: 30, event: { type: "model_delta", payload: { message_id: "m", channel: "assistant", text: "Hi" } } },
      ] as RunEventEnvelopeWire[])
      .mockResolvedValue([
        { sequence: 4, occurred_at_ms: 40, event: { type: "completed", payload: { summary: null, result_artifact_ids: [], usage: usage(9) } } },
      ] as unknown as RunEventEnvelopeWire[]);
    mocks.getRun.mockResolvedValueOnce({ status: "running" } as RunRecord)
      .mockResolvedValueOnce({ status: "running" } as RunRecord)
      .mockResolvedValue({ status: "succeeded" } as RunRecord);
    mocks.ingressTurnShow.mockResolvedValue(null);
    const seen: Array<[number, number]> = [];
    const contexts: unknown[] = [];
    await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1, lastSequence: 0, output: "" },
      new AbortController().signal,
      { onProjection: () => {}, onUsage: (_run, total, atMs) => seen.push([total.input_tokens, atMs]), onContext: (context) => contexts.push(context) },
    );
    expect(seen).toEqual([[7, 20], [9, 40]]);
    // The later measurements say nothing about the context, which stays as it was.
    expect(contexts).toEqual([{ messages_tokens: 5 }]);
  });

  it("says who used what once another provider has taken over, also after a restart", async () => {
    const usage = (input_tokens: number) => ({ input_tokens, output_tokens: 0, cached_input_tokens: 0, model_calls: 1, tool_calls: 0, cost_micros: null });
    const used = (sequence: number, input_tokens: number) => ({ sequence, occurred_at_ms: sequence * 10, event: { type: "usage_recorded", payload: { usage: usage(input_tokens) } } });
    const recovery = { kind: "alternate_target", from: "OpenAI · gpt", to: "Other · small", reason: "500" };
    mocks.loadRunEvents
      // All of it can come at once.
      .mockResolvedValueOnce([used(1, 7), { sequence: 2, occurred_at_ms: 20, event: { type: "recovery_attempted", payload: recovery } }, used(3, 9)] as RunEventEnvelopeWire[])
      .mockRejectedValue(new Error("the app closes"));
    mocks.getRun.mockResolvedValue({ status: "running" } as RunRecord);
    const seen: unknown[] = [];
    const onUsage = (_run: RunRecord, total: { input_tokens: number }, _atMs: number, by?: string) => seen.push([total.input_tokens, by]);
    const start = { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1, lastSequence: 0, output: "" };
    const app = new AbortController();
    let link: ActiveDaemonDesktopTurn = start;
    const statuses: string[] = [];
    void watchDaemonDesktopTurn(start, app.signal, {
      onProjection: ({ status }) => statuses.push(status), onUsage, onLinkChanged: (changed) => { link = changed; },
    }, false);
    await vi.waitFor(() => expect(seen).toEqual([[7, undefined], [9, "Other · small"]]));
    expect(statuses).toContain("Going on with Other · small…");
    app.abort();

    mocks.loadRunEvents.mockReset().mockResolvedValue([used(4, 12)] as RunEventEnvelopeWire[]);
    mocks.getRun.mockResolvedValue({ status: "succeeded" } as RunRecord);
    mocks.ingressTurnShow.mockResolvedValue(null);
    await watchDaemonDesktopTurn(link, new AbortController().signal, { onProjection: () => {}, onUsage });
    expect(seen[seen.length - 1]).toEqual([12, "Other · small"]);
  });

  it("refuses to fabricate a missing daemon run after reconnect", async () => {
    mocks.getRun.mockResolvedValue(null);
    mocks.loadRunEvents.mockResolvedValue([]);
    const projection = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "missing", assistantIndex: 0,
        lastSequence: 0, output: "" },
      new AbortController().signal, { onProjection: () => undefined }, false,
    );
    expect(projection).toMatchObject({
      terminal: true, terminalStatus: "needs_reconciliation",
      error: expect.stringContaining("automatic recovery is impossible"),
    });
    expect(mocks.daemonCancel).not.toHaveBeenCalled();
  });

  it("detects missing sequence numbers without combining partial model output", async () => {
    mocks.getRun.mockResolvedValue({ status: "running" } as RunRecord);
    mocks.loadRunEvents.mockResolvedValue([
      { sequence: 12, event: { type: "model_delta",
        payload: { channel: "assistant", text: "unsafe splice" } } },
    ] as RunEventEnvelopeWire[]);
    const projection = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 0,
        lastSequence: 7, output: "prior" },
      new AbortController().signal, { onProjection: () => undefined }, false,
    );
    expect(projection.terminalStatus).toBe("needs_reconciliation");
    expect(projection.error).toContain("expected 8, received 12");
    expect(projection.output).toBe("prior");
    expect(mocks.daemonCancel).not.toHaveBeenCalled();
  });

  it("refuses an interior ledger hole even when the first event is contiguous", async () => {
    mocks.getRun.mockResolvedValue({ status: "running", lastSequence: 3 } as RunRecord);
    mocks.loadRunEvents.mockResolvedValue([
      { sequence: 1, event: { type: "model_delta",
        payload: { channel: "assistant", text: "partial" } } },
      { sequence: 3, event: { type: "completed", payload: { summary: "lost seq two" } } },
    ] as RunEventEnvelopeWire[]);
    const projection = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1,
        lastSequence: 0, output: "" },
      new AbortController().signal, { onProjection: () => undefined }, false,
    );
    expect(projection).toMatchObject({
      terminal: true, terminalStatus: "needs_reconciliation",
      output: "", error: expect.stringContaining("expected 2, received 3"),
    });
    expect(mocks.daemonCancel).not.toHaveBeenCalled();
  });

  it("does not truncate a terminal answer at the first 1000-event page", async () => {
    const firstPage = Array.from({ length: 1_000 }, (_, i) => ({
      sequence: i + 1,
      event: { type: "model_delta",
        payload: { channel: "assistant", text: "x" } },
    })) as RunEventEnvelopeWire[];
    const finalPage = [
      { sequence: 1_001, event: { type: "model_delta",
        payload: { channel: "assistant", text: "FINAL" } } },
      { sequence: 1_002, event: { type: "completed",
        payload: { summary: "whole answer", result_artifact_ids: [] } } },
    ] as RunEventEnvelopeWire[];
    mocks.getRun.mockResolvedValue({
      status: "succeeded", lastSequence: 1_002,
    } as RunRecord);
    mocks.loadRunEvents.mockResolvedValueOnce(firstPage)
      .mockResolvedValueOnce(finalPage);
    mocks.ingressTurnShow.mockResolvedValue(null);
    const projections: DaemonTurnProjection[] = [];
    const projection = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 0,
        lastSequence: 0, output: "" },
      new AbortController().signal,
      { onProjection: p => projections.push(p) }, false,
    );
    expect(projection.output).toBe("x".repeat(1_000) + "FINAL");
    expect(projection.terminalStatus).toBe("succeeded");
    expect(projection.lastSequence).toBe(1_002);
    expect(mocks.loadRunEvents).toHaveBeenNthCalledWith(2, "r", 1_000, 1_000);
    expect(projections[0].terminal).toBe(false);
    expect(projections[projections.length - 1]?.terminal).toBe(true);
    expect(mocks.daemonCancel).not.toHaveBeenCalled();
  });

  it("retries an empty event page when run metadata advanced concurrently", async () => {
    mocks.getRun.mockResolvedValue({ status: "succeeded", lastSequence: 1 } as RunRecord);
    mocks.loadRunEvents
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([
        { sequence: 1, event: { type: "model_delta",
          payload: { channel: "assistant", text: "from the journal" } } },
      ] as RunEventEnvelopeWire[]);
    mocks.ingressTurnShow.mockResolvedValue(null);
    const projection = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1,
        lastSequence: 0, output: "" },
      new AbortController().signal, { onProjection: () => undefined }, false,
    );
    expect(projection).toMatchObject({
      terminal: true, terminalStatus: "succeeded",
      output: "from the journal", lastSequence: 1,
    });
    expect(mocks.loadRunEvents).toHaveBeenCalledTimes(2);
  });

  it("fails closed when the journal reports events but no records can be read", async () => {
    mocks.getRun.mockResolvedValue({ status: "succeeded", lastSequence: 3 } as RunRecord);
    mocks.loadRunEvents.mockResolvedValue([]);
    const projection = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1,
        lastSequence: 0, output: "" },
      new AbortController().signal, { onProjection: () => undefined }, false,
    );
    expect(projection).toMatchObject({
      terminal: true, terminalStatus: "needs_reconciliation",
      error: expect.stringContaining("received no events"),
    });
    expect(mocks.loadRunEvents).toHaveBeenCalledTimes(2);
  });

  it("renders approval, pause and reconciliation from authoritative run state", () => {
    const link = {
      steps: [],
      checkpoints: [],
      output: "", status: "running", terminal: false, terminalStatus: null,
      error: null, summary: null, lastSequence: 0,
    } as DaemonTurnProjection;
    expect(projectDaemonTurnEvents(link, [], {
      status: "waiting_for_permission",
    } as RunRecord).status).toMatch(/approval/i);
    expect(projectDaemonTurnEvents(link, [], {
      status: "paused",
    } as RunRecord).status).toMatch(/paused/i);
    expect(projectDaemonTurnEvents(link, [], {
      status: "needs_reconciliation",
    } as RunRecord)).toMatchObject({
      terminal: true, terminalStatus: "needs_reconciliation",
      error: expect.stringContaining("ambiguous outcome"),
    });
  });

  it("still knows after a restart what a run waits for", async () => {
    const events = [
      { run_id: "r", sequence: 1, event: { type: "tool_proposed", payload: { tool_call_id: "c", tool_name: "write_file", arguments: { value: { path: "a.txt" } } } } },
      { run_id: "r", sequence: 2, event: { type: "permission_requested", payload: {
        request_id: "p", tool_call_id: "c", tool_name: "write_file", operation_sha256: "sha", expires_at_ms: Date.now() + 60_000, detail: "?", risk_level: null } } },
      { run_id: "r", sequence: 3, event: { type: "awaiting_approval", payload: { request_id: "p", reason: "No interactive approval channel is available" } } },
    ];
    mocks.loadRunEvents.mockImplementation(async (_run: string, after: number) => events.filter(({ sequence }) => sequence > after) as RunEventEnvelopeWire[]);
    mocks.getRun.mockResolvedValue({ status: "waiting_for_permission", lastSequence: 3 } as RunRecord);
    const watch = (link: ActiveDaemonDesktopTurn) => {
      const controller = new AbortController();
      return watchDaemonDesktopTurn(link, controller.signal, { onProjection: () => controller.abort() }, false);
    };
    const approval = { runId: "r", requestId: "p", operationSha256: "sha", tool: "write_file", args: '{"path":"a.txt"}', question: "?", sensitive: false };
    const link = { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1, lastSequence: 0, output: "" };
    expect((await watch(link)).approval).toMatchObject(approval);
    const saved = loadActiveDaemonTurns().find(({ runId }) => runId === "r")!;
    expect(saved.lastSequence).toBe(3);
    expect((await watch(saved)).approval).toMatchObject(approval);
    removeActiveDaemonTurn("r");
  });

  it("detaches a recovered observer without cancelling daemon-owned execution", async () => {
    const controller = new AbortController();
    controller.abort();
    const projection = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1, lastSequence: 0, output: "" },
      controller.signal,
      { onProjection: () => undefined },
      false,
    );
    expect(projection.terminal).toBe(false);
    expect(mocks.daemonCancel).not.toHaveBeenCalled();
    expect(mocks.loadRunEvents).not.toHaveBeenCalled();
  });

  it("allows two read-only observers to replay the same run without reexecuting", async () => {
    mocks.loadRunEvents.mockResolvedValue([
      { sequence: 1, event: { type: "model_delta", payload: { channel: "assistant", text: "hello" } } },
      { sequence: 2, event: { type: "completed", payload: { summary: "done" } } },
    ] as RunEventEnvelopeWire[]);
    mocks.getRun.mockResolvedValue({ status: "succeeded" } as RunRecord);
    mocks.ingressTurnShow.mockResolvedValue(null);
    const link = { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1, lastSequence: 0, output: "" };
    const projections: DaemonTurnProjection[] = [];
    const [one, two] = await Promise.all([
      watchDaemonDesktopTurn(link, new AbortController().signal,
        { onProjection: p => projections.push(p) }, false),
      watchDaemonDesktopTurn(link, new AbortController().signal,
        { onProjection: p => projections.push(p) }, false),
    ]);
    expect(one).toMatchObject({ terminal: true, output: "hello", lastSequence: 2 });
    expect(two).toMatchObject({ terminal: true, output: "hello", lastSequence: 2 });
    expect(projections).toHaveLength(2);
    expect(mocks.daemonCancel).not.toHaveBeenCalled();
  });

  it("routes an abort to daemon cancellation while still consuming the terminal ledger event", async () => {
    const cancelled = {
      sequence: 2,
      event: { type: "cancelled", payload: { reason: "Stopped from desktop chat" } },
    } as RunEventEnvelopeWire;
    mocks.loadRunEvents.mockResolvedValue([
      { sequence: 1, event: { type: "queued", payload: { queue: "fixture" } } },
      cancelled,
    ] as RunEventEnvelopeWire[]);
    mocks.getRun.mockResolvedValue({ status: "cancelled" } as RunRecord);
    const controller = new AbortController();
    controller.abort();
    const projections: DaemonTurnProjection[] = [];
    const final = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1, lastSequence: 0, output: "" },
      controller.signal,
      { onProjection: (projection) => projections.push(projection) },
    );
    expect(mocks.daemonCancel).toHaveBeenCalledWith("r", "Stopped from desktop chat");
    expect(final).toMatchObject({ terminal: true, terminalStatus: "cancelled", lastSequence: 2 });
    expect(projections).toHaveLength(1);
  });
});

/**
 * What the surface does when a turn's workspace-mutation contract is not met.
 *
 * It reads. The correction is a durable run the backend decided on and submitted;
 * the only thing here is which run to display, which is the whole of the
 * ownership boundary this file is on the wrong side of if it ever grows an
 * `attemptStream`.
 */
describe("following the durable correction of an unmet contract", () => {
  const memory = new Map<string, string>();

  const contracted = (overrides: Partial<IngressTurn> = {}): IngressTurn => ({
    ingress_id: "ingr-1",
    source: "desktop",
    source_account_id: "s",
    account_label: null,
    source_event_id: "t",
    session_key: "desktop:s",
    state: "queued",
    attempts: 1,
    last_error: null,
    execution_version: 1,
    execution_digest: "d".repeat(64),
    mutation_required: true,
    mutation_state: null,
    mutation_detail: null,
    parent_ingress_id: null,
    continuation_kind: null,
    continuation_attempt: 0,
    job_id: "ingress-1",
    run_id: "r",
    run_state: "succeeded",
    run_error: null,
    created_at_ms: 1,
    updated_at_ms: 1,
    ...overrides,
  });

  beforeEach(() => {
    memory.clear();
    mocks.loadRunEvents.mockReset();
    mocks.getRun.mockReset();
    mocks.ingressTurnShow.mockReset();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => memory.get(key) ?? null,
      setItem: (key: string, value: string) => { memory.set(key, value); },
      removeItem: (key: string) => { memory.delete(key); },
      clear: () => memory.clear(),
      key: () => null,
      length: 0,
    });
  });

  /** Terminal runs whose output is whatever each run id is mapped to. */
  function terminalRuns(outputs: Record<string, string>): void {
    mocks.loadRunEvents.mockImplementation(async (runId: string, after: number) =>
      after > 0
        ? []
        : [{
            sequence: 1,
            event: {
              type: "model_delta",
              payload: {
                message_id: runId,
                channel: "assistant",
                text: outputs[runId] ?? `output of ${runId}`,
              },
            },
          } as RunEventEnvelopeWire],
    );
    mocks.getRun.mockResolvedValue({ status: "succeeded" } as RunRecord);
  }

  it("switches to the corrective run and replaces the answer that changed nothing", async () => {
    terminalRuns({
      r: "here is a code block instead",
      "r-correction": "edited src/lib/a.ts",
    });
    mocks.ingressTurnShow
      .mockResolvedValueOnce({
        turn: contracted({ mutation_state: "corrected" }),
        continuations: [
          contracted({
            ingress_id: "ingr-2",
            parent_ingress_id: "ingr-1",
            continuation_kind: "mutation_correction",
            continuation_attempt: 1,
            mutation_state: null,
            run_id: "r-correction",
          }),
        ],
      })
      // The correction's own run reports a satisfied contract, so nothing
      // follows it.
      .mockResolvedValue({
        turn: contracted({ mutation_state: "satisfied" }),
        continuations: [],
      });

    const projections: DaemonTurnProjection[] = [];
    const final = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1, lastSequence: 0, output: "", source: "desktop" },
      new AbortController().signal,
      { onProjection: (projection) => projections.push(projection) },
    );

    // The corrective run's output is what the operator ends up with; the
    // chat-only answer is gone rather than left looking like a completed edit.
    expect(final.output).not.toContain("code block");
    // And exactly one link is retained, pointing at the run being watched.
    expect(loadActiveDaemonTurns()).toEqual([
      expect.objectContaining({ runId: "r-correction", turnId: "t" }),
    ]);
    expect(projections.some((projection) => projection.status.includes("workspace change"))).toBe(true);
  });

  it("reports an unmet contract in place of an answer that claimed a change", async () => {
    terminalRuns({ r: "done! I updated the file." });
    mocks.ingressTurnShow.mockResolvedValue({
      turn: contracted({
        mutation_state: "unmet",
        mutation_detail: "No files changed. A requested file edit was not applied: Permission denied",
      }),
      continuations: [],
    });

    const final = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1, lastSequence: 0, output: "", source: "desktop" },
      new AbortController().signal,
      { onProjection: () => {} },
    );

    expect(final.output).toBe("");
    expect(final.error).toContain("Permission denied");
    expect(final.terminalStatus).toBe("failed");
  });

  it("leaves a turn that promised nothing exactly as its run left it", async () => {
    terminalRuns({ r: "here is the explanation" });
    mocks.ingressTurnShow.mockResolvedValue({
      turn: contracted({ mutation_required: false }),
      continuations: [],
    });

    const final = await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1, lastSequence: 0, output: "", source: "desktop" },
      new AbortController().signal,
      { onProjection: () => {} },
    );

    expect(final.output).toBe("here is the explanation");
    expect(final.error).toBeNull();
  });

  /** A run per entry: what it says, the step it takes, and how it ends. */
  function runs(entries: Record<string, { says: string; status: RunRecord["status"] }>): void {
    mocks.loadRunEvents.mockImplementation(async (runId: string, after: number) =>
      after > 0
        ? []
        : [
            { type: "checkpoint_linked", payload: { checkpoint_id: `of-${runId}`, kind: "workspace", label: "x", content_sha256: null } },
            { type: "model_delta", payload: { message_id: runId, channel: "assistant", text: entries[runId].says } },
            { type: "tool_proposed", payload: { tool_call_id: "call-1", tool_name: "read_file", arguments: { value: { path: runId } } } },
            { type: "tool_finished", payload: { tool_call_id: "call-1", outcome: "succeeded" } },
          ].map((event, index) => ({ sequence: index + 1, event }) as unknown as RunEventEnvelopeWire),
    );
    mocks.getRun.mockImplementation(async (runId: string) => ({ status: entries[runId].status }) as RunRecord);
  }
  const rest = (run: string, created: number): IngressTurn => contracted({
    ingress_id: `ingr-${run}`, parent_ingress_id: "ingr-1", continuation_kind: "resume",
    mutation_required: false, run_id: run, created_at_ms: created,
  });
  const watch = (runId = "r"): Promise<DaemonTurnProjection> => watchDaemonDesktopTurn(
    { sessionId: "s", turnId: "t", runId, assistantIndex: 1, lastSequence: 0, output: "", source: "desktop" },
    new AbortController().signal,
    { onProjection: () => {} },
  );

  it("adds the rest of a cut-off turn to what the turn had shown, over several interruptions", async () => {
    runs({
      r: { says: "I look.", status: "failed" },
      r2: { says: "Then I write.", status: "failed" },
      r3: { says: "Done.", status: "succeeded" },
    });
    mocks.ingressTurnShow.mockResolvedValue({
      turn: contracted({ mutation_required: false }),
      continuations: [rest("r2", 2), rest("r3", 3)],
    });

    const final = await watch();

    expect(final.output).toBe("I look.\n\nThen I write.\n\nDone.");
    expect(final.terminalStatus).toBe("succeeded");
    expect(final.error).toBeNull();
    expect(final.checkpoints).toEqual(["of-r", "of-r2", "of-r3"]);
    // Each run calls its first step "call-1", and each step keeps its place.
    expect(final.steps.map((step) => [step.id, step.outcome, step.at])).toEqual([
      ["r2/r/call-1", "succeeded", "I look.".length],
      ["r2/call-1", "succeeded", "I look.\n\nThen I write.".length],
      ["call-1", "succeeded", final.output.length],
    ]);
    expect(loadActiveDaemonTurns()).toEqual([expect.objectContaining({ runId: "r3", turnId: "t" })]);
  });

  it("follows no resumed run after one that was not cut off", async () => {
    runs({ r: { says: "Answer.", status: "cancelled" } });
    mocks.ingressTurnShow.mockResolvedValue({
      turn: contracted({ mutation_required: false }),
      continuations: [rest("r2", 2)],
    });
    expect((await watch()).output).toBe("Answer.");
  });

  it("does not go back from the last run to an earlier one", async () => {
    runs({ r3: { says: "Last.", status: "failed" } });
    mocks.ingressTurnShow.mockResolvedValue({
      turn: contracted({ mutation_required: false }),
      continuations: [rest("r2", 2), rest("r3", 3)],
    });
    expect((await watch("r3")).output).toBe("Last.");
  });

  it("does not chase a correction for a turn the operator stopped", async () => {
    terminalRuns({ r: "partial" });
    const controller = new AbortController();
    controller.abort();

    await watchDaemonDesktopTurn(
      { sessionId: "s", turnId: "t", runId: "r", assistantIndex: 1, lastSequence: 0, output: "", source: "desktop" },
      controller.signal,
      { onProjection: () => {} },
    );

    expect(mocks.ingressTurnShow).not.toHaveBeenCalled();
  });
});

describe("submitting one turn", () => {
  beforeEach(() => {
    mocks.daemonDesktopTurnSubmit.mockReset();
  });

  it("keeps the same turn id across a retried bridge call, so one send is one run", async () => {
    const queued = { job_id: "job-1", run_id: "run-1", state: "queued" };
    mocks.daemonDesktopTurnSubmit
      .mockRejectedValueOnce(new Error("the bridge timed out"))
      .mockResolvedValueOnce(queued);

    const recipe = { name: "desktop-turn-1" } as never;
    await expect(submitDaemonDesktopTurn("turn-1", recipe)).resolves.toEqual(queued);

    expect(mocks.daemonDesktopTurnSubmit).toHaveBeenCalledTimes(2);
    for (const call of mocks.daemonDesktopTurnSubmit.mock.calls) {
      // The dedupe identity is generated once, by the client, and reused. A
      // fresh id per attempt would turn one send into two runs.
      expect(call[0]).toMatchObject({ turnId: "turn-1", source: "desktop" });
    }
  });

  it("labels a finalized spoken utterance as a voice turn", async () => {
    mocks.daemonDesktopTurnSubmit.mockResolvedValue({ job_id: "j", run_id: "r", state: "queued" });
    await submitDaemonDesktopTurn("microphone-abc", { name: "desktop-microphone-abc" } as never, "voice");
    expect(mocks.daemonDesktopTurnSubmit).toHaveBeenCalledWith({
      turnId: "microphone-abc",
      recipe: { name: "desktop-microphone-abc" },
      source: "voice",
    });
  });

  it("surfaces the last failure once the attempts are spent", async () => {
    mocks.daemonDesktopTurnSubmit.mockRejectedValue(new Error("the runner is gone"));
    await expect(submitDaemonDesktopTurn("turn-1", { name: "x" } as never)).rejects.toThrow(
      "the runner is gone",
    );
    expect(mocks.daemonDesktopTurnSubmit).toHaveBeenCalledTimes(3);
  });
});
