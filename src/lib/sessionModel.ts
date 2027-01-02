/**
 * The model and effort of one chat.
 *
 * A chat can have its own choice (`ChatSession.modelTarget`). Without one it
 * follows the model that is selected in the app, which is also what new chats
 * start with. Nothing that happens in one chat changes that selection or another
 * chat, so chats can run on different models at the same time.
 *
 * The stored snapshot only says which model it is. Every turn looks that model
 * up again, and the snapshot still has its name when the model is gone.
 */
import {
  contextLimitOf,
  effortForTarget,
  providerIsConnected,
  useModelStore,
  type EffortLevel,
  type LlamaStatus,
  type ModelInfo,
} from "../store/modelStore";
import { useSessionStore } from "../store/sessionStore";
import { useUsageStore } from "../store/usageStore";
import {
  buildModelTargetInventory,
  effortForProviderModel,
  effortLevelsForProvider,
  findActiveModelTarget,
  localModelTarget,
  localModelTargetKey,
  ollamaModelTargetKey,
  providerModelTarget,
  providerModelTargetKey,
  type ModelTargetSnapshot,
} from "./modelTargets";
import { translate } from "./i18n";
import type { ResolvedTarget } from "./turnEngine";

/** What can be picked for a chat or for the app. */
export type ModelChoice =
  | { kind: "local"; model: ModelInfo }
  | { kind: "ollama"; model: string }
  | { kind: "provider"; providerId: string; model: string };

/** The chat's own model, or null while it follows the app. */
export function ownModelOf(sessionId: string | null | undefined): ModelTargetSnapshot | null {
  if (!sessionId) return null;
  return useSessionStore.getState().sessions.find((session) => session.id === sessionId)?.modelTarget ?? null;
}

export function useOwnModel(sessionId: string | null | undefined): ModelTargetSnapshot | null {
  return useSessionStore((state) =>
    sessionId ? state.sessions.find((session) => session.id === sessionId)?.modelTarget ?? null : null);
}

export function choiceKey(choice: ModelChoice): string {
  if (choice.kind === "local") return localModelTargetKey(choice.model.id);
  return choice.kind === "ollama"
    ? ollamaModelTargetKey(choice.model)
    : providerModelTargetKey(choice.providerId, choice.model);
}

/** The key of the model selected in the app, or null if there is none yet. */
export function appModelKey(state = useModelStore.getState()): string | null {
  if (state.activeProvider === "local") return state.active && localModelTargetKey(state.active.id);
  if (state.activeProvider === "ollama") return state.activeOllamaModel && ollamaModelTargetKey(state.activeOllamaModel);
  return state.activeProviderId && state.activeProviderModel
    ? providerModelTargetKey(state.activeProviderId, state.activeProviderModel)
    : null;
}

export function appModelName(state = useModelStore.getState()): string | null {
  if (state.activeProvider === "local") return state.active?.name ?? null;
  return state.activeProvider === "ollama" ? state.activeOllamaModel : state.activeProviderModel;
}

/** Whether new chats start with exactly this model and effort. */
export function isAppChoice(target: ModelTargetSnapshot, state = useModelStore.getState()): boolean {
  return target.key === appModelKey(state)
    && (target.kind !== "provider" || !effortLevelsForProvider(target.providerId)
      || target.effort === effortForProviderModel(state.effortByTarget, target.providerId, target.model));
}

/** The model that the next message of this chat goes to, as a key. */
export function chatModelKey(sessionId: string | null | undefined): string | null {
  return ownModelOf(sessionId)?.key ?? appModelKey();
}

/** The effort that goes with `target` in this chat: the chat's own for its own
 * model, and the one saved for that model everywhere else. */
export function chatEffort(sessionId: string | null | undefined, target: ResolvedTarget): EffortLevel | undefined {
  const own = ownModelOf(sessionId);
  const isOwn = own && (own.kind === "provider"
    ? target.kind === "provider" && target.providerId === own.providerId && target.model === own.model
    : own.kind === "ollama" && target.kind === "ollama" && target.model === own.model);
  return isOwn ? own.effort : effortForTarget(target);
}

function snapshotOf(choice: ModelChoice): ModelTargetSnapshot | null {
  const state = useModelStore.getState();
  if (choice.kind === "local") return choice.model.path ? localModelTarget(choice.model) : null;
  if (choice.kind === "provider") {
    const provider = state.providers.find((candidate) => candidate.id === choice.providerId);
    const model = state.providerModels[choice.providerId]?.find((candidate) => candidate.id === choice.model);
    return provider && model ? providerModelTarget(provider, model, state.effortByTarget) : null;
  }
  const key = choiceKey(choice);
  return buildModelTargetInventory(state).targets.find((target) => target.key === key) ?? null;
}

/** The model that `choice` names, after another look if the lists do not have it. */
export async function findModel(choice: ModelChoice): Promise<ModelTargetSnapshot> {
  const store = useModelStore.getState();
  const known = snapshotOf(choice);
  if (known) return known;
  if (choice.kind === "ollama") await store.refreshOllama().catch(() => {});
  if (choice.kind === "provider") {
    await store.refreshProviders().then(() => store.refreshProviderModels(choice.providerId)).catch(() => {});
  }
  const found = snapshotOf(choice);
  if (found) return found;
  const name = choice.kind === "local" ? choice.model.name : choice.model;
  throw new Error(translate("SessionModel.notThere", { model: name }));
}

function selectInApp(choice: ModelChoice): Promise<void> {
  const store = useModelStore.getState();
  if (choice.kind === "local") return store.selectLocal(choice.model);
  if (choice.kind === "ollama") store.useOllamaModel(choice.model);
  else store.useProviderModel(choice.providerId, choice.model);
  return Promise.resolve();
}

/**
 * Gives the chat its own model. Without a chat, or when nothing is selected in
 * the app yet, it becomes the app's model too: otherwise the first pick would
 * leave every other chat without one.
 *
 * A local model is loaded right away, and the promise settles when it is ready.
 */
export function chooseModel(sessionId: string | null | undefined, choice: ModelChoice): Promise<void> {
  if (!sessionId) return selectInApp(choice);
  return pickModel(choice, (target) => useSessionStore.getState().setSessionModelTarget(sessionId, target));
}

/** The same for a chat that does not exist yet: `keep` gets its model. */
export async function pickModel(choice: ModelChoice, keep: (target: ModelTargetSnapshot) => void): Promise<void> {
  const target = snapshotOf(choice) ?? await findModel(choice);
  const first = appModelKey() === null;
  keep(target);
  if (first) return selectInApp(choice);
  const store = useModelStore.getState();
  if (choice.kind === "local") await store.serveLocal(choice.model);
  else if (choice.kind === "ollama") void store.loadOllamaContextLimit(choice.model);
  else store.noteProviderModel(choice.providerId, choice.model);
}

/** Lets the chat follow the app again. */
export function followApp(sessionId: string): void {
  useSessionStore.getState().setSessionModelTarget(sessionId, null);
}

/** What `target` is called where models are picked, if it is still there. */
function choiceOf(target: ModelTargetSnapshot): ModelChoice | null {
  if (target.kind === "ollama") return { kind: "ollama", model: target.model };
  if (target.kind === "provider") return { kind: "provider", providerId: target.providerId, model: target.model };
  const model = installedModel(target);
  return model ? { kind: "local", model } : null;
}

/** The context window of the model that the chat's next message goes to, or null
 * if it is not known, for a local model before it is loaded. */
export function chatContextWindow(
  sessionId: string | null | undefined,
  state = useModelStore.getState(),
  ofApp = useUsageStore.getState().contextLimit,
): number | null {
  const own = ownModelOf(sessionId);
  return !own || own.key === appModelKey(state) ? ofApp : contextLimitOf(own);
}

/** Makes the chat's model and effort the app's, for new chats and for every chat
 * that follows the app. */
export async function makeAppModel(sessionId: string): Promise<void> {
  const own = ownModelOf(sessionId);
  const choice = own && choiceOf(own);
  if (!choice) return;
  if (own.kind === "provider" && effortLevelsForProvider(own.providerId)) {
    useModelStore.getState().setEffortForTarget(own.key, own.effort ?? null);
  }
  await selectInApp(choice);
}

/** Sets how hard the model thinks in this chat, which then keeps its model. */
export function chooseEffort(sessionId: string, effort: EffortLevel | null): void {
  const target = withEffort(ownModelOf(sessionId), effort);
  if (target) useSessionStore.getState().setSessionModelTarget(sessionId, target);
}

/** `own`, or else the app's model, with another effort. */
export function withEffort(own: ModelTargetSnapshot | null, effort: EffortLevel | null): ModelTargetSnapshot | null {
  const state = useModelStore.getState();
  const target = own ?? findActiveModelTarget(buildModelTargetInventory(state), state);
  if (!target) return null;
  const { effort: _before, ...rest } = target;
  return effort ? { ...rest, effort } : rest;
}

/** How far the local model at `path` is, be it the one selected in the app or one
 * that runs for a chat, and why it could not be loaded. */
export function localModelState(
  path: string,
  state = useModelStore.getState(),
): { status: LlamaStatus; error: string | null } {
  const served = state.servedLocal[path];
  if (state.active?.path === path && state.activeProvider === "local" && served?.status !== "starting") {
    return { status: state.llamaStatus, error: state.llamaError };
  }
  return { status: served?.status ?? "stopped", error: served?.error ?? null };
}

/** The installed local model that `target` names. The file is what counts: an id
 * can be given again. */
export function installedModel(target: ModelTargetSnapshot): ModelInfo | null {
  if (target.kind !== "local") return null;
  return useModelStore.getState().installed.find((model) => model.installed && model.path === target.modelPath) ?? null;
}

export type ModelProblem = "removed" | "noKey" | "notOffered" | "ollamaMissing" | "ollamaOff";

/** Why the chat's own model cannot answer now, as far as the app knows. */
export function modelProblem(
  target: ModelTargetSnapshot,
  state: Pick<ReturnType<typeof useModelStore.getState>,
    "installed" | "providers" | "providerModels" | "ollamaModels" | "ollamaReachable">,
): ModelProblem | null {
  if (target.kind === "local") {
    return state.installed.some((model) => model.installed && model.path === target.modelPath) ? null : "removed";
  }
  if (target.kind === "ollama") {
    if (state.ollamaModels.some((model) => model.name === target.model)) return null;
    return state.ollamaReachable ? "ollamaMissing" : "ollamaOff";
  }
  const provider = state.providers.find((candidate) => candidate.id === target.providerId);
  if (!provider) return "removed";
  if (!providerIsConnected(provider)) return "noKey";
  // Without a list nobody knows, and the request will tell.
  const offered = state.providerModels[target.providerId];
  return !offered?.length || offered.some((model) => model.id === target.model) ? null : "notOffered";
}

/** `modelProblem` for a picker, which is also there before the lists are. */
export function shownModelProblem(target: ModelTargetSnapshot, state = useModelStore.getState()): ModelProblem | null {
  const loaded = target.kind === "local" ? state.curated.length > 0 || state.installed.length > 0
    : target.kind === "ollama" ? state.ollamaReachable || state.ollamaVersion !== null || state.ollamaBinaryFound
      : state.providers.length > 0;
  return loaded ? modelProblem(target, state) : null;
}
