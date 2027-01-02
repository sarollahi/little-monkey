import { create } from "zustand";
import type { AttachmentRef } from "../lib/agentLoop";
import type { PastedTextPlacement } from "../lib/pastedText";

/** What the composer held, so that a queued message can be edited there. */
export interface ComposerDraft {
  input: string;
  attachments: AttachmentRef[];
  pastedPlacements: PastedTextPlacement[];
}

export interface QueuedMessage {
  id: string;
  /** The message as it will be sent, pasted text included. */
  text: string;
  /** Without the pasted text, which is part of `text`. */
  attachments: AttachmentRef[];
  ultracode: boolean;
  localModelPath?: string;
  /** See `runAgentTurn`. */
  changesOptional?: boolean;
  draft: ComposerDraft;
}

interface MessageQueueState {
  /** Messages waiting for the running turn, oldest first. Not persisted, like
   * the text in the composer. */
  queues: Record<string, QueuedMessage[]>;
  /** The queued message that is on its way out or being answered, by session. */
  dispatching: Record<string, string>;
  /** Why the last queued message of a session could not be sent. */
  failures: Record<string, { reason: unknown }>;
  add: (sessionId: string, message: Omit<QueuedMessage, "id">) => void;
  remove: (sessionId: string, id: string) => QueuedMessage | null;
  putFirst: (sessionId: string, message: QueuedMessage) => void;
  setDispatching: (sessionId: string, id: string | null) => void;
  setFailure: (sessionId: string, reason: unknown | null) => void;
  clear: (sessionId: string) => void;
}

const NONE: QueuedMessage[] = [];

function without<T>(record: Record<string, T>, key: string): Record<string, T> {
  if (!(key in record)) return record;
  const { [key]: _removed, ...rest } = record;
  return rest;
}

export const useMessageQueueStore = create<MessageQueueState>((set, get) => ({
  queues: {},
  dispatching: {},
  failures: {},

  add: (sessionId, message) => set((state) => ({
    queues: {
      ...state.queues,
      [sessionId]: [...(state.queues[sessionId] ?? NONE), { ...message, id: crypto.randomUUID() }],
    },
  })),

  remove: (sessionId, id) => {
    const queue = get().queues[sessionId] ?? NONE;
    const found = queue.find((message) => message.id === id);
    if (!found) return null;
    const rest = queue.filter((message) => message !== found);
    set((state) => ({
      queues: rest.length > 0 ? { ...state.queues, [sessionId]: rest } : without(state.queues, sessionId),
    }));
    return found;
  },

  putFirst: (sessionId, message) => set((state) => ({
    queues: {
      ...state.queues,
      [sessionId]: [message, ...(state.queues[sessionId] ?? NONE).filter((other) => other.id !== message.id)],
    },
  })),

  setDispatching: (sessionId, id) => set((state) => ({
    dispatching: id === null ? without(state.dispatching, sessionId) : { ...state.dispatching, [sessionId]: id },
  })),

  setFailure: (sessionId, reason) => set((state) => ({
    failures: reason === null ? without(state.failures, sessionId) : { ...state.failures, [sessionId]: { reason } },
  })),

  clear: (sessionId) => set((state) => ({
    queues: without(state.queues, sessionId),
    dispatching: without(state.dispatching, sessionId),
    failures: without(state.failures, sessionId),
  })),
}));

export function selectQueue(sessionId: string) {
  return (state: MessageQueueState): QueuedMessage[] => state.queues[sessionId] ?? NONE;
}
