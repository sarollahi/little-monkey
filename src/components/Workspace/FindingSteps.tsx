import { useEffect, useRef, useState, type RefObject } from "react";
import { Check, ChevronLeft, ChevronRight, Wrench } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { useT } from "../../lib/i18n";
import { useDiffCommentStore } from "../../store/diffCommentStore";
import { Button, IconButton } from "../ui";
import { useShownFolder } from "../../lib/chatFolder";
import { useOpenChat } from "./DiffComments";

/** How long a file may take to load and draw before its finding is given up on. */
const PATIENCE_MS = 3_000;

/** Goes through what a review found, one finding at a time. */
export function FindingSteps({ paths, panel, onReveal }: {
  /** The files in the order the panel shows them. */
  paths: readonly string[];
  panel: RefObject<HTMLElement | null>;
  /** Opens a file's diff. */
  onReveal: (path: string) => void;
}) {
  const { t } = useT();
  const root = useShownFolder();
  const found = useDiffCommentStore(useShallow((s) => s.comments.filter((comment) => comment.root === root && comment.by === "review")));
  const { session, send } = useOpenChat();
  const [currentId, setCurrentId] = useState<string | null>(null);
  /** Counts the steps, so that going to the same finding again scrolls again. */
  const [step, setStep] = useState(0);
  /** Where the current finding stood, for when it is gone. */
  const lastIndex = useRef(0);

  const place = (path: string) => {
    const index = paths.indexOf(path);
    return index < 0 ? paths.length : index;
  };
  const sorted = [...found].sort((a, b) => place(a.path) - place(b.path) || a.line - b.line);
  const index = sorted.findIndex((finding) => finding.id === currentId);
  const current = index < 0 ? null : sorted[index];
  useEffect(() => { if (index >= 0) lastIndex.current = index; }, [index]);

  useEffect(() => {
    if (!current) return;
    onReveal(current.path);
    let mark: HTMLElement | null = null;
    let frame = 0;
    const until = performance.now() + PATIENCE_MS;
    const look = () => {
      mark = panel.current?.querySelector<HTMLElement>(`[data-comment="${current.id}"]`) ?? null;
      if (mark) {
        mark.scrollIntoView({ block: "center" });
        mark.setAttribute("aria-current", "true");
      } else if (performance.now() < until) {
        frame = requestAnimationFrame(look);
      }
    };
    frame = requestAnimationFrame(look);
    return () => {
      cancelAnimationFrame(frame);
      mark?.removeAttribute("aria-current");
    };
    // Only a step moves the view: a new finding or an edited one must not.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [current?.id, step]);

  if (sorted.length === 0) return null;
  const go = (to: number) => {
    setCurrentId(sorted[(to + sorted.length) % sorted.length].id);
    setStep((count) => count + 1);
  };
  /** Takes the current finding off the list and goes on to the one after it. */
  const settle = () => {
    if (!current) return;
    const next = sorted[index + 1] ?? sorted[index - 1];
    useDiffCommentStore.getState().remove(current.id);
    setCurrentId(next?.id ?? null);
    setStep((count) => count + 1);
  };

  return (
    <div role="group" aria-label={t("FindingSteps.label")} className="flex shrink-0 items-center gap-1 border-b border-border bg-surface px-3 py-1.5 text-xs">
      <span role="status" className="min-w-0 flex-1 truncate text-muted" title={current?.path}>
        {current
          ? t("FindingSteps.at", { index: index + 1, count: sorted.length, path: current.path })
          : t(sorted.length === 1 ? "FindingSteps.leftOne" : "FindingSteps.left", { count: sorted.length })}
      </span>
      {current && (
        <>
          <Button size="sm" variant="ghost" title={t("FindingSteps.dismissHint")} onClick={settle}>
            <Check size={12} /> {t("FindingSteps.dismiss")}
          </Button>
          <Button
            size="sm"
            variant="secondary"
            disabled={!session}
            title={session?.title}
            onClick={() => { send([current], t("ReviewChanges.fixIntro")); settle(); }}
          >
            <Wrench size={12} /> {t("FindingSteps.fix")}
          </Button>
        </>
      )}
      <IconButton size="sm" variant="ghost" aria-label={t("FindingSteps.previous")} title={t("FindingSteps.previous")} onClick={() => go(current ? index - 1 : lastIndex.current - 1)}>
        <ChevronLeft size={14} />
      </IconButton>
      <IconButton size="sm" variant="ghost" aria-label={t("FindingSteps.next")} title={t("FindingSteps.next")} onClick={() => go(current ? index + 1 : lastIndex.current)}>
        <ChevronRight size={14} />
      </IconButton>
    </div>
  );
}
