import { describe, expect, it } from "vitest";
import type { ChatSession } from "./sessionStore";
import { isAboutFolder } from "./pullRequestStore";

const message = { id: "m", role: "user", content: "Hello" } as ChatSession["messages"][number];
const chat = (changes: Partial<ChatSession>) => ({ messages: [], workspacePath: null, ...changes });

describe("whether a chat is about the open folder", () => {
  it("is so for a new chat, and for one that was held there", () => {
    expect(isAboutFolder(chat({}), "/shop")).toBe(true);
    expect(isAboutFolder(chat({ messages: [message], workspacePath: "/shop" }), "/shop")).toBe(true);
  });

  it("is not so for a chat about another folder, or one on another computer", () => {
    expect(isAboutFolder(chat({ messages: [message], workspacePath: "/blog" }), "/shop")).toBe(false);
    const remoteWorkspace = { computer: "ssh:box", label: "box", path: "/srv/shop" };
    expect(isAboutFolder(chat({ remoteWorkspace }), "/shop")).toBe(false);
    expect(isAboutFolder(chat({ remoteWorkspace, messages: [message] }), null)).toBe(false);
    expect(isAboutFolder(undefined, "/shop")).toBe(false);
  });
});
