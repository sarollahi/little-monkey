import { lazy, Suspense, useEffect, type KeyboardEvent } from "react";
import { RefreshCw, ServerCog } from "lucide-react";
import { useRuntimeHubStore, type RuntimeHubSection } from "../../store/runtimeHubStore";
import { BusyButton, ErrorNotice } from "./runtimeHub/RuntimeHubShared";
import { RuntimeHubOverview } from "./runtimeHub/RuntimeHubOverview";
import { RuntimeHubModels } from "./runtimeHub/RuntimeHubModels";
import { RuntimeHubComponents } from "./runtimeHub/RuntimeHubComponents";
import { RuntimeHubCatalogs } from "./runtimeHub/RuntimeHubCatalogs";
import { RuntimeHubRuntimes } from "./runtimeHub/RuntimeHubRuntimes";
import { RuntimeHubApi } from "./runtimeHub/RuntimeHubApi";
import { RuntimeHubCompatibilityMatrix } from "./runtimeHub/RuntimeHubCompatibilityMatrix";
import { RuntimeHubLan } from "./runtimeHub/RuntimeHubLan";
import { RuntimeHubTelemetry } from "./runtimeHub/RuntimeHubTelemetry";
import { RuntimeHubBenchmark } from "./runtimeHub/RuntimeHubBenchmark";
import { RuntimeHubAgents } from "./runtimeHub/RuntimeHubAgents";
import { RuntimeHubQuantization } from "./runtimeHub/RuntimeHubQuantization";
import { RuntimeHubUpstreamWatcher } from "./runtimeHub/RuntimeHubUpstreamWatcher";
import { useT } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";

const RuntimeHubTraining = lazy(() => import("./runtimeHub/RuntimeHubTraining"));

const SECTIONS: Array<{ id: RuntimeHubSection; labelKey: string }> = [
  { id: "overview", labelKey: "RuntimeHubPanel.overview" },
  { id: "models", labelKey: "RuntimeHubPanel.models" },
  { id: "components", labelKey: "RuntimeHubPanel.components" },
  { id: "catalogs", labelKey: "RuntimeHubPanel.catalogs" },
  { id: "runtimes", labelKey: "RuntimeHubPanel.runtimes" },
  { id: "quantization", labelKey: "RuntimeHubPanel.quantization" },
  { id: "training", labelKey: "RuntimeHubPanel.training" },
  { id: "api", labelKey: "RuntimeHubPanel.api" },
  { id: "compatibility", labelKey: "RuntimeHubPanel.compatibility" },
  { id: "lan", labelKey: "RuntimeHubPanel.lan" },
  { id: "telemetry", labelKey: "RuntimeHubPanel.telemetry" },
  { id: "benchmark", labelKey: "RuntimeHubPanel.benchmark" },
  { id: "agents", labelKey: "RuntimeHubPanel.agents" },
  { id: "upstream-watcher", labelKey: "RuntimeHubPanel.upstreamWatcher" },
];

export function RuntimeHubPanel() {
  const { t } = useT();
  const section = useRuntimeHubStore((state) => state.section);
  const setSection = useRuntimeHubStore((state) => state.setSection);
  const refresh = useRuntimeHubStore((state) => state.refresh);
  const loaded = useRuntimeHubStore((state) => state.loaded);
  const refreshing = useRuntimeHubStore((state) => state.busy.overview || state.busy["lan-refresh"]);
  const overviewError = useRuntimeHubStore((state) => state.errors.overview);

  useEffect(() => {
    if (!loaded) void refresh().catch(() => {});
  }, [loaded, refresh]);

  function handleTabKey(event: KeyboardEvent<HTMLButtonElement>, current: number) {
    if (!(["ArrowLeft", "ArrowRight", "Home", "End"] as string[]).includes(event.key)) return;
    event.preventDefault();
    const next = event.key === "Home"
      ? 0
      : event.key === "End"
        ? SECTIONS.length - 1
        : (current + (event.key === "ArrowRight" ? 1 : -1) + SECTIONS.length) % SECTIONS.length;
    setSection(SECTIONS[next].id);
    const nextTab = document.getElementById(`runtime-hub-tab-${SECTIONS[next].id}`);
    nextTab?.focus();
    nextTab?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }

  return (
    <div className="flex min-w-0 flex-col gap-5 py-2">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <ServerCog size={18} className="text-accent" aria-hidden="true" />
            <h2 className="text-base font-semibold text-foreground">{t("RuntimeHubPanel.runtimeHub")}</h2>
          </div>
          <p className="mt-1 max-w-2xl text-xs leading-5 text-muted">
            {t("RuntimeHubPanel.discoverVerifiedModelsManageOllama")}
          </p>
        </div>
        <BusyButton type="button" busy={refreshing} onClick={() => void refresh().catch(() => {})}>
          <RefreshCw size={15} aria-hidden="true" /> {t("RuntimeHubPanel.refreshAll")}
        </BusyButton>
      </div>

      <div
        role="tablist"
        aria-label={t("RuntimeHubPanel.runtimeHubSections")}
        aria-orientation="horizontal"
        className="flex w-full flex-nowrap items-center gap-0.5 overflow-x-auto rounded-lg border border-border bg-surface p-1 [overscroll-behavior-x:contain] [scrollbar-width:thin]"
      >
        {SECTIONS.map((entry, index) => {
          const active = entry.id === section;
          return (
            <button
              key={entry.id}
              id={`runtime-hub-tab-${entry.id}`}
              type="button"
              role="tab"
              aria-selected={active}
              aria-controls={`runtime-hub-panel-${entry.id}`}
              tabIndex={active ? 0 : -1}
              onClick={() => setSection(entry.id)}
              onKeyDown={(event) => handleTabKey(event, index)}
              className={`flex min-h-11 min-w-max flex-1 shrink-0 cursor-pointer items-center justify-center whitespace-nowrap rounded-md px-2 py-1.5 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent motion-reduce:transition-none sm:min-h-9 ${
                active ? "bg-surface-2 text-foreground shadow-sm" : "text-muted hover:bg-surface-2 hover:text-foreground"
              }`}
            >
              {t(entry.labelKey)}
            </button>
          );
        })}
      </div>

      {!loaded && refreshing ? (
        <div role="status" className="flex min-h-48 items-center justify-center rounded-lg border border-dashed border-border text-sm text-muted">
          {t("RuntimeHubPanel.loadingHardwareStorageModelsRuntimes")}
        </div>
      ) : (
        <>
          {!loaded && <ErrorNotice message={overviewError} />}
          {section === "overview" && <RuntimeHubOverview />}
          {section === "models" && <RuntimeHubModels />}
          {section === "components" && <RuntimeHubComponents />}
          {section === "catalogs" && <RuntimeHubCatalogs />}
          {section === "runtimes" && <RuntimeHubRuntimes />}
          {section === "quantization" && <RuntimeHubQuantization />}
          {section === "training" && (
            <Suspense fallback={null}>
              <RuntimeHubTraining />
            </Suspense>
          )}
          {section === "api" && <RuntimeHubApi />}
          {section === "compatibility" && <RuntimeHubCompatibilityMatrix />}
          {section === "lan" && <RuntimeHubLan />}
          {section === "telemetry" && <RuntimeHubTelemetry />}
          {section === "benchmark" && <RuntimeHubBenchmark />}
          {section === "agents" && <RuntimeHubAgents />}
          {section === "upstream-watcher" && <RuntimeHubUpstreamWatcher />}
        </>
      )}
    </div>
  );
}

export default RuntimeHubPanel;
