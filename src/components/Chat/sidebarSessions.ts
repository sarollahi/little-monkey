import { useState } from "react";

import { useSessionStore, type ChatSession } from "../../store/sessionStore";
import { awaitsAnswer } from "../../lib/questions";
import { awaitsPlanApproval } from "./sessionStatus";

const MINUTE_MS = 60_000;

/**
 * Whether a session's row would look the same. Writing a reply replaces the
 * session object for every chunk, but only its last message's text and the
 * time of the change differ, and a row shows neither: its time is a rounded
 * "5 min ago", and a new message still counts as a change.
 */
export function sameSidebarRow(a: ChatSession, b: ChatSession): boolean {
  if (a === b) return true;
  const keys = new Set([...Object.keys(a), ...Object.keys(b)]) as Set<keyof ChatSession>;
  keys.delete("messages");
  keys.delete("updatedAt");
  for (const key of keys) {
    if (a[key] !== b[key]) return false;
  }
  return (
    a.messages.length === b.messages.length &&
    Math.floor(a.updatedAt / MINUTE_MS) === Math.floor(b.updatedAt / MINUTE_MS) &&
    awaitsPlanApproval(a) === awaitsPlanApproval(b) &&
    awaitsAnswer(a) === awaitsAnswer(b)
  );
}

export function createSidebarSessionsSelector(): (state: { sessions: ChatSession[] }) => ChatSession[] {
  let last: ChatSession[] | null = null;
  return ({ sessions }) => {
    const shown = last;
    if (shown?.length === sessions.length && sessions.every((session, i) => sameSidebarRow(shown[i], session))) {
      return shown;
    }
    last = sessions;
    return sessions;
  };
}

/** The sessions as the sidebar needs them. Message text in here can be behind
 * a reply that is still being written; read the store for the current one. */
export function useSidebarSessions(): ChatSession[] {
  const [select] = useState(createSidebarSessionsSelector);
  return useSessionStore(select);
}
