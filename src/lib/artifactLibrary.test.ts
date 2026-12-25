import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ChatSession } from "../store/sessionStore";
import { collectArtifacts, sessionArtifacts, type LibraryArtifact } from "./artifactLibrary";
import * as artifacts from "./artifacts";
import type { ChatMessage } from "./llamaClient";

const fence = (lang: string, body: string) => `\`\`\`${lang}\n${body}\n\`\`\``;
const answer = (content: string, at?: number): ChatMessage => ({ role: "assistant", content, at });
const chat = (id: string, messages: ChatMessage[], updatedAt = 1): ChatSession =>
  ({ id, title: id, messages, updatedAt }) as ChatSession;

describe("sessionArtifacts", () => {
  it("lists the newest version of each artifact, newest first", () => {
    const list = sessionArtifacts(
      chat("a", [
        answer(`# Clock\n${fence("html", "<p>1</p>")}`, 10),
        answer(`# Logo\n${fence("svg", "<svg></svg>")}`, 20),
        { role: "user", content: fence("html", "<p>mine</p>"), at: 25 },
        answer(`# Clock\n${fence("html", "<p>2</p>")}`, 30),
      ]),
    );
    expect(list.map(({ title, kind, content, versions, at }) => [title, kind, content, versions, at])).toEqual([
      ["Logo", "svg", "<svg></svg>", 1, 20],
      ["Clock", "html", "<p>2</p>", 2, 30],
    ]);
  });

  it("keeps artifacts without a name apart and falls back to the chat's date", () => {
    const list = sessionArtifacts(
      chat("a", [answer(fence("mermaid", "graph TD; A-->B")), answer(fence("mermaid", "graph TD; C-->D"))], 77),
    );
    expect(list.map(({ title, versions, at }) => [title, versions, at])).toEqual([
      [null, 1, 77],
      [null, 1, 77],
    ]);
  });

  it("does not read a transcript twice", () => {
    const read = vi.spyOn(artifacts, "extractArtifacts");
    const messages = [answer(fence("html", "<p>1</p>"))];
    sessionArtifacts(chat("a", messages));
    sessionArtifacts(chat("a", messages, 2));
    expect(read).toHaveBeenCalledTimes(1);
    read.mockRestore();
  });
});

describe("collectArtifacts", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  const chats = [1, 3, 2].map((at) => chat(`c${at}`, [answer(fence("html", `<p>${at}</p>`), at)]));

  it("goes through the chats in slices and sorts by date", () => {
    const done = vi.fn<(list: LibraryArtifact[]) => void>();
    collectArtifacts(chats, done, 0);
    vi.advanceTimersToNextTimer();
    expect(done).not.toHaveBeenCalled();
    vi.runAllTimers();
    expect(done).toHaveBeenCalledTimes(1);
    expect(done.mock.calls[0][0].map((artifact) => artifact.sessionId)).toEqual(["c3", "c2", "c1"]);
  });

  it("says so when there is nothing, and stops when asked", () => {
    const none = vi.fn();
    collectArtifacts([], none);
    const stopped = vi.fn();
    collectArtifacts(chats, stopped)();
    vi.runAllTimers();
    expect(none).toHaveBeenCalledWith([]);
    expect(stopped).not.toHaveBeenCalled();
  });
});
