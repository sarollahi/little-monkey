import { useEffect, useMemo, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { readFile, readTextFile } from "@tauri-apps/plugin-fs";
import { Download, Search, Sparkles } from "lucide-react";
import { Button, StatusPill } from "../ui";
import { errorMessage } from "../../lib/errors";
import { studioClient, type GenerationEntry } from "../../lib/studioClient";
import {
  CURATED_STUDIO_PROFILES,
  WORKFLOW_PRESETS,
  hardwareFit,
  modelSpecForDownload,
  studioParityClient,
  type CharacterTrainerCapabilities,
  type DiscoveryAssetKind,
  type DiscoveryItem,
  type DiscoverySource,
  type PortableTrainingStatus,
  type WorkflowKind,
  type WorkflowUpload,
} from "../../lib/studioParity";
import { useRuntimeHubStore } from "../../store/runtimeHubStore";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { wordFor } from "../../lib/i18n/words";

const formatBytes = (value: number) => value ? `${(value / 1024 ** 3).toFixed(value >= 1024 ** 3 ? 1 : 3)} GB` : "size unknown";
const toBase64 = (bytes: Uint8Array) => { let binary = ""; const step = 0x8000; for (let i = 0; i < bytes.length; i += step) binary += String.fromCharCode(...bytes.subarray(i, i + step)); return btoa(binary); };

export function CreatorHubPanel() {
  const { t } = useT();
  const [source, setSource] = useState<DiscoverySource>("hugging_face");
  const [kind, setKind] = useState<DiscoveryAssetKind>("model");
  const [query, setQuery] = useState("Qwen Image 2.1 GGUF");
  const [results, setResults] = useState<DiscoveryItem[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [totalRam, setTotalRam] = useState(0);

  const [characterName, setCharacterName] = useState(() => t("CreatorHubPanel.myCharacter"));
  const [triggerWord, setTriggerWord] = useState("mychar");
  const [photos, setPhotos] = useState("");
  const [baseModel, setBaseModel] = useState("");
  const [ditPath, setDitPath] = useState("");
  const [vaePath, setVaePath] = useState("");
  const [textEncoderPath, setTextEncoderPath] = useState("");
  const [trainingSteps, setTrainingSteps] = useState(600);
  const [trainingResolution, setTrainingResolution] = useState(768);
  const [trainingStatus, setTrainingStatus] = useState<string | null>(null);
  const [trainerCapabilities, setTrainerCapabilities] = useState<CharacterTrainerCapabilities | null>(null);
  const [portableTraining, setPortableTraining] = useState<PortableTrainingStatus | null>(null);
  const registeredPortableLora = useRef<string | null>(null);

  const [workflowKind, setWorkflowKind] = useState<WorkflowKind>("music");
  const [workflowUrl, setWorkflowUrl] = useState(() => localStorage.getItem("lm-comfy-workflow-url") ?? "http://127.0.0.1:8188/");
  const [workflow, setWorkflow] = useState<unknown | null>(null);
  const [workflowPrompt, setWorkflowPrompt] = useState("");
  const [workflowScript, setWorkflowScript] = useState("");
  const [inputImage, setInputImage] = useState<WorkflowUpload | null>(null);
  const [inputVideo, setInputVideo] = useState<WorkflowUpload | null>(null);
  const [workflowResults, setWorkflowResults] = useState<GenerationEntry[]>([]);
  const [galleryEntries, setGalleryEntries] = useState<GenerationEntry[]>([]);
  const [galleryVideoEntryId, setGalleryVideoEntryId] = useState("");

  useEffect(() => {
    void studioClient.engineStatus().then((status) => setTotalRam(status.totalRamBytes)).catch(() => undefined);
    void studioParityClient.characterCapabilities().then(setTrainerCapabilities).catch(() => undefined);
    void studioParityClient.portableCharacterStatus().then(setPortableTraining).catch(() => undefined);
  }, []);

  useEffect(() => {
    const active = portableTraining?.status === "running" || portableTraining?.status === "setting_up";
    if (!active) return;
    const timer = window.setInterval(() => {
      void studioParityClient.portableCharacterStatus().then(setPortableTraining).catch(() => undefined);
    }, 1000);
    return () => window.clearInterval(timer);
  }, [portableTraining?.status]);

  useEffect(() => {
    if (portableTraining?.status !== "complete" || !portableTraining.loraPath) return;
    if (registeredPortableLora.current === portableTraining.loraPath) return;
    registeredPortableLora.current = portableTraining.loraPath;
    void studioClient.addLora({
      name: portableTraining.loraName || characterName,
      path: portableTraining.loraPath,
    }).then(() => {
      setTrainingStatus(t("CreatorHubPanel.characterLoraFinishedWasAdded"));
    }).catch((cause) => {
      registeredPortableLora.current = null;
      setError(errorMessage(cause));
    });
  }, [portableTraining, characterName]);

  useEffect(() => {
    if (workflowKind !== "extend_video") return;
    void studioClient.gallery().then(setGalleryEntries).catch((cause) => setError(errorMessage(cause)));
  }, [workflowKind]);

  const galleryVideos = useMemo(() =>
    galleryEntries.filter((entry) => entry.mediaType === "video/mp4" || entry.mediaType === "video/webm"),
    [galleryEntries]);
  const preset = WORKFLOW_PRESETS[workflowKind];
  const portableTrainer = trainerCapabilities?.backend === "musubi_zimage";
  const portableBusy = portableTraining?.status === "running" || portableTraining?.status === "setting_up";

  const doSearch = async () => { setBusy("search"); setError(null); try { setResults(await studioParityClient.search(source, query, kind)); } catch (cause) { setError(errorMessage(cause)); } finally { setBusy(null); } };
  const install = async (item: DiscoveryItem) => { if (!item.sha256) return; setBusy(item.id); setError(null); try { const file = await studioParityClient.download(item); if (item.assetKind === "lora") await studioClient.addLora({ name: item.name, path: file.path }); else await studioClient.addModel(modelSpecForDownload(item, file.path, file.sizeBytes)); } catch (cause) { setError(errorMessage(cause)); } finally { setBusy(null); } };
  const pickDir = async (setter: (value: string) => void) => { const picked = await open({ directory: true, multiple: false }); if (typeof picked === "string") setter(picked); };
  const pickSafetensors = async (setter: (value: string) => void) => { const picked = await open({ directory: false, multiple: false, filters: [{ name: t("CreatorHubPanel.safetensorsModel"), extensions: ["safetensors"] }] }); if (typeof picked === "string") setter(picked); };

  const trainMflux = async () => {
    setBusy("train"); setError(null); setTrainingStatus(null);
    try {
      const train = () => studioParityClient.trainCharacter({ name: characterName, sourceDir: photos, baseModelPath: baseModel, triggerWord, epochs: 24, rank: 16, maxResolution: 768 });
      const result = await train().catch(async (cause) => {
        // The trainer needs the runtime that Studio makes images with. The engine
        // status does not count one that is missing or cannot start on this Mac,
        // and then the training can only go on with another.
        const engine = await studioClient.engineStatus().catch(() => null);
        if (!engine || engine.mfluxInstalled) throw cause;
        setTrainingStatus(t("Studio.mflux.preparing"));
        try { await useRuntimeHubStore.getState().ensureMfluxRuntime(); } finally { setTrainingStatus(null); }
        return train();
      });
      await studioClient.addLora({ name: characterName, path: result.loraPath });
      setTrainingStatus(t("CreatorHubPanel.trainedPhotosAddedLoraLibrary", { imageCount: result.imageCount }));
    } catch (cause) { setError(errorMessage(cause)); }
    finally { setBusy(null); }
  };

  const setupPortableTrainer = async () => {
    setBusy("trainer-setup"); setError(null); setTrainingStatus(null);
    setPortableTraining({ status: "setting_up", phase: t("CreatorHubPanel.preparingTrainerSetup"), logTail: "", loraPath: null, loraName: null, currentPid: null });
    try {
      const capabilities = await studioParityClient.setupPortableCharacterTrainer();
      setTrainerCapabilities(capabilities);
      setPortableTraining(await studioParityClient.portableCharacterStatus());
      setTrainingStatus(t("CreatorHubPanel.portableCharacterStudioTrainerReady"));
    } catch (cause) {
      setError(errorMessage(cause));
      setPortableTraining(await studioParityClient.portableCharacterStatus().catch(() => null));
    } finally { setBusy(null); }
  };

  const startPortableTraining = async () => {
    setBusy("train"); setError(null); setTrainingStatus(null); registeredPortableLora.current = null;
    try {
      const status = await studioParityClient.startPortableCharacterTraining({
        name: characterName,
        sourceDir: photos,
        ditPath,
        vaePath,
        textEncoderPath,
        triggerWord,
        steps: trainingSteps,
        resolution: trainingResolution,
      });
      setPortableTraining(status);
    } catch (cause) { setError(errorMessage(cause)); }
    finally { setBusy(null); }
  };

  const cancelPortableTraining = async () => {
    setError(null);
    try {
      await studioParityClient.cancelPortableCharacterTraining();
      setPortableTraining(await studioParityClient.portableCharacterStatus());
    } catch (cause) { setError(errorMessage(cause)); }
  };

  const pickWorkflow = async () => { const picked = await open({ directory: false, multiple: false, filters: [{ name: t("CreatorHubPanel.comfyuiApiWorkflow"), extensions: ["json"] }] }); if (typeof picked === "string") setWorkflow(JSON.parse(await readTextFile(picked))); };
  const pickMedia = async (type: "image" | "video") => {
    const picked = await open({ directory: false, multiple: false });
    if (typeof picked !== "string") return;
    const upload = {
      name: picked.split(/[/\\]/).pop() ?? `${type}.bin`,
      dataBase64: toBase64(await readFile(picked)),
    };
    if (type === "image") {
      setInputImage(upload);
    } else {
      setInputVideo(upload); setGalleryVideoEntryId("");
    }
  };
  const runWorkflow = async () => {
    if (!workflow) return;
    setBusy("workflow");
    setError(null);
    try {
      localStorage.setItem("lm-comfy-workflow-url", workflowUrl);
      const values: Record<string, unknown> = {
        prompt: workflowPrompt, negative_prompt: "", script: workflowScript,
        duration_seconds: 10, seed: 42,
      };
      const withGallery = workflowKind === "extend_video";
      setWorkflowResults(await studioParityClient.runWorkflow({
        kind: workflowKind, baseUrl: workflowUrl, workflow, values,
        inputImage, inputVideo,
        galleryVideoEntryId: withGallery && galleryVideoEntryId ? galleryVideoEntryId : null,
      }));
      // Refresh published outputs for the optional external extension workflow.
      if (withGallery) setGalleryEntries(await studioClient.gallery());
    } catch (cause) { setError(errorMessage(cause)); }
    finally { setBusy(null); }
  };
  const sortedResults = useMemo(() => [...results].sort((a, b) => Number(Boolean(b.sha256)) - Number(Boolean(a.sha256))), [results]);

  return <div className="grid gap-4 border-t border-border pt-4">
    <section className="rounded-lg border border-border bg-surface p-3">
      <div className="flex items-center gap-2"><Sparkles size={15}/><h2 className="text-xs font-medium">{t("CreatorHubPanel.curatedStudioCatalog")}</h2></div>
      <p className="mt-1 text-[11px] text-muted">{t("CreatorHubPanel.curatedFamiliesRouteIntoLive")}</p>
      <div className="mt-3 grid gap-2 sm:grid-cols-2">{CURATED_STUDIO_PROFILES.map((profile) => { const fit = hardwareFit(totalRam, profile.minRamBytes); return <button key={profile.id} type="button" className="rounded border border-border p-2 text-left hover:border-accent" onClick={() => { setSource(profile.source); setKind(profile.kind); setQuery(profile.query); }}><span className="flex justify-between gap-2"><span className="text-xs font-medium">{profile.name}</span><StatusPill tone={fit === "fits" ? "success" : fit === "too_large" ? "danger" : "warning"}>{wordFor(fit)}</StatusPill></span><span className="mt-1 block text-[11px] text-muted">{profile.note}</span></button>; })}</div>
    </section>

    <section className="rounded-lg border border-border bg-surface p-3">
      <h2 className="text-xs font-medium">{t("CreatorHubPanel.communityModelLoraBrowser")}</h2>
      <div className="mt-2 flex flex-wrap gap-2"><select aria-label={t("FieldName.source")} value={source} onChange={(e) => setSource(e.target.value as DiscoverySource)} className="h-8 rounded border border-border bg-background px-2 text-xs"><option value="hugging_face">{t("CreatorHubPanel.huggingFace")}</option><option value="civitai">{t("CreatorHubPanel.civitai")}</option></select><select aria-label={t("FieldName.kind")} value={kind} onChange={(e) => setKind(e.target.value as DiscoveryAssetKind)} className="h-8 rounded border border-border bg-background px-2 text-xs"><option value="model">{t("CreatorHubPanel.models")}</option><option value="lora">{t("CreatorHubPanel.loras")}</option></select><input aria-label={t("CreatorHubPanel.search")} value={query} onChange={(e) => setQuery(e.target.value)} className="h-8 min-w-48 flex-1 rounded border border-border bg-background px-2 text-xs"/><Button size="sm" onClick={() => void doSearch()} disabled={busy !== null}><Search size={13}/> {t("CreatorHubPanel.search")}</Button></div>
      <div className="mt-3 grid gap-2">{sortedResults.map((item) => <div key={item.id} className="flex items-center justify-between gap-3 rounded border border-border p-2"><div className="min-w-0"><p className="truncate text-xs font-medium">{item.name}</p><p className="truncate text-[11px] text-muted">{item.fileName} · {formatBytes(item.sizeBytes)} · {item.family}</p>{!item.sha256 && <p className="text-[10px] text-warning">{t("CreatorHubPanel.noPublishedSha256Browse")}</p>}</div><Button size="sm" variant="secondary" disabled={!item.sha256 || busy !== null} onClick={() => void install(item)}><Download size={13}/>{busy === item.id ? t("CreatorHubPanel.installing") : t("CreatorHubPanel.install")}</Button></div>)}</div>
    </section>

    <section className="rounded-lg border border-border bg-surface p-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-xs font-medium">{t("CreatorHubPanel.characterStudio")}</h2>
        {trainerCapabilities && <StatusPill tone={trainerCapabilities.supported ? "success" : "warning"}>{trainerCapabilities.backend === "mflux" ? t("CreatorHubPanel.mfluxAppleSilicon") : t("CreatorHubPanel.musubiZImage")}</StatusPill>}
      </div>

      {!trainerCapabilities && <p className="mt-1 text-[11px] text-muted">{t("CreatorHubPanel.checkingLocalTrainingBackend")}</p>}
      {trainerCapabilities?.reason && <p className="mt-2 rounded border border-warning/30 bg-warning/5 p-2 text-[11px] text-warning">{trainerCapabilities.reason}</p>}

      {trainerCapabilities?.backend === "mflux" && <>
        <p className="mt-1 text-[11px] text-muted">{t("CreatorHubPanel.appleSiliconUsesVerifiedMflux")}</p>
        <div className="mt-2 grid gap-2 sm:grid-cols-2"><input value={characterName} onChange={(e) => setCharacterName(e.target.value)} className="h-8 rounded border border-border bg-background px-2 text-xs" placeholder={t("CreatorHubPanel.characterName")}/><input value={triggerWord} onChange={(e) => setTriggerWord(e.target.value)} className="h-8 rounded border border-border bg-background px-2 text-xs" placeholder={t("CreatorHubPanel.triggerWord")}/><Button size="sm" variant="secondary" onClick={() => void pickDir(setPhotos)}>{photos ? t("CreatorHubPanel.photosSelected") : t("CreatorHubPanel.choosePhotosFolder")}</Button><Button size="sm" variant="secondary" onClick={() => void pickDir(setBaseModel)}>{baseModel ? t("CreatorHubPanel.baseModelSelected") : t("CreatorHubPanel.chooseKrea2RawFolder")}</Button></div>
        <Button className="mt-2" size="sm" disabled={!photos || !baseModel || busy !== null} onClick={() => void trainMflux()}>{busy === "train" ? t("CreatorHubPanel.training") : t("CreatorHubPanel.trainCharacterLora")}</Button>
      </>}

      {portableTrainer && trainerCapabilities && <>
        <p className="mt-1 text-[11px] text-muted">{t("CreatorHubPanel.pinnedTraining", { version: trainerCapabilities.sourceVersion })}{trainerCapabilities.gpuName ? ` ${trainerCapabilities.gpuName}${trainerCapabilities.vramMib ? ` · ${(trainerCapabilities.vramMib / 1024).toFixed(1)} GiB VRAM` : ""}${trainerCapabilities.computeCapability ? ` · compute ${trainerCapabilities.computeCapability}` : ""}` : ""}</p>

        {trainerCapabilities.supported && !trainerCapabilities.setupReady && <div className="mt-2 rounded border border-border p-2"><p className="text-[11px] text-muted">{t("CreatorHubPanel.trainerSourceCudaPythonEnvironment")}</p><div className="mt-2 flex gap-2"><Button size="sm" disabled={busy !== null || portableBusy} onClick={() => void setupPortableTrainer()}>{busy === "trainer-setup" || portableTraining?.status === "setting_up" ? t("CreatorHubPanel.settingUp") : t("CreatorHubPanel.setUpTrainer")}</Button>{portableTraining?.status === "setting_up" && <Button size="sm" variant="secondary" onClick={() => void cancelPortableTraining()}>{t("CreatorHubPanel.cancel")}</Button>}</div></div>}

        {trainerCapabilities.supported && trainerCapabilities.setupReady && <>
          <div className="mt-2 grid gap-2 sm:grid-cols-2"><input value={characterName} onChange={(e) => setCharacterName(e.target.value)} className="h-8 rounded border border-border bg-background px-2 text-xs" placeholder={t("CreatorHubPanel.characterName")}/><input value={triggerWord} onChange={(e) => setTriggerWord(e.target.value)} className="h-8 rounded border border-border bg-background px-2 text-xs" placeholder={t("CreatorHubPanel.triggerWord")}/><Button size="sm" variant="secondary" disabled={portableBusy} onClick={() => void pickDir(setPhotos)}>{photos ? t("CreatorHubPanel.photosSelected") : t("CreatorHubPanel.choosePhotosFolder")}</Button><Button size="sm" variant="secondary" disabled={portableBusy} onClick={() => void pickSafetensors(setDitPath)}>{ditPath ? t("CreatorHubPanel.zImageDitSelected") : t("CreatorHubPanel.chooseZImageDit")}</Button><Button size="sm" variant="secondary" disabled={portableBusy} onClick={() => void pickSafetensors(setVaePath)}>{vaePath ? t("CreatorHubPanel.vaeSelected") : t("CreatorHubPanel.chooseZImageVae")}</Button><Button size="sm" variant="secondary" disabled={portableBusy} onClick={() => void pickSafetensors(setTextEncoderPath)}>{textEncoderPath ? t("CreatorHubPanel.textEncoderSelected") : t("CreatorHubPanel.chooseQwen3TextEncoder")}</Button><label className="grid gap-1 text-[11px] text-muted">{t("CreatorHubPanel.trainingSteps")}<input type="number" min={50} max={10000} value={trainingSteps} disabled={portableBusy} onChange={(e) => setTrainingSteps(Number(e.target.value))} className="h-8 rounded border border-border bg-background px-2 text-xs text-foreground"/></label><label className="grid gap-1 text-[11px] text-muted">{t("CreatorHubPanel.resolution")}<select value={trainingResolution} disabled={portableBusy} onChange={(e) => setTrainingResolution(Number(e.target.value))} className="h-8 rounded border border-border bg-background px-2 text-xs text-foreground"><option value={512}>512</option><option value={640}>640</option><option value={768}>768</option><option value={896}>896</option><option value={1024}>1024</option></select></label></div>
          <div className="mt-2 flex gap-2"><Button size="sm" disabled={!photos || !ditPath || !vaePath || !textEncoderPath || portableBusy || busy !== null} onClick={() => void startPortableTraining()}>{portableTraining?.status === "running" ? t("CreatorHubPanel.training") : t("CreatorHubPanel.trainCharacterLora")}</Button>{portableBusy && <Button size="sm" variant="secondary" onClick={() => void cancelPortableTraining()}>{t("CreatorHubPanel.cancel")}</Button>}</div>
        </>}

        {portableTraining && portableTraining.status !== "idle" && <div className="mt-2 rounded border border-border bg-background p-2"><div className="flex items-center justify-between gap-2"><p className="text-[11px] font-medium">{portableTraining.phase || portableTraining.status}</p><StatusPill tone={portableTraining.status === "complete" ? "success" : portableTraining.status === "error" ? "danger" : portableTraining.status === "cancelled" ? "warning" : "neutral"}>{wordFor(portableTraining.status)}</StatusPill></div>{portableTraining.logTail && <pre className="mt-2 max-h-40 overflow-auto whitespace-pre-wrap break-words text-[10px] leading-4 text-muted">{portableTraining.logTail}</pre>}</div>}
      </>}

      {trainingStatus && <p className="mt-2 text-[11px] text-success">{trainingStatus}</p>}
    </section>

    <section className="rounded-lg border border-border bg-surface p-3">
      <h2 className="text-xs font-medium">{t("CreatorHubPanel.mediaWorkflowPresets")}</h2><p className="mt-1 text-[11px] text-muted">{t("CreatorHubPanel.theseOptionalWorkflowPresetsRun")}</p>
      <div className="mt-2 flex flex-wrap gap-2">{(Object.keys(WORKFLOW_PRESETS) as WorkflowKind[]).map((value) => <Button key={value} size="sm" variant={workflowKind === value ? "primary" : "secondary"} onClick={() => setWorkflowKind(value)}>{WORKFLOW_PRESETS[value].label}</Button>)}</div><p className="mt-2 text-[11px] text-muted">{t("CreatorHubPanel.placeholders", { description: preset.description })} {preset.placeholders.map((p) => `{{${p}}}`).join(", ")}</p>
      {workflowKind === "extend_video" && (
        <div className="mt-3 grid gap-2 rounded border border-border p-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium">{t("CreatorHubPanel.useStudioGalleryOutputsDirectly")}</span>
            <Button size="sm" variant="secondary" disabled={busy !== null}
              onClick={() => void studioClient.gallery().then(setGalleryEntries).catch((cause) => setError(errorMessage(cause)))}>
              {t("CreatorHubPanel.refreshGallery")}
            </Button>
          </div>
          <p className="text-[11px] text-muted">
            {t("CreatorHubPanel.optionalExternalWorkflowBackendUploads")}
          </p>
          <label className="grid gap-1 text-[11px] text-muted">
            {t("CreatorHubPanel.sourceVideoFinishedTimeline")}
            <select className="w-full rounded border border-border bg-background p-1 text-xs" value={galleryVideoEntryId}
              onChange={(event) => {
                setGalleryVideoEntryId(event.target.value);
                if (event.target.value) setInputVideo(null);
              }}>
              <option value="">{t("CreatorHubPanel.chooseLocalFileInstead")}</option>
              {galleryVideos.map((entry) => <option key={entry.entryId} value={entry.entryId}>
                {entry.prompt?.slice(0, 80) || entry.modelId} · {new Date(entry.createdAtMs).toLocaleString()}
              </option>)}
            </select>
          </label>
        </div>
      )}
      <div className="mt-2 grid gap-2"><input aria-label={t("FieldName.workflowAddress")} value={workflowUrl} onChange={(e) => setWorkflowUrl(e.target.value)} className="h-8 rounded border border-border bg-background px-2 font-mono text-xs"/><textarea value={workflowPrompt} onChange={(e) => setWorkflowPrompt(e.target.value)} className="min-h-16 rounded border border-border bg-background p-2 text-xs" placeholder={t("CreatorHubPanel.prompt")}/>{workflowKind === "talking_character" && <textarea value={workflowScript} onChange={(e) => setWorkflowScript(e.target.value)} className="min-h-16 rounded border border-border bg-background p-2 text-xs" placeholder={t("CreatorHubPanel.dialogueScript")}/>}<div className="flex flex-wrap gap-2"><Button size="sm" variant="secondary" onClick={() => void pickWorkflow()}>{workflow ? t("CreatorHubPanel.workflowLoaded") : t("CreatorHubPanel.loadApiWorkflowJson")}</Button>{(workflowKind === "talking_character" || workflowKind === "motion_control") && <Button size="sm" variant="secondary" onClick={() => void pickMedia("image")}>{inputImage ? t("CreatorHubPanel.imageLoaded") : t("CreatorHubPanel.chooseInputImage")}</Button>}{workflowKind === "extend_video" && <Button size="sm" variant="secondary" onClick={() => void pickMedia("video")}>{inputVideo ? t("CreatorHubPanel.videoLoaded") : t("CreatorHubPanel.chooseInputVideo")}</Button>}<Button size="sm" disabled={!workflow || busy !== null} onClick={() => void runWorkflow()}>{busy === "workflow" ? t("CreatorHubPanel.running") : t("CreatorHubPanel.runWorkflow")}</Button></div></div>{workflowResults.length > 0 && <p className="mt-2 text-[11px] text-success">{t(workflowResults.length === 1 ? "CreatorHubPanel.completedArtifactResultsStudioGallery" : "CreatorHubPanel.completedArtifactsResultsStudioGallery", { count: workflowResults.length })}</p>}
    </section>
    {error && <p role="alert" className="rounded border border-danger/30 bg-danger/5 p-2 text-xs text-danger">{shownError(error)}</p>}
  </div>;
}
