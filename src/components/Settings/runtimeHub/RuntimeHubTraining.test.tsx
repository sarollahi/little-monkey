// @vitest-environment jsdom
/**
 * The training tab against a stand-in for the backend. What it must keep:
 * nothing is offered where no trainer runs, no chat is read that the person did
 * not tick, no run starts before its check, and a model that was in use comes
 * back when its adapter is switched.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args), isTauri: () => false }));
const open = vi.fn();
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: (...args: unknown[]) => open(...args), confirm: vi.fn() }));

import type { DatasetSummary, Preflight, Settings, TrainingOverview, TrainingRun } from "../../../lib/loraTraining";
import { useModelStore, type ModelInfo } from "../../../store/modelStore";
import { useSessionStore, type ChatSession } from "../../../store/sessionStore";
import { RuntimeHubTraining, switchAdapter } from "./RuntimeHubTraining";

const settings: Settings = {
  steps: 75, learningRate: 1e-5, batchSize: 4, layers: 16, rank: 8, scale: 20, dropout: 0,
  maxSequenceLength: 2048, answersOnly: true, saveMemory: false, seed: 42,
};
const summary: DatasetSummary = {
  kind: "conversations", sha256: "d".repeat(64), trainExamples: 90, validationExamples: 10, bytes: 5000,
  longestExampleTokens: 120, examplesCut: 0, skipped: { noAnswer: 3 },
  sources: [{ kind: "chat", label: "Recipes", reference: "chat-2", sha256: "e".repeat(64), examples: 100 }],
};
const measured = (bytes: number) => ({ bytes, measured: true });
const preflight: Preflight = {
  weights: measured(4e9), memoryNeeded: { bytes: 6e9, measured: false }, memoryLimit: measured(12e9),
  memoryFree: measured(9e9), diskNeeded: { bytes: 1e9, measured: false }, diskFree: measured(50e9), problems: [], warnings: [],
};
const base = { path: "/models/small", name: "Small 4bit", repo: "someone/small", revision: "abc" };
const run: TrainingRun = {
  id: "run-1", name: "My recipes", createdAtMs: 1_000, finishedAtMs: null, repeatOf: null, appVersion: "1.0.0",
  base, baseSha256: "b".repeat(64), dataset: summary, settings, preflight,
  trainer: { name: "mlx-lm", version: "0.31.3", package: "mlx-1", packageSha256: "c".repeat(64) },
  state: "running", phase: "training", problem: null, result: null,
  progress: {
    step: 30, tokensPerSecond: 200, trainedTokens: 900, peakMemoryBytes: 5e9,
    losses: [{ step: 1, train: 3, validation: 3.1 }, { step: 30, train: 1.5, validation: null }],
  },
};
const finished: TrainingRun = {
  ...run, state: "finished", phase: null, finishedAtMs: 2_000,
  result: { weightsSha256: "f".repeat(64), sizeBytes: 3e6, sameAsRepeated: null },
};
const ready: TrainingOverview = {
  trainer: run.trainer, trainerProblem: null, loadingProblem: null, runs: [], adapters: [], activeAdapters: [], running: null, pytorch: null,
  bases: [
    { ...base, facts: { modelType: "llama", layers: 30, quantizationBits: 4, weightsBytes: 4e9 }, problem: null },
    { ...base, path: "/models/eyes", name: "Sees pictures", facts: null, problem: { code: "baseReadsImages" } },
  ],
};

let answers: Record<string, unknown>;
const called = (command: string) => invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);

beforeEach(() => {
  answers = {
    lora_training_overview: ready,
    lora_training_inspect_dataset: { summary, suggested: settings, preview: [{ messages: [{ role: "user", content: "How long do I boil an egg?" }] }] },
    lora_training_preflight: preflight,
    lora_training_start: run,
  };
  invoke.mockImplementation(async (command: string) => {
    if (!(command in answers)) return undefined;
    const answer = answers[command];
    return typeof answer === "function" ? answer() : answer;
  });
  const chat = (id: string, title: string, more = {}) =>
    ({ id, title, messages: [], createdAt: 1, updatedAt: 1, ...more }) as unknown as ChatSession;
  useSessionStore.setState({
    sessions: [chat("chat-1", "Private diary"), chat("chat-2", "Recipes"), chat("chat-3", "Lost", { recoveryOnly: true })],
  });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

describe("the training tab", () => {
  it("offers nothing where no trainer runs, and says why", async () => {
    answers.lora_training_overview = {
      ...ready, trainer: null, trainerProblem: { code: "platformWithoutTrainer" }, loadingProblem: { code: "platformWithoutTrainer" },
    };
    render(<RuntimeHubTraining />);
    await screen.findByText(/This computer is neither/);
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.queryByLabelText("Model")).toBeNull();
  });

  it("downloads the trainer only when asked, shows how far it is, and can stop", async () => {
    const missing = { ...ready, trainer: null, trainerProblem: { code: "trainerNotSetUp", params: { downloadBytes: "3221225472", diskBytes: "6442450944" } } };
    answers.lora_training_overview = missing;
    answers.lora_training_set_up_status = { progress: null, problem: null };
    render(<RuntimeHubTraining />);
    await screen.findByText(/downloads them once \(3.00 GB\), and they take 6.00 GB/);
    expect(called("lora_training_set_up")).toEqual([]);

    answers.lora_training_set_up_status = { progress: { phase: "downloading", doneBytes: 1073741824, totalBytes: 3221225472 }, problem: null };
    fireEvent.click(screen.getByRole("button", { name: "Download and set up" }));
    await screen.findByText("Downloading: 1.00 GB of 3.00 GB");
    expect(called("lora_training_set_up")).toHaveLength(1);
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("33");
    expect(screen.queryByRole("button", { name: "Download and set up" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(called("lora_training_cancel_set_up")).toHaveLength(1);
    answers.lora_training_set_up_status = { progress: null, problem: { code: "trainerSetupFailed", detail: "no network" } };
    await screen.findByText(/could not be set up/, undefined, { timeout: 3000 });
    screen.getByText("no network");
    screen.getByRole("button", { name: "Download and set up" });
  });

  it("goes on by itself when a set-up that was started before is done", async () => {
    answers.lora_training_overview = { ...ready, trainer: null, trainerProblem: { code: "trainerNotSetUp", params: {} } };
    answers.lora_training_set_up_status = { progress: { phase: "installing", doneBytes: 5, totalBytes: 5 }, problem: null };
    render(<RuntimeHubTraining />);
    await screen.findByText(/Installing/);
    answers.lora_training_overview = { ...ready, pytorch: { card: null, diskBytes: 1073741824 } };
    answers.lora_training_set_up_status = { progress: null, problem: null };
    await screen.findByText(/runs on the processor/, undefined, { timeout: 3000 });
    screen.getByText("During a run, the chat model is unloaded and cannot answer.");
    screen.getByRole("button", { name: "Remove the trainer (1.00 GB)" });
  });

  it("reads only the ticked chats, and starts only after the check", async () => {
    render(<RuntimeHubTraining />);
    fireEvent.change(await screen.findByRole("combobox", { name: /^Model/ }), { target: { value: base.path } });
    expect(screen.queryByRole("option", { name: "Sees pictures" })).toBeNull();
    screen.getByText(/Models that read pictures cannot be trained here/);

    // Nothing is chosen from the start, and a chat without messages is not offered.
    expect(screen.getAllByRole("checkbox", { hidden: true }).map((box) => (box as HTMLInputElement).checked)).toEqual([false, false]);
    expect(called("lora_training_inspect_dataset")).toEqual([]);
    expect(screen.getByRole("button", { name: "Check this run" })).toHaveProperty("disabled", true);
    fireEvent.click(screen.getByLabelText(/Recipes/));
    await screen.findByText("Held back for testing");
    screen.getByText(/without an answer \(3\)/);
    expect(called("lora_training_inspect_dataset")).toEqual([
      { base: base.path, sources: [{ kind: "chat", id: "chat-2" }], settings: null },
    ]);

    fireEvent.click(screen.getByRole("button", { name: "Check this run" }));
    await screen.findByText("This run fits on this computer.");
    const needed = screen.getByText("Memory needed").parentElement as HTMLElement;
    within(needed).getByText("estimated");

    // Another setting needs another check.
    fireEvent.change(screen.getByLabelText("Steps"), { target: { value: "10" } });
    expect(screen.queryByRole("button", { name: "Start training" })).toBeNull();
    fireEvent.change(screen.getByLabelText("Steps"), { target: { value: "ten" } });
    expect(screen.getByRole("button", { name: "Check this run" })).toHaveProperty("disabled", true);
    fireEvent.change(screen.getByLabelText("Steps"), { target: { value: "10" } });
    fireEvent.click(screen.getByRole("button", { name: "Check this run" }));
    fireEvent.click(await screen.findByRole("button", { name: "Start training" }));
    await screen.findByRole("progressbar");
    const request = { name: "", base: base.path, sources: [{ kind: "chat", id: "chat-2" }], settings: { ...settings, steps: 10 } };
    expect(called("lora_training_start")).toEqual([{ request }]);
    // The number of steps changes no example, so the data was read only once.
    expect(called("lora_training_inspect_dataset")).toHaveLength(1);
  });

  it("does not start a run that the check refuses", async () => {
    answers.lora_training_preflight = {
      ...preflight,
      problems: [{ code: "notEnoughMemory", params: { neededBytes: "6000000000", limitBytes: "5000000000", weightsBytes: "4000000000" } }],
    };
    open.mockResolvedValue(["/data/questions.jsonl"]);
    render(<RuntimeHubTraining />);
    fireEvent.change(await screen.findByRole("combobox", { name: /^Model/ }), { target: { value: base.path } });
    fireEvent.click(screen.getByRole("button", { name: "Add files" }));
    await screen.findByText("Held back for testing");
    expect(called("lora_training_inspect_dataset")[0].sources).toEqual([{ kind: "file", path: "/data/questions.jsonl" }]);
    fireEvent.click(screen.getByRole("button", { name: "Check this run" }));
    await screen.findByText(/needs about 5.59 GB of memory, and training may use 4.66 GB/);
    expect(screen.queryByRole("button", { name: "Start training" })).toBeNull();
  });

  it("follows a run, cancels it and shows how it ended", async () => {
    answers.lora_training_overview = { ...ready, runs: [run], running: run.id };
    answers.lora_training_status = run;
    render(<RuntimeHubTraining />);
    expect((await screen.findByRole("progressbar")).getAttribute("aria-valuenow")).toBe("40");
    screen.getByText("Step 30 of 75");
    // One run at a time, so there is no form for another one.
    expect(screen.queryByRole("button", { name: "Check this run" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await screen.findByRole("button", { name: "Cancelling…" });
    expect(called("lora_training_cancel")).toEqual([{ id: run.id }]);
    const cancelled = { ...run, state: "cancelled", phase: null };
    answers.lora_training_status = cancelled;
    answers.lora_training_overview = { ...ready, runs: [cancelled] };
    await screen.findByText("Cancelled", undefined, { timeout: 3000 });
    screen.getByText(/No adapters yet/);
  });

  it("lists an adapter with its origin, and cannot switch it on with a runtime that cannot load it", async () => {
    answers.lora_training_overview = {
      ...ready, runs: [finished], adapters: [finished], loadingProblem: { code: "adapterLoadingUnsupported", params: { package: "mlx-1" } },
    };
    render(<RuntimeHubTraining />);
    const adapters = (await screen.findByRole("heading", { name: "Adapters" })).closest("section") as HTMLElement;
    within(adapters).getByText(/Small 4bit · Chat: Recipes/);
    within(adapters).getByText("d".repeat(64));
    within(adapters).getByText(/needs a newer MLX runtime/);
    expect(within(adapters).getByRole("switch", { name: "Use with Small 4bit" })).toHaveProperty("disabled", true);
  });

  it("keeps an adapter that is switched on from being deleted", async () => {
    answers.lora_training_overview = { ...ready, adapters: [finished], activeAdapters: [finished.id] };
    render(<RuntimeHubTraining />);
    const toggle = await screen.findByRole("switch", { name: "Use with Small 4bit" });
    expect(screen.getByRole("button", { name: "Delete the adapter My recipes" })).toHaveProperty("disabled", true);
    fireEvent.click(toggle);
    await waitFor(() => expect(called("lora_adapter_set_active")).toEqual([{ id: finished.id, active: false }]));
  });
});

describe("switching an adapter", () => {
  const model = { id: "small", name: "Small", path: base.path, runtime: "mlx" } as ModelInfo;

  it.each([[true], [false]])("loads the model that was in use again (switching works: %s)", async (works) => {
    const order: string[] = [];
    if (!works) answers.lora_adapter_set_active = () => Promise.reject({ code: "adapterDamaged" });
    useModelStore.setState({
      active: model,
      mlxChat: { running: true, port: 1, modelId: "small", modelPath: base.path, vision: false },
      stop: async () => void order.push(`stop ${called("lora_adapter_set_active").length}`),
      start: async (started) => void order.push(`start ${started.id} ${called("lora_adapter_set_active").length}`),
    });
    const switched = switchAdapter("run-1", true);
    await (works ? switched : expect(switched).rejects.toEqual({ code: "adapterDamaged" }));
    expect(order).toEqual(["stop 0", "start small 1"]);
  });

  it("starts nothing if no MLX model was in use", async () => {
    const start = vi.fn();
    useModelStore.setState({ active: model, mlxChat: null, llamaStatus: "ready", start });
    await switchAdapter("run-1", true);
    expect(start).not.toHaveBeenCalled();
  });

  it.each([["Win32", ["stop", "start chat"]], ["Linux x86_64", ["stop", "start chat"]], ["MacIntel", []]])(
    "loads the model of llama-server again where its adapters are made (%s)",
    async (platform, expected) => {
      vi.spyOn(navigator, "platform", "get").mockReturnValue(platform);
      const order: string[] = [];
      useModelStore.setState({
        active: { id: "chat", name: "Chat", path: "/models/chat.gguf", runtime: "llama_cpp" } as ModelInfo,
        mlxChat: null,
        llamaStatus: "ready",
        stop: async () => void order.push("stop"),
        start: async (started) => void order.push(`start ${started.id}`),
      });
      await switchAdapter("run-1", true);
      expect(order).toEqual(expected);
    },
  );
});
