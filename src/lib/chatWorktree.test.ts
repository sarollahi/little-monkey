// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), run: vi.fn(), prepare: vi.fn() }));
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<object>()), invoke: mocks.invoke }));
vi.mock("./agentLoop", async (original) => ({ ...(await original<object>()), runAgentTurn: mocks.run }));
vi.mock("./turnInstructions", () => ({ prepareTurnInstructions: mocks.prepare }));

import { useWorktreeWishStore, wishForWorktree } from "./chatWorktree";
import { sendFirst } from "./messageQueue";
import { useMessageQueueStore } from "../store/messageQueueStore";
import { useSessionStore } from "../store/sessionStore";

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
let chat: string;
let steps: string[];
let fail: string | null;

beforeEach(() => {
  localStorage.clear();
  steps = [];
  fail = null;
  mocks.invoke.mockReset().mockImplementation(async (command: string, args?: Record<string, string>) => {
    if (command === fail) throw new Error("disk full");
    if (command === "chat_worktree_create") {
      steps.push(`create ${args!.name}`);
      return { path: "/data/chat-worktrees/app-x", branch: "chat/x" };
    }
    if (command === "set_primary_workspace_root") steps.push(`open ${args!.path}`);
    return command === "get_workspace_roots" || command === "get_recent_workspaces" ? [] : null;
  });
  mocks.prepare.mockReset().mockImplementation(async () => {
    steps.push("prepare");
    return { invocations: [], availableSkills: [] };
  });
  mocks.run.mockReset().mockImplementation(async (_id: string, text: string) => { steps.push(`run ${text}`); });
  useSessionStore.getState().newSession();
  chat = useSessionStore.getState().activeSessionId;
  useMessageQueueStore.setState({ queues: {}, dispatching: {}, failures: {} });
  useWorktreeWishStore.setState({ wishes: {} });
});

it("makes and opens the worktree before anything else happens", async () => {
  wishForWorktree(chat, true);
  sendFirst(chat, "Fix the login");
  await settle();
  expect(steps).toEqual(["create Fix the login", "open /data/chat-worktrees/app-x", "prepare", "run Fix the login"]);
  expect(useWorktreeWishStore.getState().wishes).toEqual({});
});

it("does nothing for a chat that did not ask, or that has started already", async () => {
  sendFirst(chat, "one");
  await settle();
  useMessageQueueStore.getState().setDispatching(chat, null);
  useSessionStore.getState().addMessage(chat, { role: "user", content: "one" });
  wishForWorktree(chat, true);
  sendFirst(chat, "two");
  await settle();
  expect(steps).toEqual(["prepare", "run one", "prepare", "run two"]);
});

it("keeps the message when the worktree cannot be made", async () => {
  fail = "chat_worktree_create";
  wishForWorktree(chat, true);
  sendFirst(chat, "Fix the login");
  await settle();
  expect(mocks.run).not.toHaveBeenCalled();
  expect(useMessageQueueStore.getState().queues[chat].map(({ text }) => text)).toEqual(["Fix the login"]);
  expect(useMessageQueueStore.getState().failures[chat]).toBeDefined();
  expect(useWorktreeWishStore.getState().wishes[chat]).toBe(true);
});

it("does not make a second one when only opening it failed", async () => {
  fail = "set_primary_workspace_root";
  wishForWorktree(chat, true);
  sendFirst(chat, "Fix the login");
  await settle();
  expect(mocks.run).not.toHaveBeenCalled();
  fail = null;
  sendFirst(chat, "Try again");
  await settle();
  expect(steps.filter((step) => step.startsWith("create"))).toHaveLength(1);
  expect(steps.slice(-3)).toEqual(["open /data/chat-worktrees/app-x", "prepare", "run Try again"]);
});
