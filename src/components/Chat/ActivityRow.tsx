import { memo, useId, useState } from "react";
import { ChevronRight, LoaderCircle } from "lucide-react";

import { redactPrivatePaths, redactSensitiveText } from "../../lib/durableRun";
import { useT } from "../../lib/i18n";
import { parseProgrammaticExecutionResult, type ProgrammaticNestedCallEvidence } from "../../lib/programmaticExecution";
import { useSettingsStore } from "../../store/settingsStore";
import {
  activityCallCommandLine,
  activityCallCopyText,
  activityCallDiff,
  activityCallLabel,
  activityDiffStat,
  activityProgress,
  formatActivityResult,
  resultLooksLikeError,
  summarizeActivity,
  type ActivityCall,
} from "./activityTimeline";
import { samePlainData } from "./samePlainData";
import { StepCopyButton, ToolStepRow, TOOL_STEP_LIST_CLASSES } from "./ToolStepRow";
import { wordFor } from "../../lib/i18n/words";

export function formatJson(raw: string): string {
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}

function diffBlock(text: string, marker: "-" | "+"): string {
  const value = text.length > 0 ? text : "(empty)";
  return value
    .split("\n")
    .map((line) => `${marker} ${line}`)
    .join("\n");
}

/** One tool call as a step of `ActivityRow`'s list: its command line and copy
 * button, then any diff it produced and whatever it returned. Wrapped in the
 * `ToolStepRow` chrome a subagent's own steps use, so the parent transcript
 * and a subagent card read identically. */
const ActivityCallDetail = memo(function ActivityCallDetail({ call }: { call: ActivityCall }) {
  const { t } = useT();
  const pending = call.result === undefined;
  const failed = call.result !== undefined && resultLooksLikeError(call.result);
  const diff = activityCallDiff(call);
  const result = call.result === undefined ? null : formatActivityResult(call.result);

  return (
    <ToolStepRow title={activityCallCommandLine(call)} failed={failed}>
      <div className="flex items-start gap-2">
        <pre className="min-w-0 flex-1 whitespace-pre-wrap break-all font-mono text-[11px] text-foreground">
          {activityCallCommandLine(call)}
        </pre>
        <StepCopyButton text={activityCallCopyText(call)} />
      </div>

      {diff && (
        <div
          className="mt-2 space-y-2"
          aria-label={t("ActivityRow.preview", { name: activityCallLabel(call.name), state: diff.state })}
        >
          {diff.state !== "applied" && (
            <div
              className={`text-[10px] font-medium uppercase tracking-wide ${
                diff.state === "attempted" ? "text-danger" : "text-warning"
              }`}
            >
              {diff.state === "attempted" ? t("ActivityRow.attemptedChangeFailed") : t("ActivityRow.proposedChange")}
            </div>
          )}
          {diff.before && (
            <div>
              <div className="mb-1 text-[10px] font-medium uppercase tracking-wide text-faint">
                {diff.state === "applied" ? t("ActivityRow.before") : t("ActivityRow.expectedBefore")}
              </div>
              <pre className="max-h-52 overflow-auto whitespace-pre-wrap break-all border-l-2 border-danger bg-danger-soft px-2 py-1.5 font-mono text-[11px] text-danger">
                {diffBlock(diff.before.text, "-")}
              </pre>
            </div>
          )}
          <div>
            <div className="mb-1 text-[10px] font-medium uppercase tracking-wide text-faint">
              {diff.state === "applied"
                ? diff.kind === "write" ? t("ActivityRow.addedContent") : t("ActivityRow.after")
                : diff.state === "attempted" ? t("ActivityRow.attemptedContent") : t("ActivityRow.proposedContent")}
            </div>
            <pre className="max-h-52 overflow-auto whitespace-pre-wrap break-all border-l-2 border-success bg-success-soft px-2 py-1.5 font-mono text-[11px] text-success">
              {diffBlock(diff.after.text, "+")}
            </pre>
          </div>
        </div>
      )}

      {call.recorded && !pending ? (
        <p className="mt-1.5 text-[11px] text-faint">{t("ActivityRow.outputNotKept")}</p>
      ) : call.name === "run_program" ? (
        <ProgrammaticExecutionDetail call={call} />
      ) : result ? (
        <pre
          className={`mt-1.5 max-h-56 overflow-auto whitespace-pre-wrap break-all font-mono text-[11px] ${
            failed ? "text-danger" : "text-muted"
          }`}
        >
          {result.text || t("ActivityRow.noOutput")}
        </pre>
      ) : (
        <div className="mt-1.5 flex items-center gap-1.5 font-mono text-[11px] text-muted">
          <LoaderCircle size={12} className="animate-spin motion-reduce:animate-none" aria-hidden />
          {pending ? t("ActivityRow.waitingResult") : ""}
        </div>
      )}
    </ToolStepRow>
  );
});

const ProgrammaticExecutionDetail = memo(function ProgrammaticExecutionDetail({ call }: { call: ActivityCall }) {
  const { t } = useT();
  const parsed = call.result ? parseProgrammaticExecutionResult(call.result) : null;
  const source = (() => {
    try {
      const value = JSON.parse(call.args) as { source?: unknown };
      return typeof value.source === "string" ? value.source : "";
    } catch {
      return "";
    }
  })();
  const sourcePreview = (() => {
    const redacted = redactPrivatePaths(redactSensitiveText(source));
    return redacted.length > 4_000 ? t("ActivityRow.truncated", { redacted: redacted.slice(0, 4_000) }) : redacted;
  })();
  const nestedCalls = parsed?.nestedCalls ?? [];
  const failed = parsed?.status !== "succeeded" && parsed?.status !== undefined;
  const status = parsed?.status ?? "running";

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-muted">
        <span className={failed ? "text-danger" : "text-muted"}>{t("ActivityRow.status", { status: wordFor(status) })}</span>
        {parsed && <span>{t("ActivityRow.durationMs", { durationMs: parsed.durationMs })}</span>}
        <span>{t("ActivityRow.nestedCalls", { count: nestedCalls.length })}</span>
      </div>
      {sourcePreview && (
        <div>
          <div className="mb-1 text-faint">{t("ActivityRow.program")}</div>
          <pre className="max-h-56 overflow-auto whitespace-pre-wrap break-all">{sourcePreview}</pre>
        </div>
      )}
      {nestedCalls.length > 0 && (
        <div className={TOOL_STEP_LIST_CLASSES}>
          {nestedCalls.map((nestedCall) => <ProgrammaticNestedCallRow key={nestedCall.id} call={nestedCall} />)}
        </div>
      )}
      {parsed?.logs.length ? (
        <div>
          <div className="mb-1 text-faint">{t("ActivityRow.logs")}</div>
          <pre className="max-h-40 overflow-auto whitespace-pre-wrap break-all">{parsed.logs.join("\n")}</pre>
        </div>
      ) : null}
      {parsed?.failure && (
        <pre className="whitespace-pre-wrap break-all text-danger">
          {`${parsed.failure.category}: ${parsed.failure.message}`}
        </pre>
      )}
      {parsed?.value !== undefined && (
        <div>
          <div className="mb-1 text-faint">{t("ActivityRow.result")}</div>
          <pre className="max-h-56 overflow-auto whitespace-pre-wrap break-all">{formatJson(JSON.stringify(parsed.value))}</pre>
        </div>
      )}
      {!parsed && <div className="flex items-center gap-1.5 font-mono text-[11px] text-muted"><LoaderCircle size={12} className="animate-spin motion-reduce:animate-none" aria-hidden />{t("ActivityRow.waitingResult")}</div>}
    </div>
  );
});

const ProgrammaticNestedCallRow = memo(function ProgrammaticNestedCallRow({ call }: { call: ProgrammaticNestedCallEvidence }) {
  const { t } = useT();
  const failed = call.status === "failed" || call.status === "cancelled";
  const argumentsText = JSON.stringify(call.arguments, null, 2);
  const details = call.result === undefined && call.failure === undefined
    ? ""
    : JSON.stringify(call.failure ?? call.result, null, 2);
  return (
    <ToolStepRow title={(call.durationMs === undefined ? `${call.toolName} · ${call.status}` : t("ActivityRow.ms", { toolName: call.toolName, status: call.status, durationMs: call.durationMs }))} failed={failed}>
      <div className="space-y-1.5">
        <pre className="max-h-32 overflow-auto whitespace-pre-wrap break-all font-mono text-[11px] text-muted">{argumentsText}</pre>
        {details ? <pre className="max-h-48 overflow-auto whitespace-pre-wrap break-all font-mono text-[11px]">{details}</pre> : <span className="text-xs text-muted">{t("ActivityRow.waitingResult")}</span>}
      </div>
    </ToolStepRow>
  );
});

/** Codex-style operational timeline for one assistant round. It deliberately
 * reports only observable tool activity; model reasoning remains represented
 * by the generic live "Thinking" status below. */
export const ActivityRow = memo(function ActivityRow({ calls }: { calls: ActivityCall[] }) {
  const verbose = useSettingsStore((s) => s.transcriptView === "verbose");
  const [toggled, setToggled] = useState<boolean | null>(null);
  const open = toggled ?? verbose;
  const detailsId = useId();
  const summary = summarizeActivity(calls);
  const progress = activityProgress(calls);
  const { added, removed } = activityDiffStat(calls);

  return (
    <div className="flex justify-start">
      <div className="w-full min-w-0">
        <button
          type="button"
          aria-expanded={open}
          aria-controls={detailsId}
          onClick={() => setToggled(!open)}
          className="flex w-full cursor-pointer items-center gap-1.5 py-0.5 text-left text-[13px] text-muted transition-colors duration-150 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent motion-reduce:transition-none"
        >
          <span className="min-w-0 truncate">{summary}</span>
          {added > 0 && <span className="shrink-0 text-success">+{added}</span>}
          {removed > 0 && <span className="shrink-0 text-danger">-{removed}</span>}
          {progress.status === "running" && (
            <LoaderCircle size={12} className="shrink-0 animate-spin text-faint motion-reduce:animate-none" aria-hidden />
          )}
          {progress.status === "failed" && (
            <span className="shrink-0 text-danger">{progress.label}</span>
          )}
          <ChevronRight
            size={13}
            className={`shrink-0 text-faint transition-transform duration-150 motion-reduce:transition-none ${open ? "rotate-90" : ""}`}
            aria-hidden
          />
        </button>
        {open && (
          <div id={detailsId} className={`mt-1.5 max-w-[85%] ${TOOL_STEP_LIST_CLASSES}`}>
            {calls.map((call) => (
              <ActivityCallDetail key={call.id} call={call} />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}, samePlainData);
