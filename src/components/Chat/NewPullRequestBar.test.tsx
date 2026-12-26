// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), sendFirst: vi.fn() }));
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<object>()), invoke: mocks.invoke }));
vi.mock("../../lib/messageQueue", () => ({ sendFirst: mocks.sendFirst }));

import { NewPullRequestBar } from "./NewPullRequestBar";
import { usePullRequestStore, type NewPullRequest } from "../../store/pullRequestStore";
import { useSessionStore } from "../../store/sessionStore";

const work: NewPullRequest = {
  branch: "feat/totals", base: "main", commits: [{ subject: "Add totals", body: "They were missing." }],
  changed_files: ["src/a.ts"], bases: ["main", "develop"], template: null,
};
const URL = "https://github.com/o/r/pull/12";
const field = (name: string) => screen.getByLabelText(name) as HTMLInputElement;
const type = (name: string, value: string) => fireEvent.change(field(name), { target: { value } });
const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
const show = (changes: Partial<NewPullRequest> = {}) => {
  usePullRequestStore.setState({ unpublished: { ...work, ...changes } });
  render(<NewPullRequestBar sessionId="chat" />);
};
const open = () => fireEvent.click(button("Create pull request"));
const creations = () => mocks.invoke.mock.calls.filter(([name]) => name === "pull_request_create").map(([, args]) => args.input);

beforeEach(() => {
  mocks.invoke.mockReset().mockImplementation(async (name: string) => (name === "pull_request_create" ? URL : null));
  mocks.sendFirst.mockReset();
  useSessionStore.setState({ runningTurns: {} });
});
afterEach(() => {
  cleanup();
  usePullRequestStore.setState({ unpublished: null });
});

it("shows the work and creates the pull request that was filled in", async () => {
  const setPullRequestUrl = vi.spyOn(useSessionStore.getState(), "setPullRequestUrl");
  show();
  screen.getByText("feat/totals");
  screen.getByText("Commits: 1");
  screen.getByText("Uncommitted files: 1");
  open();
  expect([field("Title").value, field("Description").value]).toEqual(["Add totals", "They were missing."]);
  type("Title", "Totals");
  type("Into branch", "develop");
  fireEvent.click(field("As a draft"));
  fireEvent.click(button("Create on GitHub"));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(creations()).toEqual([
    { title: "Totals", body: "They were missing.", base: "develop", isDraft: true, commitChanges: false, newBranch: null },
  ]);
  expect(setPullRequestUrl).toHaveBeenCalledExactlyOnceWith("chat", URL);
});

it("moves work on the main branch to a new one, and commits what there is", async () => {
  show({ commits: [] });
  open();
  type("Into branch", "feat/totals");
  type("Title", "Lägg till summor");
  expect(field("From branch").value).toBe("lagg-till-summor");
  type("From branch", "summor");
  type("Title", "Summor");
  expect(field("From branch").value).toBe("summor");
  expect(field("Commit all changed files first (1)").disabled).toBe(true);
  fireEvent.click(button("Create on GitHub"));
  await waitFor(() => expect(creations()).toHaveLength(1));
  expect(creations()[0]).toMatchObject({ newBranch: "summor", commitChanges: true });
});

it("keeps the text after a failure and does not do the first steps twice", async () => {
  // On the main branch, in a chat that changed a file there.
  useSessionStore.getState().newSession();
  const chat = useSessionStore.getState().activeSessionId;
  useSessionStore.getState().addMessage(chat, {
    role: "assistant", content: "", tool_calls: [{ id: "1", type: "function", function: { name: "edit_file", arguments: "{}" } }],
  });
  usePullRequestStore.setState({ unpublished: { ...work, branch: "main", commits: [] } });
  render(<NewPullRequestBar sessionId={chat} />);
  open();
  type("Title", "Totals");
  mocks.invoke.mockImplementation(async (name: string) => {
    if (name === "pull_request_create") throw "failed to push";
    return name === "pull_request_draft" ? { ...work, branch: "totals", changed_files: [] } : null;
  });
  fireEvent.click(button("Create on GitHub"));
  await screen.findByText("failed to push");
  await waitFor(() => expect(button("Create on GitHub").disabled).toBe(false));
  expect(field("Title").value).toBe("Totals");
  expect(field("From branch").value).toBe("totals");
  fireEvent.click(button("Create on GitHub"));
  await waitFor(() => expect(creations()).toHaveLength(2));
  expect(creations()).toMatchObject([
    { title: "Totals", newBranch: "totals", commitChanges: true },
    { title: "Totals", newBranch: null, commitChanges: false },
  ]);
});

it("can leave it to the agent, but not while the agent works", () => {
  show();
  open();
  fireEvent.click(button("Let the agent do it"));
  expect(mocks.sendFirst).toHaveBeenCalledExactlyOnceWith("chat", expect.stringContaining("gh pr create"), true);
  expect(screen.queryByRole("dialog")).toBeNull();
  cleanup();
  useSessionStore.setState({ runningTurns: { chat: true } });
  show();
  expect(button("Create pull request").disabled).toBe(true);
});

it("closes with Escape and stays away from the main branch of a chat without edits", () => {
  show();
  open();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
  cleanup();
  show({ branch: "main" });
  expect(screen.queryByRole("button")).toBeNull();
});
