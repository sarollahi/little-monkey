/**
 * Counts what a turn in the resident runner used, in the same two places a
 * turn in this window is counted: the usage history and the spending ledger
 * the budget is checked against.
 */
import type { ContextSnapshotWire, ModelTargetSnapshotWire, RunRecord, UsageSnapshotWire } from "./runProtocol";
import { modelTargetToRunWire } from "./durableRun";
import { localModelTargetKey, ollamaModelTargetKey, providerModelTargetKey } from "./modelTargets";
import { currentTargetInventory } from "./targetRouting";
import { useModelStore } from "../store/modelStore";
import { useSessionStore } from "../store/sessionStore";
import { useUsageHistoryStore } from "../store/usageHistoryStore";
import { useUsageStore } from "../store/usageStore";
import { calculateUsageCostUsd, useCostControlStore } from "../store/costControlStore";

/** How the runner records a model on a local address: as a provider, because
 * its protocol has no kind of its own for one. */
const LOCAL_ENDPOINT = "local-openai-compatible";

/** Whether the run's requests go to a paid provider, which a budget can stop. */
export function usesProvider(target: ModelTargetSnapshotWire): boolean {
  return target.kind === "provider" && target.provider_id !== LOCAL_ENDPOINT;
}

/** The model's key and name as the rates and the usage page know them. */
function billedModel(target: ModelTargetSnapshotWire): { key: string; label: string; metered: boolean } {
  if (target.kind === "ollama") {
    return { key: ollamaModelTargetKey(target.model), label: `Ollama · ${target.model}`, metered: target.is_cloud };
  }
  if (target.kind === "provider" && target.provider_id !== LOCAL_ENDPOINT) {
    return {
      key: providerModelTargetKey(target.provider_id, target.model),
      label: `${target.provider_id} · ${target.model}`,
      metered: true,
    };
  }
  const id = target.kind === "provider" ? target.model : target.model_id;
  const name = useModelStore.getState().installed.find((model) => model.id === id)?.name ?? id;
  return { key: localModelTargetKey(id), label: name, metered: false };
}

/** The model that a run's record calls `name`. Its price is unknown once it is
 * no longer set up. */
function takeoverModel(name: string): ReturnType<typeof billedModel> {
  const target = currentTargetInventory().targets
    .map(modelTargetToRunWire)
    .find(({ kind, label }) => kind === "provider" && label === name);
  return target ? billedModel(target) : { key: name, label: name, metered: true };
}

/**
 * Adds what is new in `total`, which counts from the start of the run.
 *
 * New means: not in the ledger under this run yet. A run is replayed from its
 * first event when the app restarts or its message is rebuilt, so a counter
 * kept next to the replay would charge it again.
 */
export function recordRunUsage(sessionId: string, run: RunRecord, total: UsageSnapshotWire, atMs: number, takenOverBy?: string): void {
  const { run_id: runId, target, workspace } = run.spec;
  const costs = useCostControlStore.getState();
  let promptTokens = total.input_tokens;
  let completionTokens = total.output_tokens;
  for (const entry of costs.entries) {
    if (entry.runId !== runId) continue;
    promptTokens -= entry.usage.promptTokens;
    completionTokens -= entry.usage.completionTokens;
  }
  promptTokens = Math.max(0, promptTokens);
  completionTokens = Math.max(0, completionTokens);
  if (promptTokens + completionTokens === 0) return;

  const usage = { promptTokens, completionTokens, totalTokens: promptTokens + completionTokens };
  const { key, label, metered } = takenOverBy ? takeoverModel(takenOverBy) : billedModel(target);
  costs.recordUsage({
    occurredAtMs: atMs,
    targetKey: key,
    targetLabel: label,
    sessionId,
    runId,
    workspacePath: workspace?.roots.find((root) => root.root_id === workspace.primary_root_id)?.canonical_path ?? null,
    projectPath: useSessionStore.getState().sessions.find((session) => session.id === sessionId)?.workspacePath ?? null,
    usage,
    costUsd: metered ? calculateUsageCostUsd(costs.rates[key], usage) : 0,
  });
  useUsageHistoryStore.getState().recordUsage(label, usage);
}

/** Shows on the chat's meter what its latest prompt was made of. */
export function showContext(sessionId: string, context: ContextSnapshotWire): void {
  const parts = {
    instructions: context.instructions_tokens,
    tools: context.tools_tokens,
    connectedTools: context.connected_tools_tokens,
    messages: context.messages_tokens,
    toolResults: context.tool_results_tokens,
  };
  const totalTokens = Object.values(parts).reduce((sum, tokens) => sum + tokens, 0);
  // The last answer is part of `messages` by now, so there is nothing to add to it.
  useUsageStore.getState().setUsage(sessionId, {
    promptTokens: totalTokens,
    completionTokens: 0,
    totalTokens,
    context: { ...parts, limit: context.limit_tokens },
  });
}
