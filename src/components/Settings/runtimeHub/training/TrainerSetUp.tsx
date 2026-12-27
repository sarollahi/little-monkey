import { useEffect, useState } from "react";
import { Download, Square, Trash2 } from "lucide-react";

import { confirmAction } from "../../../../lib/confirmAction";
import { formatBytes } from "../../../../lib/format";
import { useT } from "../../../../lib/i18n";
import "../../../../lib/i18n/settingsTexts";
import {
  asProblem,
  cancelTrainerSetUp,
  removeTrainer,
  setUpTrainer,
  trainerSetUpStatus,
  type Problem,
  type PytorchFacts,
  type SetUpProgress,
} from "../../../../lib/loraTraining";
import { BusyButton } from "../RuntimeHubShared";
import { ProblemNotice } from "./ProblemNotice";

const LOOK_EVERY_MS = 1000;

/**
 * Offers the download of Python and PyTorch and follows it. It goes on in the
 * backend when this window is closed, so what it is doing is asked, not kept.
 */
export function TrainerSetUp({ missing, onFinished }: { missing: Problem; onFinished: () => void }) {
  const { t } = useT();
  const [progress, setProgress] = useState<SetUpProgress | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [asked, setAsked] = useState(0);
  const [cancelling, setCancelling] = useState(false);
  const running = progress !== null;

  useEffect(() => {
    let current = true;
    let seen = false;
    let timer: ReturnType<typeof setTimeout>;
    const look = async () => {
      try {
        const status = await trainerSetUpStatus();
        if (!current) return;
        setProgress(status.progress);
        setProblem(status.problem);
        if (!status.progress) {
          setCancelling(false);
          if (seen && !status.problem) onFinished();
          return;
        }
        seen = true;
      } catch {
        // One missed look is made up by the next.
      }
      if (current) timer = setTimeout(look, LOOK_EVERY_MS);
    };
    void look();
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [asked, onFinished]);

  async function start() {
    setProblem(null);
    try {
      await setUpTrainer();
      setAsked((count) => count + 1);
    } catch (error) {
      setProblem(asProblem(error));
    }
  }

  const share = progress ? Math.floor((progress.doneBytes / Math.max(progress.totalBytes, 1)) * 100) : 0;
  return (
    <div className="flex flex-col gap-3">
      <ProblemNotice problem={problem} />
      {progress ? (
        <div className="flex flex-col gap-3 rounded-lg border border-border bg-background p-4">
          <p role="status" className="text-sm tabular-nums text-foreground">
            {t(`LoraTraining.setUpPhase.${progress.phase}`, {
              done: formatBytes(progress.doneBytes),
              total: formatBytes(progress.totalBytes),
            })}
          </p>
          <div
            role="progressbar"
            aria-label={t("LoraTraining.setUpProgress")}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={share}
            className="h-2 overflow-hidden rounded-full bg-surface-2"
          >
            <div className="h-full rounded-full bg-accent transition-[width] motion-reduce:transition-none" style={{ width: `${share}%` }} />
          </div>
          <div>
            <BusyButton
              type="button"
              busy={cancelling}
              onClick={() => {
                setCancelling(true);
                cancelTrainerSetUp().catch(() => setCancelling(false));
              }}
            >
              {!cancelling && <Square size={14} aria-hidden="true" />}
              {cancelling ? t("LoraTraining.cancelling") : t("LoraTraining.cancel")}
            </BusyButton>
          </div>
        </div>
      ) : (
        <ProblemNotice problem={missing} tone="neutral">
          <BusyButton type="button" size="sm" busy={running} onClick={() => void start()}>
            <Download size={14} aria-hidden="true" /> {t("LoraTraining.setUp")}
          </BusyButton>
        </ProblemNotice>
      )}
    </div>
  );
}

/** What the trainer computes on, and the way to get its disk space back. */
export function TrainerFacts({ facts, disabled, onRemoved }: { facts: PytorchFacts; disabled: boolean; onRemoved: () => void }) {
  const { t } = useT();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);

  async function remove() {
    if (!(await confirmAction(t("LoraTraining.removeTrainerQuestion")))) return;
    setBusy(true);
    setProblem(null);
    try {
      await removeTrainer();
      onRemoved();
    } catch (error) {
      setProblem(asProblem(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-3">
      <ProblemNotice problem={problem} />
      <div className="flex flex-wrap items-center justify-between gap-3 text-xs leading-5 text-muted">
        <p className="min-w-0 flex-1 basis-56">
          {facts.card ? t("LoraTraining.onCard", { card: facts.card }) : t("LoraTraining.onProcessor")}
        </p>
        <BusyButton type="button" size="sm" variant="ghost" busy={busy} disabled={disabled} onClick={() => void remove()}>
          <Trash2 size={14} aria-hidden="true" /> {t("LoraTraining.removeTrainer", { size: formatBytes(facts.diskBytes) })}
        </BusyButton>
      </div>
    </div>
  );
}
