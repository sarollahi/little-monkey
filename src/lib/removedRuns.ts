/** Runs whose answer the person took out of a chat, by rewinding or clearing it.
 * The background service goes on listing a finished run for a week, and an app
 * that is started again would put its answer back (see `daemonTurnRecovery`). */
import type { ChatMessage } from "./llamaClient";

const KEY = "little-monkey.removed-runs";
const KEPT = 200;
/** Holds in this window even when nothing can be stored. */
const removedHere = new Set<string>();

function removedRuns(): string[] {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(stored) ? stored.filter((run) => typeof run === "string") : [];
  } catch {
    return [];
  }
}

export function noteRemovedRuns(messages: readonly ChatMessage[]): void {
  const runs = messages.flatMap((message) => message.durableTurn?.runId ?? []);
  if (runs.length === 0) return;
  for (const run of runs) removedHere.add(run);
  try {
    localStorage.setItem(KEY, JSON.stringify([...new Set([...removedRuns(), ...runs])].slice(-KEPT)));
  } catch {
    // Without storage the answer comes back at the next start.
  }
}

export function wasRemoved(runId: string): boolean {
  return removedHere.has(runId) || removedRuns().includes(runId);
}
