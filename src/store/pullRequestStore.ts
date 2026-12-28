import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import type { ChatSession } from "./sessionStore";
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
  /** GitHub merges it by itself once everything it asks for is there. */
  merges_when_ready: boolean;
  can_merge_when_ready: boolean;
}

/** Mirrors `NewPullRequest`: what one of the open branch would be made of. */
export interface NewPullRequest {
  branch: string;
  base: string;
  /** The oldest first. */
  commits: { subject: string; body: string }[];
  changed_files: string[];
  bases: string[];
  template: string | null;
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
  /** Work that has no pull request yet. */
  unpublished: NewPullRequest | null;
  /** By address of the pull request. Ends with the window, like a running turn. */
  autoFix: Record<string, AutoFix>;
  /** Looks again. Never rejects: without `gh`, a login or a network there is
   * nothing to show. */
  refresh: () => Promise<void>;
  setAutoFix: (url: string, autoFix: AutoFix | null) => void;
}

/** Whether a chat is about the folder that is open here. One about another
 * folder has nothing to do with its pull requests, here or on another
 * computer. One without messages will be about the open folder. */
export function isAboutFolder(
  session: Pick<ChatSession, "messages" | "workspacePath" | "remoteWorkspace" | "recoveryOnly"> | undefined,
  root: string | null,
): boolean {
  return Boolean(session && !session.recoveryOnly && !session.remoteWorkspace
    && (session.messages.length === 0 || session.workspacePath === root));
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
      set((state) => (state.root === root ? state : { root, pullRequest: null, unpublished: null }));
      if (!root) continue;
      try {
        const pullRequest = await invoke<PullRequest | null>("pull_request_status");
        const unpublished = pullRequest?.state === "OPEN" ? null : await invoke<NewPullRequest | null>("pull_request_draft");
        // Another workspace by now: this answer may be about either of them.
        if (openRoot() === root) set({ pullRequest, unpublished });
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
    unpublished: null,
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
