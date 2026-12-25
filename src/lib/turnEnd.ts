/**
 * Tells the rest of the app that a turn is over and the session is free again.
 *
 * `runAgentTurn`'s own promise settles later than that: it still captures
 * memories from the finished turn, which can take a minute.
 */
export type TurnEnd = "done" | "cancelled" | "error";

type Listener = (sessionId: string, end: TurnEnd) => void;

const listeners = new Set<Listener>();

export function onTurnEnd(listener: Listener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function announceTurnEnd(sessionId: string, end: TurnEnd): void {
  for (const listener of listeners) {
    try {
      listener(sessionId, end);
    } catch (error) {
      console.error("A turn-end listener failed:", error);
    }
  }
}
