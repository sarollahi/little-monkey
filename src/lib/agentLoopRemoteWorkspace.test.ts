/** A turn of a chat on another computer must not carry, or run in, the folder
 * that happens to be open on this one. */
import { beforeEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), route: vi.fn(), submit: vi.fn(), watch: vi.fn(), streamed: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke, isTauri: () => true }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("./llamaClient", async (original) => ({
  ...(await original<object>()),
  streamChat: async function* () {
    mocks.streamed();
    yield { type: "done" };
  },
}));
vi.mock("./daemonDesktopTurn", async (original) => ({
  ...(await original<object>()),
  daemonDesktopRoute: mocks.route,
  submitDaemonDesktopTurn: mocks.submit,
  watchDaemonDesktopTurn: mocks.watch,
}));

import { runAgentTurn } from "./agentLoop";
import { useModelStore } from "../store/modelStore";
import { usePermissionStore } from "../store/permissionStore";
import { useSessionStore } from "../store/sessionStore";
import { useSettingsStore } from "../store/settingsStore";
import { useWorkspaceStore } from "../store/workspaceStore";

const REMOTE = { computer: "ssh:box", label: "Box", path: "/home/me/app" };
let chat: string;

beforeEach(() => {
  mocks.invoke.mockReset().mockImplementation(async (command: string) =>
    command === "process_admit" ? { processId: "p-1" } : command.startsWith("rules") ? [] : undefined);
  mocks.route.mockReset().mockResolvedValue("daemon");
  mocks.submit.mockReset().mockResolvedValue({ job_id: "job-1", run_id: "run-1", state: "queued" });
  mocks.watch.mockReset().mockResolvedValue({
    output: "ok", status: "done", terminal: true, terminalStatus: "succeeded", error: null, summary: null, lastSequence: 1,
  });
  mocks.streamed.mockReset();
  usePermissionStore.setState({ mode: "smart" });
  useSettingsStore.setState({ webToolsEnabled: false, memoryEnabled: false });
  useModelStore.setState({
    installed: [],
    active: null,
    llamaStatus: "stopped",
    ollamaModels: [{ name: "m", size_bytes: 1, is_cloud: false, tool_calling: true, vision: false, modified_at: "now" }],
    ollamaReachable: true,
    providers: [],
    providerModels: {},
    activeProvider: "ollama",
    activeOllamaModel: "m",
  });
  useWorkspaceStore.setState({ roots: [{ id: "here", path: "/work/here", label: "here", is_primary: true }] });
  useSessionStore.getState().newSession();
  chat = useSessionStore.getState().activeSessionId;
  useSessionStore.getState().setSessionRemoteWorkspace(chat, REMOTE);
});

it("sends the other computer's folder and nothing of the one open here", async () => {
  await runAgentTurn(chat, "Fix the bug in @src/main.rs");
  const recipe = mocks.submit.mock.calls[0][1];
  expect(recipe.workspace).toBeNull();
  expect(recipe.desktop_turn).toMatchObject({
    remote_workspace: REMOTE,
    workspace: null,
    execution_roots: [],
    attachments: [],
    workspace_mutation_required: false,
  });
  expect(JSON.stringify(recipe)).not.toContain("/work/here");
  expect(recipe.system).not.toContain("No workspace folder is open");
  const session = useSessionStore.getState().sessions.find(({ id }) => id === chat)!;
  expect(session).toMatchObject({ remoteWorkspace: REMOTE, workspacePath: null });
});

it("does not fall back to this window, which would work in the wrong folder", async () => {
  mocks.route.mockResolvedValue("browser");
  await expect(runAgentTurn(chat, "Fix the bug")).rejects.toThrow(/background runner/);
  expect(mocks.submit).not.toHaveBeenCalled();
  expect(mocks.streamed).not.toHaveBeenCalled();
});
