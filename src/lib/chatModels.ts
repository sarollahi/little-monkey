/**
 * The models that a chat can use, for places outside this window that cannot
 * read the stores, such as the panel in the user's browser. It is what the model
 * picker of that chat shows.
 */
import { DEFAULT_PROVIDER_MODEL_FILTER, useSettingsStore } from "../store/settingsStore";
import { providerIsConnected, useModelStore, type EffortLevel } from "../store/modelStore";
import {
  effortForProviderModel,
  effortLevelsForProvider,
  localModelTargetKey,
  ollamaModelTargetKey,
  providerModelTargetKey,
  type ModelTargetSnapshot,
} from "./modelTargets";
import { visibleProviderModels } from "./providerModelSelection";
import { appModelKey, localModelState, type ModelChoice } from "./sessionModel";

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
  /** The one that answers in this chat, or null if it is not there. */
  model: string | null;
  /** It is loading, and an answer waits for it. */
  loading: boolean;
  /** How long it may think, where it can be told. */
  efforts: readonly EffortLevel[];
  effort: EffortLevel | null;
  /** The chat has its own choice. Without one it follows the app. */
  own: boolean;
  /** The app's model, which the chat can go back to. */
  app: Pick<ChatModel, "name" | "where"> | null;
}

/** Some providers offer hundreds, and a browser takes no message of any size. */
const MOST_MODELS = 300;

function models(own: ModelTargetSnapshot | null): (ChatModel & { choice: ModelChoice })[] {
  const state = useModelStore.getState();
  const filters = useSettingsStore.getState().providerModelFilters;
  // The app's model and the chat's are there, also where the user has hidden most.
  const inUse = [
    ...(own?.kind === "provider" ? [own.model] : []),
    ...(state.activeProvider === "provider" && state.activeProviderModel ? [state.activeProviderModel] : []),
  ];
  return [
    ...state.installed.filter(({ kind }) => kind === "chat").map((model) => ({
      key: localModelTargetKey(model.id), name: model.name, where: "local" as const, group: "", choice: { kind: "local" as const, model },
    })),
    ...state.ollamaModels.map(({ name, is_cloud }) => ({
      key: ollamaModelTargetKey(name), name, where: is_cloud ? "cloud" as const : "local" as const, group: "Ollama", choice: { kind: "ollama" as const, model: name },
    })),
    ...state.providers.filter(providerIsConnected).flatMap(({ id, label }) => {
      const filter = filters[id] ?? DEFAULT_PROVIDER_MODEL_FILTER;
      const shown = { ...filter, selectedModelIds: [...filter.selectedModelIds, ...inUse] };
      return visibleProviderModels(state.providerModels[id] ?? [], shown).map((model) => ({
        key: providerModelTargetKey(id, model.id), name: model.id, where: "cloud" as const, group: label, choice: { kind: "provider" as const, providerId: id, model: model.id },
      }));
    }),
  ];
}

/** `own` is the chat's own model, or null for a chat that follows the app. */
export function chatModelChoice(own: ModelTargetSnapshot | null): ChatModelChoice {
  const state = useModelStore.getState();
  const model = own?.key ?? appModelKey(state);
  const all = models(own);
  const provider = own ? own.kind === "provider" && { id: own.providerId, model: own.model }
    : state.activeProvider === "provider" && state.activeProviderId && state.activeProviderModel && { id: state.activeProviderId, model: state.activeProviderModel };
  const efforts = (provider && effortLevelsForProvider(provider.id)) || [];
  const effort = !provider || !efforts.length ? null
    : own ? own.effort : effortForProviderModel(state.effortByTarget, provider.id, provider.model);
  const localPath = own ? own.kind === "local" && own.modelPath : state.activeProvider === "local" && state.active?.path;
  const ofApp = all.find(({ key }) => key === appModelKey(state));
  const shown = all.filter(({ key }, at) => at < MOST_MODELS || key === model);
  return {
    models: shown.map(({ key, name, where, group }) => ({ key, name, where, group })),
    model: shown.some(({ key }) => key === model) ? model : null,
    loading: Boolean(localPath) && localModelState(localPath as string, state).status === "starting",
    efforts,
    effort: effort ?? null,
    own: own !== null,
    app: ofApp ? { name: ofApp.name, where: ofApp.where } : null,
  };
}

/** The choice that {@link chatModelChoice} names with `key`. */
export function choiceForKey(key: string, own: ModelTargetSnapshot | null): ModelChoice {
  const model = models(own).find((candidate) => candidate.key === key);
  if (!model) throw new Error("This model is not available any more");
  return model.choice;
}
