import { beforeEach, describe, expect, it, vi } from "vitest";

/** Both runners run for real here, with the real request path, Privacy Firewall
 * and run recorder. Only the two stream clients and the native side are fake. */
const sent = vi.hoisted(() => ({ provider: vi.fn(), local: vi.fn() }));
const invokeMock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invokeMock(...args), isTauri: () => true }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("./providerClient", () => ({ streamProviderChat: (...args: unknown[]) => sent.provider(...args) }));
vi.mock("./llamaClient", async (original) => ({
  ...(await original<typeof import("./llamaClient")>()),
  streamChat: (...args: unknown[]) => sent.local(...args),
}));

import { runHeadlessAgent, type RunHeadlessAgentParams } from "./headlessAgentRunner";
import { cancelSideTask, runSideTask } from "./sideTaskRunner";
import { attemptSequence, failedBeforeContent, standInsForRunner } from "./targetRecovery";
import type { StreamEvent } from "./llamaClient";
import { providerModelTargetKey } from "./modelTargets";
import type { RunEventWire } from "./runProtocol";
import type { ResolvedTarget } from "./turnEngine";
import { useCostControlStore } from "../store/costControlStore";
import { useModelStore, type ModelInfo } from "../store/modelStore";
import { usePrivacyFirewallStore } from "../store/privacyFirewallStore";
import { useRoutingPolicyStore } from "../store/routingPolicyStore";
import { useSettingsStore } from "../store/settingsStore";
import { useSideTaskStore } from "../store/sideTaskStore";

type Answer = StreamEvent | Error;
/** One request's stream: what arrives, and the error that ends it, if any. */
async function* stream(...events: Answer[]): AsyncGenerator<StreamEvent> {
  for (const event of events) {
    if (event instanceof Error) throw event;
    yield event;
  }
}
const text = (content: string): StreamEvent => ({ type: "delta", content });
const usage: StreamEvent = { type: "usage", usage: { prompt_tokens: 7, completion_tokens: 3, total_tokens: 10 } };
const readFile: StreamEvent = {
  type: "tool_call",
  toolCall: { id: "call-1", type: "function", function: { name: "read_file", arguments: '{"path":"a.ts"}' } },
};
const down = new Error("503 Service Unavailable");

const provider = (id: string, label: string) =>
  ({ id, label, base_url: `https://${id}.example`, is_custom: false, has_key: true, is_extension: false });
const localModel = (name: string): ModelInfo => ({
  id: name, name, repo: "r", file: `${name}.gguf`, size_gb: 1, tool_calling: true, installed: true,
  path: `/models/${name}.gguf`, is_external: false, kind: "chat",
});
const qwen = localModel("Qwen");
const other = localModel("Other");

/** What the native side says; each test changes what it needs. */
let native: { llama: { status: string; port: number; model_path: string | null }; ollama: boolean[]; verdict: string };
let events: { runId: string; event: RunEventWire }[];
let specs: { run_id: string; task: string; target: { label: string } }[];

function useLocal(status: "starting" | "ready") {
  useModelStore.setState({ activeProvider: "local", active: qwen, llamaStatus: status, llamaError: null });
  native.llama = { status, port: 8090, model_path: qwen.path };
}
function nowReady(port = 8095) {
  native.llama = { status: "ready", port, model_path: qwen.path };
  useModelStore.setState({ llamaStatus: "ready" });
}
const localOnly = (taskClass: string) => [{
  id: "p", name: "Local only", enabled: true, taskClasses: [taskClass], preferredTargetKeys: [],
  requiresTools: false, sensitivity: "local_only", maxInputPerMillionUsd: null, maxOutputPerMillionUsd: null,
  maxTimeToFirstTokenMs: null,
}] as never;
const providersAsked = () => sent.provider.mock.calls.map(([id]) => id);
const recoveries = () => events.flatMap(({ event }) => (event.type === "recovery_attempted" ? [event.payload] : []));
/** A side task ends in the app first, and in its record right after. */
const endsWith = (type: string) => vi.waitFor(() => expect(events[events.length - 1].event.type).toBe(type));

beforeEach(() => {
  sent.provider.mockReset();
  sent.local.mockReset();
  events = [];
  specs = [];
  native = { llama: { status: "stopped", port: 8090, model_path: null }, ollama: [true], verdict: "allow" };
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (command: string, args: Record<string, never>) => {
    switch (command) {
      case "run_protocol_version": return 1;
      case "run_submit": specs.push(args.spec); return {};
      case "run_append_event": events.push(args as never); return {};
      case "privacy_firewall_preview": return { verdict: native.verdict, findings: [], redactedPreview: args.content };
      case "privacy_firewall_prepare_send": return { digest: "d", confirmationPhrase: "p", report: { findings: [] } };
      case "models_list_curated": return [];
      case "models_list_installed": return [qwen, other];
      case "llama_status": return native.llama;
      case "mlx_chat_status": return { running: false, port: 0, modelId: "", modelPath: "", vision: false };
      case "ollama_status": return { reachable: native.ollama.length > 1 ? native.ollama.shift() : native.ollama[0] };
      case "tool_read_file": return "1\tcode";
      default: return null;
    }
  });
  useModelStore.setState({
    installed: [qwen, other], active: null, llamaStatus: "stopped", llamaError: null, mlxChat: null,
    ollamaModels: [], ollamaReachable: false,
    providers: [provider("openai", "OpenAI"), provider("anthropic", "Anthropic"), provider("gemini", "Gemini")],
    providerModels: { openai: [{ id: "gpt" }], anthropic: [{ id: "claude" }], gemini: [{ id: "flash" }] },
    activeProvider: "provider", activeProviderId: "openai", activeProviderModel: "gpt", lastModelForProvider: {},
  });
  useRoutingPolicyStore.setState({ policies: [], lastDecision: null });
  useCostControlStore.setState({ entries: [], rates: {}, policy: { ...useCostControlStore.getState().policy } });
  useSettingsStore.setState({ autoFailoverEnabled: true });
  usePrivacyFirewallStore.setState({ pendingApproval: null });
  useSideTaskStore.setState({ tasks: {}, order: [] });
});

interface Outcome { state: string; text: string; runId: string; model?: string }
interface Run { done: Promise<Outcome>; cancel: () => void }

function headless(overrides: Partial<RunHeadlessAgentParams> = {}): Run {
  const controller = new AbortController();
  const done = runHeadlessAgent({
    runId: "run-1", signal: controller.signal, systemPrompt: "system", userMessage: "work", maxIterations: 5,
    executionSource: "test", toolProfile: "explore", durableRun: { task: "Task", instructions: null }, ...overrides,
  }).then(({ outcome, summary }) => ({ state: outcome, text: summary, runId: "run-1" }));
  return { done, cancel: () => controller.abort() };
}

function sideTask(): Run {
  const { id, turnId } = useSideTaskStore.getState().create({
    title: "Explain auth", prompt: "PRIVATE PROMPT", profile: "explore",
    source: { kind: "manual", label: "", excerpt: "" }, sessionId: "session-1", modelLabel: "pending",
  });
  const done = runSideTask(id).then(() => {
    const task = useSideTaskStore.getState().tasks[id];
    return { state: task.status, text: task.finalReport ?? task.error ?? "", runId: turnId, model: task.modelLabel };
  });
  return { done, cancel: () => cancelSideTask(id) };
}

describe.each([["a headless run", headless], ["a side task", sideTask]])("recovery of %s", (_name, start) => {
  it("asks one other provider after a failure before content, and records it in the run", async () => {
    sent.provider.mockImplementationOnce(() => stream(down)).mockImplementationOnce(() => stream(text("Done."), usage));

    const result = await start().done;

    expect(result).toMatchObject({ state: "completed", text: "Done." });
    expect(providersAsked()).toEqual(["openai", "anthropic"]);
    expect(specs[0]).toMatchObject({ run_id: result.runId, target: { label: "OpenAI · gpt" } });
    expect(events.every(({ runId }) => runId === result.runId)).toBe(true);
    expect(recoveries()).toEqual([
      { kind: "alternate_target", from: "OpenAI · gpt", to: "Anthropic · claude", reason: "503 Service Unavailable" },
    ]);
    await endsWith("completed");
    // The model that is selected in the app is the user's.
    expect(useModelStore.getState()).toMatchObject({ activeProviderId: "openai", activeProviderModel: "gpt" });
  });

  it("recovers once in a run, and stays on the new provider", async () => {
    sent.provider
      .mockImplementationOnce(() => stream(down))
      .mockImplementationOnce(() => stream(readFile, usage))
      .mockImplementationOnce(() => stream(new Error("down too")));

    expect(await start().done).toMatchObject({ state: "error", text: "down too" });
    expect(providersAsked()).toEqual(["openai", "anthropic", "anthropic"]);
    expect(recoveries()).toHaveLength(1);
    await endsWith("failed");
  });

  it("runs no tool twice when a later request fails", async () => {
    sent.provider
      .mockImplementationOnce(() => stream(readFile, usage))
      .mockImplementationOnce(() => stream(down))
      .mockImplementationOnce(() => stream(text("Done."), usage));

    expect(await start().done).toMatchObject({ state: "completed" });
    expect(events.filter(({ event }) => event.type === "tool_started")).toHaveLength(1);
    const resent = sent.provider.mock.calls[2][2] as { role: string }[];
    expect(resent.filter(({ role }) => role === "tool")).toHaveLength(1);
  });

  it.each([["text", text("Half an ans")], ["a tool call", readFile]])(
    "does not ask again once %s has arrived", async (_what, first) => {
      sent.provider.mockImplementation(() => stream(first, down));

      expect(await start().done).toMatchObject({ state: "error", text: "503 Service Unavailable" });
      expect(providersAsked()).toEqual(["openai"]);
      expect(recoveries()).toEqual([]);
      expect(events.some(({ event }) => event.type === "tool_started")).toBe(false);
    });

  it("does not switch when the user turned failover off", async () => {
    useSettingsStore.setState({ autoFailoverEnabled: false });
    sent.provider.mockImplementation(() => stream(down));

    expect(await start().done).toMatchObject({ state: "error" });
    expect(providersAsked()).toEqual(["openai"]);
  });

  it("skips a provider whose model cannot call tools", async () => {
    useModelStore.setState({
      providerModels: { openai: [{ id: "gpt" }], anthropic: [{ id: "claude", tool_calling: false }], gemini: [{ id: "flash" }] },
    });
    sent.provider.mockImplementationOnce(() => stream(down)).mockImplementationOnce(() => stream(text("Done."), usage));

    await start().done;
    expect(providersAsked()).toEqual(["openai", "gemini"]);
  });

  it("does not switch to another provider under a local-only policy", async () => {
    // Turned on while the first request was out, which had been allowed until then.
    sent.provider.mockImplementation(() => {
      useRoutingPolicyStore.setState({ policies: localOnly("subagent_explore") });
      return stream(down);
    });

    expect(await start().done).toMatchObject({ state: "error", text: "503 Service Unavailable" });
    expect(providersAsked()).toEqual(["openai"]);
  });

  it("does not take blocked content to another provider", async () => {
    native.verdict = "block";
    const run = start();
    await vi.waitFor(() => expect(usePrivacyFirewallStore.getState().pendingApproval).not.toBeNull());
    await usePrivacyFirewallStore.getState().resolveDecision("switch_local");

    const result = await run.done;
    expect(result.state).toBe("error");
    expect(result.text).toContain("Privacy Firewall");
    expect(sent.provider).not.toHaveBeenCalled();
    expect(recoveries()).toEqual([]);
  });

  it("waits for a local model that is still starting, and asks it where it is then", async () => {
    useLocal("starting");
    sent.local.mockImplementation(() => stream(text("Done."), usage));

    const run = start();
    await vi.waitFor(() => expect(recoveries()).toHaveLength(1));
    expect(sent.local).not.toHaveBeenCalled();
    nowReady(8095);

    expect(await run.done).toMatchObject({ state: "completed", text: "Done." });
    expect(sent.local.mock.calls.map(([url]) => url)).toEqual(["http://127.0.0.1:8095"]);
    expect(recoveries()[0]).toMatchObject({ kind: "local_readiness", reason: "Qwen was still starting." });
    expect(recoveries()[0].from).toBe(recoveries()[0].to);
  });

  it("gives the reason when the local model fails to start, and asks no cloud provider", async () => {
    useLocal("starting");
    const run = start();
    await vi.waitFor(() => expect(recoveries()).toHaveLength(1));
    useModelStore.setState({ llamaStatus: "error", llamaError: "out of memory" });

    expect(await run.done).toMatchObject({ state: "error", text: "Qwen failed to start: out of memory" });
    expect(sent.local).not.toHaveBeenCalled();
    expect(sent.provider).not.toHaveBeenCalled();
    await endsWith("failed");
  });

  it("does not believe a late \"ready\" that is about another model", async () => {
    useLocal("starting");
    const run = start();
    await vi.waitFor(() => expect(recoveries()).toHaveLength(1));
    native.llama = { status: "ready", port: 8095, model_path: other.path };
    useModelStore.setState({ llamaStatus: "ready" });

    expect(await run.done).toMatchObject({ state: "error", text: "Qwen is no longer loaded in a local runtime." });
    expect(sent.local).not.toHaveBeenCalled();
  });

  it("does not move to another local model that the user starts meanwhile", async () => {
    useLocal("starting");
    const run = start();
    await vi.waitFor(() => expect(recoveries()).toHaveLength(1));
    useModelStore.setState({ active: other });

    expect(await run.done).toMatchObject({ state: "error", text: "Another local model was started instead of Qwen." });
    expect(sent.local).not.toHaveBeenCalled();
  });

  it("asks a ready local model again only if it was not reachable", async () => {
    useLocal("ready");
    sent.local
      .mockImplementationOnce(() => stream(new Error("llama-server request failed (503 Service Unavailable): Loading model")))
      .mockImplementationOnce(() => stream(text("Done."), usage));
    expect(await start().done).toMatchObject({ state: "completed" });
    expect(sent.local).toHaveBeenCalledTimes(2);

    sent.local.mockReset();
    sent.local.mockImplementation(() => stream(new Error("llama-server request failed (400 Bad Request): context")));
    expect(await start().done).toMatchObject({ state: "error" });
    expect(sent.local).toHaveBeenCalledTimes(1);
    expect(sent.provider).not.toHaveBeenCalled();
  });

  it("waits for Ollama to answer", async () => {
    useModelStore.setState({
      activeProvider: "ollama", activeOllamaModel: "llama3", ollamaReachable: true,
      ollamaModels: [{ name: "llama3", size_bytes: 1, is_cloud: false, tool_calling: true, vision: false }] as never,
    });
    native.ollama = [false, true];
    sent.local
      .mockImplementationOnce(() => stream(new TypeError("Failed to fetch")))
      .mockImplementationOnce(() => stream(text("Done."), usage));

    expect(await start().done).toMatchObject({ state: "completed" });
    expect(recoveries()[0]).toMatchObject({ kind: "local_readiness", to: "Ollama · llama3" });
  });

  it("can be stopped while it waits", async () => {
    useLocal("starting");
    const run = start();
    await vi.waitFor(() => expect(recoveries()).toHaveLength(1));
    run.cancel();

    expect(await run.done).toMatchObject({ state: "cancelled" });
    await endsWith("cancelled");
    expect(sent.local).not.toHaveBeenCalled();
  });
});

describe.each([["a headless run", headless], ["a side task", sideTask]])("the first model of %s under a local-only policy", (_name, start) => {
  const ollama = (name: string, is_cloud = false) =>
    ({ name, size_bytes: 1, is_cloud, tool_calling: true, vision: false, modified_at: "2026-12-01T00:00:00Z" });

  it("sends nothing if there is no local model, and says what to do", async () => {
    useRoutingPolicyStore.setState({ policies: localOnly("subagent_explore") });

    const result = await start().done;

    expect(result.state).toBe("error");
    expect(result.text).toContain("requires local execution");
    expect(sent.provider).not.toHaveBeenCalled();
    expect(sent.local).not.toHaveBeenCalled();
  });

  it("gives the work to a local model and leaves the selected one alone", async () => {
    useRoutingPolicyStore.setState({ policies: localOnly("subagent_explore") });
    useModelStore.setState({ ollamaModels: [ollama("big:cloud", true), ollama("qwen3")], ollamaReachable: true });
    sent.local.mockImplementation(() => stream(text("Done."), usage));

    expect(await start().done).toMatchObject({ state: "completed", text: "Done." });
    expect(sent.provider).not.toHaveBeenCalled();
    expect(sent.local).toHaveBeenCalledTimes(1);
    expect(specs[0].target.label).toContain("qwen3");
    expect(events.find(({ event }) => event.type === "routing_decided")?.event).toMatchObject({
      payload: { policy_name: "Local only", changed_from_active: true },
    });
    expect(useModelStore.getState()).toMatchObject({ activeProviderId: "openai", activeProviderModel: "gpt" });
  });

  it("does not take an Ollama cloud model for a local one", async () => {
    useRoutingPolicyStore.setState({ policies: localOnly("subagent_explore") });
    useModelStore.setState({ ollamaModels: [ollama("big:cloud", true)], ollamaReachable: true, activeProvider: "ollama", activeOllamaModel: "big:cloud" });

    expect((await start().done).text).toContain("requires local execution");
    expect(sent.local).not.toHaveBeenCalled();
  });

  it("sends no further request once the policy is turned on during the run", async () => {
    sent.provider.mockImplementation(() => {
      useRoutingPolicyStore.setState({ policies: localOnly("subagent_explore") });
      return stream(readFile, usage);
    });

    const result = await start().done;

    expect(result.state).toBe("error");
    expect(result.text).toContain("requires local execution");
    expect(sent.provider).toHaveBeenCalledTimes(1);
  });

  it("waits for a selected local model that is still starting", async () => {
    useRoutingPolicyStore.setState({ policies: localOnly("subagent_explore") });
    useLocal("starting");
    sent.local.mockImplementation(() => stream(text("Done."), usage));

    const run = start();
    await vi.waitFor(() => expect(recoveries()).toHaveLength(1));
    nowReady();

    expect(await run.done).toMatchObject({ state: "completed" });
    expect(sent.provider).not.toHaveBeenCalled();
  });

  it("says nothing about work of another class", async () => {
    useRoutingPolicyStore.setState({ policies: localOnly("subagent_code") });
    sent.provider.mockImplementation(() => stream(text("Done."), usage));

    expect(await start().done).toMatchObject({ state: "completed" });
    expect(providersAsked()).toEqual(["openai"]);
  });
});

it("refuses a run about the selected model instead of giving it to a local one", async () => {
  useRoutingPolicyStore.setState({ policies: localOnly("subagent_explore") });
  useModelStore.setState({
    ollamaModels: [{ name: "qwen3", size_bytes: 1, is_cloud: false, tool_calling: true, vision: false, modified_at: "2026-12-01T00:00:00Z" }],
    ollamaReachable: true,
  });

  expect(await headless({ sameModelOnly: true }).done).toMatchObject({ state: "error" });
  expect(sent.provider).not.toHaveBeenCalled();
  expect(sent.local).not.toHaveBeenCalled();
});

describe("a side task's record", () => {
  it("shows the model that answered and keeps the prompt and the report out of the ledger", async () => {
    sent.provider
      .mockImplementationOnce(() => stream(down))
      .mockImplementationOnce(() => stream(text("PRIVATE REPORT"), usage));

    expect((await sideTask().done).model).toContain("claude");
    expect(specs[0].task).toBe("Side task: Explain auth");
    expect(JSON.stringify([specs, events])).not.toContain("PRIVATE");
  });
});

it("keeps the model of a run that is compared with another", async () => {
  sent.provider.mockImplementation(() => stream(down));
  expect(await headless({ sameModelOnly: true }).done).toMatchObject({ state: "error" });
  expect(providersAsked()).toEqual(["openai"]);
});

describe("a headless run with a frozen budget", () => {
  it("counts the failed request as all that was sent, and checks the budget again", async () => {
    sent.provider.mockImplementationOnce(() => stream(down)).mockImplementationOnce(() => stream(text("Done."), usage));
    const onUsage = vi.fn(async () => {});
    const beforeModelRequest = vi.fn(async () => {});

    expect(await headless({ onUsage, beforeModelRequest }).done).toMatchObject({ state: "completed" });
    expect(onUsage.mock.calls).toEqual([["run-1-0-failed", expect.any(Number), 0], ["run-1-0", 7, 3]]);
    expect((onUsage.mock.calls as unknown[][])[0][1]).toBeGreaterThan(0);
    expect(beforeModelRequest).toHaveBeenCalledTimes(2);
  });

  it("sends nothing more when the budget is used up", async () => {
    sent.provider.mockImplementation(() => stream(down));
    const beforeModelRequest = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValue(new Error("Budget exhausted."));

    expect(await headless({ onUsage: async () => {}, beforeModelRequest }).done)
      .toMatchObject({ state: "error", text: "Budget exhausted." });
    expect(providersAsked()).toEqual(["openai"]);
    expect(recoveries()).toEqual([]);
  });

  it("names the failure and not the missing token count", async () => {
    useSettingsStore.setState({ autoFailoverEnabled: false });
    sent.provider.mockImplementation(() => stream(down));
    expect(await headless({ onUsage: async () => {} }).done).toMatchObject({ text: "503 Service Unavailable" });
  });
});

it("gives a run with pictures only to a provider that can see them", async () => {
  useModelStore.setState({
    activeProviderModel: "gpt-4o",
    providerModels: { openai: [{ id: "gpt-4o" }], anthropic: [{ id: "text-only" }], gemini: [{ id: "gemini-2.5-flash" }] },
  });
  sent.provider.mockImplementationOnce(() => stream(down)).mockImplementationOnce(() => stream(text("Done."), usage));

  await headless({ userContent: [{ type: "image_url", image_url: { url: "data:image/png;base64,AA" } }] }).done;
  expect(providersAsked()).toEqual(["openai", "gemini"]);
});

describe("the chat's attempt order", () => {
  const openai = { kind: "provider", providerId: "openai", model: "gpt" } as const;
  const anthropic = { kind: "provider", providerId: "anthropic", model: "claude" } as const;
  const gemini = { kind: "provider", providerId: "gemini", model: "flash" } as const;
  const local = { kind: "local", baseUrl: "http://127.0.0.1:8090", modelLabel: "Qwen" } as const;
  const order = (overrides: Partial<Parameters<typeof attemptSequence>[0]> = {}) =>
    attemptSequence({ primary: openai, policySequence: null, requireVision: false, failoverEnabled: true, ...overrides });

  it("is the active provider, then every other one", () => {
    expect(order()).toEqual([openai, anthropic, gemini]);
    expect(order({ primary: gemini })).toEqual([gemini, openai, anthropic]);
  });

  it("is only the active target for a local model, or with failover off", () => {
    expect(order({ primary: local })).toEqual([local]);
    expect(order({ failoverEnabled: false, policySequence: [gemini, openai] })).toEqual([openai]);
  });

  it("is the order of a matched policy", () => {
    expect(order({ policySequence: [gemini, openai] })).toEqual([gemini, openai]);
  });

  it("goes on only after a failure before content", () => {
    const attempt = { content: "", toolCalls: [], streamError: "down", contentStarted: false };
    expect(failedBeforeContent(attempt)).toBe(true);
    expect(failedBeforeContent({ ...attempt, contentStarted: true })).toBe(false);
    expect(failedBeforeContent({ ...attempt, streamError: null })).toBe(false);
  });
});

describe("who may take over a turn in the resident runner", () => {
  const openai: ResolvedTarget = { kind: "provider", providerId: "openai", model: "gpt" };
  const gemini: ResolvedTarget = { kind: "provider", providerId: "gemini", model: "flash" };
  const ollama: ResolvedTarget = { kind: "ollama", baseUrl: "http://127.0.0.1:11434", model: "qwen" };
  const standIns = (policySequence: ResolvedTarget[] | null = null, primary: ResolvedTarget = openai) =>
    standInsForRunner({ primary, policySequence })
      .map(({ snapshot, ...rest }) => ({ name: `${snapshot.label} ${snapshot.displayName}`, ...rest }));
  const names = (...args: Parameters<typeof standIns>) => standIns(...args).map(({ name }) => name);

  it("lists the other providers with what the runner cannot know about their models", () => {
    useModelStore.setState({
      providerModels: {
        openai: [{ id: "gpt" }, { id: "gpt-old" }],
        anthropic: [{ id: "claude", context_length: 200_000, vision: true }],
        gemini: [{ id: "flash", vision: false }, { id: "pro", vision: true }],
      },
    });
    useModelStore.getState().setEffortForTarget(providerModelTargetKey("anthropic", "claude"), "high");
    expect(standIns()).toEqual([
      { name: "Anthropic claude", pictures: true, effort: "high", limitTokens: 200_000 },
      // Its usual model, and one for a turn that has pictures by then.
      { name: "Gemini flash", pictures: false, effort: null, limitTokens: null },
      { name: "Gemini pro", pictures: true, effort: null, limitTokens: null },
    ]);
  });

  it("keeps the order of a dispatch policy, without the provider that failed or a local model", () => {
    expect(names([openai, ollama, gemini])).toEqual(["Gemini flash"]);
  });

  it("leaves out a model that is known to call no tools", () => {
    useModelStore.setState({
      providerModels: { openai: [{ id: "gpt" }], anthropic: [{ id: "claude", tool_calling: false }], gemini: [{ id: "flash" }] },
    });
    expect(names()).toEqual(["Gemini flash"]);
  });

  it("lists nobody while the setting is off, for a local model, or under a local-only policy", () => {
    expect(names()).toEqual(["Anthropic claude", "Gemini flash"]);
    expect(names(null, ollama)).toEqual([]);
    useRoutingPolicyStore.setState({ policies: localOnly("chat") });
    expect(names()).toEqual([]);
    useRoutingPolicyStore.setState({ policies: [] });
    useSettingsStore.setState({ autoFailoverEnabled: false });
    expect(names()).toEqual([]);
  });
});
