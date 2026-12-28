// @vitest-environment jsdom
/**
 * When Studio asks for the MFLUX runtime.
 *
 * A package can be on disk and still be unable to start on this Mac. Only a run
 * finds that out, and the engine status then stops counting the package as
 * installed. This drives the step from there to the setup, which would otherwise
 * never run for somebody who already has a package.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";

import type { GenerationModel } from "../../lib/studioClient";

const engine = vi.hoisted(() => ({ mfluxInstalled: true }));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    onCloseRequested: vi.fn(async () => vi.fn()),
  }),
}));

vi.mock("../../lib/studioClient", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/studioClient")>();
  return {
    ...actual,
    studioClient: {
      engineStatus: async () => ({
        supported: true,
        engineInstalled: true,
        mfluxSupported: true,
        mfluxInstalled: engine.mfluxInstalled,
        loadedModelId: null,
        totalRamBytes: 32_000_000_000,
      }),
      models: async () => [MODEL],
      gallery: async () => [],
      loras: async () => [],
      parts: async () => [],
      backends: async () => [],
      capabilities: async () => null,
      onProgress: async () => () => {},
    },
  };
});

const MODEL: GenerationModel = {
  id: "mflux-model",
  name: "MFLUX model",
  family: "flux",
  tasks: ["text_to_image"],
  components: [],
  source: { kind: "local_directory", path: "/models/flux" },
  quantizationBits: 8,
  readsRefImages: false,
  defaults: {
    width: 512,
    height: 512,
    steps: 20,
    cfgScale: 3.5,
    sampleMethod: "linear",
    flowShift: null,
    fps: 8,
    videoFrames: 16,
    frameGrid: "down_to4n_plus1",
  },
  minRamBytes: 0,
  license: {
    id: "test",
    name: "Test",
    url: "",
    excludedTerritories: [],
    acceptanceRequired: false,
  },
  extraLaunchArgs: [],
  engine: "mflux_image",
  installed: true,
  totalBytes: 2_000_000_000,
  missingBytes: 0,
  licenseAccepted: true,
  fitsInMemory: true,
};

// Read once, when the module is imported, to decide whether this is the desktop
// window.
(window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
const { StudioPanel } = await import("./StudioPanel");
const { useRuntimeHubStore } = await import("../../store/runtimeHubStore");
const { useStudioRunStore } = await import("../../store/studioRunStore");

const originalEnsure = useRuntimeHubStore.getState().ensureMfluxRuntime;

describe("StudioPanel MFLUX setup", () => {
  let rail: HTMLElement;
  const ensureMfluxRuntime = vi.fn(async () => {
    engine.mfluxInstalled = true;
  });

  beforeEach(() => {
    // jsdom ships `<dialog>` without its methods; the lightbox effect calls
    // them on every render.
    HTMLDialogElement.prototype.showModal = vi.fn();
    HTMLDialogElement.prototype.close = vi.fn();
    // The model is shown in the settings rail, which the app owns.
    rail = document.createElement("div");
    document.body.append(rail);
    engine.mfluxInstalled = true;
    ensureMfluxRuntime.mockClear();
    useRuntimeHubStore.setState({ ensureMfluxRuntime, busy: {}, errors: {} });
    useStudioRunStore.setState({ error: null });
  });

  afterEach(() => {
    cleanup();
    rail.remove();
    useRuntimeHubStore.setState({ ensureMfluxRuntime: originalEnsure });
  });

  it("prepares the runtime once a run has found that the installed one cannot start", async () => {
    render(<StudioPanel mode="image" railSlot={rail} />);
    await screen.findAllByText(/MFLUX model/);
    expect(ensureMfluxRuntime).not.toHaveBeenCalled();

    // What a failed run leaves behind: the status no longer counts the package.
    engine.mfluxInstalled = false;
    act(() => {
      useStudioRunStore.setState({ error: "The installed MFLUX Image Runtime cannot start on this Mac." });
    });

    await waitFor(() => expect(ensureMfluxRuntime).toHaveBeenCalledOnce());
    // The status is read again afterwards, which is what lets the next run start.
    await waitFor(() => expect(screen.queryByText("Retry MFLUX setup")).toBeNull());
  });
});
