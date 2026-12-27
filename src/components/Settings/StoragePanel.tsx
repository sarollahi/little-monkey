import { useEffect, useRef, useState } from "react";
import { ArrowRight, FolderOpen, RefreshCw, Trash2 } from "lucide-react";

import { Button } from "../ui";
import { errorMessage } from "../../lib/errors";
import { formatBytes } from "../../lib/format";
import { useT, shownError } from "../../lib/i18n";
import {
  revealInFileManager,
  STORAGE_CLEANUPS,
  storageReport,
  type StorageCleanup,
  type StorageKind,
  type StorageReport,
} from "../../lib/storageUsage";
import type { SettingsTab } from "./SettingsModal";

/** Where the rest is managed, because only that page knows what is in use. */
const MANAGED_IN: Partial<Record<StorageKind, SettingsTab>> = {
  models: "runtimehub",
  engines: "runtimehub",
  knowledge: "knowledge",
  extensions: "extensions",
  updates: "updates",
  backups: "portability",
  backgroundService: "background",
  otherProfiles: "profiles",
};

/** What the app keeps on disk, largest first, and what to do about it. */
export function StoragePanel({ onOpenTab }: { onOpenTab: (tab: SettingsTab) => void }) {
  const { t } = useT();
  const [report, setReport] = useState<StorageReport | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<StorageKind | null>(null);
  const [cleaned, setCleaned] = useState<StorageCleanup | null>(null);
  const mounted = useRef(true);

  /** Runs one thing at a time and measures again afterwards. */
  const run = async (work?: () => Promise<StorageCleanup>) => {
    setBusy(true);
    setError(null);
    setCleaned(null);
    try {
      if (work) {
        const result = await work();
        if (mounted.current) setCleaned(result);
      }
      const next = await storageReport();
      if (mounted.current) setReport(next);
    } catch (cause) {
      if (mounted.current) setError(errorMessage(cause));
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  useEffect(() => {
    mounted.current = true;
    void run();
    return () => {
      mounted.current = false;
    };
  }, []);

  const reveal = (path: string) => {
    revealInFileManager(path).catch((cause: unknown) => setError(errorMessage(cause)));
  };

  return (
    <div className="flex flex-col gap-4 py-2">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1 basis-72">
          <p className="text-sm text-foreground" role="status">
            {report
              ? t("StoragePanel.total", { size: formatBytes(report.totalBytes) })
              : busy && t("StoragePanel.measuring")}
            {report && report.freeBytes !== null && (
              <span className="text-muted"> · {t("StoragePanel.free", { size: formatBytes(report.freeBytes) })}</span>
            )}
          </p>
          <p className="mt-1 text-xs leading-5 text-muted">{t("StoragePanel.intro")}</p>
        </div>
        <div className="flex gap-2">
          {report && (
            <Button size="sm" onClick={() => reveal(report.root)}>
              <FolderOpen size={13} />
              {t("StoragePanel.openFolder")}
            </Button>
          )}
          <Button size="sm" disabled={busy} onClick={() => void run()}>
            <RefreshCw size={13} className={busy ? "animate-spin" : undefined} />
            {t("StoragePanel.refresh")}
          </Button>
        </div>
      </div>

      {error && (
        <p role="alert" className="rounded-lg border border-danger bg-danger-soft px-3 py-2 text-xs text-danger">
          {shownError(error)}
        </p>
      )}
      {cleaned && (
        <p role="status" className="rounded-lg border border-border bg-surface px-3 py-2 text-xs text-foreground">
          {t(cleaned.kept > 0 ? "StoragePanel.cleanedSome" : "StoragePanel.cleaned", {
            removed: cleaned.removed,
            kept: cleaned.kept,
          })}
        </p>
      )}
      {report && report.unreadable > 0 && (
        <p className="text-xs text-warning">{t("StoragePanel.unreadable", { count: report.unreadable })}</p>
      )}

      {report && report.entries.length > 0 && (
        <ul className="divide-y divide-border rounded-lg border border-border bg-background px-3">
          {report.entries.map(({ kind, bytes, path }) => {
            const cleanup = STORAGE_CLEANUPS[kind];
            const tab = MANAGED_IN[kind];
            return (
              <li key={kind} className="flex flex-col gap-2 py-2.5">
                <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                  <div className="min-w-0 flex-1 basis-52">
                    <p className="text-sm text-foreground">{t(`StoragePanel.kind_${kind}`)}</p>
                    <p className="text-xs leading-5 text-muted">{t(`StoragePanel.about_${kind}`)}</p>
                  </div>
                  <div className="ml-auto flex shrink-0 items-center gap-3">
                    <div className="flex gap-1">
                      <Button size="sm" variant="ghost" title={path} onClick={() => reveal(path)}>
                        <FolderOpen size={13} />
                        {t("StoragePanel.show")}
                      </Button>
                      {tab && (
                        <Button size="sm" variant="ghost" onClick={() => onOpenTab(tab)}>
                          {t("StoragePanel.manage")}
                          <ArrowRight size={13} />
                        </Button>
                      )}
                      {cleanup && confirming !== kind && (
                        <Button size="sm" variant="ghost" disabled={busy} onClick={() => setConfirming(kind)}>
                          <Trash2 size={13} />
                          {t("StoragePanel.delete")}
                        </Button>
                      )}
                    </div>
                    <span className="w-20 shrink-0 text-right text-sm tabular-nums text-foreground">
                      {formatBytes(bytes)}
                    </span>
                  </div>
                </div>
                {cleanup && confirming === kind && (
                  <div className="flex flex-wrap items-center justify-between gap-2 rounded-md bg-surface-2 px-3 py-2">
                    <p className="min-w-0 flex-1 basis-60 text-xs leading-5 text-foreground">
                      {t(`StoragePanel.confirm_${kind}`)}
                    </p>
                    <div className="flex gap-2">
                      <Button size="sm" onClick={() => setConfirming(null)}>
                        {t("StoragePanel.cancel")}
                      </Button>
                      <Button
                        size="sm"
                        variant="danger"
                        onClick={() => {
                          setConfirming(null);
                          void run(cleanup);
                        }}
                      >
                        {t("StoragePanel.confirmDelete")}
                      </Button>
                    </div>
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
