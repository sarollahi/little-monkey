import { useEffect, useState } from "react";
import { RefreshCw } from "lucide-react";
import { Button } from "../../ui";
import { runtimeHubClient, type M3LoadRecoveryRecord } from "../../../lib/runtimeHubClient";
import { errorMessage } from "../../../lib/errors";
import { ErrorNotice, formatDate } from "./RuntimeHubShared";
import { useT } from "../../../lib/i18n";
import "../../../lib/i18n/settingsTexts";
import { wordFor } from "../../../lib/i18n/words";

/** Native-only bounded evidence; the backend never persists prompt text or logs. */
export function RuntimeHubLoadRecoveryHistory({ runtimeId, loading }: { runtimeId: string; loading: boolean }) {
  const { t } = useT();
  const [records, setRecords] = useState<M3LoadRecoveryRecord[]>([]);
  const [historyError, setHistoryError] = useState<string | null>(null);
  const [refreshNumber, setRefreshNumber] = useState(0);

  useEffect(() => {
    let active = true;
    void runtimeHubClient.runtimeLoadRecoveryHistory().then((all) => {
      if (!active) return;
      setRecords(all.filter((record) => record.runtimeId === runtimeId).slice(-5).reverse());
      setHistoryError(null);
    }).catch((error: unknown) => {
      if (active) setHistoryError(errorMessage(error));
    });
    return () => { active = false; };
  }, [runtimeId, loading, refreshNumber]);

  return (
    <section className="mt-4 rounded-md border border-border bg-surface-2 p-3" aria-label={t("RuntimeHubLoadRecoveryHistory.modelLoadRecoveryHistory")}>
      <div className="flex items-center justify-between gap-3">
        <p className="text-xs font-medium text-foreground">{t("RuntimeHubLoadRecoveryHistory.modelLoadAttempts")}</p>
        <Button type="button" className="min-h-9" onClick={() => setRefreshNumber((value) => value + 1)}>
          <RefreshCw size={13} aria-hidden="true" /> {t("RuntimeHubLoadRecoveryHistory.refresh")}
        </Button>
      </div>
      {historyError && <ErrorNotice message={historyError} />}
      {!historyError && records.length === 0 && <p className="mt-2 text-xs text-muted">{t("RuntimeHubLoadRecoveryHistory.noRecordedLoadsYet")}</p>}
      {records.map((record, index) => (
        <div key={`${record.atMs}-${record.assetId}-${index}`} className="mt-2 border-t border-border pt-2 text-xs text-muted">
          <p className="break-all text-foreground">{record.assetId} · {formatDate(record.atMs)} · {record.recovered ? t("RuntimeHubLoadRecoveryHistory.recoveredAfterOom") : record.attempts[record.attempts.length - 1]?.outcome === "success" ? t("RuntimeHubLoadRecoveryHistory.loadedNormally") : t("RuntimeHubLoadRecoveryHistory.loadFailed")}</p>
          <ol className="mt-1 list-inside list-decimal space-y-1">
            {record.attempts.map((attempt) => (
              <li key={attempt.ordinal}>
                {wordFor(attempt.outcome)} · {t("RuntimeHubLoadRecoveryHistory.context", { contextTokens: attempt.contextTokens.toLocaleString() })} · {attempt.gpuLayers === -1 ? t("RuntimeHubLoadRecoveryHistory.gpuLayersRuntimeDefault") : t("RuntimeHubLoadRecoveryHistory.gpuLayers", { gpuLayers: attempt.gpuLayers })}
              </li>
            ))}
          </ol>
        </div>
      ))}
    </section>
  );
}

