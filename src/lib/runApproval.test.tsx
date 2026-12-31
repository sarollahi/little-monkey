// @vitest-environment jsdom
/**
 * A turn in the background service that waits for an approval, from the events
 * of its run to what the chat, the sidebar and a browser's side panel say.
 */
import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const service = vi.hoisted(() => ({
  events: [] as Record<string, unknown>[],
  status: "running",
  told: [] as Record<string, Record<string, unknown>>[],
  hear: null as null | ((event: { payload: unknown }) => void),
  invoke: vi.fn(),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (name: string, handler: (event: { payload: unknown }) => void) => {
    if (name === "chrome://panel") service.hear = handler;
    return Promise.resolve(() => undefined);
  },
  emit: () => Promise.resolve(),
}));
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...await original<typeof import("@tauri-apps/api/core")>(),
  isTauri: () => true,
  invoke: service.invoke,
}));
vi.mock("@tauri-apps/api/window", async (original) => ({
  ...await original<typeof import("@tauri-apps/api/window")>(),
  getCurrentWindow: () => ({ label: "main" }),
}));

import { RunApprovalBar } from "../components/Chat/RunApprovalBar";
import { useRunApprovalStore } from "../store/runApprovalStore";
import { useSessionStore } from "../store/sessionStore";
import { observeRecoveredDesktopTurn } from "./agentLoop";
import { useBrowserPanels } from "./browserPanel";

const store = useSessionStore.getState;
const showChat = vi.fn();
const text = (words: string) => ({ type: "model_delta", payload: { message_id: "m", channel: "assistant", text: words } });
const waits = (request_id: string, more: object = {}) => [
  { type: "tool_proposed", payload: { tool_call_id: `call-${request_id}`, tool_name: "remember", arguments: { value: { text: "[REDACTED]" }, redaction: "applied" }, arguments_sha256: "a", mutation: true } },
  { type: "permission_requested", payload: {
    request_id, tool_call_id: `call-${request_id}`, tool_name: "remember", operation_sha256: `sha-${request_id}`,
    expires_at_ms: Date.now() + 60_000, risk_level: null, risk_reason: null,
    detail: "Permission requested for remember; the exact operation is redacted and bound by operation_sha256.", ...more,
  } },
  { type: "awaiting_approval", payload: {
    request_id, operation_sha256: `sha-${request_id}`, expires_at_ms: Date.now() + 60_000,
    reason: "No interactive approval channel is available", ...more,
  } },
];
const decided = (request_id: string, decision: string) =>
  ({ type: "permission_decided", payload: { request_id, operation_sha256: `sha-${request_id}`, decision, decided_by: {} } });

/** The service writes these events, and the app has time to see them. */
const happens = (status: string, ...events: object[]) => act(async () => {
  for (const event of events) {
    service.events.push({ run_id: "run-1", sequence: service.events.length + 1, occurred_at_ms: Date.now(), event });
  }
  service.status = status;
  await vi.advanceTimersByTimeAsync(1_000);
});
const chat = () => store().activeSessionId;
const answer = () => store().sessions.find(({ id }) => id === chat())!.messages[1].content;
const bar = () => screen.queryByRole("region", { name: "The agent waits for your permission" });
const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
const press = (name: string) => act(async () => { fireEvent.click(button(name)); });
const answers = () => service.invoke.mock.calls.filter(([command]) => command === "run_decide_permission").map(([, args]) => args);
const panel = () => service.told[service.told.length - 1].p;

beforeEach(async () => {
  vi.useFakeTimers();
  Object.assign(service, { events: [], status: "running", told: [] });
  service.invoke.mockReset().mockImplementation(async (command: string, args: Record<string, unknown>) => {
    if (command === "run_events") return service.events.filter(({ sequence }) => (sequence as number) > (args.afterSequence as number));
    if (command === "run_get") return { status: service.status, lastSequence: service.events.length };
    if (command === "chrome_panels_show") service.told.push(args.views as never);
    return null;
  });
  localStorage.clear();
  store().newSession();
  store().addMessage(chat(), { role: "user", content: "Remember that I like tea." });
  store().addMessage(chat(), { role: "assistant", content: "" });
  renderHook(() => useBrowserPanels(showChat));
  render(<RunApprovalBar sessionId={chat()} />);
  await act(async () => {});
  service.hear!({ payload: { panel: "p", op: "open", chat: chat() } });
  observeRecoveredDesktopTurn({ sessionId: chat(), turnId: "t", runId: "run-1", assistantIndex: 1, lastSequence: 0, output: "" });
});
afterEach(async () => {
  await happens("succeeded", { type: "completed", payload: { summary: null, usage: null, result_artifact_ids: [] } });
  cleanup();
  vi.useRealTimers();
});

it("is shown by the chat and the panel, and not written into the answer", async () => {
  await happens("running", text("I will note that."));
  expect(panel()).toMatchObject({ asks: false, working: true });

  expect(bar()).toBeNull();

  await happens("waiting_for_permission", ...waits("1"));
  expect(answer()).toBe("I will note that.");
  expect(bar()!.textContent).toContain("Save memory");
  expect(document.body.textContent).not.toMatch(/interactive|sha256/);
  expect(panel()).toMatchObject({ asks: true, messages: [{ role: "user" }, { role: "assistant", text: "I will note that." }, { role: "steps", steps: [{ state: "running" }] }] });

  await happens("running", decided("1", "allow_once"));
  expect(panel()).toMatchObject({ asks: false, working: true });
  expect(bar()).toBeNull();
});

it("is answered in the chat, for exactly what was asked", async () => {
  await happens("waiting_for_permission", ...waits("1"));
  await press("Allow Once");
  expect(answers()).toEqual([{ runId: "run-1", requestId: "1", operationSha256: "sha-1", decision: "allow_once" }]);
  // The run's log has the last word, so nobody can answer twice until then.
  expect(button("Deny").disabled).toBe(true);

  await happens("waiting_for_permission", decided("1", "allow_once"), ...waits("2"));
  await press("Allow for this answer");
  await happens("waiting_for_permission", decided("2", "allow_for_run"), ...waits("3"));
  await press("Deny");
  expect(answers().slice(1)).toMatchObject([{ requestId: "2", decision: "allow_for_run" }, { requestId: "3", decision: "deny" }]);
});

it("can be answered again when the answer did not arrive", async () => {
  await happens("waiting_for_permission", ...waits("1"));
  const works = service.invoke.getMockImplementation()!;
  service.invoke.mockImplementation((command: string, args: unknown) =>
    command === "run_decide_permission" ? Promise.reject("database is locked") : works(command, args));
  await press("Allow Once");
  expect(screen.getByRole("alert").textContent).toBe("database is locked");
  expect(button("Allow Once").disabled).toBe(false);
});

it("offers no lasting yes for a command or a sensitive place", async () => {
  await happens("waiting_for_permission", ...waits("1", { tool_name: "run_shell" }));
  expect(screen.queryByRole("button", { name: "Allow for this answer" })).toBeNull();
  await happens("waiting_for_permission", decided("1", "deny"), ...waits("2", { risk_level: "high" }));
  expect(screen.queryByRole("button", { name: "Allow for this answer" })).toBeNull();
  expect(bar()!.textContent).toContain("Sensitive path");
});

it("says what the runner asks when that is no secret", async () => {
  await happens("waiting_for_permission", ...waits("1", { tool_name: "chrome_browser", detail: 'Click "Buy now" on shop.example' }));
  expect(bar()!.textContent).toContain('Click "Buy now" on shop.example');
  // A paired browser signs its answer to exactly this: see approval.js.
  expect(panel()).toMatchObject({ asks: true, approval: { run: "run-1", request: "1", operation: "sha-1", question: 'Click "Buy now" on shop.example' } });

  // Of anything else, the panel only says that something waits.
  await happens("waiting_for_permission", decided("1", "allow_once"), ...waits("2", { tool_name: "send_mail", detail: "Send it to Ann" }));
  expect(panel()).toMatchObject({ asks: true, approval: null });
  expect(JSON.stringify(panel())).not.toContain("Ann");
});

it("keeps the tool in the chat when the agent had written nothing yet", async () => {
  await happens("waiting_for_permission", ...waits("1"));
  const [, message] = store().sessions.find(({ id }) => id === chat())!.messages;
  expect(message).toMatchObject({ content: "", steps: [{ name: "remember" }] });
});

it("is over when the time is, also if the service has died", async () => {
  await happens("waiting_for_permission", text("Hm."), ...waits("1"));
  expect(panel()).toMatchObject({ asks: true });
  await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
  expect(bar()).toBeNull();
  expect(panel()).toMatchObject({ asks: false });
  expect(answer()).toBe("Hm.");

  // The same when the service cannot be asked any more.
  await happens("waiting_for_permission", decided("1", "expired"), ...waits("2"));
  service.invoke.mockImplementation((command: string, args: { views: never }) => {
    if (command === "chrome_panels_show") service.told.push(args.views);
    return command === "chrome_panels_show" ? Promise.resolve(null) : Promise.reject(new Error("gone"));
  });
  await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
  expect(panel()).toMatchObject({ asks: true });
  expect(answer()).toBe("Hm.");
  await act(async () => { await vi.advanceTimersByTimeAsync(40_000); });
  expect(panel()).toMatchObject({ asks: false });
});

it.each([
  ["is being stopped", "cancelling", { type: "cancellation_requested", payload: { requested_by: {}, reason: null } }],
  ["was stopped", "cancelled", { type: "cancelled", payload: { reason: null } }],
  ["failed", "failed", { type: "failed", payload: { message: "The worker ended." } }],
])("is over when the run %s", async (_, status, event) => {
  await happens("waiting_for_permission", ...waits("1"));
  expect(bar()).not.toBeNull();
  await happens(status, event);
  expect(bar()).toBeNull();
  expect(panel()).toMatchObject({ asks: false });
  expect(useRunApprovalStore.getState().waiting).toEqual({});
});
