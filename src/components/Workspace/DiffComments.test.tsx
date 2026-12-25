// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

const chat = vi.hoisted(() => ({ sendFirst: vi.fn() }));
vi.mock("../../lib/messageQueue", async (original) => ({ ...(await original<object>()), sendFirst: chat.sendFirst }));

import { formatDiffComments, useDiffCommentStore, type DiffComment } from "../../store/diffCommentStore";
import { useSessionStore } from "../../store/sessionStore";
import { DiffCommentBar } from "./DiffComments";
import { DiffViewer } from "./DiffViewer";

const before = "one\ntwo\nthree";
const show = (after: string, path: string | undefined = "src/a.ts") => (
  <><DiffViewer oldValue={before} newValue={after} commentPath={path} /><DiffCommentBar /></>
);
const button = (name: string) => screen.getByRole("button", { name });
const write = (line: string, text: string) => {
  fireEvent.click(button(line));
  fireEvent.change(screen.getByRole("textbox"), { target: { value: text } });
};

beforeEach(() => {
  cleanup();
  chat.sendFirst.mockReset();
  useDiffCommentStore.setState({ comments: [] });
});

describe("comments on a diff", () => {
  it("are written below a line and sent to the open chat together", () => {
    render(show("one\n2\nthree"));
    write("Comment on line 2", "Spell it out");
    fireEvent.click(button("Add comment"));
    write("Comment on removed line 2", "Why?");
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter", ctrlKey: true });
    expect(screen.getByRole("status").textContent).toBe("2 comments");

    fireEvent.click(button("Send to the agent"));
    expect(chat.sendFirst).toHaveBeenCalledExactlyOnceWith(useSessionStore.getState().activeSessionId, [
      "Please address these comments on the changes:",
      "**`src/a.ts:2`**\n```\n2\n```\nSpell it out",
      "**`src/a.ts:2`** (before the change)\n```\ntwo\n```\nWhy?",
    ].join("\n\n"));
    expect(screen.queryByText("Why?")).toBeNull();
  });

  it("can be changed, removed and given up", () => {
    render(show("one\n2\nthree"));
    write("Comment on line 2", "Spell it out");
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Escape" });
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(document.activeElement).toBe(button("Comment on line 2"));

    write("Comment on line 2", "First");
    fireEvent.click(button("Add comment"));
    fireEvent.click(button("Edit comment"));
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "Second" } });
    fireEvent.click(button("Add comment"));
    expect(screen.queryByText("First")).toBeNull();
    screen.getByText("Second");
    fireEvent.click(button("Remove comment"));
    expect(useDiffCommentStore.getState().comments).toEqual([]);
  });

  it("stay visible when their line is gone", () => {
    const { rerender } = render(show("one\n2\nthree"));
    write("Comment on line 2", "Spell it out");
    fireEvent.click(button("Add comment"));
    rerender(show("one\ntwo!\nthree"));
    screen.getByText("Spell it out");
    screen.getByText("Was on line 2, which has changed since");
  });

  it("belong to one file, and are off where they make no sense", () => {
    const { rerender } = render(show("one\n2\nthree"));
    write("Comment on line 2", "Spell it out");
    fireEvent.click(button("Add comment"));
    rerender(<DiffViewer oldValue={before} newValue={"one\n2\nthree"} commentPath="src/b.ts" />);
    expect(screen.queryByText("Spell it out")).toBeNull();
    rerender(<DiffViewer oldValue={before} newValue={"one\n2\nthree"} />);
    expect(screen.queryAllByRole("button")).toEqual([]);
  });

  it("are reached with the arrow keys from one tab stop per change", () => {
    render(show("one\n2\nthree"));
    const stops = screen.getAllByRole("button").filter((element) => element.tabIndex === 0);
    expect(stops).toEqual([button("Comment on removed line 2")]);
    stops[0].focus();
    fireEvent.keyDown(stops[0], { key: "ArrowDown" });
    expect(document.activeElement).toBe(button("Comment on line 2"));
  });
});

it("quotes code that contains a fence", () => {
  const comment = { id: "1", root: "", path: "a.md", side: "new", line: 1, code: "````js", text: "No" } satisfies DiffComment;
  expect(formatDiffComments([comment], "Intro", "old")).toBe("Intro\n\n**`a.md:1`**\n`````\n````js\n`````\nNo");
});
