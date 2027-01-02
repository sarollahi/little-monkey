import { useState } from "react";
import { ShieldQuestion } from "lucide-react";
import { errorMessage } from "../../lib/errors";
import { formatTimestamp } from "../../lib/format";
import { shownError, useT } from "../../lib/i18n";
import { questionFor } from "../../lib/i18n/runNotes";
import type { RunApproval } from "../../lib/runApproval";
import { decideRunPermission, type PermissionDecision } from "../../lib/runProtocol";
import { useRunApprovalStore } from "../../store/runApprovalStore";
import { Button } from "../ui";
import { activityCallCommandLine, recordedCalls } from "./activityTimeline";

/**
 * Asks for what the chat's turn in the background service waits for. It stands
 * above the composer, so that it is in view wherever the transcript is scrolled
 * to. The Agent Inbox asks for the same, and either answer counts for both.
 */
export function RunApprovalBar({ sessionId }: { sessionId: string }) {
  const approval = useRunApprovalStore((state) => state.waiting[sessionId]);
  // Keyed, so that an answer or a refusal never stays for the next question.
  return approval ? <Request key={approval.requestId} approval={approval} /> : null;
}

function Request({ approval }: { approval: RunApproval }) {
  const { t } = useT();
  const [sent, setSent] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);
  const [call] = recordedCalls([{ id: approval.requestId, name: approval.tool, args: approval.args, at: 0 }]);

  // Goes away when the run's log has the answer, not before.
  const answer = async (decision: PermissionDecision) => {
    setSent(true);
    setRefusal(null);
    try {
      await decideRunPermission(approval.runId, approval.requestId, approval.operationSha256, decision);
    } catch (error) {
      setRefusal(errorMessage(error));
      setSent(false);
    }
  };

  return (
    <section aria-label={t("RunApprovalBar.title")} className="mx-auto mb-2 max-w-3xl rounded-xl border border-warning/40 bg-warning-soft px-3 py-2.5 text-sm">
      <div role="status" className="flex items-start gap-2">
        <ShieldQuestion size={16} className="mt-0.5 shrink-0 text-warning" aria-hidden />
        <div className="min-w-0 flex-1">
          <p className="text-xs text-muted">{t("RunApprovalBar.title")}</p>
          <p className="break-words font-medium text-foreground">{activityCallCommandLine(call)}</p>
          {approval.question
            ? <p className="max-h-32 overflow-y-auto whitespace-pre-wrap break-words text-foreground">{questionFor(approval.question)}</p>
            : <p className="text-xs text-muted">{t("RunApprovalBar.notShown")}</p>}
          {approval.sensitive && <p className="text-xs font-medium text-danger">{t("PermissionModal.riskFlooredText")}</p>}
        </div>
      </div>
      {refusal && <p role="alert" className="mt-1.5 break-words text-xs text-danger">{shownError(refusal)}</p>}
      <div className="mt-2 flex flex-wrap items-center justify-end gap-2">
        <p className="mr-auto text-[11px] text-faint">{t("RunApprovalBar.until", { time: formatTimestamp(approval.expiresAtMs) })}</p>
        <Button size="sm" disabled={sent} onClick={() => void answer("deny")}>{t("PermissionModal.denyButton")}</Button>
        {/* The runner asks about each command anyway. */}
        {approval.tool !== "run_shell" && approval.tool !== "run_tests" && !approval.sensitive && (
          <Button size="sm" disabled={sent} onClick={() => void answer("allow_for_run")}>{t("RunApprovalBar.allowForAnswer")}</Button>
        )}
        <Button size="sm" variant="primary" disabled={sent} onClick={() => void answer("allow_once")}>{t("PermissionModal.allowOnceButton")}</Button>
      </div>
    </section>
  );
}
