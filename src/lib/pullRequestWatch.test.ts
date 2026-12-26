// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), sendFirst: vi.fn() }));
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<object>()), invoke: mocks.invoke }));
vi.mock("./messageQueue", () => ({ sendFirst: mocks.sendFirst }));

import { archiveFinishedChats, MAX_FIXES, watchPullRequests } from "./pullRequestWatch";
import { announceTurnEnd } from "./turnEnd";
import { usePullRequestStore, type PullRequest } from "../store/pullRequestStore";
import { useSessionStore } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { useWorkspaceStore, type WorkspaceRootInfo } from "../store/workspaceStore";

const URL_12 = "https://github.com/o/r/pull/12";
const sessions = () => useSessionStore.getState();
const session = (id: string) => sessions().sessions.find((s) => s.id === id)!;
const checks = (failed = 0, pending = 0) => ({ passed: 1, failed, pending, cancelled: 0 });
let answer: PullRequest | null;
let states: Record<string, string>;
let chat: string;
let stop = () => {};

function pullRequest(changes: Partial<PullRequest> = {}): PullRequest {
  return {
    number: 12, title: "Add totals", url: URL_12, state: "OPEN", is_draft: false, base: "main", head: "feat/totals",
    head_commit: "c1", has_conflicts: false, can_merge: true, review_decision: "", checks: checks(), unresolved_threads: 0,
    merges_when_ready: false, can_merge_when_ready: false,
    ...changes,
  };
}

function openFolder(path: string) {
  useWorkspaceStore.setState((state) => ({
    roots: [{ id: path, path, label: path, is_primary: true } as WorkspaceRootInfo],
    rootsVersion: state.rootsVersion + 1,
  }));
}

/** What the watcher does on its own every minute. */
const settle = () => vi.advanceTimersByTimeAsync(60_000);
const turnOn = () => usePullRequestStore.getState().setAutoFix(URL_12, { sessionId: chat, message: "Fix #12", tried: [] });

beforeEach(async () => {
  vi.useFakeTimers();
  localStorage.clear();
  answer = pullRequest();
  states = {};
  mocks.sendFirst.mockReset();
  mocks.invoke.mockReset().mockImplementation(async (command: string, args?: { url: string }) => {
    if (command === "pull_request_status") return answer;
    if (command === "pull_request_state") return states[args!.url] ?? Promise.reject(new Error("offline"));
    return null;
  });
  usePullRequestStore.setState({ root: null, pullRequest: null, autoFix: {} });
  useSettingsStore.setState({ showPullRequest: true, archiveFinishedChats: false });
  openFolder("/work/app");
  sessions().newSession();
  chat = sessions().activeSessionId;
  sessions().addMessage(chat, { role: "user", content: "Add totals" });
});

afterEach(() => {
  stop();
  stop = () => {};
  vi.useRealTimers();
});

describe("the pull request of the open folder", () => {
  it("is missing for work that has none yet, and only that is asked about", async () => {
    const work = { branch: "feat/x", base: "main", commits: [], changed_files: ["a"], bases: [], template: null };
    mocks.invoke.mockImplementation(async (command: string) => (command === "pull_request_draft" ? work : answer));
    stop = watchPullRequests(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(usePullRequestStore.getState().unpublished).toBeNull();
    expect(mocks.invoke).not.toHaveBeenCalledWith("pull_request_draft");
    answer = null;
    openFolder("/work/app");
    await vi.advanceTimersByTimeAsync(0);
    expect(usePullRequestStore.getState().unpublished).toEqual(work);
  });

  it("is read at the start, for another folder, and after a turn", async () => {
    stop = watchPullRequests(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(usePullRequestStore.getState().pullRequest?.number).toBe(12);
    answer = pullRequest({ number: 13 });
    openFolder("/work/other");
    await vi.advanceTimersByTimeAsync(0);
    expect(usePullRequestStore.getState()).toMatchObject({ root: "/work/other", pullRequest: { number: 13 } });
    answer = null;
    announceTurnEnd(chat, "done");
    await vi.advanceTimersByTimeAsync(0);
    expect(usePullRequestStore.getState().pullRequest).toBeNull();
  });

  it("is not taken from the folder that was open before", async () => {
    let first = (_value: PullRequest | null) => {};
    mocks.invoke.mockImplementationOnce(() => new Promise((resolve) => { first = resolve; }));
    stop = watchPullRequests(false);
    await vi.advanceTimersByTimeAsync(0);
    answer = null;
    openFolder("/work/other");
    first(pullRequest());
    await vi.advanceTimersByTimeAsync(0);
    expect(usePullRequestStore.getState()).toMatchObject({ root: "/work/other", pullRequest: null });
  });

  it("is not asked about when that is turned off", async () => {
    useSettingsStore.setState({ showPullRequest: false });
    stop = watchPullRequests(true);
    await settle();
    expect(mocks.invoke).not.toHaveBeenCalled();
  });
});

describe("fixing failed checks", () => {
  it("asks the agent once per commit, when all checks are through", async () => {
    turnOn();
    answer = pullRequest({ checks: checks(1, 2) });
    stop = watchPullRequests(false);
    await settle();
    expect(mocks.sendFirst).not.toHaveBeenCalled();
    answer = pullRequest({ checks: checks(1) });
    await settle();
    await settle();
    expect(mocks.sendFirst).toHaveBeenCalledExactlyOnceWith(chat, "Fix #12", true);
    answer = pullRequest({ checks: checks(1), head_commit: "c2" });
    await settle();
    expect(mocks.sendFirst).toHaveBeenCalledTimes(2);
  });

  it("starts at once when the checks have failed already", async () => {
    answer = pullRequest({ checks: checks(1) });
    stop = watchPullRequests(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(mocks.sendFirst).not.toHaveBeenCalled();
    turnOn();
    expect(mocks.sendFirst).toHaveBeenCalledTimes(1);
  });

  it("waits while the chat is working", async () => {
    answer = pullRequest({ checks: checks(1) });
    sessions().markTurnRunning(chat, true);
    turnOn();
    stop = watchPullRequests(false);
    await settle();
    expect(mocks.sendFirst).not.toHaveBeenCalled();
    sessions().markTurnRunning(chat, false);
    announceTurnEnd(chat, "done");
    await vi.advanceTimersByTimeAsync(0);
    expect(mocks.sendFirst).toHaveBeenCalledTimes(1);
  });

  it("gives up after some commits", async () => {
    turnOn();
    stop = watchPullRequests(false);
    for (let commit = 0; commit < MAX_FIXES + 3; commit++) {
      answer = pullRequest({ checks: checks(1), head_commit: `c${commit}` });
      await settle();
    }
    expect(mocks.sendFirst).toHaveBeenCalledTimes(MAX_FIXES);
    expect(usePullRequestStore.getState().autoFix).toEqual({});
  });
});

describe("archiving finished chats", () => {
  beforeEach(async () => {
    stop = watchPullRequests(false);
    announceTurnEnd(chat, "done");
    await vi.advanceTimersByTimeAsync(0);
    sessions().newSession();
    useSettingsStore.setState({ archiveFinishedChats: true });
  });

  it("archives a chat once its pull request is merged, and only once", async () => {
    expect(session(chat).pullRequestUrl).toBe(URL_12);
    states[URL_12] = "OPEN";
    await archiveFinishedChats();
    expect(session(chat).archived).toBe(false);
    states[URL_12] = "MERGED";
    await archiveFinishedChats();
    expect(session(chat).archived).toBe(true);
    sessions().unarchiveSession(chat);
    await archiveFinishedChats();
    expect(session(chat).archived).toBe(false);
  });

  it("leaves open and pinned chats alone, and all of them when GitHub does not answer", async () => {
    await archiveFinishedChats();
    expect(session(chat).archived).toBe(false);
    states[URL_12] = "CLOSED";
    sessions().togglePin(chat);
    await archiveFinishedChats();
    expect(session(chat).archived).toBe(false);
    sessions().togglePin(chat);
    sessions().switchSession(chat);
    await archiveFinishedChats();
    expect(session(chat).archived).toBe(false);
  });

  it("does nothing unless it is turned on", async () => {
    states[URL_12] = "MERGED";
    useSettingsStore.setState({ archiveFinishedChats: false });
    await archiveFinishedChats();
    expect(session(chat).archived).toBe(false);
  });
});
