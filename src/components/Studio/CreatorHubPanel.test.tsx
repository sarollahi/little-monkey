// @vitest-environment jsdom
/**
 * Character training on Apple Silicon and the runtime it needs.
 *
 * The trainer runs in the MFLUX Image Runtime. If the installed one cannot start
 * on this Mac, the training has to get another and go on. A training that fails
 * for any other reason must not download anything.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const mocks = vi.hoisted(() => ({
  engineStatus: vi.fn(),
  addLora: vi.fn(),
  trainCharacter: vi.fn(),
  ensureMfluxRuntime: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(async () => "/picked/folder") }));

vi.mock("../../lib/studioClient", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/studioClient")>()),
  studioClient: { engineStatus: mocks.engineStatus, addLora: mocks.addLora },
}));

vi.mock("../../lib/studioParity", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/studioParity")>()),
  studioParityClient: {
    characterCapabilities: async () => ({ backend: "mflux", supported: true, setupReady: true, reason: null }),
    portableCharacterStatus: async () => null,
    trainCharacter: mocks.trainCharacter,
  },
}));

const { CreatorHubPanel } = await import("./CreatorHubPanel");
const { useRuntimeHubStore } = await import("../../store/runtimeHubStore");

const originalEnsure = useRuntimeHubStore.getState().ensureMfluxRuntime;
const trained = { loraPath: "/loras/me.safetensors", imageCount: 5, logTail: "" };

const status = (mfluxInstalled: boolean) => ({
  supported: true,
  engineInstalled: true,
  mfluxSupported: true,
  mfluxInstalled,
  loadedModelId: null,
  totalRamBytes: 32_000_000_000,
});

describe("CreatorHubPanel MFLUX training", () => {
  beforeEach(() => {
    for (const mock of Object.values(mocks)) mock.mockReset();
    mocks.engineStatus.mockResolvedValue(status(true));
    mocks.addLora.mockResolvedValue(undefined);
    mocks.ensureMfluxRuntime.mockResolvedValue(undefined);
    useRuntimeHubStore.setState({ ensureMfluxRuntime: mocks.ensureMfluxRuntime });
  });

  afterEach(() => {
    cleanup();
    useRuntimeHubStore.setState({ ensureMfluxRuntime: originalEnsure });
  });

  /** Picks both folders and presses the button. */
  async function train() {
    render(<CreatorHubPanel />);
    fireEvent.click(await screen.findByText("Choose photos folder"));
    fireEvent.click(screen.getByText("Choose Krea-2-Raw folder"));
    const button = screen.getByText("Train character LoRA").closest("button")!;
    await waitFor(() => expect(button.disabled).toBe(false));
    fireEvent.click(button);
  }

  it("replaces a runtime that cannot start and then trains without another click", async () => {
    mocks.trainCharacter
      .mockRejectedValueOnce("The installed MFLUX Image Runtime cannot start on this Mac.")
      .mockResolvedValueOnce(trained);
    let finishSetup = () => {};
    mocks.ensureMfluxRuntime.mockReturnValue(new Promise<void>((resolve) => { finishSetup = resolve; }));
    // What the failed start leaves behind.
    mocks.engineStatus.mockResolvedValue(status(false));

    await train();

    expect(await screen.findByText("Preparing the MFLUX Image Runtime…")).toBeTruthy();
    expect(mocks.trainCharacter).toHaveBeenCalledOnce();
    finishSetup();

    await waitFor(() => expect(mocks.addLora).toHaveBeenCalledWith({ name: "My character", path: trained.loraPath }));
    expect(mocks.ensureMfluxRuntime).toHaveBeenCalledOnce();
    expect(mocks.trainCharacter).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows why the runtime could not be replaced and does not train again", async () => {
    mocks.trainCharacter.mockRejectedValue("The installed MFLUX Image Runtime cannot start on this Mac.");
    mocks.engineStatus.mockResolvedValue(status(false));
    mocks.ensureMfluxRuntime.mockRejectedValue(new Error("there is no newer version yet"));

    await train();

    expect((await screen.findByRole("alert")).textContent).toContain("there is no newer version yet");
    expect(mocks.trainCharacter).toHaveBeenCalledOnce();
    expect(screen.queryByText("Preparing the MFLUX Image Runtime…")).toBeNull();
  });

  it("leaves a runtime that works alone when the training itself fails", async () => {
    mocks.trainCharacter.mockRejectedValue("Character Studio needs at least 3 photos");

    await train();

    expect((await screen.findByRole("alert")).textContent).toContain("at least 3 photos");
    expect(mocks.ensureMfluxRuntime).not.toHaveBeenCalled();
    expect(mocks.trainCharacter).toHaveBeenCalledOnce();
  });
});
