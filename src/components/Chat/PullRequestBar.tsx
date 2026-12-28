import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { confirm } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { GitMerge, GitPullRequest, GitPullRequestClosed, GitPullRequestDraft, Wrench } from "lucide-react";
import { useT, shownError } from "../../lib/i18n";
import { sendFirst } from "../../lib/messageQueue";
import { MAX_FIXES } from "../../lib/pullRequestWatch";
import { selectQueue, useMessageQueueStore } from "../../store/messageQueueStore";
import { usePullRequestStore, type PullRequest } from "../../store/pullRequestStore";
import { useSessionStore } from "../../store/sessionStore";
import { Button, IconButton } from "../ui";

function StateIcon({ state, is_draft }: PullRequest) {
  if (state === "MERGED") return <GitMerge size={14} className="shrink-0 text-accent" aria-hidden />;
  if (state === "CLOSED") return <GitPullRequestClosed size={14} className="shrink-0 text-danger" aria-hidden />;
  if (is_draft) return <GitPullRequestDraft size={14} className="shrink-0 text-faint" aria-hidden />;
  return <GitPullRequest size={14} className="shrink-0 text-success" aria-hidden />;
}

/** What GitHub says about the pull request, and what the agent or the user can do about it. */
export function PullRequestBar({ sessionId, pullRequest }: { sessionId: string; pullRequest: PullRequest }) {
  const { t } = useT();
  const { number, url, base, checks, unresolved_threads: comments } = pullRequest;
  const working = useSessionStore((s) => Boolean(s.runningTurns[sessionId]));
  const waiting = useMessageQueueStore((s) => selectQueue(sessionId)(s).length > 0);
  const autoFix = usePullRequestStore((s) => s.autoFix[url]?.sessionId === sessionId);
  const [asking, setAsking] = useState(false);
  const [merging, setMerging] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [switching, setSwitching] = useState(false);
  const open = pullRequest.state === "OPEN";
  const unfinished = checks.failed + checks.pending + checks.cancelled > 0;

  // Only the number goes into these: titles, branches and comments are text by
  // others, and this is said to the agent in the name of the user.
  const ask = (key: string) => (
    <Button size="sm" variant="secondary" disabled={working || waiting} onClick={() => sendFirst(sessionId, t(`PullRequestBar.${key}Message`, { number }), true)}>
      {t(`PullRequestBar.${key}`)}
    </Button>
  );

  async function merge() {
    const question = t("PullRequestBar.confirmMerge", { number, base });
    setAsking(true);
    setError(null);
    try {
      // Not `window.confirm`: in the app that is always true, without a question.
      if (!(await confirm(unfinished ? `${t("PullRequestBar.checksNotPassed")} ${question}` : question, { kind: "warning" }))) return;
      setMerging(true);
      await invoke("pull_request_merge", { url, headCommit: pullRequest.head_commit });
    } catch (reason) {
      setError(String(reason));
    } finally {
      setAsking(false);
    }
    await usePullRequestStore.getState().refresh();
    setMerging(false);
  }

  async function mergeWhenReady(on: boolean) {
    setSwitching(true);
    setError(null);
    try {
      if (on && !(await confirm(t("PullRequestBar.confirmMergeWhenReady", { number, base }), { kind: "warning" }))) return;
      await invoke("pull_request_merge_when_ready", { url, on });
      await usePullRequestStore.getState().refresh();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setSwitching(false);
    }
  }

  const facts: [text: string, color: string][] = [];
  if (pullRequest.state !== "OPEN") facts.push([t(pullRequest.state === "MERGED" ? "PullRequestBar.merged" : "PullRequestBar.closed"), "text-muted"]);
  else {
    if (pullRequest.is_draft) facts.push([t("PullRequestBar.draft"), "text-muted"]);
    if (checks.failed) facts.push([t("PullRequestBar.failed", { count: checks.failed }), "text-danger"]);
    if (checks.pending) facts.push([t("PullRequestBar.pending", { count: checks.pending }), "text-warning"]);
    if (checks.cancelled) facts.push([t("PullRequestBar.cancelled", { count: checks.cancelled }), "text-muted"]);
    if (checks.passed) facts.push([t("PullRequestBar.passed", { count: checks.passed }), "text-success"]);
    if (pullRequest.review_decision === "APPROVED") facts.push([t("PullRequestBar.approved"), "text-success"]);
    if (pullRequest.review_decision === "CHANGES_REQUESTED") facts.push([t("PullRequestBar.changesRequested"), "text-danger"]);
    if (comments) facts.push([t("PullRequestBar.openComments", { count: comments }), "text-muted"]);
    if (pullRequest.merges_when_ready) facts.push([t("PullRequestBar.mergesWhenReady"), "text-accent"]);
  }

  return (
    <section aria-label={t("PullRequestBar.label")} className="mx-auto mb-2 max-w-3xl rounded-xl border border-border bg-surface px-3 py-1.5 text-xs">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <StateIcon {...pullRequest} />
        <button type="button" title={`${pullRequest.title}\n${url}`} onClick={() => void openUrl(url)} className="min-w-24 flex-1 cursor-pointer truncate text-left text-foreground hover:underline">
          #{number} {pullRequest.title}
        </button>
        <span className="flex flex-wrap items-center gap-x-2">
          {facts.map(([text, color]) => <span key={text} className={color}>{text}</span>)}
        </span>
        {open && (
          <span className="ml-auto flex flex-wrap items-center gap-1">
            {checks.failed > 0 && ask("fixChecks")}
            {pullRequest.has_conflicts && ask("resolveConflicts")}
            {Boolean(comments) && ask("addressComments")}
            <IconButton
              size="sm"
              variant={autoFix ? "active" : "ghost"}
              aria-pressed={autoFix}
              aria-label={t("PullRequestBar.autoFix")}
              title={t("PullRequestBar.autoFixTitle", { count: MAX_FIXES })}
              onClick={() => usePullRequestStore.getState().setAutoFix(url, autoFix ? null : {
                sessionId,
                message: t("PullRequestBar.fixChecksMessage", { number }),
                tried: [],
              })}
            >
              <Wrench size={13} />
            </IconButton>
            {pullRequest.merges_when_ready ? (
              <Button size="sm" variant="secondary" disabled={switching} onClick={() => void mergeWhenReady(false)}>
                {t("PullRequestBar.stopMergeWhenReady")}
              </Button>
            ) : pullRequest.can_merge_when_ready && !pullRequest.can_merge && !pullRequest.is_draft && (
              <Button size="sm" variant="secondary" disabled={switching} onClick={() => void mergeWhenReady(true)}>
                <GitMerge size={13} /> {t("PullRequestBar.mergeWhenReady")}
              </Button>
            )}
            {pullRequest.can_merge && !pullRequest.is_draft && (
              <Button size="sm" variant={unfinished ? "secondary" : "primary"} disabled={asking || merging} onClick={() => void merge()}>
                <GitMerge size={13} /> {t(merging ? "PullRequestBar.merging" : "PullRequestBar.merge")}
              </Button>
            )}
          </span>
        )}
      </div>
      {error && <p role="alert" className="mt-1 whitespace-pre-wrap break-words text-danger">{shownError(error)}</p>}
    </section>
  );
}
