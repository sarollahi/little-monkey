// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { M3InstalledModel, M3RuntimeCapability } from "../../../lib/runtimeHubClient";

const client = vi.hoisted(() => ({
  runtimeLoadModel: vi.fn(),
  cancelOperation: vi.fn(),
  telemetryRecordLoad: vi.fn(),
}));

vi.mock("../../../lib/runtimeHubClient", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../../lib/runtimeHubClient")>();
  return { ...actual, runtimeHubClient: { ...actual.runtimeHubClient, ...client } };
});

import { useRuntimeHubStore } from "../../../store/runtimeHubStore";
import { RuntimeHubRuntimes } from "./RuntimeHubRuntimes";

const runtime = {
  descriptor: { runtimeId: "llama_cpp", kind: "llama_cpp", label: "llama.cpp", managed: true, apiBackend: "llama_cpp" },
  canLoad: true,
  canUnload: true,
  canLogs: false,
  canMetrics: false,
  canInfer: true,
  canEmbed: false,
  settings: [],
} as unknown as M3RuntimeCapability;

const model = {
  assetId: "big",
  modelId: "big",
  displayName: "Big model",
  runtime: "llama_cpp",
  variantId: "Q4",
  capabilities: { chat: true, embeddings: false, toolCalling: false, vision: false },
  estimatedRamBytes: 1,
  estimatedVramBytes: 0,
  requiredAccelerator: null,
  activeVersionKey: "v1",
  versions: [],
} as unknown as M3InstalledModel;

/** A load answers only when the engine has read the whole model, so it has to be stoppable. */
describe("cancelling a model load", () => {
  let host: HTMLDivElement;
  let root: Root;
  const button = (name: string) =>
    [...host.querySelectorAll("button")].find((entry) => entry.textContent?.trim() === name);

  beforeEach(() => {
    vi.clearAllMocks();
    client.cancelOperation.mockResolvedValue(true);
    useRuntimeHubStore.setState({
      runtimes: [runtime],
      installedModels: [model],
      runtimeDetails: {},
      busy: {},
      errors: {},
      refreshRuntime: vi.fn().mockResolvedValue(undefined),
      previewOffloadPlan: vi.fn().mockResolvedValue(undefined),
    });
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
  });

  it("offers Cancel only while the model loads, and ends exactly that load", async () => {
    let fail: (reason: Error) => void = () => {};
    client.runtimeLoadModel.mockReturnValue(new Promise((_, reject) => (fail = reject)));

    await act(async () => root.render(<RuntimeHubRuntimes />));
    expect(button("Cancel")).toBeUndefined();

    await act(async () => button("Load model")!.click());
    const { operationId, timeoutMs } = client.runtimeLoadModel.mock.calls[0][0];
    expect(timeoutMs).toBe(15 * 60_000);

    await act(async () => button("Cancel")!.click());
    expect(client.cancelOperation).toHaveBeenCalledWith(operationId);

    await act(async () => fail(new Error("the load was cancelled")));
    expect(button("Cancel")).toBeUndefined();
    expect(host.textContent).toContain("the load was cancelled");
  });
});
