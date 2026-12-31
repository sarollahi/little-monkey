/**
 * The models that a chat can use, for places outside this window that cannot
 * read the stores, such as the panel in the user's browser. It is the choice of
 * the model picker, which all chats share.
 */
import { DEFAULT_PROVIDER_MODEL_FILTER, useSettingsStore } from "../store/settingsStore";
import { providerIsConnected, useModelStore, type EffortLevel } from "../store/modelStore";
import {
  effortForProviderModel,
  effortLevelsForProvider,
  localModelTargetKey,
  ollamaModelTargetKey,
  providerModelTargetKey,
} from "./modelTargets";
import { visibleProviderModelsForProvider } from "./providerModelSelection";

export interface ChatModel {
  key: string;
  name: string;
  /** `local` runs on this computer. */
  where: "local" | "cloud";
  /** What it belongs to, such as "Ollama" or a provider. Empty for a model that
   * this app runs itself. */
  group: string;
}

export interface ChatModelChoice {
  models: ChatModel[];
  /** The chosen one, or null while there is none. */
  model: string | null;
  /** It is loading, and an answer waits for it. */
  loading: boolean;
  /** How long it may think, where it can be told. */
  efforts: readonly EffortLevel[];
  effort: EffortLevel | null;
}

/** Some providers offer hundreds, and a browser takes no message of any size. */
const MOST_MODELS = 300;

function models(): (ChatModel & { choose: () => unknown })[] {
  const state = useModelStore.getState();
  const filters = useSettingsStore.getState().providerModelFilters;
  return [
    ...state.installed.filter(({ kind }) => kind === "chat").map((model) => ({
      key: localModelTargetKey(model.id), name: model.name, where: "local" as const, group: "", choose: () => state.selectLocal(model),
    })),
    ...state.ollamaModels.map(({ name, is_cloud }) => ({
      key: ollamaModelTargetKey(name), name, where: is_cloud ? "cloud" as const : "local" as const, group: "Ollama", choose: () => state.useOllamaModel(name),
    })),
    ...state.providers.filter(providerIsConnected).flatMap(({ id, label }) =>
      visibleProviderModelsForProvider(id, state.providerModels[id] ?? [], filters[id] ?? DEFAULT_PROVIDER_MODEL_FILTER, state).map((model) => ({
        key: providerModelTargetKey(id, model.id), name: model.id, where: "cloud" as const, group: label, choose: () => state.useProviderModel(id, model.id),
      }))),
  ];
}

function chosenKey(): string | null {
  const { activeProvider, active, activeOllamaModel, activeProviderId, activeProviderModel } = useModelStore.getState();
  if (activeProvider === "local") return active && localModelTargetKey(active.id);
  if (activeProvider === "ollama") return activeOllamaModel && ollamaModelTargetKey(activeOllamaModel);
  return activeProviderId && activeProviderModel ? providerModelTargetKey(activeProviderId, activeProviderModel) : null;
}

export function chatModelChoice(): ChatModelChoice {
  const { activeProvider, activeProviderId, activeProviderModel, effortByTarget, llamaStatus } = useModelStore.getState();
  const model = chosenKey();
  const all = models();
  const provider = activeProvider === "provider" ? activeProviderId : null;
  const efforts = (provider && effortLevelsForProvider(provider)) || [];
  // The chosen one has to be there, however long the list is.
  const shown = all.filter(({ key }, at) => at < MOST_MODELS || key === model);
  return {
    models: shown.map(({ key, name, where, group }) => ({ key, name, where, group })),
    model: shown.some(({ key }) => key === model) ? model : null,
    loading: activeProvider === "local" && llamaStatus === "starting",
    efforts,
    effort: provider && activeProviderModel && efforts.length ? effortForProviderModel(effortByTarget, provider, activeProviderModel) ?? null : null,
  };
}

/** Chooses one of the models that {@link chatModelChoice} names. */
export async function chooseChatModel(key: string): Promise<void> {
  const model = models().find((candidate) => candidate.key === key);
  if (!model) throw new Error("This model is not available any more");
  if (key !== chosenKey()) await model.choose();
}

/** Sets how long the chosen model may think; null leaves it to the model. */
export function chooseChatEffort(effort: string | null): void {
  const { model, efforts } = chatModelChoice();
  const level = efforts.find((candidate) => candidate === effort) ?? null;
  if (model && efforts.length && (effort === null || level)) useModelStore.getState().setEffortForTarget(model, level);
}
