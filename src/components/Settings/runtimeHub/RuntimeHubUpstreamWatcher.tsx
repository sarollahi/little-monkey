import { useEffect } from "react";
import { GitPullRequestArrow, RefreshCw } from "lucide-react";
import { StatusPill } from "../../ui";
import type { RelevantPrEntry } from "../../../lib/runtimeHubClient";
import { useRuntimeHubStore } from "../../../store/runtimeHubStore";
import { BusyButton, ErrorNotice, formatDate, labelize, SectionHeading } from "./RuntimeHubShared";
import { translate, useT } from "../../../lib/i18n";
import "../../../lib/i18n/settingsTexts";

/** Composes the one-line summary shown after a "Check now" run — a plain
 * count of what GitHub returned and how much of it was new, so a check that
 * (correctly, and usually) finds nothing new doesn't read as if it failed. */
export function describeCheckResult(scannedCount: number, newlyRelevantCount: number): string {
  if (scannedCount === 0) {
    return translate("RuntimeHubUpstreamWatcher.githubReturnedNoClosedPull");
  }
  const newPart =
    newlyRelevantCount === 0
      ? translate("RuntimeHubUpstreamWatcher.noneNewlyRelevant")
      : translate(newlyRelevantCount === 1 ? "RuntimeHubUpstreamWatcher.wasNewlyRelevant" : "RuntimeHubUpstreamWatcher.wereNewlyRelevant", { newlyRelevantCount });
  return translate(scannedCount === 1 ? "RuntimeHubUpstreamWatcher.scannedClosedOne" : "RuntimeHubUpstreamWatcher.scannedClosed", { scannedCount, newPart });
}

function PrCard({ entry }: { entry: RelevantPrEntry }) {
  return (
    <article className="rounded-lg border border-border bg-background p-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <a
          href={entry.url}
          target="_blank"
          rel="noreferrer"
          className="min-w-0 break-words text-sm font-semibold text-foreground underline-offset-2 hover:underline"
        >
          #{entry.number} {entry.title}
        </a>
        <StatusPill tone="neutral">{labelize(entry.topic)}</StatusPill>
      </div>
      <p className="mt-2 text-xs leading-5 text-muted">{entry.suggestedAction}</p>
    </article>
  );
}

export function RuntimeHubUpstreamWatcher() {
  const { t } = useT();
  const prWatcherState = useRuntimeHubStore((state) => state.prWatcherState);
  const lastResult = useRuntimeHubStore((state) => state.prWatcherLastResult);
  const refreshPrWatcher = useRuntimeHubStore((state) => state.refreshPrWatcher);
  const checkPrWatcherNow = useRuntimeHubStore((state) => state.checkPrWatcherNow);
  const loaded = useRuntimeHubStore((state) => state.prWatcherState !== null);
  const refreshing = useRuntimeHubStore((state) => state.busy["pr-watcher-refresh"]);
  const checking = useRuntimeHubStore((state) => state.busy["pr-watcher-check"]);
  const checkError = useRuntimeHubStore((state) => state.errors["pr-watcher-check"]);

  useEffect(() => {
    if (!loaded) void refreshPrWatcher().catch(() => {});
  }, [loaded, refreshPrWatcher]);

  const sourceRepo = prWatcherState?.sourceRepo ?? "ollama/ollama";
  const relevantPrs = prWatcherState?.relevantPrs ?? [];
  const persistedError = prWatcherState?.lastCheckError ?? null;

  return (
    <div
      role="tabpanel"
      id="runtime-hub-panel-upstream-watcher"
      aria-labelledby="runtime-hub-tab-upstream-watcher"
      className="flex flex-col gap-5"
    >
      <SectionHeading
        title={t("RuntimeHubUpstreamWatcher.runtimePrWatcher")}
        description={t("RuntimeHubUpstreamWatcher.scansSClosedPullRequests", { sourceRepo })}
        action={
          <BusyButton type="button" busy={checking} onClick={() => void checkPrWatcherNow().catch(() => {})}>
            <RefreshCw size={15} aria-hidden="true" /> {t("RuntimeHubUpstreamWatcher.checkNow")}
          </BusyButton>
        }
      />

      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted">
        <span>{t("RuntimeHubUpstreamWatcher.lastChecked", { lastCheckedAtMs: formatDate(prWatcherState?.lastCheckedAtMs ?? null) })}</span>
        {prWatcherState?.lastSeenPrNumber != null && (
          <span>{t("RuntimeHubUpstreamWatcher.newestPrSeen", { lastSeenPrNumber: prWatcherState.lastSeenPrNumber })}</span>
        )}
      </div>

      <ErrorNotice message={checkError ?? persistedError} />

      {lastResult && !checkError && (
        <p role="status" className="text-xs text-muted">
          {describeCheckResult(lastResult.scannedCount, lastResult.newlyRelevant.length)}
        </p>
      )}

      {refreshing && !loaded && <p className="text-xs text-muted">{t("RuntimeHubUpstreamWatcher.loadingLastSavedReport")}</p>}

      <section className="flex flex-col gap-3" aria-labelledby="upstream-watcher-report-heading">
        <div className="flex items-center gap-2">
          <GitPullRequestArrow size={15} className="text-muted" aria-hidden="true" />
          <h3 id="upstream-watcher-report-heading" className="text-sm font-semibold text-foreground">
            {t("RuntimeHubUpstreamWatcher.relevantUpstreamChanges")}
          </h3>
        </div>
        {relevantPrs.length ? (
          <div className="flex flex-col gap-3" aria-live="polite">
            {relevantPrs.map((entry) => (
              <PrCard key={entry.number} entry={entry} />
            ))}
          </div>
        ) : (
          <div className="rounded-lg border border-dashed border-border p-6 text-center text-sm text-muted">
            {t("RuntimeHubUpstreamWatcher.noNewlyRelevantUpstreamChanges", { sourceRepo })}
          </div>
        )}
      </section>
    </div>
  );
}

export default RuntimeHubUpstreamWatcher;
