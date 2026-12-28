// @vitest-environment jsdom
/** The line counts above the message box follow what happens to the files. */
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ added: 1 }));
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<object>()),
  invoke: vi.fn(async (command: string) =>
    command === "git_status"
      ? { is_repo: true, branch: "main", added: mocks.added, deleted: 0, changed_files: 1, is_worktree: false, worktree_name: null }
      : null),
}));

import { WorkspaceBar } from "./WorkspaceBar";
import { useSessionStore } from "../../store/sessionStore";
import { useWorkspaceStore } from "../../store/workspaceStore";

afterEach(cleanup);

it("counts again after a file was saved, and after the agent's turn", async () => {
  useWorkspaceStore.setState({ roots: [{ id: "a", path: "/work/app", label: "app", is_primary: true }] });
  const chat = useSessionStore.getState().activeSessionId;
  render(<WorkspaceBar sessionId={chat} />);
  await screen.findByText("+1");

  mocks.added = 2;
  act(() => useWorkspaceStore.getState().filesChanged());
  await screen.findByText("+2");

  act(() => useSessionStore.getState().markTurnRunning(chat, true));
  mocks.added = 3;
  act(() => useSessionStore.getState().markTurnRunning(chat, false));
  await screen.findByText("+3");
});

it("leaves the page alone once it is gone, although its refresh icon still had to spin", async () => {
  useWorkspaceStore.setState({ roots: [{ id: "a", path: "/work/app", label: "app", is_primary: true }] });
  const bar = render(<WorkspaceBar sessionId={useSessionStore.getState().activeSessionId} />);
  await screen.findByText(/^\+\d$/);
  const failed = vi.fn();
  process.on("unhandledRejection", failed);
  bar.unmount();
  // React may still have work queued from before, and that reads `window`.
  for (let turn = 0; turn < 10; turn++) await new Promise((resolve) => setImmediate(resolve));
  vi.stubGlobal("window", undefined);
  await new Promise((resolve) => setTimeout(resolve, 700));
  vi.unstubAllGlobals();
  process.off("unhandledRejection", failed);
  expect(failed).not.toHaveBeenCalled();
});
