// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, render, waitFor } from "@testing-library/react";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<object>()), isTauri: () => true, invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
// The emulator draws on a canvas, which jsdom has not.
vi.mock("@xterm/xterm", () => {
  const nothing = () => ({ dispose: () => {} });
  return { Terminal: class { cols = 80; rows = 24; options = {}; loadAddon() {} open() {} write() {} reset() {} focus() {} dispose() {} onData = nothing; onResize = nothing; attachCustomKeyEventHandler() {} } };
});
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class { fit() {} dispose() {} } }));

import { useSessionStore } from "../../store/sessionStore";
import { useTerminalStore } from "../../store/terminalStore";
import { useWorkspaceStore } from "../../store/workspaceStore";
import { TerminalPanel } from "./TerminalPanel";

const template = useSessionStore.getState().sessions[0];
const here = { ...template, id: "here", remoteWorkspace: undefined };
const there = { ...template, id: "there", remoteWorkspace: { computer: "ssh:box", label: "The box", path: "~/project" } };
const created = () => invoke.mock.calls.filter(([name]) => name === "terminal_create").map(([, args]) => args.workspaceId);
const shown = () => {
  const { sessions, activeSessionId } = useTerminalStore.getState();
  return sessions.find(({ id }) => id === activeSessionId)?.workspace_id;
};

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  let count = 0;
  invoke.mockReset().mockImplementation(async (command: string, args: { workspaceId: string }) => {
    if (command === "terminal_list" || command === "terminal_history") return [];
    if (command !== "terminal_create") return null;
    count += 1;
    return { id: `t${count}`, workspace_id: args.workspaceId, workspace_path: args.workspaceId, shell: "sh", status: "running", exit_code: null, output: "", output_truncated: false, started_at_ms: count };
  });
  useWorkspaceStore.setState({ roots: [{ id: "/home/me/app", path: "/home/me/app", label: "app", is_primary: true }] } as never);
  useSessionStore.setState({ sessions: [here, there], activeSessionId: "here" });
  useTerminalStore.setState({ sessions: [], activeSessionId: null, initialized: false, busy: false, error: null });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("opens where the chat works, and goes along with the open chat", async () => {
  render(<TerminalPanel chatSessionId="here" onClose={() => {}} />);
  await waitFor(() => expect(shown()).toBe("/home/me/app"));

  act(() => useSessionStore.setState({ activeSessionId: "there" }));
  await waitFor(() => expect(shown()).toBe("ssh:box:~/project"));

  act(() => useSessionStore.setState({ activeSessionId: "here" }));
  await waitFor(() => expect(shown()).toBe("/home/me/app"));
  // Each folder keeps the shell it has.
  expect(created()).toEqual(["/home/me/app", "ssh:box:~/project"]);
});
