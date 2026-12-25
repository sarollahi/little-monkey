/** Bringing back a chat that was just deleted or cleared. */
import type { ChatSession, ComparisonBranch, SessionGroup } from "./sessionStore";

export interface UndoableSession {
  kind: "deleted" | "cleared";
  /** The chat as it was, and its place in the list. */
  session: ChatSession;
  index: number;
  wasActive: boolean;
  /** The empty chat that took its place, if one did. */
  replacementId: string | null;
  /** A comparison ends when only one of its chats is left. */
  endedComparison: { group: SessionGroup; survivor: { id: string; branch: ComparisonBranch } | null } | null;
}

interface SessionList {
  sessions: ChatSession[];
  groups: SessionGroup[];
  activeSessionId: string;
}

export function restoreSession(state: SessionList, undoable: UndoableSession): SessionList {
  const { session, replacementId, endedComparison } = undoable;
  if (state.sessions.some((candidate) => candidate.id === session.id)) return state;

  const groups = endedComparison && !state.groups.some((group) => group.id === endedComparison.group.id)
    ? [...state.groups, endedComparison.group]
    : state.groups;
  const survivor = endedComparison?.survivor;
  const sessions = state.sessions
    // Something may have been written in the replacement since.
    .filter((candidate) => candidate.id !== replacementId || candidate.messages.length > 0)
    .map((candidate) => candidate.id === survivor?.id
      ? { ...candidate, groupId: survivor.branch.comparisonId, comparisonBranch: survivor.branch }
      : candidate);
  const groupId = groups.some((group) => group.id === session.groupId) ? session.groupId : null;
  sessions.splice(undoable.index, 0, { ...session, groupId });

  const activeIsGone = !sessions.some((candidate) => candidate.id === state.activeSessionId);
  return { sessions, groups, activeSessionId: undoable.wasActive || activeIsGone ? session.id : state.activeSessionId };
}
