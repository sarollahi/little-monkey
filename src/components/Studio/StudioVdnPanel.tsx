import { useCallback, useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import { Play, Square, FolderOpen, RefreshCw } from "lucide-react";
import { Button } from "../ui";
import { studioClient, type GenerationEntry, type VdnBackend, type DurableVdnJob } from "../../lib/studioClient";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { wordFor } from "../../lib/i18n/words";

type PhaseEvent = { jobId: string; phase: string; detail: string };
type Region = "eu" | "uk" | "us" | "kr" | "other" | null;

/** Executes OpenVDN's actual hybrid-attention model through an app-owned
 * standalone Python worker. No FreeVideo process or ComfyUI server.
 * The Rust backend, never UI state, controls local model licensing. */
export function StudioVdnPanel({
  onCompleted,
  onOpenModels,
}: {
  onCompleted: () => void | Promise<void>;
  onOpenModels?: () => void;
}) {
  const { t } = useT();
  const [python, setPython] = useState("");
  const [backend, setBackend] = useState<VdnBackend>("diffusers");
  const [repoRoot, setRepoRoot] = useState("");
  const [checkpointRoot, setCheckpointRoot] = useState("");
  const [gpuClass, setGpuClass] = useState<"h200" | "b200">("h200");
  const [serverPort, setServerPort] = useState(30010);
  const [prompt, setPrompt] = useState("");
  const [first, setFirst] = useState<string | null>(null);
  const [last, setLast] = useState<string | null>(null);
  const [sourceGalleryId, setSourceGalleryId] = useState<string | null>(null);
  const [sourceVdnJobId, setSourceVdnJobId] = useState<string | null>(null);
  const [continuationMode, setContinuationMode] = useState<"last_frame" | "video_reference" | "latent_context">("last_frame");
  const [queueNativeTwoPass, setQueueNativeTwoPass] = useState(true);
  const [availableClips, setAvailableClips] = useState<GenerationEntry[]>([]);
  const [durableJobs, setDurableJobs] = useState<DurableVdnJob[]>([]);
  const [references, setReferences] = useState<string[]>([]);
  const [referenceVideo, setReferenceVideo] = useState<string | null>(null);
  const [referenceAudio, setReferenceAudio] = useState<string | null>(null);
  const [loraPaths, setLoraPaths] = useState<string[]>([]);
  const [steps, setSteps] = useState(8);
  const [frames, setFrames] = useState(141);
  const [segments, setSegments] = useState(1);
  const [seed, setSeed] = useState("0");
  const [fp8, setFp8] = useState(false);
  const [offload, setOffload] = useState(true);
  const [memoryMode, setMemoryMode] = useState<"auto" | "resident" | "stream_cpu" | "stream_disk">("auto");
  // Pinned learned H3 resizer uses the published 8+3 sampling schedule.
  const [lowmem, setLowmem] = useState<"auto" | "off" | "force">("auto");
  const [queryChunk, setQueryChunk] = useState(0);
  const [headChunk, setHeadChunk] = useState(0);
  const [ffChunk, setFfChunk] = useState(256);
  const refineSteps = 3;
  const [trustRemoteCode, setTrustRemoteCode] = useState(false);
  const [licenseReason, setLicenseReason] = useState<string | null | undefined>(undefined);
  const [region, setRegion] = useState<Region>(null);
  const [running, setRunning] = useState(false);
  const [phase, setPhase] = useState("");
  const [probeInfo, setProbeInfo] = useState<string | null>(null);
  const [probing, setProbing] = useState(false);
  const [gpuFp8, setGpuFp8] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [created, setCreated] = useState<GenerationEntry | null>(null);

  const job = useRef<string | null>(null);

  const refreshLicense = useCallback(async () => {
    try {
      const [reason, usageRegion] = await Promise.all([
        studioClient.vdnLicenseStatus(),
        studioClient.licenseRegion(),
      ]);
      setLicenseReason(reason);
      setRegion(usageRegion);
    } catch (cause) {
      setLicenseReason(String(cause));
    }
  }, []);

  useEffect(() => {
    void refreshLicense();
    void studioClient.vdnJobs().then(setDurableJobs).catch(() => {});
    void studioClient.gallery().then(items => setAvailableClips(items.filter(item => item.mediaType === "video/mp4" || item.mediaType === "video/webm"))).catch(() => {});
    let active = true;
    let unlisten: (() => void) | undefined;
    void listen<PhaseEvent>("studio://vdn-progress", (event) => {
      if (active && job.current === event.payload.jobId) {
        setPhase(event.payload.detail
          ? `${event.payload.phase} · ${event.payload.detail}`
          : event.payload.phase);
      }
    }).then((clean) => {
      if (active) unlisten = clean;
      else clean();
    }).catch(() => {});
    return () => { active = false; unlisten?.(); };
  }, [refreshLicense]);

  async function chooseFile(set: (value: string) => void, directory = false) {
    const value = await open({ multiple: false, directory });
    if (typeof value === "string") set(value);
  }

  async function probeRuntime() {
    if (!python || probing || running) return;
    setError(null);
    setProbInfoPlaceholder();
    setProbing(true);
    try {
      const report = await studioClient.vdnProbe(
        python, backend, repoRoot || null, checkpointRoot || null,
        gpuClass, serverPort,
      );
      if (backend === "free_video_adaptive") {
        setProbeInfo(t("StudioVdnPanel.installedFreevideoAdaptiveRuntimeDetecte"));
        setGpuFp8(false);
      } else if (backend === "sglang") {
        setProbeInfo(t("StudioVdnPanel.servingThrough12700", { model: report.model, port: report.port ?? serverPort }));
        setGpuFp8(false);
        setFp8(false);
      } else {
        const parts = [t("StudioVdnPanel.probed", {
          device: report.device ?? "",
          capability: report.computeCapability ?? "",
          memory: ((report.vramBytes ?? 0) / (1024 ** 3)).toFixed(1),
          gpus: report.visibleGpuCount ?? 1,
          torch: report.torch ?? "",
        })];
        if (backend === "diffusers") {
          parts.push(report.resourcesReady
            ? t("StudioVdnPanel.nativePlans", { plans: (report.nativeMemoryPlans ?? []).join(" → ") })
            : t("StudioVdnPanel.insufficientResources", { warning: report.resourceWarning ?? t("StudioVdnPanel.noSafeTier") }));
        }
        setProbeInfo(parts.join(" · "));
        setGpuFp8(report.fp8Supported === true);
        if (!report.fp8Supported) setFp8(false);
      }
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
      setProbeInfo(null);
    } finally {
      setProbing(false);
    }
  }

  function setProbInfoPlaceholder() {
    setProbeInfo(null);
  }

  async function acceptCommunityTerms() {
    try {
      await studioClient.vdnAcceptTerms();
      await refreshLicense();
    } catch (cause) {
      setError(String(cause));
    }
  }

  function buildRequest(jobId: string, twoPass = false): Parameters<typeof studioClient.vdnSubmit>[0] {
    return {
      jobId, pythonExecutable: python, prompt: prompt.trim(),
      firstImagePath: first, lastImagePath: last,
      sourceGalleryEntryId: sourceVdnJobId ? null : sourceGalleryId,
      sourceVdnJobId, continuationMode,
      referenceImagePaths: references,
      referenceVideoPath: referenceVideo,
      referenceAudioPath: referenceAudio,
      loraPaths, steps, frames, segments: backend === "diffusers" ? segments : 1,
      seed: Number(seed) || 0,
      fp8, offloadDit: offload, memoryMode, lowmem, queryChunk, headChunk, ffChunk, backend,
      nativeTwoPass: twoPass, refineSteps, refineFromJobId: null,
      repoRoot: repoRoot || null, checkpointRoot: checkpointRoot || null,
      gpuClass: backend === "optimized_ulysses" ? gpuClass : null,
      serverPort: backend === "sglang" ? serverPort : null,
      acknowledgeThirdPartyCode: trustRemoteCode,
    };
  }

  async function queueAfter(parent: DurableVdnJob) {
    if (!python || !probeInfo || !prompt.trim() || licenseReason !== null ||
        backend !== "diffusers" || !trustRemoteCode || (queueNativeTwoPass && steps !== 8)) return;
    setError(null);
    try {
      const jobId = crypto.randomUUID();
      const request = buildRequest(jobId);
      const record = await studioClient.vdnSubmit({
        ...request,
        firstImagePath: null, lastImagePath: null,
        sourceGalleryEntryId: null, sourceVdnJobId: parent.id,
        continuationMode: "latent_context",
        referenceVideoPath: null,
        referenceAudioPath: null,
        nativeTwoPass: queueNativeTwoPass,
        refineFromJobId: null,
      });
      setDurableJobs((items) => [...items, record]);
      setPhase(t("StudioVdnPanel.nativeMotionContinuationQueuedAfter", { id: parent.id.slice(0, 8) }));
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }

  async function queuedRun(request: Parameters<typeof studioClient.vdnSubmit>[0]): Promise<GenerationEntry> {
    const record = await studioClient.vdnSubmit(request);
    setDurableJobs((records) => [...records, record]);
    for (;;) {
      await new Promise<void>((resolve) => setTimeout(resolve, 1000));
      const records = await studioClient.vdnJobs();
      setDurableJobs(records);
      const current = records.find((item) => item.id === request.jobId);
      if (!current) throw new Error(t("StudioVdnPanel.persistedVdnJobDisappeared"));
      setPhase(current.status);
      if (current.status === "completed") {
        const gallery = await studioClient.gallery();
        const result = gallery.find((entry) => entry.entryId === current.resultEntryId);
        if (!result) throw new Error(t("StudioVdnPanel.vdnCompletedWithoutGalleryArtifact"));
        return result;
      }
      if (["cancelled", "failed", "interrupted"].includes(current.status)) {
        throw new Error(current.error || t("StudioVdnPanel.vdnJob", { status: current.status }));
      }
    }
  }

  async function run(twoPass = false) {
    if (!python || !probeInfo || !prompt.trim() || licenseReason !== null ||
        !trustRemoteCode || running || (segments > 1 && Boolean(last)) ||
        (twoPass && steps !== 8)) return;
    const id = crypto.randomUUID();
    job.current = id;
    setRunning(true);
    setPhase("queued");
    setError(null);
    setCreated(null);
    try {
      const request = buildRequest(id, twoPass);
      const entry = await queuedRun(request);
      setCreated(entry);
      setPhase("completed");
      await onCompleted();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
      setPhase("failed");
    } finally {
      setRunning(false);
      job.current = null;
      void refreshLicense();
    }
  }

  async function refineSaved(record: DurableVdnJob) {
    if (running || !record.request.nativeTwoPass || record.status !== "completed") return;
    setRunning(true);
    setError(null);
    const jobId = crypto.randomUUID();
    job.current = jobId;
    try {
      const result = await queuedRun({
        ...record.request,
        jobId,
        refineFromJobId: record.id,
        sourceVdnJobId: null,
        nativeTwoPass: true,
        refineSteps,
        memoryMode,
      });
      setCreated(result);
      setPhase("completed");
      await onCompleted();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setRunning(false);
      job.current = null;
    }
  }

  async function cancel() {
    const id = job.current;
    if (!id) return;
    try {
      await studioClient.vdnCancelJob(id);
      setPhase("cancelling");
    } catch (cause) {
      setError(String(cause));
    }
  }

  return (
    <details className="mb-3 shrink-0 rounded-lg border border-border bg-background/60 p-3 text-xs">
      <summary className="cursor-pointer font-semibold text-foreground">
        {t("StudioVdnPanel.videoDeltanetVdnH3Independent")}
      </summary>
      <div className="mt-3 grid gap-3">
        <p className="text-muted">
          {t("StudioVdnPanel.runGenuineOpenvdnDiffusersHybrid")}
        </p>

        <div className="rounded border border-border bg-background p-2">
          {licenseReason === undefined ? (
            <p className="text-muted">{t("StudioVdnPanel.checkingLocallyStoredModelRights")}</p>
          ) : licenseReason ? (
            <>
              <p role="alert" className="text-warning">{licenseReason}</p>
              <div className="mt-2 flex flex-wrap gap-2">
                {region === "other" && (
                  <Button size="sm" variant="secondary"
                    onClick={() => void acceptCommunityTerms()}>
                    {t("StudioVdnPanel.acceptUpstreamMinimaxH3Community")}
                  </Button>
                )}
                {onOpenModels && (
                  <Button size="sm" variant="secondary" onClick={onOpenModels}>
                    {t("StudioVdnPanel.manageJurisdictionEnterpriseLicense")}
                  </Button>
                )}
                <Button size="sm" variant="secondary" onClick={() => void refreshLicense()}>
                  <RefreshCw size={13} /> {t("StudioVdnPanel.recheck")}
                </Button>
              </div>
            </>
          ) : <p className="text-muted">{t("StudioVdnPanel.vdnModelLicenseEligibleDeclared")}</p>}
        </div>

        <label className="grid gap-1 text-muted">
          {t("StudioVdnPanel.nativeCudaMemoryPlacement")}
          <select className="rounded border border-border bg-background p-1 text-foreground"
            value={memoryMode} disabled={running}
            onChange={(event) => setMemoryMode(event.target.value as typeof memoryMode)}>
            <option value="auto">{t("StudioVdnPanel.adaptiveGpuStreamedCpuQuantization")}</option>
            <option value="resident">{t("StudioVdnPanel.gpuResidentOnly")}</option>
            <option value="stream_cpu">{t("StudioVdnPanel.streamBlocksCpu136Gib")}</option>
            <option value="stream_disk">{t("StudioVdnPanel.shardedH3QwenDiskLoading")}</option>
          </select>
        </label>
        {backend === "diffusers" && <div className="grid gap-2 text-muted">
          <label className="grid gap-1">
            {t("StudioVdnPanel.nativeChunkedAttentionFeedForward")}
            <select value={lowmem} disabled={running}
              className="rounded border border-border bg-background p-1 text-foreground"
              onChange={(event) => setLowmem(event.target.value as typeof lowmem)}>
              <option value="auto">{t("StudioVdnPanel.autoChunkStreamedOffloadedModel")}</option>
              <option value="force">{t("StudioVdnPanel.allNativeCudaPlans")}</option>
              <option value="off">{t("StudioVdnPanel.offReferenceDiffusersAttentionPath")}</option>
            </select>
          </label>
          <div className="grid grid-cols-3 gap-2">
            <label className="grid gap-1">{t("StudioVdnPanel.queryTokens")}
              <input type="number" min={0} max={8192} value={queryChunk}
                disabled={running || lowmem === "off"} className="rounded border border-border bg-background p-1 text-foreground"
                onChange={(event) => setQueryChunk(Math.max(0, Math.min(8192, Number(event.target.value) || 0)))} />
            </label>
            <label className="grid gap-1">{t("StudioVdnPanel.attentionHeads")}
              <input type="number" min={0} max={128} value={headChunk}
                disabled={running || lowmem === "off"} className="rounded border border-border bg-background p-1 text-foreground"
                onChange={(event) => setHeadChunk(Math.max(0, Math.min(128, Number(event.target.value) || 0)))} />
            </label>
            <label className="grid gap-1">{t("StudioVdnPanel.ffnTokens")}
              <input type="number" min={0} max={4096} value={ffChunk}
                disabled={running || lowmem === "off"} className="rounded border border-border bg-background p-1 text-foreground"
                onChange={(event) => setFfChunk(Math.max(0, Math.min(4096, Number(event.target.value) || 0)))} />
            </label>
          </div>
          <p>{t("StudioVdnPanel.zeroMeansAdaptiveAttentionEvery")}</p>
        </div>}
        <label className="grid gap-1 text-muted">
          {t("StudioVdnPanel.vdnExecutionBackend")}
          <select aria-label={t("StudioVdnPanel.vdnExecutionBackend")} disabled={running}
            className="rounded border border-border bg-background px-2 py-1 text-foreground"
            value={backend} onChange={(event) => {
              const next = event.target.value as VdnBackend;
              setBackend(next);
              setProbeInfo(null);
              if (next !== "diffusers") setSteps(8);
            }}>
            <option value="diffusers">{t("StudioVdnPanel.portableDiffusersSingleCudaGpu")}</option>
            <option value="optimized_single">{t("StudioVdnPanel.openvdnTunedKernelsLinuxOne")}</option>
            <option value="optimized_ulysses">{t("StudioVdnPanel.openvdnUlyssesLinux8H200")}</option>
            <option value="sglang">{t("StudioVdnPanel.sglangDiffusionLocalAcceleratedServer")}</option>
            <option value="free_video_adaptive">{t("StudioVdnPanel.adaptiveFreevideoMultimodalReferencesLow")}</option>
          </select>
        </label>

        {backend === "free_video_adaptive" && <label className="grid gap-1 text-muted">
          {t("StudioVdnPanel.preparedFreevideoModelCache")}
          <div className="flex gap-2">
            <input className="min-w-0 flex-1 rounded border border-border bg-background p-1 text-foreground"
              value={checkpointRoot} disabled={running}
              onChange={(event) => { setCheckpointRoot(event.target.value); setProbeInfo(null); }} />
            <Button size="sm" variant="secondary" disabled={running}
              onClick={() => void chooseFile((value) => { setCheckpointRoot(value); setProbeInfo(null); }, true)}>
              {t("StudioVdnPanel.chooseCache")}
            </Button>
          </div>
        </label>}
        {(backend === "optimized_single" || backend === "optimized_ulysses") && (
          <div className="grid gap-2">
            <label className="grid gap-1 text-muted">
              {t("StudioVdnPanel.officialOpenvdnGitCheckout")}
              <div className="flex flex-wrap gap-2">
                <input className="min-w-0 flex-1 rounded border border-border bg-background px-2 py-1 font-mono text-foreground"
                  value={repoRoot} disabled={running} onChange={(event) => {
                    setRepoRoot(event.target.value); setProbeInfo(null);
                  }} placeholder="/home/user/vdn-minimax-h3" />
                <Button size="sm" variant="secondary" disabled={running}
                  onClick={() => void chooseFile((v) => {
                    setRepoRoot(v); setProbeInfo(null);
                  }, true)}>{t("StudioVdnPanel.chooseFolder")}</Button>
              </div>
            </label>
            <label className="grid gap-1 text-muted">
              {t("StudioVdnPanel.existingAuthorizedOpenvdn8Step")}
              <div className="flex flex-wrap gap-2">
                <input className="min-w-0 flex-1 rounded border border-border bg-background px-2 py-1 font-mono text-foreground"
                  value={checkpointRoot} disabled={running} onChange={(event) => {
                    setCheckpointRoot(event.target.value); setProbeInfo(null);
                  }} placeholder="/data/ckpts" />
                <Button size="sm" variant="secondary" disabled={running}
                  onClick={() => void chooseFile((v) => {
                    setCheckpointRoot(v); setProbeInfo(null);
                  }, true)}>{t("StudioVdnPanel.chooseFolder")}</Button>
              </div>
            </label>
            {backend === "optimized_ulysses" && (
              <label className="grid gap-1 text-muted">
                {t("StudioVdnPanel.gpuConfiguration8MatchingGpu")}
                <select value={gpuClass} disabled={running}
                  className="rounded border border-border bg-background px-2 py-1 text-foreground"
                  onChange={(event) => { setGpuClass(event.target.value as "h200" | "b200"); setProbeInfo(null); }}>
                  <option value="h200">8 × H200</option>
                  <option value="b200">8 × B200</option>
                </select>
              </label>
            )}
          </div>
        )}
        {backend === "sglang" && (
          <label className="grid gap-1 text-muted">
            {t("StudioVdnPanel.existingOpenvdnSglangServerPort")}
            <input type="number" min={1} max={65535}
              className="rounded border border-border bg-background px-2 py-1 text-foreground"
              value={serverPort} disabled={running}
              onChange={(event) => { setServerPort(Number(event.target.value)); setProbeInfo(null); }}/>
            <span>{t("StudioVdnPanel.serverMustServeOpenvdnVdn")}</span>
          </label>
        )}

        <label className="grid gap-1 text-muted">
          {t("StudioVdnPanel.pythonInterpreterInstalledOpenvdnCompati")}
          <div className="flex items-center gap-2">
            <input className="min-w-0 flex-1 rounded border border-border bg-background px-2 py-1 font-mono text-foreground"
              placeholder="/path/to/vdn-venv/bin/python"
              value={python} onChange={(event) => { setPython(event.target.value); setProbeInfo(null); }}
              disabled={running} />
            <Button size="sm" variant="secondary" disabled={running}
              onClick={() => void chooseFile((value) => { setPython(value); setProbeInfo(null); })}>
              <FolderOpen size={13} /> {t("StudioVdnPanel.browse")}</Button>
          </div>
        </label>

        <div className="flex flex-wrap items-center gap-2">
          <Button size="sm" variant="secondary" disabled={!python || running || probing}
            onClick={() => void probeRuntime()}>
            <RefreshCw size={13} /> {probing ? t("StudioVdnPanel.checkingGpu") : t("StudioVdnPanel.checkInstalledVdnRuntime")}
          </Button>
          {probeInfo && <span role="status" className="text-muted">{probeInfo}</span>}
        </div>

        <label className="grid gap-1 text-muted">
          {t("StudioVdnPanel.prompt")}
          <textarea rows={3} className="rounded border border-border bg-background p-2 text-foreground"
            placeholder={t("StudioVdnPanel.describeVideo")}
            value={prompt} onChange={(event) => setPrompt(event.target.value)}
            disabled={running} />
        </label>

        <div className="grid gap-2 sm:grid-cols-2">
          {([[t("StudioVdnPanel.firstFrame"), first, setFirst], [t("StudioVdnPanel.lastFrame"), last, setLast]] as const).map(
            ([label, path, set]) => (
              <div className="grid gap-1" key={label}>
                <span className="text-muted">{t("StudioVdnPanel.pngJpegOptional", { label })}</span>
                <div className="flex flex-wrap gap-2">
                  <Button size="sm" variant="secondary" disabled={running}
                    onClick={() => void chooseFile(set)}>
                    <FolderOpen size={13} /> {path ? t("StudioVdnPanel.replaceImage") : t("StudioVdnPanel.chooseImage")}
                  </Button>
                  {path && <Button size="sm" variant="secondary" disabled={running}
                    onClick={() => set(null)}>{t("StudioVdnPanel.clear")}</Button>}
                </div>
                {path && <span className="truncate font-mono text-muted">{path}</span>}
              </div>
            ),
          )}
        </div>

        <div className="grid gap-2 sm:grid-cols-4">
          <label className="grid gap-1 text-muted">{t("StudioVdnPanel.modelEvaluations")}
            <input type="number" min={1} max={50} value={steps}
              disabled={running || backend !== "diffusers"}
              className="rounded border border-border bg-background p-1 text-foreground"
              onChange={(event) => setSteps(Math.max(1, Math.min(50, Number(event.target.value) || 8)))} />
          </label>
          <label className="grid gap-1 text-muted">{t("StudioVdnPanel.duration24Fps")}
            <select className="rounded border border-border bg-background p-1 text-foreground"
              value={frames} disabled={running}
              onChange={(event) => setFrames(Number(event.target.value))}>
              {[124, 141, 175, 209, 260, 345].map((value) =>
                <option value={value} key={value}>{t("StudioVdnPanel.sFrames", { value: (value / 24).toFixed(1), value2: value })}</option>
              )}
            </select>
          </label>
          <label className="grid gap-1 text-muted">{t("StudioVdnPanel.nativeContinuousSegments")}
            <select value={backend === "diffusers" ? segments : 1}
              disabled={running || backend !== "diffusers"}
              className="rounded border border-border bg-background p-1 text-foreground"
              onChange={(event) => setSegments(Number(event.target.value))}>
              {[1, 2, 3, 4, 5, 6, 7, 8].map((count) =>
                <option key={count} value={count}>{count} — {((frames + (count - 1) * (frames - 22)) / 24).toFixed(1)} s</option>)}
            </select>
            <span>{t("StudioVdnPanel.n22FrameNativeVisualOverlap")}</span>
          </label>
          <label className="grid gap-1 text-muted">{t("StudioVdnPanel.seed")}
            <input type="number" min={0} value={seed} disabled={running}
              className="rounded border border-border bg-background p-1 text-foreground"
              onChange={(event) => setSeed(event.target.value)} />
          </label>
        </div>

        <div className="flex flex-wrap gap-4">
          {backend === "diffusers" && <label className="flex items-center gap-2 text-muted">
            <input type="checkbox" checked={offload} disabled={running}
              onChange={(event) => setOffload(event.target.checked)} />
            {t("StudioVdnPanel.streamTransformerBlocksGpu24")}
          </label>}
          {(backend === "diffusers" || backend === "optimized_single") && <label className="flex items-center gap-2 text-muted">
            <input type="checkbox" checked={fp8} disabled={running || !gpuFp8}
              onChange={(event) => setFp8(event.target.checked)} />
            {t("StudioVdnPanel.fp8SupportedGpusOnly")}
          </label>}
        </div>

        {(backend === "optimized_single" || backend === "optimized_ulysses" || backend === "free_video_adaptive" || backend === "diffusers") &&
          <div className="grid gap-1 text-muted">
            <span>{t("StudioVdnPanel.imageMotionVideoAudioReferences")}</span>
            {backend === "diffusers" && <p className="text-muted">
              {t("StudioVdnPanel.loadsOriginalMinimaxH3Transformer")}
            </p>}
            <div className="flex items-center gap-2">
              <Button size="sm" variant="secondary" disabled={running || references.length >= 8}
                onClick={() => void open({ multiple: true, filters: [{ name: t("StudioVdnPanel.images"), extensions: ["png", "jpg", "jpeg"] }] })
                  .then((selected) => {
                    const paths = typeof selected === "string" ? [selected] : (selected ?? []);
                    setReferences((current) => [...new Set([...current, ...paths])].slice(0, 8));
                  })}>
                {t("StudioVdnPanel.addReferenceImages")}
              </Button>
              <Button size="sm" variant="secondary" disabled={running || references.length === 0}
                onClick={() => setReferences([])}>{t("StudioVdnPanel.clear")}</Button>
              <span>{t("StudioVdnPanel.n8Images", { count: references.length })}</span>
              <Button size="sm" variant="secondary" disabled={running}
                onClick={() => void chooseFile(setReferenceVideo)}>{t("StudioVdnPanel.chooseVideo")}</Button>
              {referenceVideo && <Button size="sm" variant="secondary" disabled={running}
                onClick={() => setReferenceVideo(null)}>{t("StudioVdnPanel.removeVideo")}</Button>}
              {(backend === "free_video_adaptive" || backend === "diffusers") && <>
                <Button size="sm" variant="secondary" disabled={running}
                  onClick={() => void chooseFile(setReferenceAudio)}>{t("StudioVdnPanel.chooseAudioReference")}</Button>
                {referenceAudio && <Button size="sm" variant="secondary" disabled={running}
                  onClick={() => setReferenceAudio(null)}>{t("StudioVdnPanel.removeAudio")}</Button>}
              </>}
            </div>
          </div>}
        {(backend === "optimized_single" || backend === "optimized_ulysses" || backend === "diffusers") &&
          <div className="grid gap-1 text-muted">
            <span>{t("StudioVdnPanel.externalLoraAdaptersUp4")}</span>
            <div className="flex items-center gap-2">
              <Button size="sm" variant="secondary" disabled={running || loraPaths.length >= 4}
                onClick={() => void open({ multiple: true, filters: [{ name: "LoRA", extensions: ["safetensors"] }] })
                  .then((selected) => {
                    const paths = typeof selected === "string" ? [selected] : (selected ?? []);
                    setLoraPaths((current) => [...new Set([...current, ...paths])].slice(0, 4));
                  })}>{t("StudioVdnPanel.addLora")}</Button>
              <Button size="sm" variant="secondary" disabled={running || loraPaths.length === 0}
                onClick={() => setLoraPaths([])}>{t("StudioVdnPanel.clear")}</Button>
              <span>{loraPaths.length}/4</span>
            </div>
          </div>}
        <label className="grid gap-1 text-muted">
          {t("StudioVdnPanel.continuePreviousGalleryClip")}
          <select className="rounded border border-border bg-background p-1 text-foreground"
            value={sourceGalleryId ?? ""} disabled={running || Boolean(first)}
            onChange={(event) => { setSourceGalleryId(event.target.value || null); if (event.target.value) setSourceVdnJobId(null); }}>
            <option value="">{t("StudioVdnPanel.noPreviousClip")}</option>
            {availableClips.map((entry) =>
              <option key={entry.entryId} value={entry.entryId}>
                {entry.prompt.slice(0, 48)} · {entry.entryId.slice(-8)}
              </option>
            )}
          </select>
        </label>
        <label className="grid gap-1 text-muted">
          {t("StudioVdnPanel.queueAfterExistingVdnJob")}
          <select value={sourceVdnJobId ?? ""} disabled={running || Boolean(first)}
            className="rounded border border-border bg-background p-1 text-foreground"
            onChange={(event) => {
              const id = event.target.value || null;
              setSourceVdnJobId(id);
              if (id) setSourceGalleryId(null);
            }}>
            <option value="">{t("StudioVdnPanel.noPrerequisiteVdnJob")}</option>
            {durableJobs.filter((entry) => entry.request.backend === "diffusers" &&
                entry.status !== "failed" && entry.status !== "cancelled")
              .map((entry) => <option key={entry.id} value={entry.id}>
                {entry.id.slice(0, 8)} · {wordFor(entry.status)} · {entry.request.prompt.slice(0, 30)}
              </option>)}
          </select>
        </label>
        {(sourceGalleryId || sourceVdnJobId) && backend === "diffusers" && <label className="grid gap-1 text-muted">
          {t("StudioVdnPanel.nativeContinuationStrategy")}
          <select value={continuationMode} disabled={running}
            className="rounded border border-border bg-background p-1 text-foreground"
            onChange={(event) => setContinuationMode(event.target.value as typeof continuationMode)}>
            <option value="last_frame">{t("StudioVdnPanel.lastVideoFrameFl2va")}</option>
            <option value="video_reference">{t("StudioVdnPanel.referenceOriginalVideoMotionAudio")}</option>
            <option value="latent_context">{t("StudioVdnPanel.continueUsingSavedNativeVideo")}</option>
          </select>
        </label>}
        {backend === "diffusers" && <label className="flex items-center gap-2 text-muted">
          <input type="checkbox" checked={queueNativeTwoPass} disabled={running}
            onChange={(event) => setQueueNativeTwoPass(event.target.checked)} />
          {t("StudioVdnPanel.useNativeLearned3dTwo")}
        </label>}
        <label className="flex items-start gap-2 text-muted">
          <input type="checkbox" checked={trustRemoteCode} disabled={running}
            onChange={(event) => setTrustRemoteCode(event.target.checked)} />
          {t("StudioVdnPanel.iHaveVerifiedAuthorizeRunning")}
        </label>

        <div className="flex flex-wrap items-center gap-2">
          <Button size="sm" variant="primary"
            disabled={running || !python || !probeInfo || !prompt.trim() ||
              (segments > 1 && Boolean(last)) || licenseReason !== null || !trustRemoteCode}
            onClick={() => void run()}>
            <Play size={13} /> {t("StudioVdnPanel.generateVdnH3")}
          </Button>
          <Button size="sm" variant="secondary"
            disabled={running || backend !== "diffusers" || (segments > 1 && Boolean(last)) || !python || !probeInfo || !prompt.trim() ||
              licenseReason !== null || !trustRemoteCode || steps !== 8}
            onClick={() => void run(true)}>
            <Play size={13} /> {t("StudioVdnPanel.nativeLearned3dTwoPass")}
          </Button>
          {running && <Button size="sm" variant="secondary" onClick={() => void cancel()}>
            <Square size={13} /> {t("StudioVdnPanel.cancelVdnJob")}
          </Button>}
          {phase && <span role="status" className="text-muted">{t("StudioVdnPanel.status", { phase })}</span>}
        </div>
        {backend === "diffusers" && <p className="text-muted">
          {t("StudioVdnPanel.verified3dLearnedH3Latent")}
        </p>}
        {durableJobs.length > 0 && <div className="grid gap-1">
          <strong>{t("StudioVdnPanel.persistedVdnJobs")}</strong>
          {durableJobs.slice(-8).map((item) =>
            <div key={item.id} className="flex items-center gap-2">
              <span>{item.id.slice(0, 8)} · {wordFor(item.status)}</span>
              {(item.status === "queued" || item.status === "running" || item.status === "completed") &&
                <Button size="sm" variant="secondary"
                  disabled={backend !== "diffusers" || !python || !probeInfo || !prompt.trim() ||
                    licenseReason !== null || !trustRemoteCode}
                  onClick={() => void queueAfter(item)}>
                  {t("StudioVdnPanel.queueNextNativeMotion")}
                </Button>}
              {item.status === "completed" && item.request.nativeTwoPass &&
                <Button size="sm" variant="secondary" disabled={running}
                  onClick={() => void refineSaved(item)}>
                  {t("StudioVdnPanel.refineSavedNativeLatents")}
                </Button>}
              {(item.status === "failed" || item.status === "interrupted") &&
                <Button size="sm" variant="secondary"
                  onClick={() => void studioClient.vdnResume(item.id)
                    .then(() => studioClient.vdnJobs()).then(setDurableJobs)}>
                  {t("StudioVdnPanel.retry")}
                </Button>}
              {(item.status === "running" || item.status === "queued") &&
                <Button size="sm" variant="secondary"
                  onClick={() => void studioClient.vdnCancelJob(item.id)
                    .then(() => studioClient.vdnJobs()).then(setDurableJobs)}>
                  {t("StudioVdnPanel.cancel")}
                </Button>}
            </div>
          )}
        </div>}
        {error && <p role="alert" className="text-danger">{shownError(error)}</p>}
        {created && <p className="text-foreground">
          {t("StudioVdnPanel.videoSavedStudioGalleryFrames", { frameCount: created.frameCount, durationMs: (created.durationMs / 1000).toFixed(1) })}
        </p>}
        <p className="text-muted">
          {t("StudioVdnPanel.outputVerifiedPublishedIntoSame")}
        </p>
      </div>
    </details>
  );
}
