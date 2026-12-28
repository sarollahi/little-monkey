import { useCallback, useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Camera, Mic, Octagon, Play, Save } from "lucide-react";

import {
  companionClient,
  formatSpeakerTranscript,
  type CaptureGrant,
  type CompanionConfig,
  type SpeechBackendKind,
  type TranscriptionBackendKind,
} from "../../lib/companionClient";
import {
  executableExtensionsClient,
  type ActiveCapability,
} from "../../lib/executableExtensionsClient";
import { useRefusedShortcut } from "../../lib/refusedShortcuts";
import { Button } from "../ui";
import { VoiceSettingsSection } from "./VoiceSettingsSection";
import { errorMessage } from "../../lib/errors";
import { DictateAnywhereCard } from "./DictateAnywhereCard";
import { RefusedShortcutNotice } from "./RefusedShortcutNotice";
import { TrayCard } from "./TrayCard";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { wordFor } from "../../lib/i18n/words";

const INPUT = "w-full rounded-md border border-border bg-background px-2.5 py-2 text-sm text-foreground outline-none focus:ring-1 focus:ring-accent";

function errorText(error: unknown): string {
  return errorMessage(error);
}

function capabilityValue(extensionId: string | null, capabilityId: string): string {
  return JSON.stringify([extensionId, capabilityId]);
}

/**
 * One provider picker over whatever capabilities the backend says are active.
 *
 * The list is backend truth: `activeCapabilities` only returns extensions that
 * are installed, validated, enabled, running and healthy, so nothing here can
 * offer a provider that would then fail. A selection whose owner has since
 * gone is shown as an explicitly unavailable option rather than silently
 * dropped, because a picker that quietly reverts to blank hides the fact that
 * a working feature stopped working.
 */
function CapabilityPicker({
  label,
  hint,
  capabilities,
  extensionId,
  capabilityId,
  onSelect,
}: {
  label: string;
  hint: string;
  capabilities: ActiveCapability[];
  extensionId: string | null;
  capabilityId: string | null;
  onSelect: (selected: ActiveCapability | null) => void;
}) {
  const { t } = useT();
  const value = capabilityId ? capabilityValue(extensionId, capabilityId) : "";
  const available = capabilities.some(
    (capability) => capability.extension_id === extensionId
      && capability.capability_id === capabilityId,
  );
  return (
    <label className="text-xs text-muted md:col-span-2">{label}
      <select
        className={`${INPUT} mt-1`}
        value={value}
        onChange={(event) => onSelect(
          capabilities.find(
            (capability) => capabilityValue(capability.extension_id, capability.capability_id)
              === event.target.value,
          ) ?? null,
        )}
      >
        <option value="">{t("CompanionPanel.selectHealthyRunningCapability")}</option>
        {capabilityId && !available
          && <option value={value} disabled>{t("CompanionPanel.configuredOwnerCapabilityUnavailableRese")}</option>}
        {capabilities.map((capability) => (
          <option
            key={`${capability.extension_id}:${capability.capability_id}`}
            value={capabilityValue(capability.extension_id, capability.capability_id)}
          >
            {capability.display_name} · {capability.extension_id} · {capability.version}
          </option>
        ))}
      </select>
      <span className="mt-1 block text-faint">{hint}</span>
    </label>
  );
}

export function CompanionPanel() {
  const { t } = useT();
  const [config, setConfig] = useState<CompanionConfig | null>(null);
  const [sttCapabilities, setSttCapabilities] = useState<ActiveCapability[]>([]);
  const [ttsCapabilities, setTtsCapabilities] = useState<ActiveCapability[]>([]);
  const [realtimeCapabilities, setRealtimeCapabilities] = useState<ActiveCapability[]>([]);
  const [grants, setGrants] = useState<CaptureGrant[]>([]);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [transcript, setTranscript] = useState("");
  const [meetingMode, setMeetingMode] = useState(false);
  const refusal = useRefusedShortcut("companion");

  const load = useCallback(async () => {
    const discover = (kind: "stt" | "tts" | "realtime_voice", label: string) =>
      executableExtensionsClient.activeCapabilities(kind).catch((reason) => {
        setError(t("CompanionPanel.couldNotDiscoverExecutableCapabilities", { label, reason: errorText(reason) }));
        return [];
      });
    const [nextConfig, nextGrants, nextStt, nextTts, nextRealtime] = await Promise.all([
      companionClient.config(),
      companionClient.grants(),
      discover("stt", "STT"),
      discover("tts", "speech"),
      discover("realtime_voice", "realtime voice"),
    ]);
    setConfig(nextConfig);
    setGrants(nextGrants);
    setSttCapabilities(nextStt);
    setTtsCapabilities(nextTts);
    setRealtimeCapabilities(nextRealtime);
  }, []);

  useEffect(() => {
    void load().catch((reason) => setError(errorText(reason)));
  }, [load]);

  const saveConfig = useCallback(async (next: CompanionConfig, message = t("CompanionPanel.companionSettingsSaved")) => {
    setBusy("save");
    setError(null);
    try {
      const saved = await companionClient.saveConfig(next);
      setConfig(saved);
      setStatus(message);
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(null);
    }
  }, []);

  const transcribeFile = useCallback(async () => {
    const selected = await open({
      multiple: false,
      directory: false,
      filters: [{ name: t("CompanionPanel.audio"), extensions: ["wav", "mp3", "m4a", "webm", "ogg", "flac"] }],
    });
    if (!selected || Array.isArray(selected)) return;
    const jobId = `transcribe-${crypto.randomUUID()}`;
    setBusy(jobId);
    setError(null);
    try {
      const grant = await companionClient.grant(meetingMode ? "meeting" : "file", 15 * 60_000, "settings-transcription");
      setGrants((current) => [...current, grant]);
      const result = await companionClient.transcribeFile(grant.grantId, jobId, selected);
      setTranscript(meetingMode ? formatSpeakerTranscript(result) : result.text);
      setStatus(
        meetingMode
          ? (result.segments.length > 0 ? t("CompanionPanel.meetingTranscribedTimedSpeakerSegments", { backend: result.backend, count: result.segments.length }) : t("CompanionPanel.meetingTranscribedSelectedBackendReturne", { backend: result.backend }))
          : t("CompanionPanel.transcribed", { backend: result.backend }),
      );
    } catch (reason) {
      setError(errorText(reason));
    } finally {
      setBusy(null);
    }
  }, [meetingMode]);

  if (!config) return <p className="text-sm text-muted">{t("CompanionPanel.loadingDesktopCompanion")}</p>;

  return (
    <div className="flex flex-col gap-6">
      <section className="rounded-lg border border-border bg-surface p-4">
        <div className="flex items-start justify-between gap-3">
          <div>
            <h3 className="text-sm font-semibold">{t("CompanionPanel.desktopCompanion")}</h3>
            <p className="mt-1 text-xs leading-relaxed text-muted">
              {t("CompanionPanel.openScreenMicrophoneAccessAlways", { overlayShortcut: config.overlayShortcut })}
            </p>
          </div>
          <div className="flex gap-2">
            <Button size="sm" onClick={() => void companionClient.showOverlay()}><Camera size={14} />{t("CompanionPanel.openOverlay")}</Button>
            <Button
              size="sm"
              variant="danger"
              onClick={() => void companionClient.emergencyStop().then(load).catch((reason) => setError(errorText(reason)))}
            ><Octagon size={14} />{t("CompanionPanel.emergencyStop")}</Button>
          </div>
        </div>
        <div className="mt-3 flex flex-wrap gap-2">
          {grants.filter((grant) => grant.active).length === 0 && <span className="text-xs text-faint">{t("CompanionPanel.noActiveCaptureGrants")}</span>}
          {grants.filter((grant) => grant.active).map((grant) => (
            <button
              key={grant.grantId}
              type="button"
              onClick={() => void companionClient.revoke(grant.grantId).then(load)}
              className="rounded-full border border-border bg-background px-2 py-1 text-xs text-muted hover:text-danger"
            >
              {wordFor(grant.kind)} · {t("CompanionPanel.revoke")}
            </button>
          ))}
        </div>
        <div className="mt-3 flex flex-col gap-2 border-t border-border pt-3 sm:flex-row sm:items-end">
          <label className="min-w-0 flex-1 text-xs text-muted">{t("CompanionPanel.globalOverlayShortcut")}
            <input
              className={`${INPUT} mt-1`}
              value={config.overlayShortcut}
              onChange={(event) => setConfig({ ...config, overlayShortcut: event.target.value })}
              placeholder={t("CompanionPanel.commandorcontrolShiftSpace")}
            />
          </label>
          <Button
            size="sm"
            variant="primary"
            disabled={busy !== null || !config.overlayShortcut.trim()}
            // One that was refused may still be, and the notice below says so.
            onClick={() => void saveConfig(config, refusal ? undefined : t("CompanionPanel.companionShortcutUpdatedActive"))}
          ><Save size={14} />{t("CompanionPanel.saveShortcut")}</Button>
        </div>
        <RefusedShortcutNotice className="mt-2" refusal={refusal} />
      </section>

      <DictateAnywhereCard />

      <TrayCard />

      <section className="rounded-lg border border-border bg-surface p-4">
        <div className="flex items-center gap-2"><Mic size={16} /><h3 className="text-sm font-semibold">{t("CompanionPanel.voiceTranscription")}</h3></div>
        <div className="mt-3 grid gap-3 md:grid-cols-2">
          <label className="text-xs text-muted">{t("CompanionPanel.backend")}
            <select className={`${INPUT} mt-1`} value={config.voice.backend} onChange={(event) => setConfig({ ...config, voice: { ...config.voice, backend: event.target.value as TranscriptionBackendKind } })}>
              <option value="local_whisper">{t("CompanionPanel.builtLocalWhisper")}</option>
              <option value="provider">{t("CompanionPanel.byokProvider")}</option>
              <option value="executable_extension">{t("CompanionPanel.executableExtension")}</option>
            </select>
          </label>
          <label className="text-xs text-muted">{t("CompanionPanel.language")}
            <input className={`${INPUT} mt-1`} value={config.voice.language} onChange={(event) => setConfig({ ...config, voice: { ...config.voice, language: event.target.value } })} />
          </label>
          {config.voice.backend === "local_whisper" ? (
            <div className="rounded-md border border-border bg-background p-3 text-xs text-muted md:col-span-2">
              {t("CompanionPanel.localTranscriptionBuiltLittleMonkey")}
            </div>
          ) : config.voice.backend === "provider" ? <>
            <label className="text-xs text-muted">{t("CompanionPanel.providerId")}
              <input className={`${INPUT} mt-1`} value={config.voice.providerId ?? ""} onChange={(event) => setConfig({ ...config, voice: { ...config.voice, providerId: event.target.value || null } })} placeholder="openai" />
            </label>
            <label className="text-xs text-muted">{t("CompanionPanel.transcriptionModel")}
              <input className={`${INPUT} mt-1`} value={config.voice.providerModel} onChange={(event) => setConfig({ ...config, voice: { ...config.voice, providerModel: event.target.value } })} />
            </label>
          </> : <>
            <CapabilityPicker
              label={t("CompanionPanel.executableSttCapability")}
              hint={t("CompanionPanel.onlyValidatedEnabledRunningHealthy")}
              capabilities={sttCapabilities}
              extensionId={config.voice.extensionId}
              capabilityId={config.voice.extensionCapabilityId}
              onSelect={(selected) => setConfig({
                ...config,
                voice: {
                  ...config.voice,
                  extensionId: selected?.extension_id ?? null,
                  extensionCapabilityId: selected?.capability_id ?? null,
                },
              })}
            />
          </>}
          <label className="text-xs text-muted">{t("CompanionPanel.speechSynthesis")}
            <select
              className={`${INPUT} mt-1`}
              value={config.voice.ttsBackend}
              onChange={(event) => setConfig({ ...config, voice: { ...config.voice, ttsBackend: event.target.value as SpeechBackendKind } })}
            >
              <option value="system">{t("CompanionPanel.machinesVoice")}</option>
              <option value="executable_extension">{t("CompanionPanel.executableExtension")}</option>
            </select>
          </label>
          <label className="text-xs text-muted">{t("CompanionPanel.voiceNameOptional")}
            <input className={`${INPUT} mt-1`} value={config.voice.ttsVoice ?? ""} onChange={(event) => setConfig({ ...config, voice: { ...config.voice, ttsVoice: event.target.value || null } })} />
          </label>
          {config.voice.ttsBackend === "executable_extension" && (
            <CapabilityPicker
              label={t("CompanionPanel.executableSpeechCapability")}
              hint={t("CompanionPanel.extensionReturnsAudioArtifactWrote")}
              capabilities={ttsCapabilities}
              extensionId={config.voice.ttsExtensionId}
              capabilityId={config.voice.ttsExtensionCapabilityId}
              onSelect={(selected) => setConfig({
                ...config,
                voice: {
                  ...config.voice,
                  ttsExtensionId: selected?.extension_id ?? null,
                  ttsExtensionCapabilityId: selected?.capability_id ?? null,
                },
              })}
            />
          )}
          <label className="text-xs text-muted">{t("CompanionPanel.liveCallVoice")}
            <select
              className={`${INPUT} mt-1`}
              value={config.voice.realtimeBackend}
              onChange={(event) => setConfig({ ...config, voice: { ...config.voice, realtimeBackend: event.target.value as SpeechBackendKind } })}
            >
              <option value="system">{t("CompanionPanel.transcribeSynthesizePerTurn")}</option>
              <option value="executable_extension">{t("CompanionPanel.executableRealtimeExtension")}</option>
            </select>
            <span className="mt-1 block text-faint">
              {t("CompanionPanel.livePhoneCallSessionNot")}
            </span>
          </label>
          {config.voice.realtimeBackend === "executable_extension" && (
            <CapabilityPicker
              label={t("CompanionPanel.executableRealtimeVoiceCapability")}
              hint={t("CompanionPanel.oneSandboxedSessionHeldOpen")}
              capabilities={realtimeCapabilities}
              extensionId={config.voice.realtimeExtensionId}
              capabilityId={config.voice.realtimeExtensionCapabilityId}
              onSelect={(selected) => setConfig({
                ...config,
                voice: {
                  ...config.voice,
                  realtimeExtensionId: selected?.extension_id ?? null,
                  realtimeExtensionCapabilityId: selected?.capability_id ?? null,
                },
              })}
            />
          )}
          <label className="flex items-end gap-2 pb-2 text-xs text-muted">
            <input type="checkbox" checked={config.voice.saveRawAudio} onChange={(event) => setConfig({ ...config, voice: { ...config.voice, saveRawAudio: event.target.checked } })} />{t("CompanionPanel.persistRawAudioArtifacts")}
          </label>
        </div>
        <div className="mt-3 flex gap-2">
          <Button
            size="sm"
            variant="primary"
            disabled={busy !== null
              || (config.voice.backend === "executable_extension" && (!config.voice.extensionId || !config.voice.extensionCapabilityId))
              || (config.voice.ttsBackend === "executable_extension" && (!config.voice.ttsExtensionId || !config.voice.ttsExtensionCapabilityId))
              || (config.voice.realtimeBackend === "executable_extension" && (!config.voice.realtimeExtensionId || !config.voice.realtimeExtensionCapabilityId))}
            onClick={() => void saveConfig(config)}
          ><Save size={14} />{t("CompanionPanel.saveVoiceSettings")}</Button>
          <Button size="sm" disabled={busy !== null} onClick={() => void transcribeFile()}><Play size={14} />{t("CompanionPanel.transcribeFile")}</Button>
          {busy?.startsWith("transcribe-") && <Button size="sm" variant="danger" onClick={() => void companionClient.cancelJob(busy)}>{t("CompanionPanel.cancel")}</Button>}
        </div>
        <label className="mt-3 flex items-center gap-2 text-xs text-muted">
          <input type="checkbox" checked={meetingMode} onChange={(event) => setMeetingMode(event.target.checked)} />
          {t("CompanionPanel.requestSpeakerSeparatedMeetingOutput")}
        </label>
        {transcript && <textarea className={`${INPUT} mt-3 min-h-24`} value={transcript} onChange={(event) => setTranscript(event.target.value)} aria-label={t("CompanionPanel.transcriptResult")} />}
      </section>

      <VoiceSettingsSection
        config={config}
        onChange={(voice) => setConfig({ ...config, voice })}
        onSave={saveConfig}
      />

      {status && <p role="status" className="text-xs text-success">{status}</p>}
      {error && <p role="alert" className="rounded-md border border-danger/40 bg-danger/10 p-3 text-xs text-danger">{shownError(error)}</p>}
    </div>
  );
}
