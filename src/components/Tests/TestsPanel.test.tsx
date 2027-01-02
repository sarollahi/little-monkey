// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
const sendFirst = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async (original) => ({ ...(await original<object>()), invoke, isTauri: () => true }));
vi.mock("../../lib/messageQueue", () => ({ sendFirst }));

import type { RunReport, TestList } from "../../lib/testList";
import { useFilePlaceStore } from "../../store/filePlaceStore";
import { useSessionStore } from "../../store/sessionStore";
import { useTestListStore } from "../../store/testListStore";
import { useWorkspaceStore } from "../../store/workspaceStore";
import { TestsPanel } from "./TestsPanel";

const LIST: TestList = {
  folder: "/project",
  cut: false,
  groups: [
    {
      id: "vitest:",
      tool: "vitest",
      folder: "",
      files: [
        { path: "src/sum.test.ts", tests: [{ id: "sum\nadds", name: ["sum", "adds"], line: 3 }, { id: "sum\nfails", name: ["sum", "fails"], line: 6 }] },
        { path: "src/other.test.ts", tests: [{ id: "other", name: ["other"], line: 1 }] },
      ],
    },
    { id: "cargo:core", tool: "cargo", folder: "core", files: [{ path: "core/src/lib.rs", tests: [{ id: "works", name: ["works"], line: 9 }] }] },
  ],
};
const passed = { outcome: "passed" as const, durationMs: 12, failure: null };
const failed = { outcome: "failed" as const, durationMs: 3, failure: { message: "expected 2 to be 3\n```", place: { path: "src/sum.test.ts", line: 7 } } };
const VITEST: RunReport = {
  group: LIST.groups[0],
  files: [
    { path: "src/sum.test.ts", failure: null, tests: { "sum\nadds": passed, "sum\nfails": failed } },
    { path: "src/other.test.ts", failure: null, tests: { other: { outcome: "notRun", durationMs: null, failure: null } } },
  ],
  ended: "finished",
  detail: null,
  durationMs: 50,
};
const CARGO: RunReport = { group: LIST.groups[1], files: [], ended: "failed", detail: "error[E0425]: cannot find function", durationMs: 9 };

const runs = () => invoke.mock.calls.filter(([name]) => name === "test_list_run").map(([, { group, chosen }]) => ({ group, chosen }));
const button = (name: string | RegExp) => screen.getByRole("button", { name });

beforeEach(() => {
  const chat = { ...useSessionStore.getState().sessions[0], id: "chat", remoteWorkspace: undefined };
  useSessionStore.setState({ sessions: [chat], activeSessionId: "chat", runningTurns: {} });
  useWorkspaceStore.setState({ roots: [{ id: "r", path: "/project", label: "project", is_primary: true }] as never });
  useTestListStore.setState({ list: null, looking: false, error: null, results: {}, problems: {}, run: null });
  useFilePlaceStore.setState({ place: null });
  sendFirst.mockReset();
  invoke.mockReset().mockImplementation(async (command: string, args?: { group?: string }) => {
    if (command === "test_list_find") return LIST;
    if (command === "test_list_run") return args?.group === "vitest:" ? VITEST : CARGO;
    return undefined;
  });
});
afterEach(cleanup);

/** Waits until the line above the list says this. */
const says = (text: string) => waitFor(() => expect(screen.getByRole("status").textContent).toBe(text));

async function shown() {
  render(<TestsPanel sessionId="chat" onClose={vi.fn()} />);
  await says("Tests: 4");
}

describe("TestsPanel", () => {
  it("shows the files of each tool, and runs nothing by itself", async () => {
    await shown();
    expect(screen.getByRole("region", { name: "Vitest" })).toBeTruthy();
    expect(within(screen.getByRole("region", { name: "Cargo · core" })).getByText("src/lib.rs")).toBeTruthy();
    expect(screen.queryByText("adds")).toBeNull();
    fireEvent.click(screen.getByText("src/sum.test.ts"));
    fireEvent.click(screen.getByText("adds"));
    expect(useFilePlaceStore.getState().place).toEqual({ path: "src/sum.test.ts", line: 3 });
    expect(runs()).toEqual([]);
  });

  it("runs everything, opens what failed and goes to its line", async () => {
    await shown();
    fireEvent.click(button("Run all tests"));
    await says("1 failed · 1 passed · 1 not run");
    expect(runs()).toEqual([{ group: "vitest:", chosen: null }, { group: "cargo:core", chosen: null }]);
    // Without a click: this file has a failed test, the other has not.
    fireEvent.click(screen.getByText("fails"));
    expect(useFilePlaceStore.getState().place).toEqual({ path: "src/sum.test.ts", line: 7 });
    expect(screen.queryByText("other")).toBeNull();
    expect(screen.getByText("1 of 2 failed")).toBeTruthy();
    // And what Cargo said, as it has no results.
    expect(screen.getByRole("alert").textContent).toContain("Cargo ended with an error:");
    expect(screen.getByText("error[E0425]: cannot find function")).toBeTruthy();
  });

  it("runs one test, one file, and the failed ones again", async () => {
    await shown();
    fireEvent.click(button("Run all tests"));
    await says("1 failed · 1 passed · 1 not run");
    await waitFor(() => expect(useTestListStore.getState().run).toBeNull());
    invoke.mockClear();
    const ended = () => waitFor(() => expect(useTestListStore.getState().run).toBeNull());
    fireEvent.click(button("Run sum › adds"));
    await ended();
    fireEvent.click(button("Run src/other.test.ts"));
    await ended();
    fireEvent.click(button("Run the failed tests again"));
    await ended();
    expect(runs()).toEqual([
      { group: "vitest:", chosen: [{ path: "src/sum.test.ts", tests: ["sum\nadds"] }] },
      { group: "vitest:", chosen: [{ path: "src/other.test.ts" }] },
      { group: "vitest:", chosen: [{ path: "src/sum.test.ts", tests: ["sum\nfails"] }] },
    ]);
  });

  it("keeps the other results when a part runs", async () => {
    await shown();
    fireEvent.click(button("Run all tests"));
    await says("1 failed · 1 passed · 1 not run");
    await waitFor(() => expect(useTestListStore.getState().run).toBeNull());
    const only = { ...VITEST, files: [{ path: "src/sum.test.ts", failure: null, tests: { "sum\nfails": passed } }] };
    invoke.mockImplementation(async () => only);
    fireEvent.click(button("Run the failed tests again"));
    await says("2 passed · 1 not run");
    expect(screen.queryByText(/expected 2/)).toBeNull();
  });

  it("asks the agent of the open chat to fix a failed test", async () => {
    await shown();
    fireEvent.click(button("Run all tests"));
    fireEvent.click(await screen.findByRole("button", { name: "Ask to fix" }));
    const [session, text, changesOptional] = sendFirst.mock.calls[0];
    expect([session, changesOptional]).toEqual(["chat", true]);
    expect(text).toMatch(/^The test src\/sum\.test\.ts › sum › fails fails\./);
    // The message has a fence of its own.
    expect(text).toContain("\n````\nexpected 2 to be 3\n```\n````");
  });

  it("stops a run, also when the tool had not started yet", async () => {
    await shown();
    let end: (report: RunReport) => void = () => undefined;
    let stops = 0;
    invoke.mockImplementation((command: string) => {
      if (command === "test_list_run") return new Promise((resolve) => { end = resolve; });
      // The first call comes too early.
      if (command === "tools_cancel_running" && (stops += 1) === 2) end({ ...VITEST, files: [], ended: "stopped" });
      return Promise.resolve(undefined);
    });
    fireEvent.click(button("Run all tests"));
    await says("Running…");
    fireEvent.click(button("Stop"));
    await screen.findByText("Stopped. This run has no results.");
    expect(runs()).toHaveLength(1);
    const [, { turnId }] = invoke.mock.calls.find(([name]) => name === "tools_cancel_running")!;
    expect(turnId).toBe(invoke.mock.calls.find(([name]) => name === "test_list_run")![1].runId);
  });

  it("finds tests by name and by path", async () => {
    await shown();
    const field = screen.getByRole("searchbox", { name: "Search tests" });
    fireEvent.change(field, { target: { value: "ADDS" } });
    expect(screen.getByText("adds")).toBeTruthy();
    expect(screen.queryByText("fails")).toBeNull();
    fireEvent.change(field, { target: { value: "core/" } });
    expect(screen.getByText("src/lib.rs")).toBeTruthy();
    expect(screen.queryByText("src/sum.test.ts")).toBeNull();
    fireEvent.change(field, { target: { value: "nothing" } });
    expect(screen.getByText("No test matches.")).toBeTruthy();
  });

  it("says what is missing on this computer or in the project", async () => {
    await shown();
    invoke.mockImplementation(async (_command: string, args?: { group?: string }) =>
      args?.group === "vitest:" ? { ...VITEST, files: [], ended: "notInstalled" } : { ...CARGO, ended: "noProgram", detail: "cargo" });
    fireEvent.click(button("Run all tests"));
    await screen.findByText(/^Vitest is not installed in this project/);
    await screen.findByText(/^cargo was not found on this computer/);
  });

  it("says how to get a missing browser, and where the tests of an app run", async () => {
    await shown();
    invoke.mockImplementation(async (_command: string, args?: { group?: string }) =>
      args?.group === "vitest:"
        ? { ...VITEST, group: { ...VITEST.group, tool: "playwright" }, files: [], ended: "noBrowser", detail: "npx playwright install" }
        : { ...CARGO, group: { ...CARGO.group, tool: "xcode" }, files: [], ended: "onlyOnMac" });
    fireEvent.click(button("Run all tests"));
    await screen.findByText(/^Playwright is there, but .*: npx playwright install$/);
    await screen.findByText(/^Xcode tests only run on a Mac/);
  });

  it("looks again after the agent's turn, and keeps tests that only a run made known", async () => {
    await shown();
    const added = { id: "made", name: ["made"], line: null, added: true };
    const group = { ...LIST.groups[0], files: LIST.groups[0].files.map((file, index) => (index === 0 ? { ...file, tests: [...file.tests, added] } : file)) };
    invoke.mockImplementation(async (command: string) => (command === "test_list_find"
      ? LIST
      : { ...VITEST, group, files: [{ path: "src/sum.test.ts", failure: null, tests: { made: failed } }] }));
    fireEvent.click(button("Run src/sum.test.ts"));
    await screen.findByText("made");
    act(() => useSessionStore.setState({ runningTurns: { chat: {} } as never }));
    invoke.mockClear();
    act(() => useSessionStore.setState({ runningTurns: {} }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("test_list_find"));
    await waitFor(() => expect(useTestListStore.getState().looking).toBe(false));
    expect(screen.getByText("made")).toBeTruthy();
    await says("1 failed · 0 passed");
  });

  it("does not look here for the tests of a folder on another computer", async () => {
    const chat = { ...useSessionStore.getState().sessions[0], remoteWorkspace: { computer: "ssh:box", label: "The box", path: "~/project" } };
    useSessionStore.setState({ sessions: [chat] });
    render(<TestsPanel sessionId="chat" onClose={vi.fn()} />);
    expect(screen.getByText("Tests in a folder on another computer cannot be shown here yet.")).toBeTruthy();
    expect(invoke).not.toHaveBeenCalled();
  });
});
