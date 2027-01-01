// @vitest-environment jsdom
/**
 * A model whose file is missing or damaged: what its card says, and how it is
 * downloaded again.
 *
 * Which state a file is in is decided in Rust and tested there
 * (`src-tauri/tests/m3_runtime_hub_contract.rs`).
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invoke(...args),
}));
vi.mock("./RuntimeHubStudioModels", () => ({ RuntimeHubStudioModels: () => null }));

import type {
  M3CatalogMatch,
  M3InstalledFileState,
  M3InstalledModel,
  M3InstalledVersion,
} from "../../../lib/runtimeHubClient";
import { RuntimeHubModels } from "./RuntimeHubModels";
import { useRuntimeHubStore } from "../../../store/runtimeHubStore";

const license = {
  name: "MIT",
  spdxId: "MIT",
  sourceUrl: "https://example.test/license",
  revision: "1",
  retrievedAtMs: 1,
  rawDeclaration: "MIT",
};
const capabilities = {
  chat: true,
  embeddings: false,
  toolCalling: false,
  vision: false,
  structuredOutput: false,
};

function model(
  modelId: string,
  ...versions: [revision: string, fileState: M3InstalledFileState][]
): M3InstalledModel {
  return {
    assetId: `llama_cpp:${modelId}:q4`,
    modelId,
    displayName: modelId,
    runtime: "llama_cpp",
    variantId: "q4",
    capabilities,
    estimatedRamBytes: 1024,
    estimatedVramBytes: 0,
    requiredAccelerator: null,
    activeVersionKey: versions[0][0],
    versions: versions.map(([revision, fileState], index): M3InstalledVersion => ({
      versionKey: revision,
      revision,
      sha256: "a".repeat(64),
      sizeBytes: 1024,
      artifactPath: `/models/${revision}`,
      fileState,
      installedAtMs: 1_000 - index,
      active: index === 0,
      license,
      sourceId: "test",
      template: null,
      projector: null,
      catalogRetrievedAtMs: null,
      projectorVerification: "not_required",
      projectorVerifiedAtMs: null,
      estimatedProjectorMemoryBytes: null,
      visionReady: false,
    })),
  };
}

const match = (modelId: string, revision: string): M3CatalogMatch => ({
  model: {
    schemaVersion: 1,
    sourceId: "test",
    modelId,
    displayName: `${modelId} in the catalog`,
    runtime: "llama_cpp",
    variantId: "q4",
    revision,
    quantization: null,
    downloadUrl: "https://models.example.test/model.gguf",
    sha256: "a".repeat(64),
    sizeBytes: 1024,
    estimatedRamBytes: 1024,
    estimatedVramBytes: 0,
    supportedOs: [],
    supportedArch: [],
    requiredAccelerator: null,
    capabilities,
    license,
    metadata: {},
    template: null,
    projector: null,
    catalogRetrievedAtMs: null,
  },
  fit: {
    rating: "recommended",
    requiredRamBytes: 1024,
    availableRamBytes: 4096,
    requiredVramBytes: 0,
    availableVramBytes: 0,
    reasons: [],
  },
});

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation(async (command: string) =>
    command === "m3_chat_template_lab_report" ? { results: [] } : [],
  );
});

afterEach(() => {
  cleanup();
});

function show(installedModels: M3InstalledModel[], catalogResults: M3CatalogMatch[] = []) {
  useRuntimeHubStore.setState({
    installedModels,
    catalogResults,
    catalogQuery: "",
    downloadProgress: {},
    busy: {},
    errors: {},
  });
  render(<RuntimeHubModels />);
}

const card = (name: string) =>
  within(screen.getByRole("heading", { name }).closest("article") as HTMLElement);

describe("a model whose file is missing or damaged", () => {
  it("is the only one that says so, and can still be deleted", () => {
    show([model("good", ["1", "ready"]), model("bad", ["1", "damaged"])]);
    expect(card("good").getByText("Verified")).toBeTruthy();
    expect(card("good").queryByText("File damaged")).toBeNull();
    expect(card("bad").queryByText("Verified")).toBeNull();
    expect(card("bad").getByText(/The file of this model is damaged.*“Find updates”/)).toBeTruthy();
    expect(card("bad").getByRole("button", { name: "Delete" })).toBeTruthy();
  });

  it("is searched for in the catalog and downloaded again from there", async () => {
    show([model("bad", ["1", "missing"])]);
    fireEvent.click(card("bad").getByRole("button", { name: "Find updates" }));
    await waitFor(() => expect(useRuntimeHubStore.getState().catalogQuery).toBe("bad"));
    cleanup();

    show([model("bad", ["1", "missing"])], [match("bad", "1")]);
    const download = card("bad in the catalog").getByRole<HTMLButtonElement>("button", { name: "Download" });
    expect(download.disabled).toBe(true);
    fireEvent.click(card("bad in the catalog").getByRole("checkbox"));
    expect(download.disabled).toBe(false);
  });

  it("is not offered again while its file is fine", () => {
    show([model("good", ["1", "ready"])], [match("good", "1")]);
    expect(
      card("good in the catalog").getByRole<HTMLButtonElement>("button", { name: "Installed" }).disabled,
    ).toBe(true);
  });

  it("is no version to go back to", () => {
    show([model("one", ["3", "ready"], ["2", "missing"], ["1", "ready"])]);
    expect(card("one").getByText("Verified")).toBeTruthy();
    expect(card("one").getAllByText("File missing")).toHaveLength(1);
    expect(card("one").getAllByRole("button", { name: "Roll back to this version" })).toHaveLength(1);
  });
});
