// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), confirm: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), confirm: mocks.confirm }));
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<object>()), invoke: mocks.invoke }));

import { WorkspaceBar } from "./WorkspaceBar";
import { useWorktreeWishStore } from "../../lib/chatWorktree";
import { useSessionStore } from "../../store/sessionStore";
import { useWorkspaceStore, type WorkspaceRootInfo } from "../../store/workspaceStore";

const WORKTREE = "/data/chat-worktrees/app-x";
const root = (path: string) => ({ id: path, path, label: path.split("/").pop()!, is_primary: true }) as WorkspaceRootInfo;
const button = (name: string) => screen.getByRole("button", { name });
const called = (command: string) => mocks.invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);
const folderOf = (id: string) => useSessionStore.getState().sessions.find((session) => session.id === id)?.workspacePath;
let chat: string;
let open: string;
let uncommitted: number;
let added: number;

beforeEach(() => {
  localStorage.clear();
  open = WORKTREE;
  uncommitted = added = 0;
  mocks.confirm.mockReset().mockResolvedValue(true);
  mocks.invoke.mockReset().mockImplementation(async (command: string, args?: { path: string }) => {
    if (command === "git_status") {
      return { is_repo: true, branch: "chat/x", added, deleted: 0, changed_files: 0, is_worktree: true, worktree_name: "the-worktree" };
    }
    if (command === "chat_worktree_info") return { repository: "/work/app", uncommitted };
    if (command === "set_primary_workspace_root") open = args!.path;
    if (command === "get_workspace_roots") return [root(open)];
    return command === "get_recent_workspaces" ? [] : null;
  });
  useWorkspaceStore.setState({ roots: [root(WORKTREE)], recent: [] });
  useWorktreeWishStore.setState({ wishes: {} });
  useSessionStore.getState().newSession();
  chat = useSessionStore.getState().activeSessionId;
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("offers a new worktree only before the first message", async () => {
  render(<WorkspaceBar sessionId={chat} />);
  fireEvent.click(await screen.findByRole("button", { name: "New worktree" }));
  expect(useWorktreeWishStore.getState().wishes[chat]).toBe(true);
  fireEvent.click(button("New worktree"));
  expect(useWorktreeWishStore.getState().wishes).toEqual({});
  useSessionStore.getState().addMessage(chat, { role: "user", content: "Hi" });
  await waitFor(() => expect(screen.queryByRole("button", { name: "New worktree" })).toBeNull());
});

it("does not speak of a worktree in a chat that has none", async () => {
  mocks.invoke.mockImplementation(async (command: string) =>
    command === "git_status"
      ? { is_repo: true, branch: "main", added: 0, deleted: 0, changed_files: 0, is_worktree: false, worktree_name: null }
      : null);
  useSessionStore.getState().addMessage(chat, { role: "user", content: "Hi" });
  const { container } = render(<WorkspaceBar sessionId={chat} />);
  await screen.findByRole("button", { name: "main" });
  expect(container.textContent).not.toMatch(/worktree\b(?!s)/i);
});

it("opens the folder of a chat that works elsewhere", async () => {
  useSessionStore.getState().addMessage(chat, { role: "user", content: "Hi" });
  useSessionStore.getState().moveSessionsToFolder(WORKTREE, "/work/other");
  render(<WorkspaceBar sessionId={chat} />);
  screen.getByText("This chat works in /work/other, which is not open.");
  fireEvent.click(button("Open folder"));
  await waitFor(() => expect(screen.queryByText(/which is not open/)).toBeNull());
  expect(called("set_primary_workspace_root")).toEqual([{ path: "/work/other" }]);
});

async function clickRemove(meanwhile = () => {}) {
  render(<WorkspaceBar sessionId={chat} />);
  fireEvent.click(await screen.findByRole("button", { name: "the-worktree" }));
  const item = await screen.findByText("Remove worktree…");
  meanwhile();
  fireEvent.click(item);
}

it("removes a worktree after a question and moves its chats", async () => {
  await clickRemove();
  await screen.findByText("Worktree removed");
  expect(mocks.confirm.mock.calls[0][0]).toContain("chat/x");
  // Opened first: the open folder must not disappear.
  expect(mocks.invoke.mock.calls.map(([name]) => name).filter((name) => /^set_primary|_remove$/.test(name)))
    .toEqual(["set_primary_workspace_root", "chat_worktree_remove"]);
  expect(called("chat_worktree_remove")).toEqual([{ path: WORKTREE }]);
  expect(folderOf(chat)).toBe("/work/app");
  // The recent folders are read again without it.
  expect(mocks.invoke.mock.lastCall![0]).toBe("get_recent_workspaces");
});

it("does not remove one with uncommitted work, or while a chat works in it", async () => {
  await clickRemove(() => { uncommitted = 2; });
  await screen.findByText("Commit or discard the changes first.");
  cleanup();
  uncommitted = 0;
  useSessionStore.getState().markTurnRunning(chat, true);
  await clickRemove();
  await screen.findByText("A chat is still working in this folder.");
  useSessionStore.getState().markTurnRunning(chat, false);
  expect(mocks.confirm).not.toHaveBeenCalled();
  expect(called("chat_worktree_remove")).toEqual([]);
});

it("changes nothing when the answer is no, or when it cannot ask", async () => {
  mocks.confirm.mockResolvedValue(false);
  await clickRemove();
  await waitFor(() => expect(mocks.confirm).toHaveBeenCalledOnce());
  cleanup();
  mocks.confirm.mockRejectedValue("no dialog");
  await clickRemove();
  await screen.findByText("no dialog");
  expect(called("set_primary_workspace_root")).toEqual([]);
  expect(called("chat_worktree_remove")).toEqual([]);
});

it("goes back to the worktree when it could not be removed", async () => {
  const answer = mocks.invoke.getMockImplementation()!;
  mocks.invoke.mockImplementation(async (command: string, args?: { path: string }) => {
    if (command === "chat_worktree_remove") throw "it is locked";
    return answer(command, args);
  });
  await clickRemove();
  await screen.findByText("it is locked");
  expect(called("set_primary_workspace_root")).toEqual([{ path: "/work/app" }, { path: WORKTREE }]);
  expect(folderOf(chat)).toBe(WORKTREE);
  expect(screen.queryByText(/which is not open/)).toBeNull();
});

it("has the worktree's menu beside changed lines too", async () => {
  added = uncommitted = 3;
  await clickRemove();
  screen.getByText("+3");
  await screen.findByText("Commit or discard the changes first.");
});

it("moves a new chat to a folder on another computer, and back", async () => {
  const local = mocks.invoke.getMockImplementation()!;
  let problem: string | null = "box: The folder '~/app' cannot be opened";
  mocks.invoke.mockImplementation(async (command: string, args?: { path: string }) => {
    if (command === "remote_computers") return [{ id: "ssh:box", label: "Box" }];
    if (command !== "remote_folder_check") return local(command, args);
    if (problem) throw problem;
    return { folder: "/home/me/app", platform: "linux", version: "1" };
  });
  const session = () => useSessionStore.getState().sessions.find(({ id }) => id === chat)!;
  render(<WorkspaceBar sessionId={chat} />);
  fireEvent.click(await screen.findByRole("button", { name: "app-x" }));
  fireEvent.click(button("Folder on another computer…"));
  await screen.findByRole("option", { name: "Box" });
  fireEvent.change(screen.getByLabelText("Folder"), { target: { value: " ~/app " } });
  fireEvent.click(button("Use this folder"));
  await screen.findByText(problem);
  expect(session().remoteWorkspace ?? null).toBeNull();

  problem = null;
  fireEvent.click(button("Use this folder"));
  await screen.findByText("Box: /home/me/app");
  expect(called("remote_folder_check").pop()).toEqual({ computer: "ssh:box", path: "~/app" });
  expect(session()).toMatchObject({
    remoteWorkspace: { computer: "ssh:box", label: "Box", path: "/home/me/app" },
    workspacePath: null,
  });
  expect(screen.queryByRole("button", { name: "app-x" })).toBeNull();

  useSessionStore.getState().setSessionRemoteWorkspace(chat, null);
  await screen.findByRole("button", { name: "app-x" });
  expect(session()).toMatchObject({ remoteWorkspace: null, workspacePath: WORKTREE });
});
