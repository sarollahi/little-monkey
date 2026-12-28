// @vitest-environment jsdom
/**
 * Runs that the background service adds and changes while the app is open. It
 * writes them in a process of its own, so no event tells the app.
 */
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const service = vi.hoisted(() => ({ runs: [] as { spec: { run_id: string }; status: string }[], invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => undefined), emit: () => Promise.resolve() }));
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...await original<typeof import("@tauri-apps/api/core")>(),
  isTauri: () => true,
  invoke: service.invoke,
}));

import { disposeRunStoreSubscription, useRunStore } from "../../store/runStore";
import { AgentInbox } from "./AgentInbox";

const run = (id: string, created: number, status: string) => ({
  spec: {
    run_id: id, created_at_ms: created, kind: "chat", task: `Task of ${id}`, workspace: null,
    submitted_by: { kind: "desktop" }, target: { label: "Model" }, budgets: {},
    permission_policy: { mode: "default", unattended: false, tool_rules: [] },
  },
  status, lastSequence: 1, terminalSequence: null, updatedAtMs: created, archivedAtMs: null,
});
const waiting = () => service.runs.filter(({ status }) => status === "waiting_for_permission").length;
const pass = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const open = async () => {
  const { unmount } = render(<AgentInbox onClose={() => undefined} onOpenRunCenter={() => undefined} />);
  await pass(0);
  return unmount;
};
/** Each run in the list as its title and its states. */
const rows = () => screen.queryAllByRole("button", { name: /Task of/ })
  .map((row) => [row.firstElementChild!.firstElementChild!, ...row.firstElementChild!.lastElementChild!.children].map((part) => part.textContent).join(", "));
const page = () => document.body.textContent;

beforeEach(() => {
  vi.useFakeTimers();
  service.runs = [run("first", 1, "running")];
  service.invoke.mockImplementation(async (command: string, args?: { runId?: string }) => {
    if (command === "run_list") return service.runs.map((entry) => ({ ...entry }));
    if (command === "run_get") return service.runs.find(({ spec }) => spec.run_id === args?.runId) ?? null;
    if (command === "run_events") return [];
    if (command === "daemon_desktop_status") {
      return { installed: true, serviceRunning: true, active: 1, waitingApproval: waiting(), queued: 0, paused: 0, managedRunIds: [] };
    }
    return null;
  });
  disposeRunStoreSubscription();
  useRunStore.setState({ runs: [], selectedRunId: null, eventsByRun: {}, loading: false, detailLoading: false, error: null, showArchived: true });
});
afterEach(() => { cleanup(); vi.useRealTimers(); });

/** The service ends the first run, and a second one waits for an approval. */
const goesOn = () => { service.runs = [run("second", 2, "waiting_for_permission"), run("first", 1, "succeeded")]; };

const NEWEST = ["Task of second, Needs approval, Waiting", "Task of first, Completed"];

it("shows a new waiting run while it is open, without Refresh", async () => {
  await open();
  expect(rows()).toEqual(["Task of first, Active"]);
  goesOn();
  await pass(5_000);
  expect(rows()).toEqual(NEWEST);
  expect(page()).toContain("Needs approval only (1)");
  expect(page()).toContain("1 waiting on you");
});

it("shows it at once when it is opened again", async () => {
  const close = await open();
  close();
  goesOn();
  await open();
  expect(rows()).toEqual(NEWEST);
  expect(page()).toContain("Needs approval only (1)");
});

it("keeps the chosen run, and looks no more when it is closed", async () => {
  const close = await open();
  fireEvent.click(screen.getByRole("button", { name: /Task of first/ }));
  goesOn();
  await pass(5_000);
  expect(rows()).toEqual(NEWEST);
  expect(screen.getByRole("heading", { name: "Task of first" })).toBeTruthy();
  close();
  service.invoke.mockClear();
  await pass(60_000);
  expect(service.invoke).not.toHaveBeenCalled();
});
