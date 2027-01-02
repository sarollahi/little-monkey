/**
 * Which local models running work needs.
 *
 * Several chats can have a local model each, and an idle one is unloaded when
 * another needs the memory. Between two requests of one answer a model looks
 * idle too, so the work names its model here for as long as it runs.
 */
import { invoke } from "@tauri-apps/api/core";

import { useModelStore } from "../store/modelStore";
import { ownModelOf } from "./sessionModel";

const needed = new Map<string, string>();

/** Also called when the window has loaded: what it held before that is over. */
export function tellLocalHolds(): Promise<void> {
  return invoke<void>("local_models_hold", { paths: [...new Set(needed.values())] }).catch((error) => {
    console.warn("Could not say which local models are in use:", error);
  });
}

/** The local model that a chat, or the app without one, runs on. */
export function localModelOf(sessionId?: string | null): string | null {
  const own = ownModelOf(sessionId);
  if (own) return own.kind === "local" ? own.modelPath : null;
  const { activeProvider, active } = useModelStore.getState();
  return activeProvider === "local" ? active?.path ?? null : null;
}

/** Settles once the model is safe from being unloaded. */
export async function holdLocalModel(work: string, path: string | null | undefined): Promise<void> {
  if (!path || needed.get(work) === path) return;
  needed.set(work, path);
  await tellLocalHolds();
}

export function releaseLocalModel(work: string): void {
  if (needed.delete(work)) void tellLocalHolds();
}

/** Keeps a model loaded until `work` is over, by default the one selected in the
 * app. */
export function holdUntil<T>(
  work: Promise<T>,
  path: string | null = useModelStore.getState().active?.path ?? null,
): Promise<T> {
  const id = crypto.randomUUID();
  void holdLocalModel(id, path);
  const release = () => releaseLocalModel(id);
  work.then(release, release);
  return work;
}

/** Keeps `path` loaded while `run` works. */
export async function withLocalModel<T>(path: string | null | undefined, run: () => Promise<T>): Promise<T> {
  const work = crypto.randomUUID();
  await holdLocalModel(work, path);
  try {
    return await run();
  } finally {
    releaseLocalModel(work);
  }
}
