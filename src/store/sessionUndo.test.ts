// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const hooks = vi.hoisted(() => ({ fire: vi.fn() }));
vi.mock("../lib/userHooks", async (original) => ({ ...(await original<object>()), fireObservedHooks: hooks.fire }));

import { isDaemonSessionDismissed } from "../lib/daemonSessionDismissals";
import { hasAutomaticTitle, useSessionStore, type ChatSession, type SessionGroup } from "./sessionStore";

const store = () => useSessionStore.getState();
const ids = () => store().sessions.map((session) => session.id);
const chat = (id: string, patch: Partial<ChatSession> = {}): ChatSession => ({
  id, title: id, messages: [{ role: "user", content: `about ${id}` }], createdAt: 1, updatedAt: 1, pinned: false,
  unread: false, archived: false, groupId: null, modelTarget: null, comparisonBranch: null, workspacePath: null,
  personaId: null, attachedStackIds: [], docChatMode: false, subagentRuns: {}, ...patch,
});

function open(sessions: ChatSession[], groups: SessionGroup[] = []): void {
  useSessionStore.setState({
    sessions, groups, activeSessionId: sessions[0].id, messages: sessions[0].messages,
    splitSessionId: null, runningTurns: {}, undoableSession: null,
  });
}

beforeEach(() => { hooks.fire.mockReset(); localStorage.clear(); });

describe("undoing a deleted chat", () => {
  it("puts it back where it was, and open if it was", () => {
    const b = chat("b", { updatedAt: 5 });
    open([chat("a"), b, chat("c", { updatedAt: 9 })]);
    store().switchSession("b");
    store().deleteSession("b");
    expect([ids(), store().activeSessionId, isDaemonSessionDismissed("b")]).toEqual([["a", "c"], "c", true]);
    store().undoSession();
    expect([ids(), store().activeSessionId, isDaemonSessionDismissed("b")]).toEqual([["a", "b", "c"], "b", false]);
    expect(store().messages).toBe(b.messages);
    expect(store().undoableSession).toBeNull();
    store().undoSession();
    expect(ids()).toEqual(["a", "b", "c"]);
  });

  it("leaves the open chat alone if another one was deleted", () => {
    open([chat("a"), chat("b")]);
    store().deleteSession("b");
    store().undoSession();
    expect([ids(), store().activeSessionId]).toEqual([["a", "b"], "a"]);
  });

  it("removes the empty chat that stood in for the last one, unless it was used", () => {
    open([chat("only")]);
    store().deleteSession("only");
    expect(store().sessions[0].messages).toEqual([]);
    store().undoSession();
    expect(ids()).toEqual(["only"]);

    store().deleteSession("only");
    const stand = store().activeSessionId;
    store().addMessage(stand, { role: "user", content: "new" });
    store().undoSession();
    expect(ids()).toEqual(["only", stand]);
  });

  it("restores a comparison that ended with it", () => {
    const branch = (position: number) => ({ comparisonId: "cmp", position }) as unknown as ChatSession["comparisonBranch"];
    const group = { id: "cmp", name: "Compare", kind: "comparison", createdAt: 1 } as SessionGroup;
    const sessions = [
      chat("a", { groupId: "cmp", comparisonBranch: branch(0) }), chat("b", { groupId: "cmp", comparisonBranch: branch(1) }),
    ];
    open(sessions, [group]);
    store().deleteSession("b");
    expect([store().groups, store().sessions[0].comparisonBranch]).toEqual([[], null]);
    store().undoSession();
    expect(store().groups).toEqual([group]);
    expect(store().sessions).toEqual(sessions);
  });

  it("drops a folder that is gone by then", () => {
    open([chat("a"), chat("b", { groupId: "f" })], [{ id: "f", name: "F", kind: "folder", createdAt: 1 }]);
    store().deleteSession("b");
    store().deleteGroup("f");
    store().undoSession();
    expect(store().sessions[1].groupId).toBeNull();
  });

  it("is not offered for a chat the user never saw", () => {
    open([chat("a"), chat("b")]);
    store().deleteSession("b", false);
    expect(store().undoableSession).toBeNull();
  });
});

describe("clearing a chat", () => {
  it("starts it over under a new id and can be undone", () => {
    const b = chat("b", { title: "Mine", workspacePath: "/w", personaId: "p", pinned: true, attachedStackIds: ["s"] });
    open([chat("a"), b]);
    store().switchSession("b");
    const fresh = store().clearSession("b")!;
    expect(ids()).toEqual(["a", fresh]);
    expect(store().activeSessionId).toBe(fresh);
    expect(store().messages).toEqual([]);
    expect(store().sessions[1]).toMatchObject({ title: "Mine", workspacePath: "/w", personaId: "p", pinned: true, attachedStackIds: ["s"] });
    expect(hooks.fire).toHaveBeenCalledExactlyOnceWith("SessionEnd", { session_id: "b" });
    store().undoSession();
    expect([ids(), store().activeSessionId, store().sessions[1].messages]).toEqual([["a", "b"], "b", b.messages]);
  });

  it("keeps the split pane on the same chat", () => {
    open([chat("a"), chat("b")]);
    useSessionStore.setState({ splitSessionId: "b" });
    const fresh = store().clearSession("b");
    expect([store().activeSessionId, store().splitSessionId]).toEqual(["a", fresh]);
    store().undoSession();
    expect([store().activeSessionId, store().splitSessionId]).toEqual(["a", "b"]);
  });

  it("refuses while the agent works and for special chats", () => {
    open([chat("a"), chat("r", { recoveryOnly: true })]);
    useSessionStore.setState({ runningTurns: { a: true } });
    expect([store().clearSession("a"), store().clearSession("r"), store().clearSession("none")]).toEqual([null, null, null]);
    expect(ids()).toEqual(["a", "r"]);
  });
});

describe("a model's title", () => {
  it("replaces an automatic one, never the user's", () => {
    open([chat("a", { title: "about a" }), chat("b", { title: "Mine" })]);
    store().setModelTitle("a", "Topic");
    store().setModelTitle("b", "Topic");
    expect(store().sessions.map((session) => session.title)).toEqual(["Topic", "Mine"]);
    expect(store().sessions.map(hasAutomaticTitle)).toEqual([true, false]);
    store().renameSession("a", "Better");
    store().setModelTitle("a", "Other");
    expect(store().sessions[0].title).toBe("Better");
  });
});
