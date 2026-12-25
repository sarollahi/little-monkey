/**
 * Keeps an eye on the pull request of the open workspace: refreshes what the
 * bar above the composer shows, hands failed checks to a chat that was told to
 * fix them, and archives chats whose pull request is finished.
 */
import { invoke } from "@tauri-apps/api/core";
import { useMessageQueueStore } from "../store/messageQueueStore";
import { usePullRequestStore } from "../store/pullRequestStore";
import { useSessionStore, type ChatSession } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { useWorkspaceStore } from "../store/workspaceStore";
import { sendFirst } from "./messageQueue";
import { onTurnEnd } from "./turnEnd";

/** While checks run, or a chat waits for them. */
const BUSY_MS = 60_000;
const QUIET_MS = 5 * 60_000;
const ARCHIVE_MS = 60 * 60_000;
/** Pull requests asked about in one round of archiving. */
const MAX_ASKED = 20;
/** Commits the agent gets to make the checks pass before a person is needed. */
export const MAX_FIXES = 5;

function isBusy(sessionId: string): boolean {
  const { queues, dispatching } = useMessageQueueStore.getState();
  return Boolean(
    useSessionStore.getState().runningTurns[sessionId] || dispatching[sessionId] || queues[sessionId]?.length,
  );
}

/** Hands failed checks to the agent, once per commit and not before all of them are through. */
export function fixFailedChecks(): void {
  const { root, pullRequest, autoFix, setAutoFix } = usePullRequestStore.getState();
  if (pullRequest?.state !== "OPEN") return;
  const order = autoFix[pullRequest.url];
  if (!order || pullRequest.checks.failed === 0 || pullRequest.checks.pending > 0) return;
  if (order.tried.includes(pullRequest.head_commit)) return;
  const session = useSessionStore.getState().sessions.find(({ id }) => id === order.sessionId);
  if (!session || session.archived || order.tried.length >= MAX_FIXES) {
    setAutoFix(pullRequest.url, null);
    return;
  }
  // Tried again at the end of its turn, or when its folder is open again.
  if ((session.messages.length > 0 && session.workspacePath !== root) || isBusy(session.id)) return;
  setAutoFix(pullRequest.url, { ...order, tried: [...order.tried, pullRequest.head_commit] });
  sendFirst(session.id, order.message, true);
}

function mayArchive(session: ChatSession): boolean {
  const { activeSessionId, splitSessionId } = useSessionStore.getState();
  return Boolean(session.pullRequestUrl)
    && !session.archived
    && !session.pinned
    && session.id !== activeSessionId
    && session.id !== splitSessionId
    && !isBusy(session.id);
}

/** Archives the chats that worked on a pull request which is merged or closed now. */
export async function archiveFinishedChats(): Promise<void> {
  if (!useSettingsStore.getState().archiveFinishedChats) return;
  const candidates = useSessionStore.getState().sessions.filter(mayArchive);
  const urls = [...new Set(candidates.map((session) => session.pullRequestUrl!))].slice(0, MAX_ASKED);
  for (const url of urls) {
    const state = await invoke<string>("pull_request_state", { url }).catch(() => null);
    if (state !== "MERGED" && state !== "CLOSED") continue;
    // Things may have changed while GitHub was asked.
    for (const session of useSessionStore.getState().sessions) {
      if (session.pullRequestUrl !== url || !mayArchive(session)) continue;
      // Forgotten first, so that a chat the user brings back stays.
      useSessionStore.getState().setPullRequestUrl(session.id, null);
      useSessionStore.getState().archiveSession(session.id);
    }
  }
}

/** Starts watching; `owner` is the one window that archives. */
export function watchPullRequests(owner: boolean): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;

  async function look(): Promise<void> {
    clearTimeout(timer);
    const { showPullRequest } = useSettingsStore.getState();
    const store = usePullRequestStore.getState();
    // Nobody is looking: only a chat that waits for checks needs to know.
    const wanted = showPullRequest && (!document.hidden || Object.keys(store.autoFix).length > 0);
    if (wanted) {
      await store.refresh();
      if (!stopped) fixFailedChecks();
    }
    if (stopped) return;
    const { pullRequest, autoFix } = usePullRequestStore.getState();
    const busy = pullRequest?.state === "OPEN" && (pullRequest.checks.pending > 0 || Boolean(autoFix[pullRequest.url]));
    clearTimeout(timer);
    timer = setTimeout(() => void look(), busy ? BUSY_MS : QUIET_MS);
  }

  const onVisible = () => {
    if (!document.hidden) void look();
  };
  document.addEventListener("visibilitychange", onVisible);
  const stops = [
    () => document.removeEventListener("visibilitychange", onVisible),
    useWorkspaceStore.subscribe((state, before) => {
      if (state.rootsVersion !== before.rootsVersion) void look();
    }),
    useSettingsStore.subscribe((state, before) => {
      if (state.showPullRequest && !before.showPullRequest) void look();
      if (owner && state.archiveFinishedChats && !before.archiveFinishedChats) void archiveFinishedChats();
    }),
    // Turning it on for checks that have failed already must not have to wait.
    usePullRequestStore.subscribe((state, before) => {
      if (state.autoFix !== before.autoFix) fixFailedChecks();
    }),
    onTurnEnd((sessionId) => {
      void look().then(() => {
        // The agent may have opened it during this very turn.
        const { root, pullRequest } = usePullRequestStore.getState();
        const session = useSessionStore.getState().sessions.find(({ id }) => id === sessionId);
        if (session && session.workspacePath === root && pullRequest?.state === "OPEN") {
          useSessionStore.getState().setPullRequestUrl(sessionId, pullRequest.url);
        }
      });
    }),
  ];
  void look();
  if (owner) {
    void archiveFinishedChats();
    const archiving = setInterval(() => void archiveFinishedChats(), ARCHIVE_MS);
    stops.push(() => clearInterval(archiving));
  }
  return () => {
    stopped = true;
    clearTimeout(timer);
    for (const stop of stops) stop();
  };
}
