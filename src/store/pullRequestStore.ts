import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import { primaryRoot, useWorkspaceStore } from "./workspaceStore";

/** Mirrors `PullRequest` in `src-tauri/src/pull_request.rs`. */
export interface PullRequest {
  number: number;
  title: string;
  url: string;
  state: "OPEN" | "MERGED" | "CLOSED";
  is_draft: boolean;
  base: string;
  head: string;
  head_commit: string;
  has_conflicts: boolean;
  can_merge: boolean;
  review_decision: string;
  checks: { passed: number; failed: number; pending: number; cancelled: number };
  unresolved_threads: number | null;
}

/** A chat that was told to keep fixing the checks of a pull request. */
export interface AutoFix {
  sessionId: string;
  /** What to say to the agent, in the language it was turned on in. */
  message: string;
  /** Commits whose failed checks were handed to the agent already. */
  tried: string[];
}

interface PullRequestState {
  /** The workspace `pullRequest` was read in. */
  root: string | null;
  pullRequest: PullRequest | null;
  /** By address of the pull request. Ends with the window, like a running turn. */
  autoFix: Record<string, AutoFix>;
  /** Looks again. Never rejects: without `gh`, a login or a network there is
   * nothing to show. */
  refresh: () => Promise<void>;
  setAutoFix: (url: string, autoFix: AutoFix | null) => void;
}

const openRoot = () => primaryRoot(useWorkspaceStore.getState().roots)?.path ?? null;

let looking: Promise<void> | null = null;
let lookAgain = false;

export const usePullRequestStore = create<PullRequestState>((set) => {
  async function look(): Promise<void> {
    await null; // `looking` is set by now.
    while (lookAgain) {
      lookAgain = false;
      const root = openRoot();
      set((state) => (state.root === root ? state : { root, pullRequest: null }));
      if (!root) continue;
      try {
        const pullRequest = await invoke<PullRequest | null>("pull_request_status");
        // Another workspace by now: this answer may be about either of them.
        if (openRoot() === root) set({ pullRequest });
        else lookAgain = true;
      } catch (error) {
        console.debug("No pull request to show:", error);
      }
    }
    looking = null;
  }

  return {
    root: null,
    pullRequest: null,
    autoFix: {},
    refresh: () => {
      lookAgain = true;
      looking ??= look();
      return looking;
    },
    setAutoFix: (url, autoFix) => set((state) => {
      const { [url]: _, ...others } = state.autoFix;
      return { autoFix: autoFix ? { ...others, [url]: autoFix } : others };
    }),
  };
});
