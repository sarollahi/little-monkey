import { useEffect, useState } from "react";
import { Boxes, Cpu, Database, Gauge, HardDrive, Server } from "lucide-react";
import { StatusPill } from "../../ui";
import { useRuntimeHubStore } from "../../../store/runtimeHubStore";
import { resolveEdgeRuntimeProfile } from "../../../lib/runtimeEdgeProfiles";
import type { BenchmarkHistoryEntry, M3AcceleratorStatus } from "../../../lib/runtimeHubClient";
import { runtimeHubClient } from "../../../lib/runtimeHubClient";
import { ErrorNotice, formatBytes, labelize, SectionHeading } from "./RuntimeHubShared";
import { useT } from "../../../lib/i18n";
import "../../../lib/i18n/settingsTexts";
import { wordFor } from "../../../lib/i18n/words";

const COMPATIBILITY_TONE: Record<M3AcceleratorStatus, "success" | "warning" | "danger" | "neutral"> = {
  available: "success",
  not_detected: "neutral",
  driver_too_old: "danger",
  tool_missing: "warning",
  unsupported: "neutral",
};

const COMPATIBILITY_LABEL_KEYS: Record<M3AcceleratorStatus, string> = {
  available: "RuntimeHubOverview.available",
  not_detected: "RuntimeHubOverview.notDetected",
  driver_too_old: "RuntimeHubOverview.driverTooOld",
  tool_missing: "RuntimeHubOverview.toolMissing",
  unsupported: "RuntimeHubOverview.unsupportedHere",
};

function MetricCard({
  icon: Icon,
  label,
  value,
  detail,
}: {
  icon: typeof Cpu;
  label: string;
  value: string;
  detail: string;
}) {
  return (
    <div className="rounded-lg border border-border bg-background p-4">
      <div className="flex items-center gap-2 text-muted">
        <Icon size={16} aria-hidden="true" />
        <p className="text-xs font-medium uppercase tracking-wide">{label}</p>
      </div>
      <p className="mt-3 text-lg font-semibold text-foreground">{value}</p>
      <p className="mt-1 text-xs text-muted">{detail}</p>
    </div>
  );
}

export function RuntimeHubOverview() {
  const { t } = useT();
  const hardware = useRuntimeHubStore((state) => state.hardware);
  const profile = useRuntimeHubStore((state) => state.profile);
  const storage = useRuntimeHubStore((state) => state.storage);
  const installedModels = useRuntimeHubStore((state) => state.installedModels);
  const runtimes = useRuntimeHubStore((state) => state.runtimes);
  const error = useRuntimeHubStore((state) => state.errors.overview);
  const compatibilityReport = useRuntimeHubStore((state) => state.compatibilityReport);
  const compatibilityError = useRuntimeHubStore((state) => state.errors.compatibility);

  // The edge profile's throughput line defers to "the local benchmark" — this is
  // what lets it stop deferring once one has actually been run. A read failure
  // leaves the list empty, which is the same state as "never benchmarked" and
  // renders the same hedge, so there is nothing to report.
  const [benchmarks, setBenchmarks] = useState<BenchmarkHistoryEntry[]>([]);
  useEffect(() => {
    let cancelled = false;
    runtimeHubClient
      .benchmarkHistory()
      .then((entries) => {
        if (!cancelled) setBenchmarks(entries);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);

  const usedPercent = storage?.quotaBytes
    ? Math.min(100, Math.max(0, (storage.usedBytes / storage.quotaBytes) * 100))
    : 0;
  const accelerators = hardware?.platform.accelerators.filter((accelerator) => accelerator.available) ?? [];
  const matrix = [
    {
      label: t("RuntimeHubOverview.ollama"),
      platform: hardware?.platform.supported_runtimes.includes("ollama") ?? false,
      driver: runtimes.some((runtime) => runtime.descriptor.kind === "ollama"),
      backend: t("RuntimeHubOverview.openaiLocalAdapter"),
    },
    {
      label: t("RuntimeHubOverview.managedLlamaCpp"),
      platform: hardware?.platform.supported_runtimes.includes("llama_cpp") ?? false,
      driver: runtimes.some((runtime) => runtime.descriptor.kind === "llama_cpp"),
      backend: t("RuntimeHubOverview.appOwnedProcess"),
    },
    {
      label: "MLX",
      platform: Boolean(hardware && hardware.platform.os === "macos" && hardware.platform.arch === "aarch64" && hardware.platform.accelerators.some((accelerator) => accelerator.kind === "metal" && accelerator.available)),
      driver: runtimes.some((runtime) => runtime.descriptor.kind === "mlx"),
      backend: t("RuntimeHubOverview.appPrivateMlx"),
    },
  ];
  const edgeProfile = hardware && profile
    ? resolveEdgeRuntimeProfile(hardware, profile, compatibilityReport, benchmarks)
    : null;

  return (
    <div role="tabpanel" id="runtime-hub-panel-overview" aria-labelledby="runtime-hub-tab-overview" className="flex flex-col gap-5">
      <ErrorNotice message={error} />

      <SectionHeading
        title={t("RuntimeHubOverview.systemFit")}
        description={t("RuntimeHubOverview.liveHardwareDataUsedGrade")}
      />
      <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
        <MetricCard
          icon={Cpu}
          label={t("RuntimeHubOverview.computeProfile")}
          value={profile ? labelize(profile.tier) : t("RuntimeHubOverview.loading")}
          detail={
            profile
              ? t(profile.recommended_process_slots === 1 ? "RuntimeHubOverview.processSlot" : "RuntimeHubOverview.processSlots", { recommendedProcessSlots: profile.recommended_process_slots, preferredAccelerator: labelize(profile.preferred_accelerator) })
              : t("RuntimeHubOverview.detectingCpuAccelerators")
          }
        />
        <MetricCard
          icon={Gauge}
          label={t("RuntimeHubOverview.availableMemory")}
          value={formatBytes(hardware?.available_ram_bytes)}
          detail={t("RuntimeHubOverview.totalSystemRam", { totalRamBytes: formatBytes(hardware?.total_ram_bytes) })}
        />
        <MetricCard
          icon={Server}
          label={t("RuntimeHubOverview.runtimeDrivers")}
          value={String(runtimes.length)}
          detail={t("RuntimeHubOverview.readyInference", { count: runtimes.filter((runtime) => runtime.canInfer).length })}
        />
        <MetricCard
          icon={Boxes}
          label={t("RuntimeHubOverview.installedModels")}
          value={String(installedModels.length)}
          detail={t((installedModels.reduce((sum, model) => sum + model.versions.length, 0) === 1) ? "RuntimeHubOverview.verifiedVersion" : "RuntimeHubOverview.verifiedVersions", { value: installedModels.reduce((sum, model) => sum + model.versions.length, 0) })}
        />
        <MetricCard
          icon={HardDrive}
          label={t("RuntimeHubOverview.modelStorage")}
          value={formatBytes(storage?.usedBytes)}
          detail={t("RuntimeHubOverview.availableModels", { availableForModelsBytes: formatBytes(storage?.availableForModelsBytes) })}
        />
        <MetricCard
          icon={Database}
          label={t("RuntimeHubOverview.storageReserve")}
          value={formatBytes(storage?.reserveBytes)}
          detail={storage?.pendingDownloadBytes ? t("RuntimeHubOverview.downloading", { pendingDownloadBytes: formatBytes(storage.pendingDownloadBytes) }) : t("RuntimeHubOverview.noActiveDownloads")}
        />
      </div>

      {storage && (
        <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="runtime-storage-heading">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 id="runtime-storage-heading" className="text-sm font-semibold text-foreground">{t("RuntimeHubOverview.storageQuota")}</h3>
              <p className="mt-1 break-all font-mono text-xs text-muted">{storage.root}</p>
            </div>
            <StatusPill tone={usedPercent >= 90 ? "danger" : usedPercent >= 75 ? "warning" : "success"}>
              {t("RuntimeHubOverview.used", { usedPercent: usedPercent.toFixed(1) })}
            </StatusPill>
          </div>
          <div
            role="progressbar"
            aria-label={t("RuntimeHubOverview.modelStorageUsed")}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(usedPercent)}
            className="mt-4 h-2 overflow-hidden rounded-full bg-surface-2"
          >
            <div className="h-full rounded-full bg-accent transition-[width] motion-reduce:transition-none" style={{ width: `${usedPercent}%` }} />
          </div>
          <div className="mt-2 flex flex-wrap justify-between gap-2 text-xs text-muted">
            <span>{t("RuntimeHubOverview.used2", { usedBytes: formatBytes(storage.usedBytes) })}</span>
            <span>{t("RuntimeHubOverview.quota", { quotaBytes: formatBytes(storage.quotaBytes) })}</span>
          </div>
        </section>
      )}

      <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="runtime-accelerators-heading">
        <SectionHeading
          title={t("RuntimeHubOverview.detectedAcceleration")}
          description={t("RuntimeHubOverview.logicalCpus", { os: hardware?.platform.os ?? t("RuntimeHubOverview.unknownOs"), arch: hardware?.platform.arch ?? t("RuntimeHubOverview.unknownArchitecture"), logicalCpuCount: hardware?.logical_cpu_count ?? 0 })}
        />
        <div id="runtime-accelerators-heading" className="mt-3 flex flex-wrap gap-2">
          {accelerators.length ? (
            accelerators.map((accelerator) => (
              <StatusPill key={accelerator.kind} tone="success">
                {labelize(accelerator.kind)}
                {accelerator.device_names.length ? ` · ${accelerator.device_names.join(", ")}` : ""}
                {accelerator.total_memory_bytes != null ? t("RuntimeHubOverview.total", { totalMemoryBytes: formatBytes(accelerator.total_memory_bytes) }) : ""}
                {accelerator.available_memory_bytes != null ? t("RuntimeHubOverview.free", { availableMemoryBytes: formatBytes(accelerator.available_memory_bytes) }) : ""}
              </StatusPill>
            ))
          ) : (
            <p className="text-sm text-muted">{t("RuntimeHubOverview.noSupportedAcceleratorWasReported")}</p>
          )}
        </div>
        {hardware && <p className="mt-3 text-xs text-muted">{t("RuntimeHubOverview.snapshotCaptured", { value: new Date(hardware.captured_at_ms).toLocaleString() })}</p>}
      </section>

      <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="runtime-edge-profile-heading">
        <SectionHeading
          title={t("RuntimeHubOverview.edgeDeviceRuntimeProfile")}
          description={t("RuntimeHubOverview.conservativeLocalRecommendationDerivedDe")}
        />
        {edgeProfile ? (
          <div id="runtime-edge-profile-heading" className="mt-3 grid gap-3 lg:grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)]">
            <div className="rounded-md border border-border bg-surface-2 p-3">
              <div className="flex flex-wrap items-center gap-2">
                <p className="text-sm font-semibold text-foreground">{edgeProfile.label}</p>
                <StatusPill tone={edgeProfile.confidence === "confirmed" ? "success" : "neutral"}>
                  {wordFor(edgeProfile.confidence)}
                </StatusPill>
              </div>
              <p className="mt-2 text-xs leading-5 text-muted">{edgeProfile.summary}</p>
              <dl className="mt-3 grid gap-2 text-xs sm:grid-cols-2">
                <div><dt className="text-faint">{t("RuntimeHubOverview.runtime")}</dt><dd className="font-medium text-foreground">{labelize(edgeProfile.recommendedRuntime)}</dd></div>
                <div><dt className="text-faint">{t("RuntimeHubOverview.modelClass")}</dt><dd className="font-medium text-foreground">{edgeProfile.recommendedModelClass}</dd></div>
                <div><dt className="text-faint">{t("RuntimeHubOverview.safeContextStart")}</dt><dd className="font-medium text-foreground">{t("RuntimeHubOverview.tokens", { contextTokens: edgeProfile.contextTokens.toLocaleString() })}</dd></div>
                <div><dt className="text-faint">{t("RuntimeHubOverview.processSlots2")}</dt><dd className="font-medium text-foreground">{edgeProfile.processSlots}</dd></div>
              </dl>
              <p className="mt-3 text-xs leading-5 text-muted">{edgeProfile.expectedSpeed}</p>
            </div>
            <div className="rounded-md border border-border bg-surface-2 p-3 text-xs leading-5 text-muted">
              <p className="font-semibold text-foreground">{t("RuntimeHubOverview.requiredComponents")}</p>
              <ul className="mt-1 list-disc pl-5">
                {edgeProfile.requiredComponents.map((entry) => <li key={entry}>{entry}</li>)}
              </ul>
              <p className="mt-3 font-semibold text-foreground">{t("RuntimeHubOverview.safeFallbacks")}</p>
              <ul className="mt-1 list-disc pl-5">
                {edgeProfile.fallbacks.map((entry) => <li key={entry}>{entry}</li>)}
              </ul>
              <p className="mt-3 font-semibold text-foreground">{t("RuntimeHubOverview.evidence")}</p>
              <ul className="mt-1 list-disc pl-5">
                {edgeProfile.evidence.map((entry) => <li key={entry}>{entry}</li>)}
              </ul>
            </div>
          </div>
        ) : (
          <p id="runtime-edge-profile-heading" className="mt-3 text-sm text-muted">{t("RuntimeHubOverview.loadingLocalHardwareProfile")}</p>
        )}
      </section>

      <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="runtime-compatibility-heading">
        <SectionHeading
          title={t("RuntimeHubOverview.hardwareCompatibilityMatrixDriverDoctor")}
          description={t("RuntimeHubOverview.whatWillWorkWhatFalls")}
        />
        <ErrorNotice message={compatibilityError} />
        <div id="runtime-compatibility-heading" className="mt-3 overflow-x-auto">
          <table className="w-full min-w-[40rem] text-left text-xs">
            <thead className="text-muted">
              <tr className="border-b border-border">
                <th className="px-2 py-2 font-medium">{t("RuntimeHubOverview.backend")}</th>
                <th className="px-2 py-2 font-medium">{t("RuntimeHubOverview.status")}</th>
                <th className="px-2 py-2 font-medium">{t("RuntimeHubOverview.runsWorkHere")}</th>
                <th className="px-2 py-2 font-medium">{t("RuntimeHubOverview.driverCompute")}</th>
                <th className="px-2 py-2 font-medium">{t("RuntimeHubOverview.details")}</th>
              </tr>
            </thead>
            <tbody>
              {compatibilityReport ? (
                compatibilityReport.accelerators.map((accelerator) => (
                  <tr key={accelerator.kind} className="border-b border-border/60 last:border-0">
                    <td className="px-2 py-3 font-medium text-foreground">{labelize(accelerator.kind)}</td>
                    <td className="px-2 py-3">
                      <StatusPill tone={COMPATIBILITY_TONE[accelerator.status]}>
                        {t(COMPATIBILITY_LABEL_KEYS[accelerator.status])}
                        {!accelerator.confirmed ? t("RuntimeHubOverview.unconfirmed") : ""}
                      </StatusPill>
                    </td>
                    {/* Deliberately its own column rather than folded into the
                        status pill: "detected" and "this app can use it" are
                        different facts, and three of the six backends are the
                        first without being the second. */}
                    <td className="px-2 py-3">
                      <StatusPill tone={accelerator.execution.state === "executes" ? "success" : "neutral"}>
                        {accelerator.execution.state === "executes" ? t("RuntimeHubOverview.yes") : t("RuntimeHubOverview.detectionOnly")}
                      </StatusPill>
                    </td>
                    <td className="px-2 py-3 text-muted">
                      {[accelerator.driverVersion, accelerator.computeCapability].filter(Boolean).join(" · ") || "—"}
                    </td>
                    <td className="px-2 py-3 text-muted">
                      {accelerator.summary}
                      {/* The reason, next to the claim it qualifies. A backend
                          nothing runs on is the case a user most needs an
                          explanation for, and it is the one the summary — which
                          describes the *hardware* — cannot give. */}
                      <span className="mt-1 block text-faint">
                        {accelerator.execution.state === "executes"
                          ? t("RuntimeHubOverview.runs", { via: accelerator.execution.via })
                          : accelerator.execution.reason}
                      </span>
                    </td>
                  </tr>
                ))
              ) : (
                <tr>
                  <td colSpan={5} className="px-2 py-3 text-muted">{t("RuntimeHubOverview.detectingHardwareCompatibility")}</td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
        {compatibilityReport?.jetson.detected && (
          <p className="mt-3 text-xs text-muted">
            {compatibilityReport.jetson.model ? t("RuntimeHubOverview.jetsonDeviceDetectedUseJetson", { model: compatibilityReport.jetson.model }) : t("RuntimeHubOverview.jetsonDeviceDetectedUseJetson2")}
          </p>
        )}
        {compatibilityReport?.hybridGraphicsDetected && (
          <p className="mt-2 text-xs text-muted">{t("RuntimeHubOverview.hybridMultiGpuConfigurationDetected")}</p>
        )}
        {compatibilityReport?.notes.map((note, index) => (
          <p key={`compat-note-${index}`} className="mt-2 text-xs text-muted">{note}</p>
        ))}
      </section>

      <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="runtime-capability-matrix-heading">
        <SectionHeading
          title={t("RuntimeHubOverview.platformBackendMatrix")}
          description={t("RuntimeHubOverview.platformEligibilityLiveFactoryDiscovery")}
        />
        <div id="runtime-capability-matrix-heading" className="mt-3 overflow-x-auto">
          <table className="w-full min-w-[34rem] text-left text-xs">
            <thead className="text-muted">
              <tr className="border-b border-border">
                <th className="px-2 py-2 font-medium">{t("RuntimeHubOverview.runtime")}</th>
                <th className="px-2 py-2 font-medium">{t("RuntimeHubOverview.platform")}</th>
                <th className="px-2 py-2 font-medium">{t("RuntimeHubOverview.liveDriver")}</th>
                <th className="px-2 py-2 font-medium">{t("RuntimeHubOverview.boundary")}</th>
              </tr>
            </thead>
            <tbody>
              {matrix.map((entry) => (
                <tr key={entry.label} className="border-b border-border/60 last:border-0">
                  <td className="px-2 py-3 font-medium text-foreground">{entry.label}</td>
                  <td className="px-2 py-3"><StatusPill tone={entry.platform ? "success" : "neutral"}>{entry.platform ? t("RuntimeHubOverview.supported") : t("RuntimeHubOverview.unavailable")}</StatusPill></td>
                  <td className="px-2 py-3"><StatusPill tone={entry.driver ? "success" : "warning"}>{entry.driver ? t("RuntimeHubOverview.discovered") : t("RuntimeHubOverview.notInstalled")}</StatusPill></td>
                  <td className="px-2 py-3 text-muted">{entry.backend}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  );
}
