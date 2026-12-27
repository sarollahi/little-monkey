import type { ReactNode } from "react";

import { formatBytes } from "../../../../lib/format";
import { useT } from "../../../../lib/i18n";
import "../../../../lib/i18n/settingsTexts";
import { NUMBER_SETTINGS, type RunState, type TrainingRun } from "../../../../lib/loraTraining";
import { StatusPill, type PillTone } from "../../../ui";
import { formatDate } from "../RuntimeHubShared";
import { DatasetFacts } from "./DatasetPicker";
import { LossChart } from "./LossChart";
import { PreflightFacts } from "./TrainingForm";

const TONES: Record<RunState, PillTone> = {
  running: "neutral",
  finished: "success",
  failed: "danger",
  cancelled: "neutral",
};

/** How far a run is, and what it measured. */
export function RunProgress({ run }: { run: TrainingRun }) {
  const { t } = useT();
  const { step, tokensPerSecond, peakMemoryBytes, losses } = run.progress;
  const share = Math.round((step / run.settings.steps) * 100);
  return (
    <div className="flex flex-col gap-3">
      {run.state === "running" && (
        <div className="flex flex-col gap-1.5">
          <div className="flex flex-wrap justify-between gap-2 text-xs text-muted">
            <span role="status">{t(`LoraTraining.phase.${run.phase ?? "checkingModel"}`)}</span>
            <span className="tabular-nums">{t("LoraTraining.stepOf", { step, steps: run.settings.steps })}</span>
          </div>
          <div
            role="progressbar"
            aria-label={t("LoraTraining.progress")}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={share}
            className="h-2 overflow-hidden rounded-full bg-surface-2"
          >
            <div className="h-full rounded-full bg-accent transition-[width] motion-reduce:transition-none" style={{ width: `${share}%` }} />
          </div>
        </div>
      )}
      <LossChart losses={losses} steps={run.settings.steps} />
      {peakMemoryBytes != null && (
        <p className="text-xs tabular-nums text-muted">
          {t("LoraTraining.peakMemory", { size: formatBytes(peakMemoryBytes) })}
          {tokensPerSecond != null && ` · ${t("LoraTraining.speed", { count: Math.round(tokensPerSecond).toLocaleString() })}`}
        </p>
      )}
    </div>
  );
}

/** What an ended run measured, and everything that is needed to do it again. */
function RunRecord({ run }: { run: TrainingRun }) {
  const { t } = useT();
  const rows: Array<[string, string | null | undefined]> = [
    [t("LoraTraining.startedAt"), formatDate(run.createdAtMs)],
    [t("LoraTraining.endedAt"), run.finishedAtMs ? formatDate(run.finishedAtMs) : null],
    [t("LoraTraining.model"), [run.base.repo ?? run.base.path, run.base.revision].filter(Boolean).join(" @ ")],
    [t("LoraTraining.modelDigest"), run.baseSha256],
    [t("LoraTraining.dataDigest"), run.dataset.sha256],
    [t("LoraTraining.adapterDigest"), run.result?.weightsSha256],
    [t("LoraTraining.trainer"), `${run.trainer.name} ${run.trainer.version}`],
    [t("LoraTraining.runtimePackage"), run.trainer.package],
    [t("LoraTraining.appVersion"), run.appVersion],
    ...NUMBER_SETTINGS.map(({ name }): [string, string] => [t(`LoraTraining.setting.${name}`), String(run.settings[name])]),
    ...(["answersOnly", "saveMemory"] as const).map((name): [string, string] => [
      t(`LoraTraining.setting.${name}`),
      run.settings[name] ? t("LoraTraining.on") : t("LoraTraining.off"),
    ]),
  ];
  return (
    <details className="text-xs text-muted">
      <summary className="cursor-pointer">{t("LoraTraining.record")}</summary>
      <div className="mt-3 flex flex-col gap-4 border-l-2 border-border pl-3">
        {run.state !== "running" && <RunProgress run={run} />}
        <dl className="grid gap-x-4 gap-y-2 sm:grid-cols-2">
          {rows.map(([label, value]) => value && (
            <div key={label} className="min-w-0">
              <dt>{label}</dt>
              <dd className="break-all text-foreground">{value}</dd>
            </div>
          ))}
        </dl>
        <DatasetFacts summary={run.dataset} />
        <PreflightFacts preflight={run.preflight} />
      </div>
    </details>
  );
}

export function TrainingRunCard({
  run,
  actions,
  children,
  showState = true,
}: {
  run: TrainingRun;
  actions?: ReactNode;
  children?: ReactNode;
  showState?: boolean;
}) {
  const { t } = useT();
  return (
    <article className="flex flex-col gap-3 rounded-lg border border-border bg-background p-4" aria-label={run.name}>
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1 basis-56">
          <div className="flex flex-wrap items-center gap-2">
            <h4 className="break-words text-sm font-semibold text-foreground">{run.name}</h4>
            {showState && <StatusPill tone={TONES[run.state]}>{t(`LoraTraining.state.${run.state}`)}</StatusPill>}
          </div>
          <p className="mt-1 break-words text-xs text-muted">
            {[
              run.base.name,
              run.dataset.sources
                .map((source) => (source.kind === "chat" ? t("LoraTraining.chatSource", { name: source.label }) : source.label))
                .join(", "),
              formatDate(run.createdAtMs),
              run.result && formatBytes(run.result.sizeBytes),
            ].filter(Boolean).join(" · ")}
          </p>
        </div>
        {actions && <div className="flex flex-wrap gap-2">{actions}</div>}
      </div>
      {children}
      <RunRecord run={run} />
    </article>
  );
}
