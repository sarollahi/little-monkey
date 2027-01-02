// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<object>()), isTauri: () => true, invoke }));

import { useFileDraftStore } from "../../store/fileDraftStore";
import { useFilePlaceStore } from "../../store/filePlaceStore";
import { useSessionStore } from "../../store/sessionStore";
import { useWorkspaceStore } from "../../store/workspaceStore";
import { FileTree } from "./FileTree";

let content: string;
const scrolled = vi.fn();

beforeEach(() => {
  content = "one\ntwo\nthree\n";
  scrolled.mockReset();
  Element.prototype.scrollIntoView = scrolled;
  useSessionStore.setState({ sessions: [{ ...useSessionStore.getState().sessions[0], id: "chat", remoteWorkspace: undefined }], activeSessionId: "chat" });
  useWorkspaceStore.setState({ roots: [{ id: "r", path: "/project", label: "project", is_primary: true }] as never });
  useFileDraftStore.setState({ drafts: {} });
  useFilePlaceStore.setState({ place: null });
  invoke.mockReset().mockImplementation(async (command: string) => (command === "tool_list_dir" ? [{ name: "a.ts", is_dir: false, size: 9 }] : content));
});
afterEach(cleanup);

it("opens a file at a line, also when it was asked before the tab was there", async () => {
  useFilePlaceStore.getState().show({ path: "src/b.ts", line: 2 });
  render(<FileTree />);
  const mark = await screen.findByLabelText("Line 2");
  expect(mark.textContent).toBe("two");
  // An effect scrolls, and it can run a moment after the line is there.
  await waitFor(() => expect(scrolled).toHaveBeenCalled());
  expect(invoke).toHaveBeenCalledWith("tool_read_file", { path: "src/b.ts" });

  act(() => useFilePlaceStore.getState().show({ path: "src/b.ts", line: 99 }));
  // The file got shorter since the test ran.
  expect((await screen.findByLabelText("Line 4")).textContent).toBe(" ");

  // A file that was chosen by hand has no line to go to.
  fireEvent.click(screen.getByText("a.ts"));
  await screen.findByText(/one\s+two\s+three/);
  expect(screen.queryByLabelText(/^Line/)).toBeNull();
});

it("shows the part with the line of a file that is too long", async () => {
  content = Array.from({ length: 30_000 }, (_, index) => `line ${index + 1}`).join("\n");
  useFilePlaceStore.getState().show({ path: "long.ts", line: 29_000 });
  render(<FileTree />);
  expect((await screen.findByLabelText("Line 29000")).textContent).toBe("line 29000");
});

it("puts the cursor of the editor on the line", async () => {
  useFilePlaceStore.getState().show({ path: "src/b.ts", line: 3 });
  render(<FileTree />);
  await screen.findByLabelText("Line 3");
  fireEvent.click(screen.getByRole("button", { name: /edit/i }));
  const editor = screen.getByRole<HTMLTextAreaElement>("textbox");
  expect(editor.value.slice(editor.selectionStart, editor.selectionEnd)).toBe("three");
});
