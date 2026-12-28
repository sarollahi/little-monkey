/**
 * Training LoRA adapters: the types and commands of `src-tauri/src/lora_training.rs`.
 *
 * The backend answers every failure with a `Problem`: a code and its values.
 * The words for it are here, under `LoraTraining.problem.<code>`.
 */
import { invoke } from "@tauri-apps/api/core";

import { formatBytes } from "./format";
import "./i18n/settingsTexts";

export type Translate = (key: string, vars?: Record<string, string | number>) => string;

export interface Problem {
  code: string;
  params?: Record<string, string>;
  /** What the system or the trainer said, untranslated. */
  detail?: string;
}

export type SourceRequest = { kind: "file"; path: string } | { kind: "chat"; id: string };

export interface BaseModel {
  path: string;
  name: string;
  repo: string | null;
  revision: string | null;
}

export interface BaseFacts {
  modelType: string;
  layers: number;
  quantizationBits: number | null;
  weightsBytes: number;
}

export type BaseChoice = BaseModel & { facts: BaseFacts | null; problem: Problem | null };

export interface DatasetSummary {
  kind: "conversations" | "text";
  sha256: string;
  trainExamples: number;
  validationExamples: number;
  bytes: number;
  longestExampleTokens: number;
  examplesCut: number;
  skipped: Record<string, number>;
  sources: Array<{ kind: "file" | "chat"; label: string; reference: string; sha256: string; examples: number }>;
}

export type Example = { messages: Array<{ role: string; content: string }> } | { text: string };

export interface Settings {
  steps: number;
  learningRate: number;
  batchSize: number;
  layers: number;
  rank: number;
  scale: number;
  dropout: number;
  maxSequenceLength: number;
  answersOnly: boolean;
  saveMemory: boolean;
  seed: number;
}

export interface Amount {
  bytes: number;
  measured: boolean;
}

export interface Preflight {
  weights: Amount;
  memoryNeeded: Amount;
  memoryLimit: Amount;
  memoryFree: Amount;
  diskNeeded: Amount;
  diskFree: Amount | null;
  problems: Problem[];
  warnings: Problem[];
}

export interface LossPoint {
  step: number;
  train: number | null;
  validation: number | null;
}

export type RunState = "running" | "finished" | "failed" | "cancelled";

export interface TrainingRun {
  id: string;
  name: string;
  createdAtMs: number;
  finishedAtMs: number | null;
  repeatOf: string | null;
  appVersion: string;
  base: BaseModel;
  baseSha256: string | null;
  dataset: DatasetSummary;
  settings: Settings;
  trainer: { name: string; version: string; package: string; packageSha256: string };
  preflight: Preflight;
  state: RunState;
  phase: "checkingModel" | "loadingModel" | "training" | "saving" | null;
  progress: {
    step: number;
    losses: LossPoint[];
    tokensPerSecond: number | null;
    trainedTokens: number;
    peakMemoryBytes: number | null;
  };
  problem: Problem | null;
  result: { weightsSha256: string; sizeBytes: number; sameAsRepeated: boolean | null } | null;
}

export interface TrainingOverview {
  trainer: TrainingRun["trainer"] | null;
  /** Why nothing can be trained here. */
  trainerProblem: Problem | null;
  /** Why an adapter cannot be switched on here. */
  loadingProblem: Problem | null;
  bases: BaseChoice[];
  runs: TrainingRun[];
  adapters: TrainingRun[];
  activeAdapters: string[];
  running: string | null;
  /** What is particular to the trainer for Windows and Linux. */
  pytorch: PytorchFacts | null;
}

export interface PytorchFacts {
  /** The graphics card it uses, or null for the processor. */
  card: string | null;
  diskBytes: number;
}

export interface SetUpProgress {
  phase: "downloading" | "installing" | "checking";
  doneBytes: number;
  totalBytes: number;
}

export interface DatasetView {
  summary: DatasetSummary;
  preview: Example[];
  suggested: Settings;
}

export interface TrainingRequest {
  name: string;
  base: string;
  sources: SourceRequest[];
  settings: Settings;
}

export const trainingOverview = () => invoke<TrainingOverview>("lora_training_overview");
export const inspectDataset = (base: string | null, sources: SourceRequest[], settings: Settings | null) =>
  invoke<DatasetView>("lora_training_inspect_dataset", { base, sources, settings });
export const checkTraining = (request: TrainingRequest) => invoke<Preflight>("lora_training_preflight", { request });
export const startTraining = (request: TrainingRequest) => invoke<TrainingRun>("lora_training_start", { request });
export const repeatTraining = (id: string) => invoke<TrainingRun>("lora_training_repeat", { id });
export const trainingStatus = (id: string) => invoke<TrainingRun>("lora_training_status", { id });
export const cancelTraining = (id: string) => invoke<void>("lora_training_cancel", { id });
export const deleteTrainingRun = (id: string) => invoke<void>("lora_training_delete_run", { id });
export const deleteAdapter = (id: string) => invoke<void>("lora_adapter_delete", { id });
export const setAdapterActive = (id: string, active: boolean) =>
  invoke<void>("lora_adapter_set_active", { id, active });

export const setUpTrainer = () => invoke<void>("lora_training_set_up");
export const trainerSetUpStatus = () =>
  invoke<{ progress: SetUpProgress | null; problem: Problem | null }>("lora_training_set_up_status");
export const cancelTrainerSetUp = () => invoke<void>("lora_training_cancel_set_up");
export const removeTrainer = () => invoke<void>("lora_training_remove_trainer");

export function asProblem(error: unknown): Problem {
  if (error && typeof error === "object" && typeof (error as Problem).code === "string") return error as Problem;
  return { code: "storageFailed", detail: error instanceof Error ? error.message : String(error) };
}

export function problemText(t: Translate, problem: Problem): string {
  const values: Record<string, string> = {};
  for (const [name, value] of Object.entries(problem.params ?? {})) {
    if (name.endsWith("Bytes")) values[name] = formatBytes(Number(value));
    else values[name] = name === "setting" ? t(`LoraTraining.setting.${value}`) : value;
  }
  return t(`LoraTraining.problem.${problem.code}`, values);
}

/** The settings that are numbers, in the order of the form. */
export const NUMBER_SETTINGS = [
  { name: "steps", whole: true },
  { name: "learningRate", whole: false },
  { name: "batchSize", whole: true },
  { name: "layers", whole: true },
  { name: "rank", whole: true },
  { name: "scale", whole: false },
  { name: "dropout", whole: false },
  { name: "maxSequenceLength", whole: true },
  { name: "seed", whole: true },
] as const;

export type NumberSetting = (typeof NUMBER_SETTINGS)[number]["name"];
/** What the person changed: a number as it was typed, or a switch. */
export type SettingEdits = Partial<Record<NumberSetting, string> & Record<"answersOnly" | "saveMemory", boolean>>;

/** The suggested settings with the changes, or null while one is no number. */
export function editedSettings(suggested: Settings, edits: SettingEdits): Settings | null {
  const settings = { ...suggested };
  for (const { name, whole } of NUMBER_SETTINGS) {
    const typed = edits[name];
    if (typed === undefined) continue;
    const value = typed.trim() === "" ? Number.NaN : Number(typed);
    // The backend reads whole numbers without a sign.
    if (!(whole ? Number.isSafeInteger(value) && value >= 0 : Number.isFinite(value))) return null;
    settings[name] = value;
  }
  settings.answersOnly = edits.answersOnly ?? settings.answersOnly;
  settings.saveMemory = edits.saveMemory ?? settings.saveMemory;
  return settings;
}

/** Three to five round numbers that cover `values`. */
export function axisTicks(values: number[]): number[] {
  const low = Math.min(...values);
  const high = Math.max(...values);
  const span = high - low || Math.abs(high) || 1;
  const power = 10 ** Math.floor(Math.log10(span / 3));
  const step = [1, 2, 5, 10].map((factor) => factor * power).find((candidate) => span / candidate <= 4) ?? span;
  const first = Math.floor(low / step);
  const last = Math.max(Math.ceil(high / step), first + 1);
  return Array.from({ length: last - first + 1 }, (_, index) => Number(((first + index) * step).toPrecision(12)));
}
