import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => null), isTauri: () => false }));

import type { ChatSession } from "../../store/sessionStore";
import { createSidebarSessionsSelector } from "./sidebarSessions";

const NOW = 1_760_000_040_000;

function session(id: string, overrides: Partial<ChatSession> = {}): ChatSession {
  return {
    id,
    title: id,
    messages: [{ role: "user", content: "q" }, { role: "assistant", content: "a" }],
    createdAt: NOW,
    updatedAt: NOW,
    pinned: false,
    unread: false,
    archived: false,
    groupId: null,
    ...overrides,
  } as ChatSession;
}

describe("createSidebarSessionsSelector", () => {
  const a = session("a");
  const b = session("b");
  const before = [a, b];

  function after(changed: ChatSession): boolean {
    const select = createSidebarSessionsSelector();
    select({ sessions: before });
    return select({ sessions: [changed, b] }) !== before;
  }

  it("ignores the text of a reply being written", () => {
    expect(after({ ...a, updatedAt: NOW + 50, messages: [a.messages[0], { role: "assistant", content: "ab" }] })).toBe(false);
  });

  it.each([
    ["a new message", { messages: [...a.messages, { role: "user" as const, content: "next" }] }],
    ["a new title", { title: "renamed" }],
    ["a pin", { pinned: true }],
    ["an unread mark", { unread: true }],
    ["a workspace", { workspacePath: "/w" }],
    ["activity in a later minute", { updatedAt: NOW + 60_000 }],
  ])("notices %s", (_name, change) => {
    expect(after({ ...a, ...change })).toBe(true);
  });

  it("notices a session that was added or removed", () => {
    const select = createSidebarSessionsSelector();
    select({ sessions: before });
    expect(select({ sessions: [a] })).toEqual([a]);
    expect(select({ sessions: [a, b] })).toEqual([a, b]);
  });
});
