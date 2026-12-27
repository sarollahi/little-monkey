import { useEffect, useId, useState } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { X } from "lucide-react";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import { sendFirst } from "../../lib/messageQueue";
import { branchName, suggestText } from "../../lib/newPullRequest";
import { usePullRequestStore, type NewPullRequest } from "../../store/pullRequestStore";
import { DEFAULT_TITLE, useSessionStore } from "../../store/sessionStore";
import { useWorkspaceStore } from "../../store/workspaceStore";
import { Button, IconButton } from "../ui";

const FIELD = "w-full rounded-md border border-border bg-surface px-2.5 py-1.5 text-sm text-foreground outline-none focus-visible:border-accent";
const LABEL = "flex flex-col gap-1 text-xs font-medium text-muted";
const CHECK = "flex cursor-pointer items-center gap-2 text-sm text-foreground";

/** Asks for what goes into a new pull request, and creates it. */
export function CreatePullRequest({ sessionId, onClose }: { sessionId: string; onClose: () => void }) {
  const { t } = useT();
  const id = useId();
  // Kept from the moment it opened, so that a look at GitHub in the meantime
  // does not change what the user is reading.
  const [work, setWork] = useState(() => usePullRequestStore.getState().unpublished!);
  const [text, setText] = useState(() => {
    const title = useSessionStore.getState().sessions.find((session) => session.id === sessionId)?.title;
    return suggestText(work, title && title !== DEFAULT_TITLE ? title : null);
  });
  const [base, setBase] = useState(work.base);
  const [branch, setBranch] = useState<string | null>(null);
  const [commitsToo, setCommitsToo] = useState(work.commits.length === 0);
  const [isDraft, setIsDraft] = useState(false);
  const [creating, setCreating] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const needsBranch = work.branch === base.trim();
  const newBranch = branch ?? branchName(text.title);
  // Without any commit there would be nothing to show in it.
  const mustCommit = work.commits.length === 0;
  const commitChanges = work.changed_files.length > 0 && (commitsToo || mustCommit);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      if (!creating) onClose();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [creating, onClose]);

  async function create() {
    setCreating(true);
    setError(null);
    try {
      const url = await invoke<string>("pull_request_create", {
        input: { title: text.title, body: text.body, base, isDraft, commitChanges, newBranch: needsBranch ? newBranch : null },
      });
      useSessionStore.getState().setPullRequestUrl(sessionId, url);
      onClose();
      void usePullRequestStore.getState().refresh();
    } catch (reason) {
      setError(errorMessage(reason));
      // The branch or the commit may exist by now, and must not be made twice.
      const now = await invoke<NewPullRequest | null>("pull_request_draft").catch(() => null);
      if (now) setWork(now);
      setCreating(false);
    }
    useWorkspaceStore.getState().filesChanged();
  }

  return createPortal(
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby={`${id}-title`}
      className="fixed inset-0 z-[100] flex items-center justify-center bg-black/35 p-4"
    >
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (!creating) void create();
        }}
        className="flex max-h-full w-full max-w-lg flex-col overflow-hidden rounded-xl border border-border bg-background shadow-2xl"
      >
        <header className="flex items-center justify-between border-b border-border px-4 py-3">
          <h2 id={`${id}-title`} className="text-sm font-semibold text-foreground">{t("NewPullRequest.create")}</h2>
          <IconButton size="sm" type="button" disabled={creating} onClick={onClose} aria-label={t("NewPullRequest.cancel")}>
            <X size={15} />
          </IconButton>
        </header>

        <fieldset disabled={creating} className="flex min-h-0 flex-col gap-4 overflow-y-auto px-4 py-4">
          <label className={LABEL}>
            {t("NewPullRequest.title")}
            <input autoFocus required maxLength={256} value={text.title} onChange={(event) => setText({ ...text, title: event.target.value })} className={FIELD} />
          </label>
          <label className={LABEL}>
            {t("NewPullRequest.body")}
            <textarea rows={8} maxLength={65_000} value={text.body} onChange={(event) => setText({ ...text, body: event.target.value })} className={`${FIELD} resize-y`} />
          </label>
          <div className="grid gap-4 sm:grid-cols-2">
            <label className={LABEL}>
              {t("NewPullRequest.from")}
              <input
                required
                readOnly={!needsBranch}
                spellCheck={false}
                value={needsBranch ? newBranch : work.branch}
                onChange={(event) => setBranch(event.target.value)}
                className={`${FIELD} read-only:text-muted`}
              />
            </label>
            <label className={LABEL}>
              {t("NewPullRequest.into")}
              <input required spellCheck={false} list={`${id}-bases`} value={base} onChange={(event) => setBase(event.target.value)} className={FIELD} />
              <datalist id={`${id}-bases`}>
                {work.bases.map((name) => <option key={name} value={name} />)}
              </datalist>
            </label>
          </div>
          {needsBranch && <p className="-mt-2 text-xs text-faint">{t("NewPullRequest.newBranchHint", { branch: work.branch })}</p>}
          <div className="flex flex-col gap-2">
            {work.changed_files.length > 0 && (
              <>
                <label className={CHECK}>
                  <input type="checkbox" checked={commitChanges} disabled={mustCommit} onChange={(event) => setCommitsToo(event.target.checked)} className="accent-accent" />
                  {t("NewPullRequest.commitChanges", { count: work.changed_files.length })}
                </label>
                <details className="text-xs text-muted">
                  <summary className="cursor-pointer">{t("NewPullRequest.showFiles")}</summary>
                  <ul className="mt-1 max-h-32 overflow-y-auto rounded-md border border-border px-2 py-1 font-mono">
                    {work.changed_files.map((file) => <li key={file} className="truncate" title={file}>{file}</li>)}
                  </ul>
                </details>
              </>
            )}
            <label className={CHECK}>
              <input type="checkbox" checked={isDraft} onChange={(event) => setIsDraft(event.target.checked)} className="accent-accent" />
              {t("NewPullRequest.asDraft")}
            </label>
          </div>
          {error && <p role="alert" className="whitespace-pre-wrap break-words text-xs text-danger">{shownError(error)}</p>}
        </fieldset>

        <footer className="flex items-center gap-2 border-t border-border px-4 py-3">
          <Button
            type="button"
            size="sm"
            variant="ghost"
            disabled={creating}
            title={t("NewPullRequest.askAgentTitle")}
            onClick={() => {
              sendFirst(sessionId, t("NewPullRequest.askAgentMessage"), true);
              onClose();
            }}
          >
            {t("NewPullRequest.askAgent")}
          </Button>
          <Button type="button" size="sm" variant="secondary" disabled={creating} onClick={onClose} className="ml-auto">
            {t("NewPullRequest.cancel")}
          </Button>
          <Button type="submit" size="sm" variant="primary" disabled={creating}>
            {t(creating ? "NewPullRequest.creating" : "NewPullRequest.createOnGitHub")}
          </Button>
        </footer>
      </form>
    </div>,
    document.body,
  );
}
