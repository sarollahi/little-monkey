import { useEffect, useState, type FormEvent } from "react";
import { ArchiveRestore, Download, Eraser, ExternalLink, GitCompareArrows, RefreshCw, Search, ShieldCheck, Trash2, X } from "lucide-react";
import { Button, StatusPill, Phrase } from "../../ui";
import {
  activeFileState,
  gateCapabilities,
  type AcceleratorKind,
  type CapabilityArea,
  type HardwareProfile,
  type HardwareSnapshot,
  type M3CatalogMatch,
  type M3InstalledModel,
  type M3InstalledVersion,
  type M3ModelCapabilities,
  type M3RuntimeCapability,
  type M3SchedulingInput,
  type SchedulerRuntimeKind,
  type TemplateFamily,
} from "../../../lib/runtimeHubClient";
import { useRuntimeHubStore, type RuntimeDetail } from "../../../store/runtimeHubStore";
import { RuntimeHubStudioModels } from "./RuntimeHubStudioModels";
import {
  BusyButton,
  CompatibilityWarningBanner,
  CONTROL_CLASS,
  ErrorNotice,
  Field,
  FileStatePill,
  formatBytes,
  formatDate,
  labelize,
  SectionHeading,
} from "./RuntimeHubShared";
import { useT } from "../../../lib/i18n";
import "../../../lib/i18n/settingsTexts";
import { wordFor } from "../../../lib/i18n/words";

function assetIdFor(match: M3CatalogMatch): string {
  return `${match.model.runtime}:${match.model.modelId}:${match.model.variantId}`;
}

function FitPill({ match }: { match: M3CatalogMatch }) {
  const tone =
    match.fit.rating === "recommended"
      ? "success"
      : match.fit.rating === "tight"
        ? "warning"
        : "danger";
  return <StatusPill tone={tone}>{labelize(match.fit.rating)}</StatusPill>;
}

/** Fetches (and caches, keyed by the raw template string) this model's Chat
 * Template Compatibility Lab report — see `chat_template_lab.rs`. Returns
 * `undefined` until the first fetch resolves, in which case callers should
 * treat capabilities as still-declared (not yet gated) rather than block on
 * a loading state for every card. */
function useChatTemplateLabReport(template: string | null) {
  const cacheKey = template ?? "";
  const report = useRuntimeHubStore((state) => state.chatTemplateLabReports[cacheKey]);
  const fetchReport = useRuntimeHubStore((state) => state.fetchChatTemplateLabReport);
  useEffect(() => {
    if (!report) void fetchReport(template).catch(() => {});
    // Only re-runs when the requested template string actually changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cacheKey]);
  return report;
}

/**
 * Renders only the capabilities that are both declared by the catalog/
 * installed model AND, when a lab report is available for this model's
 * template, verified by the Chat Template Compatibility Lab (see
 * `gateCapabilities`). A declared capability the lab has flagged is listed
 * separately below, muted, so users can see it's a *known, explained* gap
 * rather than data silently disappearing — see the "Chat template
 * compatibility lab" section for the full fixture detail.
 */
function CapabilityList({ capabilities, template }: { capabilities: M3ModelCapabilities; template: string | null }) {
  const { t } = useT();
  const report = useChatTemplateLabReport(template);
  const gated = gateCapabilities(capabilities, report);
  const ready = Object.entries(gated).filter(([, enabled]) => enabled);
  const flagged = report
    ? Object.entries(capabilities).filter(([key, enabled]) => enabled && !gated[key as keyof M3ModelCapabilities])
    : [];
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex flex-wrap gap-1.5" aria-label={t("RuntimeHubModels.modelCapabilities")}>
        {ready.map(([capability]) => (
          <span key={capability} className="rounded-md bg-surface-2 px-2 py-1 text-xs text-muted">
            {labelize(capability)}
          </span>
        ))}
      </div>
      {flagged.length > 0 && (
        <p className="text-[11px] leading-4 text-muted">
          {t("RuntimeHubModels.notYetRendererVerified")} {flagged.map(([capability]) => labelize(capability)).join(", ")} {t("RuntimeHubModels.seeChatTemplateCompatibilityLab")}
        </p>
      )}
    </div>
  );
}

function CatalogCard({ match }: { match: M3CatalogMatch }) {
  const { t } = useT();
  const installedModels = useRuntimeHubStore((state) => state.installedModels);
  const busy = useRuntimeHubStore((state) => state.busy);
  const errors = useRuntimeHubStore((state) => state.errors);
  const progress = useRuntimeHubStore((state) => state.downloadProgress);
  const downloadModel = useRuntimeHubStore((state) => state.downloadModel);
  const updateModel = useRuntimeHubStore((state) => state.updateModel);
  const cancelOperation = useRuntimeHubStore((state) => state.cancelOperation);
  const [accepted, setAccepted] = useState(false);

  const assetId = assetIdFor(match);
  const installed = installedModels.find((model) => model.assetId === assetId);
  const activeVersion = installed?.versions.find((version) => version.active);
  const sameVersion = activeVersion?.revision === match.model.revision && activeVersion.sha256 === match.model.sha256;
  const alreadyCurrent = sameVersion && activeVersion.fileState === "ready";
  const operationKey = installed ? `update:${assetId}` : `download:${assetId}`;
  const currentProgress = progress[assetId];
  const percent = currentProgress?.totalBytes
    ? Math.min(100, (currentProgress.downloadedBytes / currentProgress.totalBytes) * 100)
    : 0;

  return (
    <article className="rounded-lg border border-border bg-background p-4 transition-colors hover:border-border-strong">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <h4 className="break-words text-sm font-semibold text-foreground">{match.model.displayName}</h4>
            <FitPill match={match} />
          </div>
          <p className="mt-1 break-all font-mono text-xs text-muted">
            {match.model.modelId} · {match.model.variantId} · {match.model.revision}
          </p>
        </div>
        <span className="rounded-md border border-border px-2 py-1 font-mono text-xs text-muted">
          {labelize(match.model.runtime)}
        </span>
      </div>

      <div className="mt-3 grid gap-2 text-xs text-muted sm:grid-cols-3">
        <span>{t("RuntimeHubModels.download", { sizeBytes: formatBytes(match.model.sizeBytes) })}</span>
        <span>{t("RuntimeHubModels.estimatedRam", { estimatedRamBytes: formatBytes(match.model.estimatedRamBytes) })}</span>
        <span>{match.model.quantization ?? t("RuntimeHubModels.unquantized")}</span>
      </div>
      {(match.model.template || match.model.projector) && (
        <div className="mt-2 flex flex-wrap gap-1.5 text-xs text-muted">
          {match.model.template && (
            <span className="rounded-md bg-surface-2 px-2 py-1">{t("RuntimeHubModels.template", { template: match.model.template })}</span>
          )}
          {match.model.projector && (
            <span className="rounded-md bg-surface-2 px-2 py-1">
              {t("RuntimeHubModels.projector", { kind: match.model.projector.kind, sizeBytes: formatBytes(match.model.projector.sizeBytes) })}
            </span>
          )}
        </div>
      )}
      <div className="mt-3 grid gap-2 rounded-md border border-border bg-surface-2 p-3 text-xs text-muted sm:grid-cols-2">
        <span>{t("RuntimeHubModels.ramRequiredSchedulable", { requiredRamBytes: formatBytes(match.fit.requiredRamBytes), availableRamBytes: formatBytes(match.fit.availableRamBytes) })}</span>
        <span>{t("RuntimeHubModels.vramRequiredAvailable", { requiredVramBytes: formatBytes(match.fit.requiredVramBytes), availableVramBytes: formatBytes(match.fit.availableVramBytes) })}</span>
      </div>
      <div className="mt-3"><CapabilityList capabilities={match.model.capabilities} template={match.model.template} /></div>

      {match.fit.reasons.length > 0 && (
        <ul className="mt-3 list-disc space-y-1 pl-5 text-xs leading-5 text-muted">
          {match.fit.reasons.map((reason) => <li key={reason}>{reason}</li>)}
        </ul>
      )}

      <div className="mt-4 rounded-md border border-border bg-surface-2 p-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <p className="text-xs font-medium text-foreground">{match.model.license.name}</p>
            <p className="mt-0.5 text-xs text-muted">
              {match.model.license.spdxId ?? t("RuntimeHubModels.noSpdxId")} · {t("RuntimeHubModels.declarationRevision", { revision: match.model.license.revision })}
            </p>
          </div>
          <a
            href={match.model.license.sourceUrl}
            target="_blank"
            rel="noreferrer"
            className="inline-flex min-h-11 items-center gap-1.5 rounded-md px-2 text-xs text-accent hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent"
          >
            {t("RuntimeHubModels.licenseSource")} <ExternalLink size={13} aria-hidden="true" />
          </a>
        </div>
        {!alreadyCurrent && (
          <label className="mt-2 flex min-h-11 cursor-pointer items-center gap-2 text-xs text-foreground">
            <input
              type="checkbox"
              checked={accepted}
              onChange={(event) => setAccepted(event.target.checked)}
              className="h-4 w-4 rounded border-border accent-[var(--color-accent)] focus-visible:ring-2 focus-visible:ring-accent"
            />
            {t("RuntimeHubModels.iAcceptExactLicenseDeclaration")}
          </label>
        )}
      </div>

      {currentProgress && (
        <div className="mt-4" aria-live="polite">
          <div className="flex justify-between gap-2 text-xs text-muted">
            <span>{labelize(currentProgress.phase)}</span>
            <span>{formatBytes(currentProgress.downloadedBytes)} / {formatBytes(currentProgress.totalBytes)}</span>
          </div>
          <div
            role="progressbar"
            aria-label={t("RuntimeHubModels.download2", { displayName: match.model.displayName })}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(percent)}
            className="mt-2 h-2 overflow-hidden rounded-full bg-surface-2"
          >
            <div
              className="h-full rounded-full bg-accent transition-[width] motion-reduce:transition-none"
              style={{ width: `${Math.max(2, percent)}%` }}
            />
          </div>
        </div>
      )}

      <ErrorNotice message={errors[operationKey]} />
      <div className="mt-4 flex flex-wrap justify-end gap-2">
        {currentProgress ? (
          <Button
            type="button"
            variant="danger"
            className="min-h-11"
            onClick={() => void cancelOperation(operationKey).catch(() => {})}
            disabled={currentProgress.phase === "cancelling"}
          >
            <X size={15} aria-hidden="true" /> {t("RuntimeHubModels.cancel")}
          </Button>
        ) : alreadyCurrent ? (
          <Button type="button" className="min-h-11" disabled>
            <ShieldCheck size={15} aria-hidden="true" /> {t("RuntimeHubModels.installed")}
          </Button>
        ) : installed ? (
          <BusyButton
            type="button"
            variant="primary"
            busy={busy[operationKey]}
            disabled={!accepted || match.fit.rating === "incompatible"}
            onClick={() => void updateModel(assetId, match).catch(() => {})}
          >
            {sameVersion ? (
              <><Download size={15} aria-hidden="true" /> {t("RuntimeHubModels.download3")}</>
            ) : (
              <><RefreshCw size={15} aria-hidden="true" /> {t("RuntimeHubModels.update")}</>
            )}
          </BusyButton>
        ) : (
          <BusyButton
            type="button"
            variant="primary"
            busy={busy[operationKey]}
            disabled={!accepted || match.fit.rating === "incompatible"}
            onClick={() => void downloadModel(match).catch(() => {})}
          >
            <Download size={15} aria-hidden="true" /> {t("RuntimeHubModels.download3")}
          </BusyButton>
        )}
      </div>
    </article>
  );
}

const SCHEDULER_ACCELERATORS = new Set<AcceleratorKind>(["cpu", "metal", "cuda", "rocm", "vulkan", "direct_ml"]);

export function buildSchedulingInput(
  hardware: HardwareSnapshot,
  profile: HardwareProfile,
  runtimes: M3RuntimeCapability[],
  runtimeDetails: Record<string, RuntimeDetail>,
  installedModels: M3InstalledModel[],
  selectedAssetIds: string[],
): M3SchedulingInput {
  const eligibleRuntimes = runtimes.filter((runtime) => runtime.descriptor.kind !== "mlx");
  const residentRecords = eligibleRuntimes.flatMap((runtime) => {
    const detail = runtimeDetails[runtime.descriptor.runtimeId];
    if (!detail?.status || detail.status.runtimeType !== "adapter") return [];
    return detail.status.running_models.map((resident) => ({ runtime, resident }));
  });
  const processSlots = eligibleRuntimes.flatMap((runtime) => {
    const runtimeResidents = residentRecords.filter((record) => record.runtime.descriptor.runtimeId === runtime.descriptor.runtimeId);
    const slotCount = runtime.descriptor.kind === "llama_cpp"
      ? 1
      : Math.max(1, profile.recommended_process_slots, runtimeResidents.length);
    return Array.from({ length: slotCount }, (_, index) => {
      const resident = runtimeResidents[index]?.resident;
      return {
        slot_id: runtime.descriptor.kind === "llama_cpp" ? runtime.descriptor.runtimeId : `${runtime.descriptor.runtimeId}-${index + 1}`,
        runtime: runtime.descriptor.kind as SchedulerRuntimeKind,
        port: null,
        state: resident
          ? { state: "occupied" as const, model_id: resident.model_id, ownership: resident.ownership }
          : { state: "available" as const },
      };
    });
  });
  const residents = residentRecords.map(({ runtime, resident }) => ({
    runtime: runtime.descriptor.kind as SchedulerRuntimeKind,
    model_id: resident.model_id,
    memory: { ram_bytes: resident.memory_bytes, vram_bytes: resident.vram_bytes },
    ownership: resident.ownership,
    slot_id: runtime.descriptor.kind === "llama_cpp" ? runtime.descriptor.runtimeId : null,
    port: null,
  }));
  const selected = new Set(selectedAssetIds);
  const targets = installedModels
    .filter((model) => selected.has(model.assetId) && model.runtime !== "mlx")
    .map((model) => ({
      target_id: model.assetId,
      runtime: model.runtime as SchedulerRuntimeKind,
      model_id: model.modelId,
      memory: { ram_bytes: model.estimatedRamBytes, vram_bytes: model.estimatedVramBytes },
      accelerator: model.requiredAccelerator && SCHEDULER_ACCELERATORS.has(model.requiredAccelerator as AcceleratorKind)
        ? model.requiredAccelerator as AcceleratorKind
        : null,
      preferred_slot_id: null,
    }));
  const availableVram = Math.max(
    0,
    ...hardware.platform.accelerators
      .filter((accelerator) => accelerator.available)
      .map((accelerator) => accelerator.available_memory_bytes ?? 0),
  );
  return {
    platform: hardware.platform,
    memory: {
      available_ram_bytes: hardware.available_ram_bytes,
      reserve_ram_bytes: Math.min(profile.recommended_ram_reserve_bytes, hardware.available_ram_bytes),
      available_vram_bytes: availableVram,
      reserve_vram_bytes: 0,
    },
    process_slots: processSlots,
    residents,
    ports: [],
    targets,
  };
}

const PROJECTOR_VERIFICATION_TONE: Record<M3InstalledVersion["projectorVerification"], "neutral" | "success" | "warning" | "danger"> = {
  not_required: "neutral",
  missing_reference: "danger",
  unverified: "warning",
  verified: "success",
};

const PROJECTOR_VERIFICATION_LABEL_KEYS: Record<M3InstalledVersion["projectorVerification"], string> = {
  not_required: "RuntimeHubModels.noProjectorRequired",
  missing_reference: "RuntimeHubModels.missingProjector",
  unverified: "RuntimeHubModels.projectorUnverified",
  verified: "RuntimeHubModels.projectorVerified",
};

/** Inline provenance/placement/capability evidence for one installed
 * version's multimodal projector (ROADMAP Phase 8 item 12), plus a form to
 * promote it from "declared" to genuinely `verified` by pointing at a local
 * file that should match the manifest's declared digest/size. There is
 * deliberately no download button here: `M3ProjectorRef` carries no fetch
 * URL yet, so a user (or a future PR) supplies the bytes. */
function ProjectorEvidence({ assetId, version }: { assetId: string; version: M3InstalledVersion }) {
  const { t } = useT();
  const verifyProjector = useRuntimeHubStore((state) => state.verifyProjector);
  const busy = useRuntimeHubStore((state) => state.busy[`verify-projector:${assetId}`]);
  const error = useRuntimeHubStore((state) => state.errors[`verify-projector:${assetId}`]);
  const [candidatePath, setCandidatePath] = useState("");
  // Nothing to show for the common case: not vision-capable and no
  // projector reference at all. A projector present despite not being
  // "required" (an inconsistent manifest) still gets its evidence shown.
  if (version.projectorVerification === "not_required" && !version.projector) return null;

  return (
    <div className="mt-2 rounded-md border border-border bg-surface p-2">
      <div className="flex flex-wrap items-center gap-2">
        {version.projectorVerification !== "not_required" && (
          <StatusPill tone={PROJECTOR_VERIFICATION_TONE[version.projectorVerification]}>
            {t(PROJECTOR_VERIFICATION_LABEL_KEYS[version.projectorVerification])}
          </StatusPill>
        )}
        {version.visionReady && <StatusPill tone="success">{t("RuntimeHubModels.visionReady")}</StatusPill>}
        {version.projector && (
          <span className="font-mono text-[11px] text-muted">
            {wordFor(version.projector.kind)} · {t("RuntimeHubModels.sha256", { sha256: version.projector.sha256.slice(0, 12) })} ·{t("RuntimeHubModels.estimatedMemory", { estimatedProjectorMemoryBytes: formatBytes(version.estimatedProjectorMemoryBytes ?? version.projector.sizeBytes) })}
          </span>
        )}
      </div>
      {version.projectorVerification === "missing_reference" && (
        <p className="mt-1.5 text-[11px] leading-5 text-danger">
          {t("RuntimeHubModels.versionDeclaresVisionCapabilityBut")}
        </p>
      )}
      {version.projector && version.projectorVerification === "unverified" && (
        <form
          className="mt-2 flex flex-wrap items-center gap-2"
          onSubmit={(event: FormEvent) => {
            event.preventDefault();
            if (!candidatePath.trim()) return;
            void verifyProjector(assetId, version.versionKey, candidatePath.trim()).catch(() => {});
          }}
        >
          <input
            value={candidatePath}
            onChange={(changeEvent) => setCandidatePath(changeEvent.target.value)}
            placeholder="/path/to/projector-file"
            aria-label={t("RuntimeHubModels.localProjectorFilePathVerify", { revision: version.revision })}
            className={`${CONTROL_CLASS} min-w-[16rem] flex-1 font-mono text-xs`}
          />
          <BusyButton type="submit" busy={busy} disabled={!candidatePath.trim()}>
            <ShieldCheck size={14} aria-hidden="true" /> {t("RuntimeHubModels.verifyProjector")}
          </BusyButton>
        </form>
      )}
      <ErrorNotice message={error} />
    </div>
  );
}

function InstalledCard({ model }: { model: M3InstalledModel }) {
  const { t } = useT();
  const setCatalogQuery = useRuntimeHubStore((state) => state.setCatalogQuery);
  const searchCatalog = useRuntimeHubStore((state) => state.searchCatalog);
  const activateVersion = useRuntimeHubStore((state) => state.activateModelVersion);
  const pruneVersions = useRuntimeHubStore((state) => state.pruneModelVersions);
  const deleteModel = useRuntimeHubStore((state) => state.deleteModel);
  const busyState = useRuntimeHubStore((state) => state.busy);
  const errors = useRuntimeHubStore((state) => state.errors);
  const [confirming, setConfirming] = useState(false);
  const [confirmation, setConfirmation] = useState("");
  const [confirmingPrune, setConfirmingPrune] = useState(false);
  const [pruneConfirmation, setPruneConfirmation] = useState("");
  const expected = `DELETE ${model.assetId}`;
  const expectedPrune = `PRUNE ${model.assetId}`;
  const active = model.versions.find((version) => version.active);
  const fileState = activeFileState(model);

  function findUpdates() {
    setCatalogQuery(model.modelId);
    void searchCatalog(model.modelId).catch(() => {});
  }

  return (
    <article className="rounded-lg border border-border bg-background p-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h4 className="break-words text-sm font-semibold text-foreground">{model.displayName}</h4>
          <p className="mt-1 break-all font-mono text-xs text-muted">{model.assetId}</p>
        </div>
        {fileState === "ready" ? (
          <StatusPill tone="success">{t("RuntimeHubModels.verified")}</StatusPill>
        ) : (
          <FileStatePill state={fileState} />
        )}
      </div>
      {fileState !== "ready" && (
        <p className="mt-3 text-xs leading-5 text-danger">
          {t(fileState === "missing" ? "RuntimeHubModels.fileMissing" : "RuntimeHubModels.fileDamaged", {
            findUpdates: t("RuntimeHubModels.findUpdates"),
          })}
        </p>
      )}
      <div className="mt-3 grid gap-2 text-xs text-muted sm:grid-cols-2">
        <span>{t(model.versions.length === 1 ? "RuntimeHubModels.installedVersion" : "RuntimeHubModels.installedVersions", { count: model.versions.length })}</span>
        <span>{t("RuntimeHubModels.active", { sizeBytes: formatBytes(active?.sizeBytes) })}</span>
        <span>{t("RuntimeHubModels.revision", { revision: active?.revision ?? t("RuntimeHubModels.unknown") })}</span>
        <span>{active?.license.name ?? t("RuntimeHubModels.licenseUnavailable")}</span>
      </div>
      <div className="mt-3">
        <CapabilityList capabilities={model.capabilities} template={active?.template ?? null} />
      </div>
      <div className="mt-4 flex flex-col gap-2" aria-label={t("RuntimeHubModels.installedVersions2", { displayName: model.displayName })}>
        {model.versions
          .slice()
          .sort((left, right) => right.installedAtMs - left.installedAtMs)
          .map((version) => (
            <div key={version.versionKey} className="rounded-md border border-border bg-surface-2 p-3">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <p className="text-xs font-medium text-foreground">{t("RuntimeHubModels.revision", { revision: version.revision })}</p>
                    {version.active && <StatusPill tone="success">{t("RuntimeHubModels.active2")}</StatusPill>}
                    {version.fileState !== "ready" && <FileStatePill state={version.fileState} />}
                  </div>
                  <p className="mt-1 break-all font-mono text-[11px] text-muted">
                    {version.versionKey.slice(0, 16)}… · {formatBytes(version.sizeBytes)} · {formatDate(version.installedAtMs)}
                  </p>
                  <p className="mt-1 break-all text-[11px] text-muted">
                    {[
                      t("RuntimeHubModels.source", { sourceId: version.sourceId }),
                      version.template ? t("RuntimeHubModels.template", { template: version.template }) : null,
                      version.catalogRetrievedAtMs ? t("RuntimeHubModels.catalogRetrieved", { catalogRetrievedAtMs: formatDate(version.catalogRetrievedAtMs) }) : null,
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </p>
                </div>
                {!version.active && version.fileState === "ready" && (
                  <BusyButton
                    type="button"
                    busy={busyState[`activate-version:${model.assetId}`]}
                    onClick={() => void activateVersion(model.assetId, version.versionKey).catch(() => {})}
                  >
                    <ArchiveRestore size={15} aria-hidden="true" /> {t("RuntimeHubModels.rollBackVersion")}
                  </BusyButton>
                )}
              </div>
              <ProjectorEvidence assetId={model.assetId} version={version} />
            </div>
          ))}
      </div>
      <ErrorNotice message={errors[`activate-version:${model.assetId}`]} />
      <ErrorNotice message={errors[`prune:${model.assetId}`]} />
      <ErrorNotice message={errors[`delete:${model.assetId}`]} />

      {confirmingPrune && (
        <div className="mt-4 rounded-md border border-warning/30 bg-warning-soft p-3">
          <p className="text-xs leading-5 text-warning">
            <Phrase text={t(model.versions.length === 2 ? "RuntimeHubModels.keepsActiveVersionPermanentlyRemoves" : "RuntimeHubModels.keepsActiveVersionPermanentlyRemoves2", { value: Math.max(0, model.versions.length - 1) })} parts={{ words: <code className="font-mono font-semibold">{expectedPrune}</code> }} />
          </p>
          <input
            value={pruneConfirmation}
            onChange={(event) => setPruneConfirmation(event.target.value)}
            aria-label={t("RuntimeHubModels.confirmationPruneVersions", { displayName: model.displayName })}
            className={`${CONTROL_CLASS} mt-3 font-mono`}
            autoComplete="off"
          />
          <div className="mt-3 flex flex-wrap justify-end gap-2">
            <Button type="button" className="min-h-11" onClick={() => { setConfirmingPrune(false); setPruneConfirmation(""); }}>
              {t("RuntimeHubModels.keepVersions")}
            </Button>
            <BusyButton
              type="button"
              variant="danger"
              busy={busyState[`prune:${model.assetId}`]}
              disabled={pruneConfirmation !== expectedPrune}
              onClick={() => void pruneVersions(model.assetId).then(() => { setConfirmingPrune(false); setPruneConfirmation(""); }).catch(() => {})}
            >
              <Eraser size={15} aria-hidden="true" /> {t("RuntimeHubModels.removeInactiveVersions")}
            </BusyButton>
          </div>
        </div>
      )}

      {confirming ? (
        <div className="mt-4 rounded-md border border-danger/30 bg-danger-soft p-3">
          <p className="text-xs leading-5 text-danger">
            <Phrase text={t("RuntimeHubModels.removesEveryLocallyStoredVersion")} parts={{ words: <code className="font-mono font-semibold">{expected}</code> }} />
          </p>
          <input
            value={confirmation}
            onChange={(event) => setConfirmation(event.target.value)}
            aria-label={t("RuntimeHubModels.confirmationDelete", { displayName: model.displayName })}
            className={`${CONTROL_CLASS} mt-3 font-mono`}
            autoComplete="off"
          />
          <div className="mt-3 flex flex-wrap justify-end gap-2">
            <Button type="button" className="min-h-11" onClick={() => { setConfirming(false); setConfirmation(""); }}>
              {t("RuntimeHubModels.keepModel")}
            </Button>
            <BusyButton
              type="button"
              variant="danger"
              busy={busyState[`delete:${model.assetId}`]}
              disabled={confirmation !== expected}
              onClick={() => void deleteModel(model.assetId).then(() => setConfirming(false)).catch(() => {})}
            >
              <Trash2 size={15} aria-hidden="true" /> {t("RuntimeHubModels.deletePermanently")}
            </BusyButton>
          </div>
        </div>
      ) : (
        <div className="mt-4 flex flex-wrap justify-end gap-2">
          <Button type="button" className="min-h-11" onClick={findUpdates}>
            <RefreshCw size={15} aria-hidden="true" /> {t("RuntimeHubModels.findUpdates")}
          </Button>
          {model.versions.length > 1 && (
            <Button type="button" className="min-h-11" onClick={() => setConfirmingPrune(true)}>
              <Eraser size={15} aria-hidden="true" /> {t("RuntimeHubModels.cleanOldVersions")}
            </Button>
          )}
          <Button type="button" variant="danger" className="min-h-11" onClick={() => setConfirming(true)}>
            <Trash2 size={15} aria-hidden="true" /> {t("RuntimeHubModels.delete")}
          </Button>
        </div>
      )}
    </article>
  );
}

function CapacityPlanner() {
  const { t } = useT();
  const hardware = useRuntimeHubStore((state) => state.hardware);
  const profile = useRuntimeHubStore((state) => state.profile);
  const runtimes = useRuntimeHubStore((state) => state.runtimes);
  const installedModels = useRuntimeHubStore((state) => state.installedModels);
  const plan = useRuntimeHubStore((state) => state.schedulingPlan);
  const planSchedule = useRuntimeHubStore((state) => state.planSchedule);
  const refreshRuntime = useRuntimeHubStore((state) => state.refreshRuntime);
  const busy = useRuntimeHubStore((state) => state.busy["schedule-plan"]);
  const error = useRuntimeHubStore((state) => state.errors["schedule-plan"]);
  const [selected, setSelected] = useState<string[]>([]);
  const schedulable = installedModels.filter((model) => model.runtime !== "mlx");

  async function preview() {
    if (!hardware || !profile || !selected.length) return;
    await Promise.all(runtimes.map((runtime) => refreshRuntime(runtime.descriptor.runtimeId).catch(() => {})));
    const current = useRuntimeHubStore.getState();
    const input = buildSchedulingInput(
      hardware,
      profile,
      current.runtimes,
      current.runtimeDetails,
      current.installedModels,
      selected,
    );
    await planSchedule(input);
  }

  return (
    <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="capacity-planner-heading">
      <SectionHeading
        title={t("RuntimeHubModels.localCapacityPlanner")}
        description={t("RuntimeHubModels.previewMemoryAwareExecutionWaves")}
      />
      <div id="capacity-planner-heading" className="mt-3 grid gap-2 sm:grid-cols-2">
        {schedulable.map((model) => (
          <label key={model.assetId} className="flex min-h-11 cursor-pointer items-center gap-3 rounded-md border border-border bg-surface-2 px-3 py-2">
            <input
              type="checkbox"
              checked={selected.includes(model.assetId)}
              onChange={(event) => setSelected((current) => event.target.checked ? [...current, model.assetId] : current.filter((id) => id !== model.assetId))}
              className="h-4 w-4 accent-[var(--color-accent)]"
            />
            <span className="min-w-0">
              <span className="block truncate text-sm font-medium text-foreground">{model.displayName}</span>
              <span className="block text-xs text-muted">{labelize(model.runtime)} · {t("RuntimeHubModels.ram", { estimatedRamBytes: formatBytes(model.estimatedRamBytes) })} · {t("RuntimeHubModels.vram", { estimatedVramBytes: formatBytes(model.estimatedVramBytes) })}</span>
            </span>
          </label>
        ))}
      </div>
      {!schedulable.length && <p className="mt-3 text-sm text-muted">{t("RuntimeHubModels.installOllamaLlamaCppModel")}</p>}
      <ErrorNotice message={error} />
      <div className="mt-3 flex justify-end">
        <BusyButton type="button" variant="primary" busy={busy} disabled={!hardware || !profile || !selected.length} onClick={() => void preview().catch(() => {})}>
          <GitCompareArrows size={15} aria-hidden="true" /> {t("RuntimeHubModels.previewExecutionWaves")}
        </BusyButton>
      </div>
      {plan && (
        <div className="mt-4 flex flex-col gap-2" aria-live="polite">
          {plan.waves.map((wave) => (
            <div key={wave.wave_index} className="rounded-md border border-border bg-surface-2 p-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <p className="text-xs font-semibold text-foreground">{t("RuntimeHubModels.wave", { waveIndex: wave.wave_index + 1 })}</p>
                <span className="text-xs text-muted">{t("RuntimeHubModels.ram2", { ramBytes: formatBytes(wave.ram_bytes) })} · {t("RuntimeHubModels.vram2", { vramBytes: formatBytes(wave.vram_bytes) })}</span>
              </div>
              <div className="mt-2 flex flex-wrap gap-1.5">
                {wave.targets.map((target) => (
                  <StatusPill key={target.target_id} tone={target.queued ? "warning" : "success"}>
                    {target.model_id} · {labelize(target.residency)}{target.queued ? t("RuntimeHubModels.queued") : ""}
                  </StatusPill>
                ))}
              </div>
            </div>
          ))}
          {!plan.waves.length && <p className="text-sm text-muted">{t("RuntimeHubModels.noTargetsWereSelectedSchedule")}</p>}
        </div>
      )}
    </section>
  );
}

function InterruptedStorageCleanup() {
  const { t } = useT();
  const cleanup = useRuntimeHubStore((state) => state.cleanupOrphans);
  const report = useRuntimeHubStore((state) => state.cleanupReport);
  const busy = useRuntimeHubStore((state) => state.busy["cleanup-orphans"]);
  const error = useRuntimeHubStore((state) => state.errors["cleanup-orphans"]);
  const [confirmation, setConfirmation] = useState("");
  return (
    <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="runtime-cleanup-heading">
      <SectionHeading
        title={t("RuntimeHubModels.interruptedStorageCleanup")}
        description={t("RuntimeHubModels.removeOnlyAppOwnedPartial")}
      />
      <Field label={t("RuntimeHubModels.confirmation")} hint={t("RuntimeHubModels.typeCleanOrphansAuthorizeBounded")}>
        <input id="runtime-cleanup-heading" value={confirmation} onChange={(event) => setConfirmation(event.target.value)} className={`${CONTROL_CLASS} mt-3 font-mono`} />
      </Field>
      <ErrorNotice message={error} />
      {report && (
        <p role="status" className="mt-3 text-xs text-muted">
          {t(report.removedPaths === 1 ? "RuntimeHubModels.lastCleanupRemovedOwnedPath" : "RuntimeHubModels.lastCleanupRemovedOwnedPaths", { removedPaths: report.removedPaths, reclaimedBytes: formatBytes(report.reclaimedBytes) })}
        </p>
      )}
      <div className="mt-3 flex justify-end">
        <BusyButton
          type="button"
          variant="danger"
          busy={busy}
          disabled={confirmation !== "CLEAN ORPHANS"}
          onClick={() => void cleanup().then(() => setConfirmation("")).catch(() => {})}
        >
          <Eraser size={15} aria-hidden="true" /> {t("RuntimeHubModels.cleanOwnedOrphans")}
        </BusyButton>
      </div>
    </section>
  );
}

const KNOWN_TEMPLATE_FAMILIES: Array<{ value: string; labelKey: string; family: TemplateFamily }> = [
  { value: "chatml", labelKey: "RuntimeHubModels.chatmlQwenAndSimilar", family: "chatml" },
  { value: "llama3", labelKey: "RuntimeHubModels.llama3", family: "llama3" },
  { value: "mistral", labelKey: "RuntimeHubModels.mistral", family: "mistral" },
  { value: "gemma", labelKey: "RuntimeHubModels.gemma", family: "gemma" },
  { value: "generic", labelKey: "RuntimeHubModels.genericUnrecognizedTemplate", family: "generic" },
];

const CAPABILITY_AREA_HINT_KEYS: Record<CapabilityArea, string> = {
  tool_calling: "RuntimeHubModels.gatesTheToolCallingCapability",
  system_prompt: "RuntimeHubModels.gatesTheChatCapability",
  stop_token: "RuntimeHubModels.gatesTheChatCapability",
  structured_output: "RuntimeHubModels.gatesTheStructuredOutputCapability",
  vision: "RuntimeHubModels.gatesTheVisionCapability",
  thinking: "RuntimeHubModels.informationalOnlyNoM3modelcapabilitiesFlag",
};

/**
 * Chat Template and Renderer Compatibility Lab (ROADMAP Phase 8 item 8):
 * lets a user pick one of the five coarse template families
 * `chat_template_lab.rs` understands and see exactly which fixtures pass or
 * fail against Little Monkey's real renderer/parser code for that family —
 * the same report `CapabilityList` above uses to gate what's shown as
 * chat/tool/vision-ready on each model card.
 */
function ChatTemplateLabSection() {
  const { t } = useT();
  const [selected, setSelected] = useState("chatml");
  const template = selected === "generic" ? null : selected;
  const cacheKey = template ?? "";
  const fetchReport = useRuntimeHubStore((state) => state.fetchChatTemplateLabReport);
  const report = useRuntimeHubStore((state) => state.chatTemplateLabReports[cacheKey]);
  const busy = useRuntimeHubStore((state) => state.busy[`chat-template-lab:${cacheKey}`]);
  const error = useRuntimeHubStore((state) => state.errors[`chat-template-lab:${cacheKey}`]);

  useEffect(() => {
    void fetchReport(template).catch(() => {});
    // Only re-runs when the selected family actually changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cacheKey]);

  return (
    <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="chat-template-lab-heading">
      <SectionHeading
        title={t("RuntimeHubModels.chatTemplateCompatibilityLab")}
        description={t("RuntimeHubModels.runsToolCallSystemPrompt")}
      />
      <label className="mt-3 flex min-h-11 w-fit items-center gap-2 text-sm text-foreground">
        <span className="text-xs font-medium text-muted">{t("RuntimeHubModels.templateFamily")}</span>
        <select
          id="chat-template-lab-heading"
          value={selected}
          onChange={(event) => setSelected(event.target.value)}
          className={`${CONTROL_CLASS} w-auto`}
        >
          {KNOWN_TEMPLATE_FAMILIES.map((family) => (
            <option key={family.value} value={family.value}>{t(family.labelKey)}</option>
          ))}
        </select>
      </label>
      <ErrorNotice message={error} />
      {busy && !report && <p className="mt-3 text-xs text-muted">{t("RuntimeHubModels.runningFixtures")}</p>}
      {report && (
        <ul className="mt-3 flex flex-col gap-2" aria-live="polite">
          {report.results.map((result) => (
            <li
              key={result.area}
              className={`rounded-md border p-3 text-xs leading-5 ${
                result.passed ? "border-success/30 bg-success-soft" : "border-warning/30 bg-warning-soft"
              }`}
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="font-medium text-foreground">{labelize(result.area)}</span>
                <StatusPill tone={result.passed ? "success" : "warning"}>{result.passed ? t("RuntimeHubModels.pass") : t("RuntimeHubModels.notVerified")}</StatusPill>
              </div>
              <p className="mt-1 text-muted">{result.detail}</p>
              <p className="mt-1 text-[11px] italic text-faint">{t(CAPABILITY_AREA_HINT_KEYS[result.area])}</p>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

export function RuntimeHubModels() {
  const { t } = useT();
  const query = useRuntimeHubStore((state) => state.catalogQuery);
  const setQuery = useRuntimeHubStore((state) => state.setCatalogQuery);
  const results = useRuntimeHubStore((state) => state.catalogResults);
  const installedModels = useRuntimeHubStore((state) => state.installedModels);
  const searchCatalog = useRuntimeHubStore((state) => state.searchCatalog);
  const searching = useRuntimeHubStore((state) => state.busy.catalog);
  const error = useRuntimeHubStore((state) => state.errors.catalog);
  const compatibilityReport = useRuntimeHubStore((state) => state.compatibilityReport);

  function submit(event: FormEvent) {
    event.preventDefault();
    void searchCatalog().catch(() => {});
  }

  return (
    <div role="tabpanel" id="runtime-hub-panel-models" aria-labelledby="runtime-hub-tab-models" className="flex flex-col gap-6">
      <section className="flex flex-col gap-3" aria-labelledby="installed-models-heading">
        <SectionHeading
          title={t("RuntimeHubModels.installedModels")}
          description={t("RuntimeHubModels.verifiedArtifactsVersionedIntegrityCheck")}
        />
        <div id="installed-models-heading" className="grid gap-3 lg:grid-cols-2">
          {installedModels.length ? installedModels.map((model) => <InstalledCard key={model.assetId} model={model} />) : (
            <div className="rounded-lg border border-dashed border-border p-6 text-center text-sm text-muted lg:col-span-2">
              {t("RuntimeHubModels.noRuntimeHubModelsInstalled")}
            </div>
          )}
        </div>
      </section>

      <RuntimeHubStudioModels />

      <CapacityPlanner />
      <ChatTemplateLabSection />
      <InterruptedStorageCleanup />

      <section className="flex flex-col gap-3" aria-labelledby="model-catalog-heading">
        <SectionHeading
          title={t("RuntimeHubModels.modelCatalog")}
          description={t("RuntimeHubModels.resultsIncludeExactRevisionLicense")}
        />
        <CompatibilityWarningBanner report={compatibilityReport} />
        <form onSubmit={submit} className="flex flex-col gap-2 sm:flex-row">
          <label className="relative min-w-0 flex-1">
            <span className="sr-only">{t("RuntimeHubModels.searchModelCatalog")}</span>
            <Search size={16} className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-faint" aria-hidden="true" />
            <input
              id="model-catalog-heading"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={t("RuntimeHubModels.searchModelFamilyQuantization")}
              className={`${CONTROL_CLASS} pl-9`}
            />
          </label>
          <BusyButton type="submit" variant="primary" busy={searching}>
            <Search size={15} aria-hidden="true" /> {t("RuntimeHubModels.search")}
          </BusyButton>
        </form>
        <ErrorNotice message={error} />

        {results.length > 0 ? (
          <div className="grid gap-3 lg:grid-cols-2" aria-live="polite">
            {results.map((match) => <CatalogCard key={`${match.model.sourceId}:${assetIdFor(match)}:${match.model.revision}`} match={match} />)}
          </div>
        ) : (
          <div className="rounded-lg border border-dashed border-border p-6 text-center text-sm text-muted">
            {searching ? t("RuntimeHubModels.searchingConfiguredCatalogSources") : t("RuntimeHubModels.searchConfiguredSourcesCompareVariants")}
          </div>
        )}
      </section>
    </div>
  );
}
