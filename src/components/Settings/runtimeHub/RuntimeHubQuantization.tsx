import { useEffect, useState, type FormEvent } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { File, FlaskConical, FolderOpen, Gauge, PlayCircle, ShieldAlert } from "lucide-react";
import { Button, StatusPill, type PillTone } from "../../ui";
import type { ConversionReport, LicenseRisk, QuantTypeDescriptor } from "../../../lib/runtimeHubClient";
import { useRuntimeHubStore } from "../../../store/runtimeHubStore";
import {
  BusyButton,
  CONTROL_CLASS,
  ErrorNotice,
  Field,
  formatBytes,
  formatDate,
  JsonView,
  labelize,
  SectionHeading,
} from "./RuntimeHubShared";
import { useT } from "../../../lib/i18n";
import "../../../lib/i18n/settingsTexts";

/** Maps a heuristic license risk to the `StatusPill` tone that best conveys
 * it: permissive is safe, restricted is the most serious, copyleft sits in
 * between, and unknown/unrecognized licenses are flagged neutrally for
 * manual review rather than alarmed over. */
export function licenseRiskTone(risk: LicenseRisk): PillTone {
  switch (risk) {
    case "permissive":
      return "success";
    case "restricted":
      return "danger";
    case "copyleft":
      return "warning";
    default:
      return "neutral";
  }
}

/** Picks a sensible default quantization choice from the backend's
 * descriptor list: `Q4_K_M` (the most common size/quality balance, see
 * `quantization.rs`'s tradeoff table) when it's offered, otherwise the first
 * entry, otherwise an empty string when the list hasn't loaded yet. */
export function pickDefaultQuantType(quantTypes: QuantTypeDescriptor[]): string {
  const preferred = quantTypes.find((entry) => entry.id === "Q4_K_M");
  return (preferred ?? quantTypes[0])?.id ?? "";
}

function BackendStatus() {
  const { t } = useT();
  const backends = useRuntimeHubStore((state) => state.quantizationBackends);
  if (!backends.length) {
    return <p className="text-sm text-muted">{t("RuntimeHubQuantization.noQuantizationBackendsWereReported")}</p>;
  }
  return (
    <div className="flex flex-wrap gap-2" aria-label={t("RuntimeHubQuantization.quantizationBackends")}>
      {backends.map((backend) => (
        <StatusPill key={backend.id} tone={backend.available ? "success" : "neutral"}>
          {backend.id} · {backend.available ? t("RuntimeHubQuantization.available") : t("RuntimeHubQuantization.notFound")}
        </StatusPill>
      ))}
    </div>
  );
}

function ReportCard({ report }: { report: ConversionReport }) {
  const { t } = useT();
  return (
    <article className="rounded-lg border border-border bg-background p-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h4 className="break-all font-mono text-sm font-semibold text-foreground">{report.quantChoice}</h4>
          <p className="mt-1 break-all font-mono text-xs text-muted">{report.source.path}</p>
        </div>
        <div className="flex flex-wrap gap-1.5">
          <StatusPill tone={report.tool.real ? "success" : "warning"}>
            {report.tool.name}
            {report.tool.version ? ` ${report.tool.version}` : ""} · {report.tool.real ? t("RuntimeHubQuantization.real") : t("RuntimeHubQuantization.passthrough")}
          </StatusPill>
          <StatusPill tone={report.eval.passed ? "success" : "danger"}>
            {report.eval.passed ? t("RuntimeHubQuantization.evalPassed") : t("RuntimeHubQuantization.evalFailed")}
          </StatusPill>
        </div>
      </div>

      <div className="mt-3 grid gap-2 text-xs text-muted sm:grid-cols-2">
        <span>{t("RuntimeHubQuantization.source", { format: labelize(report.source.format) })} · {formatBytes(report.source.sizeBytes)}</span>
        <span>{t("RuntimeHubQuantization.output", { sizeBytes: formatBytes(report.output.sizeBytes) })}</span>
        <span className="break-all font-mono">{t("RuntimeHubQuantization.sourceSha256", { sha256: report.source.sha256.slice(0, 16) })}</span>
        <span className="break-all font-mono">{t("RuntimeHubQuantization.outputSha256", { sha256: report.output.sha256.slice(0, 16) })}</span>
        <span>{t("RuntimeHubQuantization.generated", { generatedAtMs: formatDate(report.generatedAtMs) })}</span>
        <span>{report.allowRequantize ? t("RuntimeHubQuantization.requantizeAllowed") : t("RuntimeHubQuantization.requantizeNotAllowed")}</span>
      </div>

      <p className="mt-3 text-xs leading-5 text-muted">{report.tradeoffNote}</p>
      <p className="mt-2 text-xs leading-5 text-muted">{report.eval.detail}</p>

      <div className="mt-3 rounded-md border border-border bg-surface-2 p-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-xs font-medium text-foreground">
            {report.license.declaredName ?? t("RuntimeHubQuantization.noDeclaredLicense")}
          </span>
          <StatusPill tone={licenseRiskTone(report.license.risk)}>{labelize(report.license.risk)}</StatusPill>
        </div>
        {report.license.warning && (
          <p className="mt-2 flex items-start gap-1.5 text-xs leading-5 text-muted">
            <ShieldAlert size={13} className="mt-0.5 shrink-0" aria-hidden="true" /> {report.license.warning}
          </p>
        )}
      </div>

      <div className="mt-3">
        <JsonView value={report} label={t("RuntimeHubQuantization.fullReproducibleReport")} />
      </div>
    </article>
  );
}

function ConvertForm() {
  const { t } = useT();
  const installedModels = useRuntimeHubStore((state) => state.installedModels);
  const quantTypes = useRuntimeHubStore((state) => state.quantizationQuantTypes);
  const convertPath = useRuntimeHubStore((state) => state.convertPathQuantization);
  const convertInstalledModel = useRuntimeHubStore((state) => state.convertInstalledModelQuantization);
  const busy = useRuntimeHubStore((state) => state.busy["quantization-convert"]);
  const error = useRuntimeHubStore((state) => state.errors["quantization-convert"]);

  const [mode, setMode] = useState<"installed" | "path">("installed");
  const [assetId, setAssetId] = useState("");
  const [sourcePath, setSourcePath] = useState("");
  const [quantChoice, setQuantChoice] = useState("");
  const [allowRequantize, setAllowRequantize] = useState(false);
  const [localError, setLocalError] = useState<string | null>(null);

  useEffect(() => {
    if (!quantChoice && quantTypes.length) setQuantChoice(pickDefaultQuantType(quantTypes));
  }, [quantTypes, quantChoice]);
  useEffect(() => {
    if (!assetId && installedModels.length) setAssetId(installedModels[0].assetId);
  }, [installedModels, assetId]);

  const selectedNote = quantTypes.find((entry) => entry.id === quantChoice)?.note;

  async function chooseSourcePath(directory: boolean) {
    try {
      const selected = await open({
        directory,
        multiple: false,
        ...(directory ? {} : { filters: [{ name: t("RuntimeHubQuantization.ggufModel"), extensions: ["gguf"] }] }),
      });
      if (typeof selected === "string") {
        setSourcePath(selected);
        setLocalError(null);
      }
    } catch {
      setLocalError(t("RuntimeHubQuantization.couldNotOpenSourcePicker"));
    }
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    setLocalError(null);
    if (!quantChoice) {
      setLocalError(t("RuntimeHubQuantization.chooseQuantizationTypeFirst"));
      return;
    }
    if (mode === "installed") {
      if (!assetId) {
        setLocalError(t("RuntimeHubQuantization.chooseInstalledModelConvert"));
        return;
      }
      await convertInstalledModel(assetId, null, quantChoice, allowRequantize).catch(() => {});
    } else {
      if (!sourcePath.trim()) {
        setLocalError(t("RuntimeHubQuantization.enterAbsolutePathGgufFile"));
        return;
      }
      await convertPath(sourcePath.trim(), quantChoice, allowRequantize).catch(() => {});
    }
  }

  return (
    <form onSubmit={submit} className="flex flex-col gap-4 rounded-lg border border-border bg-background p-4">
      <div className="grid gap-4 sm:grid-cols-2">
        <Field label={t("RuntimeHubQuantization.source2")}>
          <select value={mode} onChange={(event) => setMode(event.target.value as "installed" | "path")} className={CONTROL_CLASS}>
            <option value="installed">{t("RuntimeHubQuantization.installedRuntimeHubModelActive")}</option>
            <option value="path">{t("RuntimeHubQuantization.filePathDisk")}</option>
          </select>
        </Field>
        {mode === "installed" ? (
          <Field label={t("RuntimeHubQuantization.installedModel")} hint={t("RuntimeHubQuantization.reusesModelsVerifiedCatalogLicense")}>
            <select value={assetId} onChange={(event) => setAssetId(event.target.value)} className={CONTROL_CLASS} disabled={!installedModels.length}>
              {!installedModels.length && <option value="">{t("RuntimeHubQuantization.noInstalledModels")}</option>}
              {installedModels.map((model) => (
                <option key={model.assetId} value={model.assetId}>
                  {model.displayName}
                </option>
              ))}
            </select>
          </Field>
        ) : (
          <Field label={t("RuntimeHubQuantization.sourcePath")} hint={t("RuntimeHubQuantization.ggufFileDirectoryContainingSafetensors")}>
            <div className="flex min-w-0 gap-2">
              <input value={sourcePath} onChange={(event) => setSourcePath(event.target.value)} className={`${CONTROL_CLASS} min-w-0 flex-1 font-mono`} placeholder="/path/to/model.gguf" autoComplete="off" />
              <Button
                type="button"
                size="sm"
                variant="secondary"
                className="min-h-11 shrink-0"
                aria-label={t("RuntimeHubQuantization.chooseGgufFile")}
                title={t("RuntimeHubQuantization.chooseGgufFile")}
                onClick={() => void chooseSourcePath(false)}
              >
                <File size={14} aria-hidden="true" /> {t("RuntimeHubQuantization.file")}
              </Button>
              <Button
                type="button"
                size="sm"
                variant="secondary"
                className="min-h-11 shrink-0"
                aria-label={t("RuntimeHubQuantization.chooseSafetensorsFolder")}
                title={t("RuntimeHubQuantization.chooseSafetensorsFolder")}
                onClick={() => void chooseSourcePath(true)}
              >
                <FolderOpen size={14} aria-hidden="true" /> {t("RuntimeHubQuantization.folder")}
              </Button>
            </div>
          </Field>
        )}
        <Field label={t("RuntimeHubQuantization.quantizationType")} hint={selectedNote}>
          <select value={quantChoice} onChange={(event) => setQuantChoice(event.target.value)} className={CONTROL_CLASS} disabled={!quantTypes.length}>
            {!quantTypes.length && <option value="">{t("RuntimeHubQuantization.loading")}</option>}
            {quantTypes.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.cliName}
              </option>
            ))}
          </select>
        </Field>
        <label className="flex min-h-11 cursor-pointer items-center gap-2 text-xs text-foreground sm:mt-6 sm:self-start">
          <input
            type="checkbox"
            checked={allowRequantize}
            onChange={(event) => setAllowRequantize(event.target.checked)}
            className="h-4 w-4 rounded border-border accent-[var(--color-accent)] focus-visible:ring-2 focus-visible:ring-accent"
          />
          {t("RuntimeHubQuantization.allowRequantizingAlreadyQuantizedSource")}
        </label>
      </div>

      <ErrorNotice message={localError ?? error} />

      <div className="flex justify-end">
        <BusyButton type="submit" variant="primary" busy={busy} disabled={!quantChoice}>
          <PlayCircle size={15} aria-hidden="true" /> {t("RuntimeHubQuantization.convertQuantize")}
        </BusyButton>
      </div>
    </form>
  );
}

export function RuntimeHubQuantization() {
  const { t } = useT();
  const loaded = useRuntimeHubStore((state) => state.quantizationQuantTypes.length > 0);
  const refreshQuantization = useRuntimeHubStore((state) => state.refreshQuantization);
  const refreshing = useRuntimeHubStore((state) => state.busy["quantization-refresh"]);
  const refreshError = useRuntimeHubStore((state) => state.errors["quantization-refresh"]);
  const reports = useRuntimeHubStore((state) => state.quantizationReports);

  useEffect(() => {
    if (!loaded) void refreshQuantization().catch(() => {});
  }, [loaded, refreshQuantization]);

  return (
    <div role="tabpanel" id="runtime-hub-panel-quantization" aria-labelledby="runtime-hub-tab-quantization" className="flex flex-col gap-5">
      <SectionHeading
        title={t("RuntimeHubQuantization.modelConversionQuantizationWorkbench")}
        description={t("RuntimeHubQuantization.quantizeInstalledModelArbitraryGguf")}
      />

      <section className="flex flex-col gap-2" aria-labelledby="quantization-backends-heading">
        <div className="flex items-center gap-2">
          <Gauge size={15} className="text-muted" aria-hidden="true" />
          <h3 id="quantization-backends-heading" className="text-sm font-semibold text-foreground">{t("RuntimeHubQuantization.availableBackends")}</h3>
        </div>
        <ErrorNotice message={refreshError} />
        <BackendStatus />
        {refreshing && <p className="text-xs text-muted">{t("RuntimeHubQuantization.refreshing")}</p>}
      </section>

      <ConvertForm />

      <section className="flex flex-col gap-3" aria-labelledby="quantization-reports-heading">
        <div className="flex items-center gap-2">
          <FlaskConical size={15} className="text-muted" aria-hidden="true" />
          <h3 id="quantization-reports-heading" className="text-sm font-semibold text-foreground">{t("RuntimeHubQuantization.conversionReportsSession")}</h3>
        </div>
        {reports.length ? (
          <div className="flex flex-col gap-3" aria-live="polite">
            {reports.map((report) => (
              <ReportCard key={report.conversionId} report={report} />
            ))}
          </div>
        ) : (
          <div className="rounded-lg border border-dashed border-border p-6 text-center text-sm text-muted">
            {t("RuntimeHubQuantization.noConversionsHaveBeenRun")}
          </div>
        )}
      </section>
    </div>
  );
}

export default RuntimeHubQuantization;
