// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: () => Promise.resolve([]), isTauri: () => false }));

import { recordRunUsage } from "./backgroundUsage";
import { providerModelTargetKey } from "./modelTargets";
import type { ModelTargetSnapshotWire, RunRecord } from "./runProtocol";
import { useCostControlStore } from "../store/costControlStore";
import { useModelStore } from "../store/modelStore";
import { useUsageHistoryStore } from "../store/usageHistoryStore";

const cloud = { kind: "provider", provider_id: "acme", model: "big" } as ModelTargetSnapshotWire;
const run = (run_id: string, target = cloud) => ({
  spec: {
    run_id,
    target,
    workspace: { primary_root_id: "a", roots: [{ root_id: "b", canonical_path: "/other" }, { root_id: "a", canonical_path: "/work" }] },
  },
}) as RunRecord;
const used = (input_tokens: number, output_tokens: number) =>
  ({ input_tokens, output_tokens, cached_input_tokens: 0, model_calls: 1, tool_calls: 0, cost_micros: null });
const entries = () => useCostControlStore.getState().entries;

beforeEach(() => {
  useCostControlStore.getState().clearUsage();
  useUsageHistoryStore.getState().clear();
  useCostControlStore.getState().setRate(providerModelTargetKey("acme", "big"), { inputPerMillionUsd: 1, outputPerMillionUsd: 10 });
});

it("prices each step of a run, and a replay of it only once", () => {
  recordRunUsage("s", run("r1"), used(1_000_000, 0), 5);
  recordRunUsage("s", run("r1"), used(1_500_000, 100_000), 9);
  expect(entries().map((entry) => entry.costUsd)).toEqual([1, 1.5]);
  expect(entries()[1]).toMatchObject({ sessionId: "s", runId: "r1", occurredAtMs: 9, workspacePath: "/work", targetLabel: "acme · big" });

  // A restart reads the run again from its first event.
  recordRunUsage("s", run("r1"), used(1_000_000, 0), 5);
  recordRunUsage("s", run("r1"), used(1_500_000, 100_000), 9);
  expect(entries()).toHaveLength(2);
  expect(useUsageHistoryStore.getState().totalTokens).toBe(1_600_000);

  recordRunUsage("s", run("r2"), used(1_000_000, 0), 12);
  expect(entries()).toHaveLength(3);
});

it("says a cloud model without a rate has an unknown price, and a local one is free", () => {
  recordRunUsage("s", run("r1", { ...cloud, model: "new" } as ModelTargetSnapshotWire), used(10, 1), 1);
  recordRunUsage("s", run("r2", { kind: "ollama", model: "qwen", is_cloud: false } as ModelTargetSnapshotWire), used(10, 1), 1);
  recordRunUsage("s", run("r3", { ...cloud, provider_id: "local-openai-compatible", model: "gemma" } as ModelTargetSnapshotWire), used(10, 1), 1);
  expect(entries().map((entry) => [entry.targetLabel, entry.costUsd])).toEqual([["acme · new", null], ["Ollama · qwen", 0], ["gemma", 0]]);
});

it("records nothing before the first measurement", () => {
  recordRunUsage("s", run("r1"), used(0, 0), 1);
  expect(entries()).toEqual([]);
});

it("charges what came after a recovery to the provider that took over", () => {
  useModelStore.setState({
    providers: [{ id: "other", label: "Other", base_url: "https://other.example", is_custom: false, has_key: true, is_extension: false }],
    providerModels: { other: [{ id: "small" }] },
  });
  useCostControlStore.getState().setRate(providerModelTargetKey("other", "small"), { inputPerMillionUsd: 3, outputPerMillionUsd: 3 });
  recordRunUsage("s", run("r1"), used(1_000_000, 0), 5);
  recordRunUsage("s", run("r1"), used(3_000_000, 0), 9, "Other · small");
  // The provider was removed in the meantime.
  recordRunUsage("s", run("r2"), used(10, 0), 12, "Gone · model");
  expect(entries().map((entry) => [entry.targetLabel, entry.costUsd]))
    .toEqual([["acme · big", 1], ["other · small", 6], ["Gone · model", null]]);
});
