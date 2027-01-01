// @vitest-environment jsdom
/**
 * What a run's record says, in the language of the person who reads it. The
 * record itself is in English: the capsule keeps it, and the panel translates.
 */
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, expect, it, vi } from "vitest";

const core = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => undefined), emit: () => Promise.resolve() }));
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...await original<typeof import("@tauri-apps/api/core")>(),
  isTauri: () => true,
  invoke: core.invoke,
}));

import { loadLocaleTranslations } from "../../lib/i18n";
import { buildRunCapsule, compareRunCapsules } from "../../lib/runCapsule";
import { EMPTY_USAGE, type RunEventEnvelopeWire, type RunEventWire, type RunRecord } from "../../lib/runProtocol";
import { useLocaleStore } from "../../store/localeStore";
import { en } from "../../lib/i18n/locales/enAll";
import { RunCapsulePanel } from "./RunCapsulePanel";

const SHA = "f".repeat(64);
const DESKTOP = { kind: "desktop", client_id: "app", instance_id: "one", display_name: "App", version: "1" };

const run = (id: string, status: RunRecord["status"]) => ({
  spec: {
    run_id: id, created_at_ms: 1_000, kind: "background", task: "Fix the cart", instructions: null, input_artifact_ids: [],
    submitted_by: DESKTOP, target: { kind: "ollama", label: "Ollama · qwen3", model: "qwen3" }, workspace: null, budgets: {},
    permission_policy: { mode: "manual", unattended: false, tool_rules: [] },
  },
  status, lastSequence: 9, terminalSequence: 9, updatedAtMs: 2_000, archivedAtMs: null,
}) as unknown as RunRecord;

const log = (id: string, events: RunEventWire[]) => events.map((event, index) => ({
  schema_version: 1, event_id: `${id}-${index + 1}`, run_id: id, sequence: index + 1, occurred_at_ms: 1_000 + index, actor_id: null, emitter: DESKTOP, event,
})) as unknown as RunEventEnvelopeWire[];

const QUESTION = "Click \"Pay\" (button) on shop.example in your browser";
const EVENTS = log("first", [
  { type: "routing_decided", payload: { reason: "No enabled routing policy covers this task class." } },
  { type: "model_delta", payload: { message_id: "m", channel: "status", text: "Context compacted: replaced 12 earlier messages to fit the context window" } },
  {
    type: "permission_requested",
    payload: { request_id: "r", tool_call_id: "c", tool_name: "chrome_browser", operation_sha256: SHA, expires_at_ms: 9_000, detail: QUESTION, risk_level: null, risk_reason: null },
  },
  { type: "permission_decided", payload: { request_id: "r", operation_sha256: SHA, decision: "allow_once", decided_by: DESKTOP } },
  { type: "verification_finished", payload: { verification_id: "v", name: "Page check", passed: false, summary: "http://localhost:5173/: 2 problems", artifact_ids: [], duration_ms: 5 } },
  { type: "verification_finished", payload: { verification_id: "w", name: "vitest", passed: true, summary: "passed (exit 0)", artifact_ids: [], duration_ms: 5 } },
  { type: "checkpoint_linked", payload: { checkpoint_id: "k", kind: "workspace", label: "Workspace checkpoint", content_sha256: null } },
  { type: "cancelled", payload: { reason: "Stopped from Run Center" } },
] as unknown as RunEventWire[]);

const show = () => render(
  <RunCapsulePanel run={run("first", "cancelled")} events={EVENTS} runs={[run("first", "cancelled"), run("second", "succeeded")]} replayEngineAvailable actionBusy={false} onReplay={async () => undefined} />,
);
const page = () => document.body.textContent;
const speak = (locale: "de-DE" | "ja-JP" | "en-US") => act(() => useLocaleStore.setState({ locale }));

beforeAll(() => Promise.all([loadLocaleTranslations("de-DE"), loadLocaleTranslations("ja-JP")]));
afterEach(() => { cleanup(); useLocaleStore.setState({ locale: "en-US" }); });

it("says in the chosen language what the record notes", async () => {
  speak("de-DE");
  show();
  for (const text of [
    "Keine eingeschaltete Regel gilt für diese Art von Aufgabe.",
    "Kontext verkürzt: 12 frühere Nachrichten ersetzt, damit alles in das Kontextfenster passt",
    "chrome_browser: Auf „Pay“ (Schaltfläche) klicken: shop.example in Ihrem Browser",
    "einmal erlaubt",
    "Prüfung der Seite: http://localhost:5173/: 2 Probleme",
    "vitest: bestanden (Exit-Code 0)",
    "Checkpoint des Arbeitsbereichs",
    "In der Laufzentrale gestoppt",
    "Was ein Modell erzeugt, ist ohne aufgezeichneten Startwert",
    "Die Kosten in Dollar sind nicht bekannt",
  ]) expect(page()).toContain(text);
  expect(page()).not.toMatch(/Workspace checkpoint|Page check|earlier messages|Stopped from|Model generation|Dollar cost/);

  speak("ja-JP");
  expect(page()).toContain("実行センターから停止");
  expect(page()).toContain("ワークスペースのチェックポイント");
  expect(page()).not.toMatch(/Laufzentrale|Arbeitsbereichs/);
});

it("says what the record says in English, and keeps it in the capsule", () => {
  show();
  expect(page()).toContain(QUESTION);
  expect(page()).toContain("Stopped from Run Center");

  speak("de-DE");
  const capsule = buildRunCapsule(run("first", "cancelled"), EVENTS);
  expect(capsule.approvals[0].detail).toBe(QUESTION);
  expect(capsule.verifications[0]).toMatchObject({ name: "Page check", summary: "http://localhost:5173/: 2 problems" });
  expect(capsule.checkpoints[0].label).toBe("Workspace checkpoint");
  expect(capsule.replay.reasons[0]).toMatch(/^Model generation is not/);
});

it("compares two runs in the chosen language", async () => {
  core.invoke.mockImplementation(async (command: string) => command === "run_events"
    ? log("second", [{ type: "completed", payload: { summary: null, result_artifact_ids: [], usage: { ...EMPTY_USAGE, cost_micros: 5_000 } } }] as unknown as RunEventWire[])
    : null);
  speak("de-DE");
  show();
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "second" } });
  const table = await screen.findByRole("table");
  const rows = [...table.querySelectorAll("tbody tr")].map((row) => [...row.children].map((cell) => cell.textContent));
  expect(rows).toContainEqual(["Status", "abgebrochen", "erfolgreich"]);
  expect(rows).toContainEqual(["Prüfung", "1/2 bestanden", "keine"]);
  expect(rows).toContainEqual(["Aufgabe", "Fix the cart", "Fix the cart"]);
  expect(rows.find(([label]) => label === "Verbrauch")).toEqual(["Verbrauch", "0 Tokens · 0 Modell · 0 Werkzeug · Kosten unbekannt", "0 Tokens · 0 Modell · 0 Werkzeug · $0.0050"]);

  // No line of the table is without a text of its own.
  const capsule = buildRunCapsule(run("first", "cancelled"), EVENTS);
  for (const row of compareRunCapsules(capsule, capsule).rows) expect(en[`RunCapsule.compared.${row.key}`]).toBe(row.label);
});
