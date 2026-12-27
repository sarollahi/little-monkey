import { useCallback, useEffect, useRef, useState } from "react";
import { RotateCcw, Square, Trash2 } from "lucide-react";

import { confirmAction } from "../../../lib/confirmAction";
import { useT } from "../../../lib/i18n";
import "../../../lib/i18n/settingsTexts";
import {
  asProblem,
  cancelTraining,
  deleteAdapter,
  deleteTrainingRun,
  repeatTraining,
  setAdapterActive,
  trainingOverview,
  trainingStatus,
  type Problem,
  type TrainingOverview,
  type TrainingRun,
} from "../../../lib/loraTraining";
import { resolveShortcutPlatform } from "../../../lib/shortcuts";
import { useModelStore } from "../../../store/modelStore";
import { useRuntimeHubStore } from "../../../store/runtimeHubStore";
import { Button } from "../../ui";
import { BusyButton, SectionHeading, Toggle } from "./RuntimeHubShared";
import { ProblemNotice } from "./training/ProblemNotice";
import { TrainerFacts, TrainerSetUp } from "./training/TrainerSetUp";
import { TrainingForm } from "./training/TrainingForm";
import { RunProgress, TrainingRunCard } from "./training/TrainingRunCard";

const LOOK_EVERY_MS = 1000;

/**
 * Switches an adapter on or off, and loads the model again if a chat was using
 * one: an adapter is put on when a model is loaded.
 */
export async function switchAdapter(id: string, active: boolean): Promise<void> {
  const { mlxChat, llamaStatus, active: model, stop, start } = useModelStore.getState();
  // On Windows and Linux the adapters are for the models of llama-server, and
  // on a Mac that one is not touched.
  const usesLlama = llamaStatus === "ready" && model?.runtime !== "mlx" && resolveShortcutPlatform() !== "macos";
  const loaded = mlxChat?.running || usesLlama ? model : null;
  if (loaded) await stop();
  try {
    await setAdapterActive(id, active);
  } finally {
    // A failed start is shown where models are chosen, and is not about this.
    if (loaded) await start(loaded).catch(() => {});
  }
}

export function RuntimeHubTraining() {
  const { t } = useT();
  const setSection = useRuntimeHubStore((state) => state.setSection);
  const [overview, setOverview] = useState<TrainingOverview | null>(null);
  const [running, setRunning] = useState<TrainingRun | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const shown = useRef(true);

  const load = useCallback(async () => {
    try {
      const found = await trainingOverview();
      if (!shown.current) return;
      setOverview(found);
      setRunning(found.runs.find((run) => run.id === found.running) ?? null);
    } catch (error) {
      if (shown.current) setProblem(asProblem(error));
    }
  }, []);

  useEffect(() => {
    shown.current = true;
    void load();
    return () => {
      shown.current = false;
    };
  }, [load]);

  const runningId = running?.id;
  useEffect(() => {
    if (!runningId) return;
    let current = true;
    let timer: ReturnType<typeof setTimeout>;
    const look = async () => {
      try {
        const run = await trainingStatus(runningId);
        if (!current) return;
        if (run.state !== "running") {
          setCancelling(false);
          await load();
          return;
        }
        setRunning(run);
      } catch {
        // One missed look is made up by the next.
      }
      if (current) timer = setTimeout(look, LOOK_EVERY_MS);
    };
    timer = setTimeout(look, LOOK_EVERY_MS);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [runningId, load]);

  async function act(what: string, work: () => Promise<unknown>) {
    setBusy(what);
    setProblem(null);
    try {
      await work();
    } catch (error) {
      setProblem(asProblem(error));
    } finally {
      await load();
      setBusy(null);
    }
  }

  async function remove(run: TrainingRun, kind: "run" | "adapter") {
    const question = kind === "run" ? t("LoraTraining.deleteRunQuestion", { name: run.name }) : t("LoraTraining.deleteAdapterQuestion", { name: run.name });
    if (!(await confirmAction(question))) return;
    await act(`${kind}:${run.id}`, () => (kind === "run" ? deleteTrainingRun(run.id) : deleteAdapter(run.id)));
  }

  const runs = overview?.runs.filter((run) => run.id !== running?.id) ?? [];
  return (
    <div role="tabpanel" id="runtime-hub-panel-training" aria-labelledby="runtime-hub-tab-training" className="flex flex-col gap-6">
      <SectionHeading title={t("LoraTraining.title")} description={t("LoraTraining.intro")} />
      <ProblemNotice problem={problem} />
      {!overview && !problem && <p role="status" className="text-sm text-muted">{t("LoraTraining.loading")}</p>}

      {overview?.trainerProblem?.code === "trainerNotSetUp" && (
        <TrainerSetUp missing={overview.trainerProblem} onFinished={load} />
      )}
      {overview?.trainerProblem && overview.trainerProblem.code !== "trainerNotSetUp" && (
        <ProblemNotice problem={overview.trainerProblem} tone="neutral">
          {overview.trainerProblem.code === "runtimeMissing" && (
            <Button type="button" size="sm" onClick={() => setSection("runtimes")}>{t("LoraTraining.openRuntimes")}</Button>
          )}
        </ProblemNotice>
      )}

      {running && (
        <TrainingRunCard
          run={running}
          actions={
            <BusyButton
              type="button"
              busy={cancelling}
              onClick={() => {
                setCancelling(true);
                cancelTraining(running.id).catch((error) => {
                  setCancelling(false);
                  setProblem(asProblem(error));
                });
              }}
            >
              {!cancelling && <Square size={14} aria-hidden="true" />}
              {cancelling ? t("LoraTraining.cancelling") : t("LoraTraining.cancel")}
            </BusyButton>
          }
        >
          <RunProgress run={running} />
        </TrainingRunCard>
      )}
      {overview?.trainer && !running && (
        <section className="flex flex-col gap-3" aria-labelledby="training-new-heading">
          <SectionHeading id="training-new-heading" title={t("LoraTraining.newRun")} />
          {overview.pytorch && <TrainerFacts facts={overview.pytorch} disabled={busy !== null} onRemoved={load} />}
          <TrainingForm bases={overview.bases} pausesChat={overview.pytorch !== null} onStarted={setRunning} />
        </section>
      )}

      {overview && (overview.trainer || overview.adapters.length > 0) && (
        <section className="flex flex-col gap-3" aria-labelledby="training-adapters-heading">
          <SectionHeading id="training-adapters-heading" title={t("LoraTraining.adapters")} description={t("LoraTraining.adaptersHint")} />
          {overview.adapters.length > 0 && <ProblemNotice problem={overview.loadingProblem} tone="neutral" />}
          {overview.adapters.map((adapter) => {
            const active = overview.activeAdapters.includes(adapter.id);
            return (
              <TrainingRunCard
                key={adapter.id}
                run={adapter}
                showState={false}
                actions={
                  <BusyButton
                    type="button"
                    variant="ghost"
                    busy={busy === `adapter:${adapter.id}`}
                    disabled={active || busy !== null}
                    aria-label={t("LoraTraining.deleteAdapter", { name: adapter.name })}
                    onClick={() => void remove(adapter, "adapter")}
                  >
                    <Trash2 size={14} aria-hidden="true" />
                  </BusyButton>
                }
              >
                <Toggle
                  label={t("LoraTraining.useWith", { model: adapter.base.name })}
                  checked={active}
                  disabled={busy !== null || running !== null || (!active && overview.loadingProblem !== null)}
                  onChange={(value) => void act(`switch:${adapter.id}`, () => switchAdapter(adapter.id, value))}
                />
              </TrainingRunCard>
            );
          })}
          {!overview.adapters.length && <p className="text-sm text-muted">{t("LoraTraining.noAdapters")}</p>}
        </section>
      )}

      {runs.length > 0 && (
        <section className="flex flex-col gap-3" aria-labelledby="training-runs-heading">
          <SectionHeading id="training-runs-heading" title={t("LoraTraining.runs")} />
          {runs.map((run) => (
            <TrainingRunCard
              key={run.id}
              run={run}
              actions={
                <>
                  {overview?.trainer && (
                    <BusyButton
                      type="button"
                      busy={busy === `repeat:${run.id}`}
                      disabled={busy !== null || running !== null}
                      onClick={() => void act(`repeat:${run.id}`, () => repeatTraining(run.id))}
                    >
                      <RotateCcw size={14} aria-hidden="true" /> {t("LoraTraining.repeat")}
                    </BusyButton>
                  )}
                  <BusyButton
                    type="button"
                    variant="ghost"
                    busy={busy === `run:${run.id}`}
                    disabled={busy !== null}
                    aria-label={t("LoraTraining.deleteRun", { name: run.name })}
                    onClick={() => void remove(run, "run")}
                  >
                    <Trash2 size={14} aria-hidden="true" />
                  </BusyButton>
                </>
              }
            >
              <ProblemNotice problem={run.problem} />
              {run.repeatOf && (
                <p className="text-xs text-muted">
                  {run.result?.sameAsRepeated == null
                    ? t("LoraTraining.repeats")
                    : run.result.sameAsRepeated
                      ? t("LoraTraining.sameWeights")
                      : t("LoraTraining.otherWeights")}
                </p>
              )}
            </TrainingRunCard>
          ))}
        </section>
      )}
    </div>
  );
}

export default RuntimeHubTraining;
