import type { IssueToPrRun } from "../../lib/issueToPr";
import { translate, useT } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { wordFor } from "../../lib/i18n/words";

type StageStatus = "complete" | "active" | "failed" | "pending";
interface Stage { name: string; status: StageStatus; evidence: string; }

export function issueToPrStages(run: IssueToPrRun): Stage[] {
  const phase = run.status;
  const testsPassed = run.checks.length > 0 && run.checks.every((check) => check.passed && check.code === 0);
  const testsFailed = run.checks.some((check) => !check.passed || check.code !== 0);
  const reviewed = Boolean(run.reviewEvidence && run.reviewEvidence.filesReviewed.length > 0);
  const ci = run.ciHistory.length ? run.ciHistory[run.ciHistory.length - 1] : undefined;
  const ciVerified = Boolean(ci && ci.verdict === "passed" && ci.headOid === run.ciHeadOid);
  const codingComplete = ["checking", "opening_pr", "awaiting_review", "monitoring_ci", "repairing", "ready", "done"].includes(phase)
    || (phase === "failed" && run.checks.length > 0);
  const ready = (phase === "ready" || phase === "done") && ciVerified && testsPassed && reviewed;
  return [
    { name: translate("IssueToPrTimeline.issue"), status: "complete", evidence: run.repositorySlug + "#" + run.issueNumber },
    { name: translate("IssueToPrTimeline.planning"), status: phase === "planning" ? "active" : phase === "failed" && run.checks.length === 0 ? "pending" : "complete", evidence: translate("IssueToPrTimeline.frozenBase", { baseRef: run.baseRef }) },
    { name: translate("IssueToPrTimeline.coding"), status: phase === "implementing" ? "active" : codingComplete ? "complete" : "pending", evidence: run.branch },
    { name: translate("IssueToPrTimeline.testing"), status: testsPassed ? "complete" : testsFailed ? "failed" : phase === "checking" ? "active" : "pending", evidence: run.checks.length ? translate("IssueToPrTimeline.checksPassed", { count: run.checks.filter((check) => check.passed && check.code === 0).length, count2: run.checks.length }) : translate("IssueToPrTimeline.noAuthoritativeLocalResults") },
    { name: translate("IssueToPrTimeline.review"), status: reviewed ? "complete" : phase === "checking" && testsPassed ? "active" : "pending", evidence: reviewed ? translate("IssueToPrTimeline.filesReviewedRevision", { count: run.reviewEvidence!.filesReviewed.length, revision: run.reviewEvidence!.revision.slice(0, 12) }) : translate("IssueToPrTimeline.diffCoverageAcceptanceReviewRequired") },
    { name: translate("IssueToPrTimeline.draftPr"), status: run.prNumber ? "complete" : phase === "opening_pr" ? "active" : "pending", evidence: run.prNumber ? translate("IssueToPrTimeline.draftPr2", { prNumber: run.prNumber }) : translate("IssueToPrTimeline.requiresTypedDeliveryApproval") },
    { name: "CI", status: ciVerified ? "complete" : ci?.verdict === "failed" ? "failed" : phase === "monitoring_ci" ? "active" : "pending", evidence: ci ? translate("IssueToPrTimeline.checks", { verdict: ci.verdict, headOid: ci.headOid.slice(0, 12), count: ci.checks.length }) : translate("IssueToPrTimeline.noVerifiedGithubChecks") },
    { name: translate("IssueToPrTimeline.repair"), status: phase === "repairing" ? "active" : run.repairAttempts > 0 && ciVerified ? "complete" : "pending", evidence: translate("IssueToPrTimeline.attempts", { repairAttempts: run.repairAttempts, maxRepairAttempts: run.maxRepairAttempts }) },
    { name: translate("IssueToPrTimeline.ready"), status: ready ? "complete" : "pending", evidence: ready ? translate("IssueToPrTimeline.humanApprovalBeforeFinalPublication") : translate("IssueToPrTimeline.awaitingLocalTestsIndependentReview") },
  ];
}

export function IssueToPrTimeline({ run }: { run: IssueToPrRun }) {
  const { t } = useT();
  return (
    <section aria-label={t("IssueToPrTimeline.issuePrWorkflowTimeline")}>
      <h4 className="text-xs font-semibold text-foreground">{t("IssueToPrTimeline.issuePlanningCodingTestingReview")}</h4>
      <ol className="mt-2 grid gap-1.5 sm:grid-cols-3">
        {issueToPrStages(run).map((stage) => (
          <li key={stage.name} className="rounded-md border border-border bg-background p-2 text-[11px]">
            <div className="flex items-center justify-between gap-2">
              <strong className="text-foreground">{stage.name}</strong>
              <span className={stage.status === "complete" ? "text-success" : stage.status === "failed" ? "text-danger" : "text-muted"}>{wordFor(stage.status)}</span>
            </div>
            <p className="mt-1 break-words text-faint">{stage.evidence}</p>
          </li>
        ))}
      </ol>
      {(run.ciHistory?.length ?? 0) > 0 && (
        <details className="mt-2 text-xs text-muted">
          <summary>{t("IssueToPrTimeline.githubCiEvidenceObservations", { count: run.ciHistory.length })}</summary>
          {run.ciHistory.slice(-12).map((observation, index) => (
            <div key={observation.headOid + "-" + observation.observedAtMs + "-" + index} className="mt-1 rounded-md border border-border p-2">
              <p>{wordFor(observation.verdict)} · {observation.headOid} · {new Date(observation.observedAtMs).toLocaleString()}</p>
              {observation.checks.map((check, checkIndex) => (
                <p key={check.name + "-" + checkIndex}>{check.name}: {wordFor(check.state)} / {check.conclusion}{check.url ? <> · <a href={check.url} target="_blank" rel="noopener noreferrer">{t("IssueToPrTimeline.checkDetails")}</a></> : null}</p>
              ))}
            </div>
          ))}
        </details>
      )}
    </section>
  );
}
