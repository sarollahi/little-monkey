/** The resident runner gives the agents that a turn starts the turn's own model.
 * A local-only policy for their work must not be lost on the way there. */
import { beforeEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), submit: vi.fn(), watch: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke, isTauri: () => true }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("./daemonDesktopTurn", async (original) => ({
  ...(await original<object>()),
  daemonDesktopRoute: async () => "daemon",
  submitDaemonDesktopTurn: mocks.submit,
  watchDaemonDesktopTurn: mocks.watch,
}));

import { runAgentTurn } from "./agentLoop";
import type { RoutingTaskClass } from "./modelRouting";
import { useModelStore } from "../store/modelStore";
import { useRoutingPolicyStore } from "../store/routingPolicyStore";
import { useSessionStore } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";

const selectModel = (is_cloud: boolean) => useModelStore.setState({
  installed: [], active: null, llamaStatus: "stopped", providers: [], providerModels: {}, ollamaReachable: true,
  ollamaModels: [{ name: "m", size_bytes: 1, is_cloud, tool_calling: true, vision: false, modified_at: "now" }],
  activeProvider: "ollama", activeOllamaModel: "m",
});
const localOnlyFor = (taskClass: RoutingTaskClass) => useRoutingPolicyStore.getState()
  .addPolicy({ name: "Stay here", enabled: true, taskClasses: [taskClass], sensitivity: "local_only" });

async function subagentsOffered(): Promise<boolean> {
  useSessionStore.getState().newSession();
  await runAgentTurn(useSessionStore.getState().activeSessionId, "What does this do?");
  return mocks.submit.mock.calls[0][1].desktop_turn.tool_profile.subagents_enabled;
}

beforeEach(() => {
  mocks.invoke.mockReset().mockImplementation(async (command: string) =>
    command === "process_admit" ? { processId: "p-1" } : command.startsWith("rules") ? [] : undefined);
  mocks.submit.mockReset().mockResolvedValue({ job_id: "job-1", run_id: "run-1", state: "queued" });
  mocks.watch.mockReset().mockResolvedValue({
    output: "ok", status: "done", terminal: true, terminalStatus: "succeeded", error: null, summary: null, lastSequence: 1,
  });
  useSettingsStore.setState({ webToolsEnabled: false, memoryEnabled: false, subagentsEnabled: true });
  useRoutingPolicyStore.setState({ policies: [], lastDecision: null });
  selectModel(true);
});

it("offers agents to a cloud model without such a policy", async () => {
  expect(await subagentsOffered()).toBe(true);
});

it.each(["subagent_explore", "subagent_code"] as const)("offers a cloud model no agents if %s is local-only", async (taskClass) => {
  localOnlyFor(taskClass);
  expect(await subagentsOffered()).toBe(false);
});

it("offers them to a local model under the same policy", async () => {
  localOnlyFor("subagent_code");
  selectModel(false);
  expect(await subagentsOffered()).toBe(true);
});
