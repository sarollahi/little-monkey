import { useState } from "react";
import { GitPullRequestCreate } from "lucide-react";
import { useT } from "../../lib/i18n";
import { offersPullRequest } from "../../lib/newPullRequest";
import { selectQueue, useMessageQueueStore } from "../../store/messageQueueStore";
import { usePullRequestStore } from "../../store/pullRequestStore";
import { useSessionStore } from "../../store/sessionStore";
import { Button } from "../ui";
import { CreatePullRequest } from "./CreatePullRequest";

/** Work of the open branch that has no pull request yet, and the button to make one. */
export function NewPullRequestBar({ sessionId }: { sessionId: string }) {
  const { t } = useT();
  const work = usePullRequestStore((s) => s.unpublished);
  const offered = useSessionStore((s) => work !== null && offersPullRequest(work, s.sessions.find(({ id }) => id === sessionId)));
  const working = useSessionStore((s) => Boolean(s.runningTurns[sessionId]));
  const waiting = useMessageQueueStore((s) => selectQueue(sessionId)(s).length > 0);
  const [creating, setCreating] = useState(false);
  if (!work || (!offered && !creating)) return null;

  return (
    <section aria-label={t("NewPullRequest.label")} className="mx-auto mb-2 max-w-3xl rounded-xl border border-border bg-surface px-3 py-1.5 text-xs">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <GitPullRequestCreate size={14} className="shrink-0 text-faint" aria-hidden />
        <span title={work.branch} className="min-w-24 flex-1 truncate text-foreground">{work.branch}</span>
        <span className="flex flex-wrap items-center gap-x-2 text-muted">
          {work.commits.length > 0 && <span>{t("NewPullRequest.commits", { count: work.commits.length })}</span>}
          {work.changed_files.length > 0 && <span>{t("NewPullRequest.changedFiles", { count: work.changed_files.length })}</span>}
        </span>
        <Button size="sm" variant="secondary" disabled={working || waiting} onClick={() => setCreating(true)}>
          {t("NewPullRequest.create")}
        </Button>
      </div>
      {creating && <CreatePullRequest sessionId={sessionId} onClose={() => setCreating(false)} />}
    </section>
  );
}
