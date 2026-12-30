// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: () => Promise.resolve([]), isTauri: () => false }));

import type { ChatMessage } from "../../lib/llamaClient";
import type { RunApproval } from "../../lib/runApproval";
import { useRunApprovalStore } from "../../store/runApprovalStore";
import { useTurnStatusStore } from "../../store/turnStatusStore";
import { useSettingsStore, type TranscriptView } from "../../store/settingsStore";
import MessageList from "./MessageList";

afterEach(() => {
  cleanup();
  act(() => useSettingsStore.getState().setTranscriptView("normal"));
});

const IN_THE_WINDOW: ChatMessage[] = [
  { role: "user", content: "Fix the bug" },
  {
    role: "assistant",
    content: "Looking first.",
    tool_calls: [{ id: "a", type: "function", function: { name: "read_file", arguments: '{"path":"src/a.ts"}' } }],
  },
  { role: "tool", tool_call_id: "a", content: "1\tcode" },
  { role: "assistant", content: "It is fixed." },
];
const IN_THE_RUNNER: ChatMessage[] = [
  { role: "user", content: "Fix the bug" },
  {
    role: "assistant",
    content: "Looking first.It is fixed.",
    steps: [
      { id: "a", name: "read_file", args: '{"path":"src/a.ts"}', at: 14, outcome: "succeeded" },
      { id: "b", name: "run_shell", args: "{}", at: 14, outcome: "failed" },
    ],
  },
];

describe.each([["the window", IN_THE_WINDOW], ["the background runner", IN_THE_RUNNER]])("a turn that ran in %s", (_where, messages) => {
  const show = (view: TranscriptView) => {
    useSettingsStore.getState().setTranscriptView(view);
    render(<MessageList sessionId="s" messages={messages} />);
  };

  it("folds its steps between the texts they came between", () => {
    show("normal");
    const [first, step, last] = [screen.getByText("Looking first."), screen.getByText(/^Read a\.ts/), screen.getByText("It is fixed.")];
    expect(first.compareDocumentPosition(step) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(step.compareDocumentPosition(last) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.queryByText("Read file src/a.ts")).toBeNull();
  });

  it("lists every step in the verbose view", () => {
    show("verbose");
    expect(screen.getByText("Read file src/a.ts")).toBeTruthy();
  });

  it("shows only what was asked and answered in the summary", () => {
    show("summary");
    expect(screen.getByText("Fix the bug")).toBeTruthy();
    expect(screen.getByText("It is fixed.")).toBeTruthy();
    expect(screen.queryByText("Looking first.")).toBeNull();
    expect(screen.queryByText(/^Read a\.ts/)).toBeNull();
  });
});

describe("a question card", () => {
  it("keeps the choices made so far when the view changes", () => {
    const content = "Looking first.\n\n```question\nWhich?\n- [ ] One\n- [ ] Two\n```";
    const step = { id: "a", name: "read_file", args: '{"path":"src/a.ts"}', at: 14, outcome: "succeeded" as const };
    render(<MessageList sessionId="s" messages={[{ role: "user", content: "Go" }, { role: "assistant", content, steps: [step] }]} />);
    fireEvent.click(screen.getByRole("button", { name: "Two" }));
    for (const view of ["summary", "verbose", "normal"] as const) {
      act(() => useSettingsStore.getState().setTranscriptView(view));
      expect(screen.getByRole("button", { name: "Two" }).getAttribute("aria-pressed")).toBe("true");
      expect(screen.getByRole("button", { name: "One" }).getAttribute("aria-pressed")).toBe("false");
    }
  });
});

describe("a recorded command", () => {
  it("does not pretend to know the command", () => {
    useSettingsStore.getState().setTranscriptView("verbose");
    render(<MessageList sessionId="s" messages={IN_THE_RUNNER} />);
    expect(screen.getByText("Run command")).toBeTruthy();
    expect(screen.queryByText(/unavailable/)).toBeNull();
    expect(screen.getByText("Failed")).toBeTruthy();
  });
});

describe("a turn that waits for an approval", () => {
  it("shows its tool before the first word, and is not said to be thinking", () => {
    act(() => {
      useTurnStatusStore.getState().begin("s");
      useRunApprovalStore.getState().note("s", { requestId: "1" } as RunApproval);
    });
    render(<MessageList sessionId="s" messages={[{ role: "user", content: "Go" }, { role: "assistant", content: "", steps: [{ id: "a", name: "remember", args: "{}", at: 0 }] }]} />);
    expect(screen.getByText(/memor/i)).toBeTruthy();
    expect(screen.getByText("waits for your permission…")).toBeTruthy();
    act(() => useRunApprovalStore.getState().note("s", undefined));
    expect(screen.getByText("thinking…")).toBeTruthy();
    act(() => useTurnStatusStore.getState().end("s"));
  });
});

it("keeps the live timer in the last assistant footer and removes it when finished", () => {
  act(() => useTurnStatusStore.getState().begin("s"));
  render(<MessageList sessionId="s" onStartSideTask={vi.fn()} messages={[
    { role: "user", content: "Go" },
    { role: "assistant", at: Date.now(), content: "⏳ Resident agent is working…" },
  ]} />);
  const reply = screen.getByText(/Resident agent is working/).closest(".group")!;
  expect(reply.contains(screen.getByText("thinking…"))).toBe(true);
  expect(reply.querySelector("time")).toBeTruthy();
  expect(reply.querySelectorAll("button").length).toBeGreaterThanOrEqual(4);
  act(() => useTurnStatusStore.getState().end("s"));
  expect(screen.queryByText("thinking…")).toBeNull();
  expect(reply.querySelector("button")).toBeTruthy();
});
