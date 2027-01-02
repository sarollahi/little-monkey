import { useEffect, useRef, useState } from "react";
import { ScanSearch, Square } from "lucide-react";
import { shownFolder } from "../../lib/chatFolder";
import { reviewDiff, type ReviewedFile } from "../../lib/diffReview";
import { errorMessage } from "../../lib/errors";
import { useT } from "../../lib/i18n";
import { useDiffCommentStore } from "../../store/diffCommentStore";
import { useSessionStore } from "../../store/sessionStore";
import { Button } from "../ui";

export type ReviewState =
  | { kind: "idle" }
  | { kind: "running"; part: number; of: number }
  | { kind: "done"; found: number; skipped: string[] }
  | { kind: "failed"; reason: string };

/** Runs a model over the changes and puts what it finds next to the lines. */
export function useReview(files: readonly ReviewedFile[], unreadable: readonly string[]) {
  const [state, setState] = useState<ReviewState>({ kind: "idle" });
  const running = useRef<AbortController | null>(null);
  useEffect(() => () => running.current?.abort(), []);

  const stop = () => {
    running.current?.abort();
    running.current = null;
    setState({ kind: "idle" });
  };
  const start = async () => {
    const abort = new AbortController();
    running.current = abort;
    const root = shownFolder();
    const comments = useDiffCommentStore.getState();
    comments.clear(root, "review");
    let found = 0;
    setState({ kind: "running", part: 1, of: 1 });
    try {
      const skipped = await reviewDiff(files, abort.signal, {
        onPart: (part, of) => setState({ kind: "running", part, of }),
        onFindings: (findings) => {
          found += findings.length;
          for (const finding of findings) comments.add({ root, by: "review", ...finding });
        },
      }, useSessionStore.getState().activeSessionId);
      if (!abort.signal.aborted) setState({ kind: "done", found, skipped: [...skipped, ...unreadable] });
    } catch (reason) {
      if (!abort.signal.aborted) setState({ kind: "failed", reason: errorMessage(reason) });
    }
  };
  return { state, start, stop };
}

export function ReviewButton({ review, disabled }: { review: ReturnType<typeof useReview>; disabled: boolean }) {
  const { t } = useT();
  return review.state.kind === "running" ? (
    <Button size="sm" variant="secondary" onClick={review.stop}>
      <Square size={11} /> {t("ReviewChanges.stop")}
    </Button>
  ) : (
    <Button size="sm" variant="secondary" disabled={disabled} title={t("ReviewChanges.hint")} onClick={() => void review.start()}>
      <ScanSearch size={13} /> {t("ReviewChanges.start")}
    </Button>
  );
}

export function ReviewStatus({ state }: { state: ReviewState }) {
  const { t } = useT();
  if (state.kind === "idle") return null;
  return (
    <div role="status" className={`shrink-0 border-b border-border px-3 py-1.5 text-xs ${state.kind === "failed" ? "text-danger" : "text-muted"}`}>
      {state.kind === "running" && t(state.of > 1 ? "ReviewChanges.runningPart" : "ReviewChanges.running", { part: state.part, of: state.of })}
      {state.kind === "failed" && t("ReviewChanges.failed", { reason: state.reason })}
      {state.kind === "done" && (
        <>
          {state.found === 0 ? t("ReviewChanges.nothing") : t("ReviewChanges.found", { count: state.found })}
          {state.skipped.length > 0 && <span className="block truncate" title={state.skipped.join("\n")}>
            {t("ReviewChanges.skipped", { paths: state.skipped.join(", ") })}
          </span>}
        </>
      )}
    </div>
  );
}
