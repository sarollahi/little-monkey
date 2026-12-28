import { create } from "zustand";

import type { ComposerDraft } from "../store/messageQueueStore";

/** What is written in a chat's composer but not sent. */
export interface UnsentMessage extends ComposerDraft {
  /** Quick entry: send it as soon as the chat is on screen. */
  send?: boolean;
}

export const EMPTY_DRAFT: UnsentMessage = { input: "", attachments: [], pastedPlacements: [] };

const isEmpty = ({ input, attachments }: UnsentMessage) => !input.trim() && attachments.length === 0;

/** The unsent messages of the chats that are not on screen, by session id. */
export const useDraftStore = create<Record<string, UnsentMessage>>(() => ({}));
/** The composers on screen, which hold their text themselves. */
const onScreen = new Map<string, () => UnsentMessage>();

export function keepDraft(sessionId: string, draft: UnsentMessage): void {
  if (!isEmpty(draft)) useDraftStore.setState({ [sessionId]: draft });
}

/** Hands the draft over to the composer, which keeps it from then on. */
export function takeDraft(sessionId: string): UnsentMessage {
  const { [sessionId]: draft, ...others } = useDraftStore.getState();
  if (draft) useDraftStore.setState(others, true);
  return draft ?? EMPTY_DRAFT;
}

export function hasDraft(sessionId: string): boolean {
  return sessionId in useDraftStore.getState() || !isEmpty(onScreen.get(sessionId)?.() ?? EMPTY_DRAFT);
}

/** Keeps what is in a composer when its chat leaves the screen. */
export function attachComposer(sessionId: string, read: () => UnsentMessage): () => void {
  onScreen.set(sessionId, read);
  return () => {
    onScreen.delete(sessionId);
    keepDraft(sessionId, read());
  };
}
