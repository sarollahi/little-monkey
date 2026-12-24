// @vitest-environment jsdom
/**
 * What one streamed chunk, or one keystroke, is allowed to cost.
 *
 * Counts renders instead of timing them, so it holds on a slow machine: the
 * finished part of a conversation must not be parsed again while a reply is
 * being written or while somebody types. Every one of these numbers used to
 * grow with the length of the chat.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

const counts = vi.hoisted(() => ({ markdown: 0, sidebar: 0 }));
vi.mock("react-markdown", () => ({
  default: ({ children }: { children: string }) => {
    counts.markdown += 1;
    return <p>{children}</p>;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}), emit: () => Promise.resolve() }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn((command: string) => Promise.resolve(command.startsWith("conversations") ? { conversations: [] } : [])),
  isTauri: () => false,
}));
vi.mock("./sessionListView", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./sessionListView")>();
  return {
    ...actual,
    buildSessionListView: (...args: Parameters<typeof actual.buildSessionListView>) => {
      counts.sidebar += 1;
      return actual.buildSessionListView(...args);
    },
  };
});

import ChatWindow from "./ChatWindow";
import ChatSessionList from "./ChatSessionList";
import { useSessionStore } from "../../store/sessionStore";

const noop = () => {};
import type { ChatMessage } from "../../lib/llamaClient";

const TURNS = 20;

function seed(): string {
  const id = useSessionStore.getState().activeSessionId;
  const messages: ChatMessage[] = [];
  for (let i = 0; i < TURNS; i += 1) {
    messages.push({ role: "user", content: `question ${i}` }, { role: "assistant", content: `answer ${i}` });
  }
  messages.push({ role: "user", content: "last question" }, { role: "assistant", content: "Once" });
  useSessionStore.getState().replaceMessages(id, messages);
  return id;
}

beforeEach(() => {
  class Observer {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal("ResizeObserver", Observer);
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("a long chat while a reply is being written", () => {
  it("parses only the reply that is growing", async () => {
    const id = seed();
    render(<ChatWindow sessionId={id} onManagePrompts={noop} onOpenSettingsTab={noop} />);
    await act(async () => {});
    counts.markdown = 0;
    for (let i = 0; i < 10; i += 1) {
      act(() => useSessionStore.getState().updateLastMessage(id, { content: `Once upon ${i}` }));
    }
    // One paragraph, drawn once per chunk; the 20 answers above it are not.
    expect(counts.markdown).toBe(10);
  });

  it("parses only the last paragraph of a long reply", async () => {
    const id = seed();
    const finished = Array.from({ length: 30 }, (_, i) => `Paragraph ${i}.`).join("\n\n");
    useSessionStore.getState().updateLastMessage(id, { content: `${finished}\n\nOnce` });
    render(<ChatWindow sessionId={id} onManagePrompts={noop} onOpenSettingsTab={noop} />);
    await act(async () => {});
    counts.markdown = 0;
    for (let i = 0; i < 10; i += 1) {
      act(() => useSessionStore.getState().updateLastMessage(id, { content: `${finished}\n\nOnce upon ${i}` }));
    }
    expect(counts.markdown).toBe(10);
  });

  it("parses nothing while the user types", async () => {
    const id = seed();
    render(<ChatWindow sessionId={id} onManagePrompts={noop} onOpenSettingsTab={noop} />);
    await act(async () => {});
    counts.markdown = 0;
    const box = screen.getByRole("textbox");
    for (const value of ["h", "he", "hel"]) fireEvent.change(box, { target: { value } });
    expect(counts.markdown).toBe(0);
  });

  it("does not rebuild the sidebar for each chunk", async () => {
    const id = seed();
    render(<ChatSessionList />);
    await act(async () => {});
    counts.sidebar = 0;
    for (let i = 0; i < 10; i += 1) {
      act(() => useSessionStore.getState().updateLastMessage(id, { content: `Once upon ${i}` }));
    }
    expect(counts.sidebar).toBeLessThanOrEqual(1);
  });
});
