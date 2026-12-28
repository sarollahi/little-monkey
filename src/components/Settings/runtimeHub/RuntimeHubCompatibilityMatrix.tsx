import { useEffect, useMemo } from "react";
import { RefreshCw, ShieldCheck } from "lucide-react";
import { StatusPill, type PillTone } from "../../ui";
import type { M3CompatibilityMatrixRow, M3CompatibilityStatus } from "../../../lib/runtimeHubClient";
import { useRuntimeHubStore } from "../../../store/runtimeHubStore";
import { BusyButton, ErrorNotice, SectionHeading, labelize } from "./RuntimeHubShared";
import { RuntimeHubConformance } from "./RuntimeHubConformance";
import { useT } from "../../../lib/i18n";
import "../../../lib/i18n/settingsTexts";

const STATUS_TONE: Record<M3CompatibilityStatus, PillTone> = {
  pass: "success",
  unsupported: "warning",
  fail: "danger",
};

const STATUS_LABEL_KEYS: Record<M3CompatibilityStatus, string> = {
  pass: "RuntimeHubCompatibilityMatrix.pass2",
  unsupported: "RuntimeHubCompatibilityMatrix.unsupported2",
  fail: "RuntimeHubCompatibilityMatrix.fail2",
};

export function groupByRuntime(rows: M3CompatibilityMatrixRow[]): Map<string, M3CompatibilityMatrixRow[]> {
  const groups = new Map<string, M3CompatibilityMatrixRow[]>();
  for (const row of rows) {
    const bucket = groups.get(row.runtimeId);
    if (bucket) bucket.push(row);
    else groups.set(row.runtimeId, [row]);
  }
  return groups;
}

export function RuntimeHubCompatibilityMatrix() {
  const { t } = useT();
  const matrix = useRuntimeHubStore((state) => state.compatibilityMatrix);
  const refresh = useRuntimeHubStore((state) => state.refreshCompatibilityMatrix);
  const busy = useRuntimeHubStore((state) => state.busy["compatibility-matrix"]);
  const error = useRuntimeHubStore((state) => state.errors["compatibility-matrix"]);

  useEffect(() => {
    if (!matrix) void refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const groups = useMemo(() => groupByRuntime(matrix?.rows ?? []), [matrix]);
  const counts = useMemo(() => {
    const totals: Record<M3CompatibilityStatus, number> = { pass: 0, unsupported: 0, fail: 0 };
    for (const row of matrix?.rows ?? []) totals[row.status] += 1;
    return totals;
  }, [matrix]);

  return (
    <div role="tabpanel" id="runtime-hub-panel-compatibility" aria-labelledby="runtime-hub-tab-compatibility" className="flex flex-col gap-5">
      <SectionHeading
        title={t("RuntimeHubCompatibilityMatrix.openaiOllamaApiCompatibilityMatrix")}
        description={t("RuntimeHubCompatibilityMatrix.perRoutePerBackendPer")}
        action={
          <BusyButton type="button" busy={busy} onClick={() => void refresh()}>
            <RefreshCw size={15} aria-hidden="true" /> {t("RuntimeHubCompatibilityMatrix.runCompatibilityCheck")}
          </BusyButton>
        }
      />

      <ErrorNotice message={error} />

      {matrix && (
        <div className="flex flex-wrap items-center gap-2 text-xs text-muted">
          <ShieldCheck size={14} aria-hidden="true" />
          <span>{t("RuntimeHubCompatibilityMatrix.generated", { value: new Date(matrix.generatedAtMs).toLocaleString() })}</span>
          <StatusPill tone="success">{t("RuntimeHubCompatibilityMatrix.pass", { pass: counts.pass })}</StatusPill>
          <StatusPill tone="warning">{t("RuntimeHubCompatibilityMatrix.unsupported", { unsupported: counts.unsupported })}</StatusPill>
          <StatusPill tone="danger">{t("RuntimeHubCompatibilityMatrix.fail", { fail: counts.fail })}</StatusPill>
        </div>
      )}

      {!matrix && !busy && !error && (
        <p className="text-sm text-muted">{t("RuntimeHubCompatibilityMatrix.noCompatibilityDataYetRun")}</p>
      )}

      {[...groups.entries()].map(([runtimeId, rows]) => (
        <section key={runtimeId} className="rounded-lg border border-border bg-background p-4">
          <h4 className="mb-3 text-sm font-semibold text-foreground">
            {runtimeId} <span className="font-normal text-muted">({labelize(rows[0]?.backend ?? "")})</span>
          </h4>
          <div className="overflow-x-auto">
            <table className="w-full min-w-[640px] border-collapse text-left text-xs">
              <thead>
                <tr className="border-b border-border text-muted">
                  <th className="py-1.5 pr-3 font-medium">{t("RuntimeHubCompatibilityMatrix.method")}</th>
                  <th className="py-1.5 pr-3 font-medium">{t("RuntimeHubCompatibilityMatrix.route")}</th>
                  <th className="py-1.5 pr-3 font-medium">{t("RuntimeHubCompatibilityMatrix.model")}</th>
                  <th className="py-1.5 pr-3 font-medium">{t("RuntimeHubCompatibilityMatrix.status")}</th>
                  <th className="py-1.5 font-medium">{t("RuntimeHubCompatibilityMatrix.reason")}</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((row, index) => (
                  <tr key={`${row.method}-${row.route}-${row.modelId ?? "runtime"}-${index}`} className="border-b border-border/60 last:border-0">
                    <td className="py-1.5 pr-3 font-mono text-foreground">{row.method}</td>
                    <td className="py-1.5 pr-3 font-mono text-foreground">{row.route}</td>
                    <td className="py-1.5 pr-3 text-muted">{row.modelId ?? "—"}</td>
                    <td className="py-1.5 pr-3">
                      <StatusPill tone={STATUS_TONE[row.status]}>{t(STATUS_LABEL_KEYS[row.status])}</StatusPill>
                    </td>
                    <td className="py-1.5 text-muted">{row.reason}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      ))}

      <RuntimeHubConformance />
    </div>
  );
}

export default RuntimeHubCompatibilityMatrix;
