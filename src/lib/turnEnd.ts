/**
 * Tells the rest of the app that a turn is over and the session is free again.
 *
 * `runAgentTurn`'s own promise settles later than that: it still captures
 * memories from the finished turn, which can take a minute.
 */
import type { ResolvedTarget } from "./turnEngine";

export type TurnEnd = "done" | "cancelled" | "error";

/** `target` is the model that answered, or null if none did. */
type Listener = (sessionId: string, end: TurnEnd, target: ResolvedTarget | null) => void;

const listeners = new Set<Listener>();
const answeredBy = new Map<string, ResolvedTarget>();

/** Called by the running turn, which may change its model on the way. */
export function noteTurnTarget(sessionId: string, target: ResolvedTarget): void {
  answeredBy.set(sessionId, target);
}

/** The model that answers, or has just answered, in this chat. */
export function turnTarget(sessionId: string): ResolvedTarget | null {
  return answeredBy.get(sessionId) ?? null;
}

const waiting = new Set<string>();
const waitingListeners = new Set<(sessionId: string) => void>();

/** Called when a background turn starts to wait for an approval. */
export function onTurnWaiting(listener: (sessionId: string) => void): () => void {
  waitingListeners.add(listener);
  return () => waitingListeners.delete(listener);
}

/** Called with every status of a background turn; only a change is passed on. */
export function noteTurnWaiting(sessionId: string, isWaiting: boolean): void {
  if (!isWaiting) waiting.delete(sessionId);
  else if (!waiting.has(sessionId)) {
    waiting.add(sessionId);
    for (const listener of waitingListeners) listener(sessionId);
  }
}

export function onTurnEnd(listener: Listener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function announceTurnEnd(sessionId: string, end: TurnEnd): void {
  const target = answeredBy.get(sessionId) ?? null;
  answeredBy.delete(sessionId);
  waiting.delete(sessionId);
  for (const listener of listeners) {
    try {
      listener(sessionId, end, target);
    } catch (error) {
      console.error("A turn-end listener failed:", error);
    }
  }
}
