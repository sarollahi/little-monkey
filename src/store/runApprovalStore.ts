import { create } from "zustand";
import type { RunApproval } from "../lib/runApproval";

/**
 * The approvals that chats wait for whose turn runs in the background service,
 * by session. `permissionStore` has those of turns that run in this app.
 * Never saved: watching the turn again after a restart brings them back.
 */
interface RunApprovalState {
  waiting: Record<string, RunApproval>;
  /** Called with every look at a running turn; without an approval it is over. */
  note: (sessionId: string, approval: RunApproval | undefined) => void;
}

export const useRunApprovalStore = create<RunApprovalState>((set) => ({
  waiting: {},
  note: (sessionId, approval) => set((state) => {
    if (state.waiting[sessionId]?.requestId === approval?.requestId) return state;
    const { [sessionId]: _over, ...waiting } = state.waiting;
    return { waiting: approval ? { ...waiting, [sessionId]: approval } : waiting };
  }),
}));
