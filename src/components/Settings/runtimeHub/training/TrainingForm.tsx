import { useEffect, useMemo, useState } from "react";
import { ClipboardCheck, PlayCircle } from "lucide-react";

import { formatBytes } from "../../../../lib/format";
import { useT } from "../../../../lib/i18n";
import "../../../../lib/i18n/settingsTexts";
import {
  asProblem,
  checkTraining,
  editedSettings,
  inspectDataset,
  NUMBER_SETTINGS,
  problemText,
  startTraining,
  type Amount,
  type BaseChoice,
  type DatasetView,
  type NumberSetting,
  type Preflight,
  type Problem,
  type SettingEdits,
  type SourceRequest,
  type TrainingRequest,
  type TrainingRun,
} from "../../../../lib/loraTraining";
import { Button } from "../../../ui";
import { BusyButton, CONTROL_CLASS, Field, SuccessNotice, Toggle } from "../RuntimeHubShared";
import { DatasetPicker } from "./DatasetPicker";
import { ProblemNotice } from "./ProblemNotice";

/** Shown at once. The others are for people who know them. */
const FIRST_SETTINGS: readonly NumberSetting[] = ["steps", "learningRate"];

export function PreflightFacts({ preflight }: { preflight: Preflight }) {
  const { t } = useT();
  const rows: Array<[string, Amount | null]> = [
    [t("LoraTraining.memoryNeeded"), preflight.memoryNeeded],
    [t("LoraTraining.memoryLimit"), preflight.memoryLimit],
    [t("LoraTraining.memoryFree"), preflight.memoryFree],
    [t("LoraTraining.diskNeeded"), preflight.diskNeeded],
    [t("LoraTraining.diskFree"), preflight.diskFree],
  ];
  return (
    <dl className="grid gap-x-4 gap-y-2 text-xs text-muted sm:grid-cols-3">
      {rows.map(([label, amount]) => amount && (
        <div key={label}>
          <dt>{label}</dt>
          <dd className="text-sm font-medium tabular-nums text-foreground">
            {formatBytes(amount.bytes)}{" "}
            <span className="text-xs font-normal text-muted">
              {amount.measured ? t("LoraTraining.measured") : t("LoraTraining.estimated")}
            </span>
          </dd>
        </div>
      ))}
    </dl>
  );
}

export function TrainingForm({
  bases,
  pausesChat = false,
  onStarted,
}: {
  bases: BaseChoice[];
  /** Whether a run needs the memory of llama-server, and not only that of MLX. */
  pausesChat?: boolean;
  onStarted: (run: TrainingRun) => void;
}) {
  const { t } = useT();
  const [base, setBase] = useState("");
  const [name, setName] = useState("");
  const [sources, setSources] = useState<SourceRequest[]>([]);
  const [view, setView] = useState<DatasetView | null>(null);
  const [reading, setReading] = useState(false);
  const [dataProblem, setDataProblem] = useState<Problem | null>(null);
  const [edits, setEdits] = useState<SettingEdits>({});
  const [checked, setChecked] = useState<{ request: string; preflight: Preflight } | null>(null);
  const [busy, setBusy] = useState<"check" | "start" | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);

  const usable = bases.filter((choice) => choice.facts);
  const unusable = bases.filter((choice) => choice.problem);
  const facts = usable.find((choice) => choice.path === base)?.facts;
  const settings = useMemo(() => (view ? editedSettings(view.suggested, edits) : null), [view, edits]);

  // Only what changes the examples reads the data again.
  const { maxSequenceLength, batchSize, seed } = edits;
  const shape = view ? editedSettings(view.suggested, { maxSequenceLength, batchSize, seed }) : null;
  const shapeKey = [maxSequenceLength, batchSize, seed].join();
  const readable = !view || shape !== null;
  useEffect(() => {
    if (!sources.length) {
      setView(null);
      setDataProblem(null);
      setReading(false);
      return;
    }
    if (!readable) return;
    let current = true;
    setReading(true);
    const timer = setTimeout(() => {
      inspectDataset(base || null, sources, shape)
        .then((found) => {
          if (!current) return;
          setView(found);
          setDataProblem(null);
        })
        .catch((error) => {
          if (!current) return;
          // The settings stay, because one of them may be what is wrong.
          setDataProblem(asProblem(error));
        })
        .finally(() => current && setReading(false));
    }, 300);
    return () => {
      current = false;
      clearTimeout(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [base, sources, shapeKey, readable]);

  const request: TrainingRequest | null = facts && settings && !dataProblem && !reading
    ? { name, base, sources, settings }
    : null;
  // The name changes nothing about what the run needs.
  const checkKey = request && JSON.stringify({ ...request, name: "" });
  const preflight = checked && checked.request === checkKey ? checked.preflight : null;

  async function act(kind: "check" | "start", work: () => Promise<void>) {
    setBusy(kind);
    setProblem(null);
    try {
      await work();
    } catch (error) {
      setProblem(asProblem(error));
    } finally {
      setBusy(null);
    }
  }

  const check = () => request && checkKey && act("check", async () => {
    const found = await checkTraining(request);
    setChecked({ request: checkKey, preflight: found });
  });
  const start = () => request && act("start", async () => onStarted(await startTraining(request)));

  const numberField = ({ name: setting, whole }: (typeof NUMBER_SETTINGS)[number]) => (
    <Field key={setting} label={t(`LoraTraining.setting.${setting}`)}>
      <input
        inputMode={whole ? "numeric" : "decimal"}
        value={edits[setting] ?? String(view?.suggested[setting] ?? "")}
        aria-invalid={edits[setting] !== undefined && !!view && !editedSettings(view.suggested, { [setting]: edits[setting] })}
        onChange={(event) => setEdits({ ...edits, [setting]: event.target.value })}
        className={`${CONTROL_CLASS} aria-[invalid=true]:border-danger`}
        autoComplete="off"
      />
    </Field>
  );

  if (!bases.length) {
    return (
      <p className="rounded-lg border border-dashed border-border p-6 text-center text-sm text-muted">
        {t("LoraTraining.noModels")}
      </p>
    );
  }
  return (
    <form
      className="flex flex-col gap-5 rounded-lg border border-border bg-background p-4"
      onSubmit={(event) => {
        event.preventDefault();
        void (preflight && !preflight.problems.length ? start() : check());
      }}
    >
      <div className="grid gap-4 sm:grid-cols-2">
        <Field
          label={t("LoraTraining.model")}
          hint={facts ? [
            t("LoraTraining.modelFacts", { architecture: facts.modelType, layers: facts.layers, size: formatBytes(facts.weightsBytes) }),
            facts.quantizationBits ? t("LoraTraining.quantized", { bits: facts.quantizationBits }) : "",
          ].filter(Boolean).join(" · ") : undefined}
        >
          <select value={base} onChange={(event) => setBase(event.target.value)} className={CONTROL_CLASS}>
            <option value="">{t("LoraTraining.chooseModel")}</option>
            {usable.map((choice) => <option key={choice.path} value={choice.path}>{choice.name}</option>)}
          </select>
        </Field>
        <Field label={t("LoraTraining.name")}>
          <input value={name} maxLength={80} onChange={(event) => setName(event.target.value)} className={CONTROL_CLASS} autoComplete="off" />
        </Field>
      </div>
      {unusable.length > 0 && (
        <details className="text-xs text-muted">
          <summary className="cursor-pointer">{t("LoraTraining.unusableModels", { count: unusable.length })}</summary>
          <ul className="mt-2 space-y-1.5">
            {unusable.map((choice) => (
              <li key={choice.path}>
                <span className="font-medium text-foreground">{choice.name}</span>
                {": "}
                {choice.problem && problemText(t, choice.problem)}
              </li>
            ))}
          </ul>
        </details>
      )}

      <DatasetPicker sources={sources} onChange={setSources} view={view} problem={dataProblem} reading={reading} />

      {view && (
        <section className="flex flex-col gap-3" aria-labelledby="training-settings-heading">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <h4 id="training-settings-heading" className="text-sm font-medium text-foreground">{t("LoraTraining.settings")}</h4>
            {Object.keys(edits).length > 0 && (
              <Button type="button" size="sm" variant="ghost" onClick={() => setEdits({})}>{t("LoraTraining.useSuggested")}</Button>
            )}
          </div>
          <div className="grid gap-4 sm:grid-cols-2">
            {NUMBER_SETTINGS.filter((setting) => FIRST_SETTINGS.includes(setting.name)).map(numberField)}
          </div>
          <details>
            <summary className="cursor-pointer text-xs text-muted">{t("LoraTraining.moreSettings")}</summary>
            <div className="mt-3 grid gap-4 sm:grid-cols-2">
              {NUMBER_SETTINGS.filter((setting) => !FIRST_SETTINGS.includes(setting.name)).map(numberField)}
              {(["answersOnly", "saveMemory"] as const).map((setting) => (
                <Toggle
                  key={setting}
                  label={t(`LoraTraining.setting.${setting}`)}
                  description={t(`LoraTraining.settingHint.${setting}`)}
                  checked={edits[setting] ?? view.suggested[setting]}
                  onChange={(value) => setEdits({ ...edits, [setting]: value })}
                />
              ))}
            </div>
          </details>
        </section>
      )}

      {preflight && (
        <section className="flex flex-col gap-3" aria-label={t("LoraTraining.whatItNeeds")}>
          <PreflightFacts preflight={preflight} />
          {preflight.problems.map((found) => <ProblemNotice key={found.code} problem={found} />)}
          {preflight.warnings.map((found) => <ProblemNotice key={found.code} problem={found} tone="warning" />)}
          {!preflight.problems.length && <SuccessNotice>{t("LoraTraining.checkPassed")}</SuccessNotice>}
        </section>
      )}
      <ProblemNotice problem={problem} />

      <div className="flex flex-wrap items-center justify-end gap-3">
        <p className="min-w-0 flex-1 text-xs leading-5 text-muted">{pausesChat ? t("LoraTraining.modelsPausePytorch") : t("LoraTraining.modelsPause")}</p>
        {preflight && !preflight.problems.length ? (
          <BusyButton type="submit" variant="primary" busy={busy === "start"}>
            <PlayCircle size={15} aria-hidden="true" /> {t("LoraTraining.start")}
          </BusyButton>
        ) : (
          <BusyButton type="submit" variant="primary" busy={busy === "check"} disabled={!request}>
            <ClipboardCheck size={15} aria-hidden="true" /> {t("LoraTraining.check")}
          </BusyButton>
        )}
      </div>
    </form>
  );
}
