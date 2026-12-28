/**
 * Voice settings: the devices Talk uses, how it decides you stopped speaking,
 * whether anything listens on its own, and what the last hundred turns cost in
 * milliseconds.
 *
 * The wake word and always-listening are the two settings here that can make
 * a machine listen without anyone pressing anything, so they are the two that
 * are gated: a plain checkbox arms nothing, and the arming step spells out what
 * it turns on. The Rust side refuses the pair unless transcription is local, so
 * "always listening" can never quietly mean "always uploading".
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import { openMicrophone } from "../../lib/microphoneAccess";
import { AlertTriangle, Gauge, Mic, Radio, Save, Trash2, Volume2 } from 'lucide-react';

import {
  blobToBase64,
  companionClient,
  realtimeVoiceClient,
  type CompanionConfig,
  type RealtimeVoiceMetricsSnapshot,
  type RealtimeVoiceStatus,
  type TranscriptionBackendKind,
  type VoiceConfig,
} from '../../lib/companionClient';
import { dictationClient, type DictationCapabilities } from '../../lib/dictationClient';
import { errorMessage } from '../../lib/errors';
import { Phrase } from "../ui";
import { useT, shownError } from '../../lib/i18n';
import '../../lib/i18n/settingsTexts';
import {
  BoundedPcmQueue,
  PCM_CAPTURE_WORKLET_URL,
  StreamingLinearResampler,
  base64AudioBlob,
} from '../../lib/talkAudio';
import {
  latencySummary,
  talkClient,
  type TalkMetricsSnapshot,
  type TranscriptionLanguage,
  type TranscriptionModel,
  type WakeWordRuntimeStatus,
} from '../../lib/talkClient';
import { talkPlayer } from '../../lib/talkPlayback';
import { Button } from '../ui';
import "../../lib/i18n/settingsTexts";

/** Download size, in the units the choice is actually weighed in. */
function formatModelSize(bytes: number): string {
  const mb = bytes / 1_000_000;
  return mb >= 1_000 ? `${(mb / 1_000).toFixed(1)} GB` : `${Math.round(mb)} MB`;
}

const INPUT =
  'w-full rounded-md border border-border bg-background px-2.5 py-2 text-sm text-foreground outline-none focus:ring-1 focus:ring-accent';

/** How long the microphone test records before playing itself back. */
const MIC_TEST_MS = 3_000;
const WAKE_TEST_MS = 10_000;

/**
 * The transcription backend is chosen in “Voice and transcription” above, not
 * here — but it decides whether the wake word can be armed at all, so this
 * section has to be able to say which one is selected instead of asking the
 * operator to go and find out.
 */
const BACKEND_LABEL_KEYS: Record<TranscriptionBackendKind, string> = {
  local_whisper: 'VoiceSettingsSection.localWhisperCppOnThis',
  provider: 'VoiceSettingsSection.aByokProvider',
  executable_extension: 'VoiceSettingsSection.aSandboxedExecutableExtension',
};

export interface VoiceSettingsSectionProps {
  config: CompanionConfig;
  onChange: (voice: VoiceConfig) => void;
  onSave: (config: CompanionConfig, message?: string) => Promise<void>;
}

interface DeviceOption {
  deviceId: string;
  label: string;
}

export function VoiceSettingsSection({ config, onChange, onSave }: VoiceSettingsSectionProps) {
  const [inputs, setInputs] = useState<DeviceOption[]>([]);
  const [outputs, setOutputs] = useState<DeviceOption[]>([]);
  const [metrics, setMetrics] = useState<TalkMetricsSnapshot | null>(null);
  const [wakeStatus, setWakeStatus] = useState<WakeWordRuntimeStatus | null>(null);
  const [realtimeMetrics, setRealtimeMetrics] = useState<RealtimeVoiceMetricsSnapshot | null>(null);
  const [realtimeStatus, setRealtimeStatus] = useState<RealtimeVoiceStatus | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [dictationCapabilities, setDictationCapabilities] = useState<DictationCapabilities | null>(null);
  const clearedDictationLanguageRef = useRef<string | null>(null);
  /** Second step before always-listening arms. Reset whenever it is turned off. */
  const [confirmingAlwaysListening, setConfirmingAlwaysListening] = useState(false);

  const voice = config.voice;
  const { t } = useT();
  // The window's one player. A second element would be a second output, set
  // to the system default and deaf to this panel's picker — which is the exact
  // bug that put every clip on one path in the first place.
  const player = talkPlayer;
  const selectedDictationLanguage = dictationCapabilities?.languages.find(
    (language) => language.id === voice.dictationLanguage,
  );
  const supportsSelectedOnDevice = voice.dictationLanguage
    ? selectedDictationLanguage?.supportsOnDevice === true
    : dictationCapabilities?.supportsOnDevice === true;

  const loadDevices = useCallback(async () => {
    // Labels only exist after permission has been given once — an unlabelled
    // list is the honest state, not an error.
    const devices = await navigator.mediaDevices.enumerateDevices();
    const named = (kind: MediaDeviceKind) =>
      devices
        .filter((device) => device.kind === kind)
        .map((device, index) => ({
          deviceId: device.deviceId,
          label: device.label || t(kind === 'audioinput' ? "VoiceSettingsSection.microphone2" : "VoiceSettingsSection.speaker2", { index: index + 1 }),
        }));
    setInputs(named('audioinput'));
    setOutputs(named('audiooutput'));
  }, []);

  useEffect(() => {
    void loadDevices().catch((reason) => setError(errorMessage(reason)));
    void talkClient.metrics().then(setMetrics).catch(() => undefined);
    void realtimeVoiceClient.metrics().then(setRealtimeMetrics).catch(() => undefined);
    void realtimeVoiceClient.status().then(setRealtimeStatus).catch(() => undefined);
    void dictationClient.capabilities().then(setDictationCapabilities).catch(() => undefined);
  }, [loadDevices]);

  useEffect(() => {
    let active = true;
    const refresh = () => {
      void talkClient
        .wakeWordStatus()
        .then((status) => {
          if (active) setWakeStatus(status);
        })
        .catch(() => undefined);
    };
    refresh();
    const interval = window.setInterval(refresh, 2_000);
    return () => {
      active = false;
      window.clearInterval(interval);
    };
  }, []);

  useEffect(() => {
    const selected = voice.dictationLanguage;
    if (!selected || !dictationCapabilities) return;
    const available = dictationCapabilities.languages;
    if (available.length === 0 || !available.some((language) => language.id === selected)) {
      if (clearedDictationLanguageRef.current === selected) return;
      clearedDictationLanguageRef.current = selected;
      onChange({ ...voice, dictationLanguage: null });
    } else {
      clearedDictationLanguageRef.current = null;
    }
  }, [dictationCapabilities, onChange, voice.dictationLanguage]);

  const patch = (change: Partial<VoiceConfig>) => onChange({ ...voice, ...change });

  const testMicrophone = useCallback(async () => {
    setBusy('mic');
    setError(null);
    setNote(null);
    let stream: MediaStream | null = null;
    try {
      const grant = await companionClient.grant('microphone', 60_000, 'voice-settings-test');
      stream = await openMicrophone({
        audio: voice.inputDeviceId
          ? { deviceId: { exact: voice.inputDeviceId } }
          : true,
        video: false,
      });
      // Labels become readable once permission exists, so refresh the lists.
      await loadDevices();
      const recorder = new MediaRecorder(stream);
      const chunks: Blob[] = [];
      recorder.ondataavailable = (event) => {
        if (event.data.size > 0) chunks.push(event.data);
      };
      const recorded = new Promise<Blob>((resolve) => {
        recorder.onstop = () => resolve(new Blob(chunks, { type: recorder.mimeType || 'audio/webm' }));
      });
      recorder.start();
      await new Promise((resolve) => window.setTimeout(resolve, MIC_TEST_MS));
      recorder.stop();
      const blob = await recorded;
      const jobId = `mic-test-${crypto.randomUUID()}`;
      const result = await companionClient.transcribeAudio(
        grant.grantId,
        jobId,
        await blobToBase64(blob),
        blob.type,
      );
      setNote(
        result.text.trim()
          ? t("VoiceSettingsSection.heardVia", { text: result.text.trim(), backend: result.backend })
          : t("VoiceSettingsSection.microphoneRecordedBytesButFound", { size: blob.size, backend: result.backend }),
      );
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      stream?.getTracks().forEach((track) => track.stop());
      setBusy(null);
    }
  }, [loadDevices, voice.inputDeviceId]);

  const testSpeaker = useCallback(async () => {
    setBusy('speaker');
    setError(null);
    setNote(null);
    try {
      const jobId = `speaker-test-${crypto.randomUUID()}`;
      const speech = await talkClient.synthesize(
        jobId,
        'This is Little Monkey. If you can hear this, speech output is working.',
      );
      // The same player a conversation uses, so what this button proves is what
      // Talk will do — including the chosen output, and including falling back
      // to the system default where the browser cannot route at all.
      const played = await player.play(base64AudioBlob(speech.audioBase64, speech.mediaType));
      setNote(
        played
          ? t("VoiceSettingsSection.playedTestPhraseThroughSelected")
          : t("VoiceSettingsSection.outputRefusedPlayTestPhrase"),
      );
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(null);
    }
  }, [player, voice.outputDeviceId]);

  /** The operator is the only oracle for a false wake. Count it; keep nothing else. */
  const reportFalseTrigger = useCallback(async () => {
    setError(null);
    try {
      const status = await talkClient.wakeWordReportFalseTrigger();
      setWakeStatus(status);
      setNote(
        t(status.falseTriggerReports === 1 ? "VoiceSettingsSection.recordedFalseTriggerReportedSession" : "VoiceSettingsSection.recordedFalseTriggersReportedSession", { falseTriggerReports: status.falseTriggerReports }),
      );
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }, [setError, setNote]);

  const testWakeWord = useCallback(async () => {
    setBusy('wake');
    setError(null);
    setNote(t("VoiceSettingsSection.listeningConfiguredWakeWord"));
    let stream: MediaStream | null = null;
    let context: AudioContext | null = null;
    let source: MediaStreamAudioSourceNode | null = null;
    let worklet: AudioWorkletNode | null = null;
    let wakeSessionId: string | null = null;
    let grantId: string | null = null;
    let timeoutId: number | null = null;
    try {
      await onSave(config, t("VoiceSettingsSection.wakeWordSettingsSavedProduction"));
      const grant = await companionClient.grant('microphone', 60_000, 'wake-word-test');
      grantId = grant.grantId;
      stream = await openMicrophone({
        audio: voice.inputDeviceId ? { deviceId: { exact: voice.inputDeviceId } } : true,
        video: false,
      });
      context = new AudioContext();
      if (context.state === 'suspended') await context.resume();
      if (!context.audioWorklet || typeof AudioWorkletNode === 'undefined') {
        throw new Error(t("VoiceSettingsSection.webviewDoesNotSupportRequired"));
      }
      await context.audioWorklet.addModule(PCM_CAPTURE_WORKLET_URL);
      worklet = new AudioWorkletNode(context, 'little-monkey-pcm-capture', {
        numberOfInputs: 1,
        numberOfOutputs: 0,
        channelCount: 1,
      });
      source = context.createMediaStreamSource(stream);
      source.connect(worklet);
      const started = await talkClient.wakeWordStart(grantId);
      wakeSessionId = started.sessionId;
      setWakeStatus(started.status);
      const resampler = new StreamingLinearResampler(16_000);
      const queue = new BoundedPcmQueue(3_200);
      let pushing = false;
      let settled = false;
      let resolveDetected!: () => void;
      let rejectDetected!: (reason: unknown) => void;
      const detected = new Promise<void>((resolve, reject) => {
        resolveDetected = resolve;
        rejectDetected = reject;
      });
      const pump = async (): Promise<void> => {
        if (pushing || settled || !grantId || !wakeSessionId) return;
        const frame = queue.take();
        if (frame.length === 0) return;
        pushing = true;
        try {
          const result = await talkClient.wakeWordPush(grantId, wakeSessionId, frame);
          if (result) {
            settled = true;
            resolveDetected();
          }
        } catch (reason) {
          settled = true;
          rejectDetected(reason);
        } finally {
          pushing = false;
          if (!settled && queue.length > 0) void pump();
        }
      };
      worklet.port.onmessage = (event: MessageEvent<Float32Array | ArrayBuffer>) => {
        const raw = event.data instanceof Float32Array ? event.data : new Float32Array(event.data);
        const pcm = resampler.process(raw, context?.sampleRate ?? 16_000);
        if (pcm.length === 0) return;
        queue.enqueue(pcm);
        void pump();
      };
      const timedOut = new Promise<never>((_, reject) => {
        timeoutId = window.setTimeout(
          () => reject(new Error(t("VoiceSettingsSection.noWakeWordWasDetected"))),
          WAKE_TEST_MS,
        );
      });
      await Promise.race([detected, timedOut]);
      setNote(t("VoiceSettingsSection.wakeWordDetectedProductionLocal"));
    } catch (reason) {
      setError(errorMessage(reason));
      setNote(null);
    } finally {
      if (timeoutId !== null) window.clearTimeout(timeoutId);
      if (wakeSessionId) await talkClient.wakeWordStop(wakeSessionId).catch(() => false);
      worklet?.port.close();
      worklet?.disconnect();
      source?.disconnect();
      stream?.getTracks().forEach((track) => track.stop());
      if (context) await context.close().catch(() => undefined);
      if (grantId) await companionClient.revoke(grantId).catch(() => false);
      void talkClient.wakeWordStatus().then(setWakeStatus).catch(() => undefined);
      setBusy(null);
    }
  }, [config, onSave, voice.inputDeviceId]);

  const localOnly = voice.backend === 'local_whisper';
  const wakeAvailable = wakeStatus?.available === true && wakeStatus.local;
  /** Wake listening left armed under a backend that cannot have it: the
   * checkbox that turns it off is disabled by the same condition, so without a
   * way out of this the whole configuration becomes unsaveable. */
  const armedElsewhere = !localOnly && (voice.wakePhraseEnabled || voice.alwaysListening);
  const [transcriptionLanguages, setTranscriptionLanguages] = useState<TranscriptionLanguage[]>([
    { id: 'auto', label: t("VoiceSettingsSection.detectAutomatically") },
  ]);
  const [models, setModels] = useState<TranscriptionModel[]>([]);
  const [installing, setInstalling] = useState<string | null>(null);
  const [modelError, setModelError] = useState<string | null>(null);
  const refreshModels = useCallback(() => {
    void talkClient
      .models()
      .then((list) => {
        if (Array.isArray(list)) setModels(list);
      })
      .catch(() => undefined);
  }, []);
  useEffect(refreshModels, [refreshModels]);

  /** Choosing a model that is not here yet downloads it now, rather than
   * stalling the first thing the operator says afterwards. */
  const chooseModel = useCallback(
    async (modelId: string) => {
      setModelError(null);
      patch({ transcriptionModel: modelId });
      if (models.find((model) => model.id === modelId)?.installed) return;
      setInstalling(modelId);
      try {
        await talkClient.installModel(modelId);
        refreshModels();
      } catch (reason) {
        setModelError(errorMessage(reason));
      } finally {
        setInstalling(null);
      }
    },
    [models, patch, refreshModels],
  );
  useEffect(() => {
    // Whisper's own table, so this list cannot drift from what the model honours.
    // Keep the built-in default unless a real list comes back: a backend
    // without this command answers null, and "Detect automatically" alone is a
    // working control while a missing list is a blank one.
    void talkClient
      .languages()
      .then((list) => {
        if (Array.isArray(list) && list.length > 0) setTranscriptionLanguages(list);
      })
      .catch(() => undefined);
  }, []);
  const stt = metrics ? latencySummary(metrics.metrics, 'sttMs') : null;
  const firstToken = metrics ? latencySummary(metrics.metrics, 'modelFirstTokenMs') : null;
  const firstAudio = metrics ? latencySummary(metrics.metrics, 'ttsFirstAudioMs') : null;
  const endToEnd = metrics ? latencySummary(metrics.metrics, 'endToEndMs') : null;
  const latestRealtime = realtimeMetrics?.metrics[realtimeMetrics.metrics.length - 1] ?? null;

  return (
    <section className="rounded-lg border border-border bg-surface p-4">
      <div className="flex items-center gap-2">
        <Mic size={16} />
        <h3 className="text-sm font-semibold">{t("VoiceSettingsSection.talk")}</h3>
      </div>
      <p className="mt-1 text-xs text-muted">
        {t("VoiceSettingsSection.chooseClassicSpeechPipelineOne")}
      </p>
      <p className="mt-1 text-[11px] text-faint">
        {(voice.engineKind ?? 'pipeline') === 'pipeline'
          ? <>{t("VoiceSettingsSection.transcriptionRunsThroughChosenUnder", { backend: t(BACKEND_LABEL_KEYS[voice.backend]) })}</>
          : <>{t("VoiceSettingsSection.realtimeUsesNativeAudioAudio")}</>}
      </p>

      <div className="mt-4 rounded-md border border-border p-3">
        <h4 className="text-xs font-semibold">{t("VoiceSettingsSection.voiceMode")}</h4>
        <div className="mt-2 grid gap-2 sm:grid-cols-2">
          <label className={`rounded-md border p-3 text-xs ${(voice.engineKind ?? 'pipeline') === 'pipeline' ? 'border-accent bg-accent/5' : 'border-border'}`}>
            <input
              className="mr-2"
              type="radio"
              name="voice-engine"
              checked={(voice.engineKind ?? 'pipeline') === 'pipeline'}
              onChange={() => patch({ engineKind: 'pipeline' })}
            />
            <span className="font-medium">{t("VoiceSettingsSection.classicPipeline")}</span>
            <span className="mt-1 block text-[11px] text-faint">{t("VoiceSettingsSection.microphoneVadTranscriptionNormalAgent")}</span>
          </label>
          <label className={`rounded-md border p-3 text-xs ${voice.engineKind === 'realtime' ? 'border-accent bg-accent/5' : 'border-border'}`}>
            <input
              className="mr-2"
              type="radio"
              name="voice-engine"
              checked={voice.engineKind === 'realtime'}
              onChange={() => {
                setConfirmingAlwaysListening(false);
                patch({ engineKind: 'realtime', wakePhraseEnabled: false, alwaysListening: false });
              }}
            />
            <span className="font-medium">{t("VoiceSettingsSection.realtimeWebrtc")}</span>
            <span className="mt-1 block text-[11px] text-faint">{t("VoiceSettingsSection.directLiveAudioSessionDoes")}</span>
          </label>
        </div>
      </div>

      {voice.engineKind === 'realtime' && (
        <div className="mt-4 rounded-md border border-warning/40 bg-warning/5 p-3">
          <div className="flex items-center gap-2">
            <AlertTriangle size={14} />
            <h4 className="text-xs font-semibold">{t("VoiceSettingsSection.realtimeProvider")}</h4>
            <span className={`ml-auto text-[11px] ${realtimeStatus?.configured ? 'text-success' : 'text-warning'}`}>
              {voice.realtimeProviderId === 'loopback'
                ? t("VoiceSettingsSection.loopbackTestPeerNoProvider")
                : realtimeStatus?.configured ? t("VoiceSettingsSection.activeKeyOsKeychain", { activeSessions: realtimeStatus.activeSessions }) : t("VoiceSettingsSection.openaiKeyRequired")}
            </span>
          </div>
          {/* The privacy claim below is only true of the real provider, so the
              loopback peer states its own terms rather than borrowing them. */}
          <p className="mt-1 text-[11px] text-faint">
            {voice.realtimeProviderId === 'loopback'
              ? t("VoiceSettingsSection.nothingLeavesMachineAudioAnswered")
              : t("VoiceSettingsSection.duringActiveSessionMicrophoneAudio")}
          </p>
          <p className="mt-1 text-[11px] text-faint">
            {t("VoiceSettingsSection.capabilitiesAudioOutInputAssistant")}
          </p>
          <div className="mt-3 grid gap-3 sm:grid-cols-2">
            <label className="text-xs text-muted">{t("VoiceSettingsSection.provider")}
              <select
                className={`${INPUT} mt-1`}
                value={voice.realtimeProviderId ?? 'openai'}
                onChange={(event) => patch({ realtimeProviderId: event.target.value as VoiceConfig['realtimeProviderId'] })}
              >
                <option value="openai">{t("VoiceSettingsSection.openaiFixedOfficialOrigin")}</option>
                <option value="loopback">{t("VoiceSettingsSection.loopbackTestPeerLocalNot")}</option>
              </select>
              <span className="mt-1 block text-[11px] text-faint">
                {t("VoiceSettingsSection.loopbackPeerTestingAudioRouting")}
              </span>
            </label>
            <label className="text-xs text-muted">{t("VoiceSettingsSection.model")}
              <input className={`${INPUT} mt-1`} value={voice.realtimeModel ?? 'gpt-realtime-2.1'} maxLength={128} onChange={(event) => patch({ realtimeModel: event.target.value })} />
            </label>
            <label className="text-xs text-muted">{t("VoiceSettingsSection.voice")}
              <select className={`${INPUT} mt-1`} value={voice.realtimeVoice ?? 'marin'} onChange={(event) => patch({ realtimeVoice: event.target.value })}>
                {['marin', 'cedar', 'alloy', 'ash', 'ballad', 'coral', 'echo', 'sage', 'shimmer', 'verse'].map((value) => <option key={value} value={value}>{value}</option>)}
              </select>
            </label>
            <label className="text-xs text-muted">{t("VoiceSettingsSection.turnDetection")}
              <select className={`${INPUT} mt-1`} value={voice.realtimeTurnDetection ?? 'semantic_vad'} onChange={(event) => patch({ realtimeTurnDetection: event.target.value as VoiceConfig['realtimeTurnDetection'] })}>
                <option value="semantic_vad">{t("VoiceSettingsSection.semanticVad")} · {t("VoiceSettingsSection.automaticInterruption")}</option>
                <option value="manual">{t("VoiceSettingsSection.pushTalk")}</option>
              </select>
            </label>
          </div>
          <div className="mt-3 grid gap-3 sm:grid-cols-2">
            <label className="text-xs text-muted">{t("VoiceSettingsSection.microphone")}
              <select className={`${INPUT} mt-1`} value={voice.inputDeviceId ?? ''} onChange={(event) => patch({ inputDeviceId: event.target.value || null })}>
                <option value="">{t("VoiceSettingsSection.systemDefault")}</option>
                {inputs.map((device) => <option key={device.deviceId} value={device.deviceId}>{device.label}</option>)}
              </select>
            </label>
            <label className="text-xs text-muted">{t("VoiceSettingsSection.speaker")}
              <select className={`${INPUT} mt-1`} value={voice.outputDeviceId ?? ''} onChange={(event) => { const chosen = event.target.value || null; void player.setOutput(chosen); patch({ outputDeviceId: chosen }); }}>
                <option value="">{t("VoiceSettingsSection.systemDefault")}</option>
                {outputs.map((device) => <option key={device.deviceId} value={device.deviceId}>{device.label}</option>)}
              </select>
            </label>
          </div>
          <div className="mt-3 flex items-center gap-2 text-[11px] text-faint">
            <Gauge size={13} />
            <span>{realtimeMetrics ? t("VoiceSettingsSection.realtimeSessionsInterruptedReconnects", { count: realtimeMetrics.metrics.length, interruptCount: realtimeMetrics.interruptCount, reconnectCount: realtimeMetrics.reconnectCount }) : t("VoiceSettingsSection.realtimeMetricsLoading")}</span>
            <Button
              className="ml-auto"
              size="sm"
              disabled={!realtimeMetrics?.metrics.length}
              onClick={() => void realtimeVoiceClient.clearMetrics().then(() => realtimeVoiceClient.metrics()).then(setRealtimeMetrics).catch((reason) => setError(errorMessage(reason)))}
            ><Trash2 size={13} />{t("VoiceSettingsSection.clearRealtimeMetrics")}</Button>
          </div>
          {latestRealtime && (
            <dl className="mt-2 grid gap-1 text-[11px] sm:grid-cols-2">
              {[
                [t("VoiceSettingsSection.connect"), latestRealtime.connectionMs],
                [t("VoiceSettingsSection.firstRecognizedSpeech"), latestRealtime.firstRecognizedSpeechMs],
                [t("VoiceSettingsSection.firstModelEvent"), latestRealtime.firstModelEventMs],
                [t("VoiceSettingsSection.firstOutputAudio"), latestRealtime.firstAudioMs],
                [t("VoiceSettingsSection.endEnd"), latestRealtime.endToEndMs],
              ].map(([label, value]) => (
                <div key={String(label)} className="flex justify-between gap-2">
                  <dt className="text-muted">{String(label)}</dt>
                  <dd className="tabular-nums">{typeof value === 'number' ? t("VoiceSettingsSection.ms", { value }) : '—'}</dd>
                </div>
              ))}
              <div className="flex justify-between gap-2"><dt className="text-muted">{t("VoiceSettingsSection.toolRoundTrips")}</dt><dd>{latestRealtime.toolRoundTripMs.length}</dd></div>
              <div className="flex justify-between gap-2"><dt className="text-muted">{t("VoiceSettingsSection.outputUnderruns")}</dt><dd>{latestRealtime.outputUnderruns}</dd></div>
              <div className="flex justify-between gap-2"><dt className="text-muted">{t("VoiceSettingsSection.providerTokens")}</dt><dd>{t("VoiceSettingsSection.in", { inputTokens: latestRealtime.inputTokens })} · {t("VoiceSettingsSection.out", { outputTokens: latestRealtime.outputTokens })}</dd></div>
            </dl>
          )}
        </div>
      )}

      <div className="mt-4 rounded-md border border-border p-3">
        <div className="flex items-center gap-2">
          <Mic size={14} />
          <h4 className="text-xs font-semibold">{t('VoiceSettings.composerDictation')}</h4>
        </div>
        <p className="mt-1 text-[11px] text-faint">
          {t('VoiceSettings.composerDictationDescription')}
        </p>
        <div className="mt-3 grid gap-3 sm:grid-cols-2">
          <label className="text-xs text-muted">
            {t('VoiceSettings.recognition')}
            <select className={`${INPUT} mt-1`} value="native" disabled>
              <option value="native">{t('VoiceSettings.systemSpeechRecognition')}</option>
            </select>
          </label>
          <label className="text-xs text-muted">
            {t('VoiceSettings.language')}
            <select
              className={`${INPUT} mt-1`}
              value={voice.dictationLanguage ?? ''}
              onChange={(event) => patch({ dictationLanguage: event.target.value || null })}
            >
              <option value="">{t('VoiceSettings.systemDefault')}</option>
              {dictationCapabilities?.languages.map((language) => (
                <option key={language.id} value={language.id}>{language.label}</option>
              ))}
            </select>
          </label>
        </div>
        {dictationCapabilities?.platform === 'macos' && (
          <label className="mt-3 flex items-start gap-2 text-xs text-muted">
            <input
              className="mt-0.5"
              type="checkbox"
              checked={voice.dictationRequireOnDevice}
              disabled={!supportsSelectedOnDevice}
              onChange={(event) => patch({ dictationRequireOnDevice: event.target.checked })}
            />
            <span>
              {t('VoiceSettings.requireOnDevice')}
              {!supportsSelectedOnDevice && (
                <span className="mt-1 block text-[11px] text-faint">{t('VoiceSettings.onDeviceUnavailable')}</span>
              )}
            </span>
          </label>
        )}
        {dictationCapabilities && !dictationCapabilities.supported && (
          <p className="mt-2 text-[11px] text-warning">{t('VoiceSettings.speechRecognitionUnavailable')}</p>
        )}
      </div>

      {(voice.engineKind ?? 'pipeline') === 'pipeline' && (
        <>
      <p className="mt-4 text-xs font-semibold">{t("VoiceSettingsSection.classicPipelineSettings")}</p>
      <label className="mt-3 block text-xs text-muted">
        {t("VoiceSettingsSection.agentModelRoute")}
        <select className={`${INPUT} mt-1`} value="session" disabled>
          <option value="session">{t("VoiceSettingsSection.sessionsOrdinarySelectedChatModel")}</option>
        </select>
        <span className="mt-1 block text-[11px] text-faint">{t("VoiceSettingsSection.voiceTypedTurnsShareSame")}</span>
      </label>
      <label className="mt-3 block text-xs text-muted">
        {t("VoiceSettingsSection.transcriptionModel")}
        <select
          className={`${INPUT} mt-1`}
          value={voice.transcriptionModel || 'base'}
          disabled={installing !== null}
          onChange={(event) => void chooseModel(event.target.value)}
        >
          {models.map((model) => (
            <option key={model.id} value={model.id}>
              {model.label} · {formatModelSize(model.bytes)}
              {model.installed ? '' : t("VoiceSettingsSection.downloads")}
            </option>
          ))}
        </select>
        <span className="mt-1 block text-[11px] text-faint">
          {installing
            ? t("VoiceSettingsSection.downloadingVerifiedAgainstPublishedCheck", { installing })
            : t("VoiceSettingsSection.biggerModelHearsNamesAccents")}
        </span>
        {modelError && (
          <span role="alert" className="mt-1 block text-[11px] text-danger">
            {shownError(modelError)}
          </span>
        )}
      </label>

      <label className="mt-3 block text-xs text-muted">
        {t("VoiceSettingsSection.spokenLanguage")}
        <select
          className={`${INPUT} mt-1`}
          value={voice.language || 'auto'}
          onChange={(event) => patch({ language: event.target.value })}
        >
          {transcriptionLanguages.map((language) => (
            <option key={language.id} value={language.id}>
              {language.label}
            </option>
          ))}
        </select>
        <span className="mt-1 block text-[11px] text-faint">
          {t("VoiceSettingsSection.automaticDetectionDecidesAudioOne")}
        </span>
      </label>

      <div className="mt-3 grid gap-3 sm:grid-cols-2">
        <label className="text-xs text-muted">
          {t("VoiceSettingsSection.microphone")}
          <select
            className={`${INPUT} mt-1`}
            value={voice.inputDeviceId ?? ''}
            onChange={(event) => patch({ inputDeviceId: event.target.value || null })}
          >
            <option value="">{t("VoiceSettingsSection.systemDefault")}</option>
            {inputs.map((device) => (
              <option key={device.deviceId} value={device.deviceId}>
                {device.label}
              </option>
            ))}
          </select>
        </label>
        <label className="text-xs text-muted">
          {t("VoiceSettingsSection.speaker")}
          <select
            className={`${INPUT} mt-1`}
            value={voice.outputDeviceId ?? ''}
            // Synchronous on purpose: the change event is the user gesture
            // WebKit requires for `setSinkId`, and one await spends it.
            onChange={(event) => {
              const chosen = event.target.value || null;
              void player.setOutput(chosen);
              patch({ outputDeviceId: chosen });
            }}
          >
            <option value="">{t("VoiceSettingsSection.systemDefault")}</option>
            {outputs.map((device) => (
              <option key={device.deviceId} value={device.deviceId}>
                {device.label}
              </option>
            ))}
          </select>
        </label>
        <label className="text-xs text-muted">
          {t("VoiceSettingsSection.speechBackend")}
          <select
            className={`${INPUT} mt-1`}
            value={voice.ttsBackend}
            onChange={(event) => patch({ ttsBackend: event.target.value as VoiceConfig['ttsBackend'] })}
          >
            <option value="system">{t("VoiceSettingsSection.machinesSystemVoice")}</option>
          </select>
        </label>
        <div className="flex items-end gap-2">
          <Button size="sm" disabled={busy !== null} onClick={() => void testMicrophone()}>
            <Mic size={14} />
            {busy === 'mic' ? t("VoiceSettingsSection.listening") : t("VoiceSettingsSection.testMicrophone")}
          </Button>
          <Button size="sm" disabled={busy !== null} onClick={() => void testSpeaker()}>
            <Volume2 size={14} />
            {t("VoiceSettingsSection.testSpeaker")}
          </Button>
        </div>
      </div>

      <div className="mt-4 grid gap-3 sm:grid-cols-3">
        <label className="text-xs text-muted">
          {t("VoiceSettingsSection.minimumSpeechMs")}
          <input
            className={`${INPUT} mt-1`}
            type="number"
            min={50}
            max={2000}
            step={10}
            value={voice.vadMinSpeechMs}
            onChange={(event) => patch({ vadMinSpeechMs: Number(event.target.value) })}
          />
          <span className="mt-1 block text-[11px] text-faint">
            {t("VoiceSettingsSection.howLongSoundMustLast")}
          </span>
        </label>
        <label className="text-xs text-muted">
          {t("VoiceSettingsSection.endSpeechSilenceMs")}
          <input
            className={`${INPUT} mt-1`}
            type="number"
            min={400}
            max={2000}
            step={50}
            value={voice.vadSilenceMs}
            onChange={(event) => patch({ vadSilenceMs: Number(event.target.value) })}
          />
          <span className="mt-1 block text-[11px] text-faint">
            {t("VoiceSettingsSection.raiseIfTalkCutsOff")}
          </span>
        </label>
        <label className="text-xs text-muted">
          {t("VoiceSettingsSection.longestUtteranceMs")}
          <input
            className={`${INPUT} mt-1`}
            type="number"
            min={1000}
            max={90000}
            step={1000}
            value={voice.vadMaxUtteranceMs}
            onChange={(event) => patch({ vadMaxUtteranceMs: Number(event.target.value) })}
          />
          <span className="mt-1 block text-[11px] text-faint">
            {t("VoiceSettingsSection.monologueAnsweredPointRatherThan")}
          </span>
        </label>
      </div>

      <div className="mt-4 rounded-md border border-border p-3">
        <div className="flex items-center gap-2">
          <Radio size={14} className={wakeStatus?.acceptingAudio ? 'animate-pulse text-danger' : ''} />
          <h4 className="text-xs font-semibold">{t("VoiceSettingsSection.wakeWord")}</h4>
          {voice.alwaysListening && (
            <span className="rounded-full bg-danger/15 px-2 py-0.5 text-[11px] font-medium text-danger">
              {wakeStatus?.acceptingAudio ? t("VoiceSettingsSection.listeningNow") : t("VoiceSettingsSection.alwaysListeningEnabled")}
            </span>
          )}
          <span className="ml-auto rounded-full bg-success/15 px-2 py-0.5 text-[11px] font-medium text-success">
            {t("VoiceSettingsSection.local")} · {t("VoiceSettingsSection.offline")}
          </span>
        </div>
        <dl className="mt-2 grid gap-1 text-[11px] sm:grid-cols-2">
          <div className="flex justify-between gap-2">
            <dt className="text-muted">{t("VoiceSettingsSection.backend")}</dt>
            <dd>{wakeStatus?.backend === 'sherpa_onnx' ? 'sherpa-onnx' : (wakeStatus?.backend ?? t("VoiceSettingsSection.checking"))}</dd>
          </div>
          <div className="flex justify-between gap-2">
            <dt className="text-muted">{t("VoiceSettingsSection.modelRuntime")}</dt>
            <dd>
              {wakeStatus?.lastError
                ? t("VoiceSettingsSection.loadFailed")
                : wakeStatus?.available
                  ? (wakeStatus.loaded ? t("VoiceSettingsSection.loadedVerified") : t("VoiceSettingsSection.filesVerifiedRuntimeNotOpened"))
                  : t("VoiceSettingsSection.unavailable")}
            </dd>
          </div>
          <div className="flex justify-between gap-2 sm:col-span-2">
            <dt className="text-muted">{t("VoiceSettingsSection.pinnedRuntime")}</dt>
            <dd className="break-all text-right">{wakeStatus?.runtimeVersion ?? t("VoiceSettingsSection.checking")}</dd>
          </div>
          <div className="flex justify-between gap-2 sm:col-span-2">
            <dt className="text-muted">{t("VoiceSettingsSection.pinnedModel")}</dt>
            <dd className="break-all text-right">{wakeStatus?.modelId ?? t("VoiceSettingsSection.checking")}</dd>
          </div>
          <div className="flex justify-between gap-2">
            <dt className="text-muted">{t("VoiceSettingsSection.modelFiles")}</dt>
            <dd>{wakeStatus ? formatModelSize(wakeStatus.modelBytes) : t("VoiceSettingsSection.checking")}</dd>
          </div>
          <div className="flex justify-between gap-2">
            <dt className="text-muted">{t("VoiceSettingsSection.licenseMetadata")}</dt>
            <dd>{wakeStatus?.modelLicense ?? t("VoiceSettingsSection.checking")}</dd>
          </div>
          <div className="flex justify-between gap-2">
            <dt className="text-muted">{t("VoiceSettingsSection.inferenceFrame")}</dt>
            <dd className="tabular-nums">
              {wakeStatus?.averageInferenceMs == null
                ? t("VoiceSettingsSection.notMeasuredYet")
                : t("VoiceSettingsSection.msAverage", { averageInferenceMs: wakeStatus.averageInferenceMs.toFixed(1) })}
            </dd>
          </div>
          <div className="flex justify-between gap-2">
            <dt className="text-muted">{t("VoiceSettingsSection.droppedFrames")}</dt>
            <dd className="tabular-nums">{wakeStatus?.droppedFrames ?? 0}</dd>
          </div>
          <div className="flex justify-between gap-2">
            <dt className="text-muted" title={t("VoiceSettingsSection.wholeProcessCpuAcrossArmed")}>
              {t("VoiceSettingsSection.idleCpuWhileArmed")}
            </dt>
            <dd className="tabular-nums">
              {wakeStatus?.idleCpuPercent == null
                ? t("VoiceSettingsSection.notMeasuredYet")
                : `${wakeStatus.idleCpuPercent.toFixed(1)}%`}
            </dd>
          </div>
          <div className="flex justify-between gap-2">
            <dt className="text-muted" title={t("VoiceSettingsSection.residentGrowthMeasuredAcrossOne")}>
              {t("VoiceSettingsSection.residentModelMemory")}
            </dt>
            <dd>{wakeStatus?.modelMemoryBytes == null ? t("VoiceSettingsSection.notMeasuredYet") : formatModelSize(wakeStatus.modelMemoryBytes)}</dd>
          </div>
          <div className="flex justify-between gap-2">
            <dt className="text-muted">{t("VoiceSettingsSection.detections")}</dt>
            <dd className="tabular-nums">{wakeStatus?.detections ?? 0}</dd>
          </div>
          <div className="flex justify-between gap-2">
            <dt className="text-muted">{t("VoiceSettingsSection.falseTriggersReported")}</dt>
            <dd className="tabular-nums">{wakeStatus?.falseTriggerReports ?? 0}</dd>
          </div>
          <div className="flex justify-between gap-2 sm:col-span-2">
            <dt className="text-muted">{t("VoiceSettingsSection.measuredDetectionLatency")}</dt>
            <dd className="tabular-nums">
              {wakeStatus?.averageDetectionLatencyMs == null
                ? t("VoiceSettingsSection.notMeasuredYet")
                : t("VoiceSettingsSection.msAverage2", { averageDetectionLatencyMs: wakeStatus.averageDetectionLatencyMs.toFixed(1) })}
            </dd>
          </div>
        </dl>
        {wakeStatus && !wakeStatus.available && (
          <p role="alert" className="mt-2 text-[11px] text-danger">
            <Phrase text={t("VoiceSettingsSection.checksumVerifiedKwsModelMissing")} parts={{ command: <code>pnpm stage:wake-word</code> }} />
          </p>
        )}
        {wakeStatus?.lastError && (
          <p role="alert" className="mt-2 text-[11px] text-danger">
            {t("VoiceSettingsSection.nativeKwsError", { lastError: wakeStatus.lastError })}
          </p>
        )}
        {!localOnly && (
          <div className="mt-2 flex items-start gap-2 rounded border border-warning/40 bg-warning/10 p-2 text-[11px]">
            <AlertTriangle size={12} className="mt-0.5 shrink-0" />
            <div>
              {t("VoiceSettingsSection.wakeDetectionLocalOnlyTranscription", { backend: t(BACKEND_LABEL_KEYS[voice.backend]) })}
              {armedElsewhere && (
                <>
                  {t("VoiceSettingsSection.untilThenPairCannotSaved")}
                  <Button
                    className="mt-2"
                    size="sm"
                    onClick={() => {
                      setConfirmingAlwaysListening(false);
                      patch({ wakePhraseEnabled: false, alwaysListening: false });
                    }}
                  >
                    {t("VoiceSettingsSection.turnWakeListeningOff")}
                  </Button>
                </>
              )}
            </div>
          </div>
        )}
        <label className="mt-2 flex items-center gap-2 text-xs">
          <input
            type="checkbox"
            disabled={!localOnly || !wakeAvailable}
            checked={voice.wakePhraseEnabled}
            onChange={(event) => {
              const enabled = event.target.checked;
              setConfirmingAlwaysListening(false);
              patch({
                wakePhraseEnabled: enabled,
                alwaysListening: enabled ? voice.alwaysListening : false,
              });
            }}
          />
          {t("VoiceSettingsSection.enableLocalWakeWordGating")}
        </label>
        <span className="mt-1 block text-[11px] text-faint">
          {t("VoiceSettingsSection.appliesWhileTalkContinuousMode")}
        </span>
        <label className="mt-2 block text-xs text-muted">
          {t("VoiceSettingsSection.phrase")}
          <input
            className={`${INPUT} mt-1`}
            disabled={!voice.wakePhraseEnabled}
            value={voice.wakePhrase}
            maxLength={128}
            onChange={(event) => patch({ wakePhrase: event.target.value })}
          />
        </label>
        <label className="mt-2 block text-xs text-muted">
          {t("VoiceSettingsSection.sensitivity", { wakeWordSensitivity: voice.wakeWordSensitivity ?? 50 })}
          <input
            className="mt-1 w-full"
            type="range"
            min={0}
            max={100}
            step={1}
            disabled={!voice.wakePhraseEnabled}
            value={voice.wakeWordSensitivity ?? 50}
            onChange={(event) => patch({ wakeWordSensitivity: Number(event.target.value) })}
          />
          <span className="mt-1 block text-[11px] text-faint">
            {t("VoiceSettingsSection.higherDetectsMoreEasilyMay")}
          </span>
        </label>

        <div className="mt-3 flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            disabled={busy !== null || !voice.wakePhraseEnabled || !wakeAvailable}
            onClick={() => void testWakeWord()}
          >
            <Mic size={14} />
            {busy === 'wake' ? t("VoiceSettingsSection.listeningWakeWord") : t("VoiceSettingsSection.testWakeWord")}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={busy !== null || !voice.wakePhraseEnabled}
            onClick={() => void reportFalseTrigger()}
          >
            {t("VoiceSettingsSection.wasNotMe")}
          </Button>
        </div>
        <span className="mt-1 block text-[11px] text-faint">
          {t("VoiceSettingsSection.reportingFalseWakeKeepsCount")}
        </span>

        {voice.alwaysListening ? (
          <div className="mt-3 rounded border border-danger/40 bg-danger/10 p-2">
            <p className="text-[11px] text-danger">
              {t("VoiceSettingsSection.openingTalkKeepsMicrophoneActive")}
            </p>
            <Button
              className="mt-2"
              size="sm"
              variant="danger"
              onClick={() => {
                setConfirmingAlwaysListening(false);
                patch({ alwaysListening: false });
              }}
            >
              {t("VoiceSettingsSection.stopAlwaysListening")}
            </Button>
          </div>
        ) : confirmingAlwaysListening ? (
          <div className="mt-3 rounded border border-danger/40 bg-danger/10 p-2">
            <p className="text-[11px] text-danger">
              {t("VoiceSettingsSection.turningKeepsMicrophoneActiveWhenever")}
            </p>
            <div className="mt-2 flex gap-2">
              <Button
                size="sm"
                variant="danger"
                onClick={() => {
                  setConfirmingAlwaysListening(false);
                  patch({ alwaysListening: true });
                }}
              >
                {t("VoiceSettingsSection.yesListenContinuously")}
              </Button>
              <Button size="sm" onClick={() => setConfirmingAlwaysListening(false)}>
                {t("VoiceSettingsSection.cancel")}
              </Button>
            </div>
          </div>
        ) : (
          <Button
            className="mt-3"
            size="sm"
            disabled={!voice.wakePhraseEnabled || !wakeAvailable}
            onClick={() => setConfirmingAlwaysListening(true)}
          >
            <Radio size={14} />
            {t("VoiceSettingsSection.listenContinuously")}
          </Button>
        )}
      </div>

      <div className="mt-4 rounded-md border border-border p-3">
        <div className="flex items-center gap-2">
          <Gauge size={14} />
          <h4 className="text-xs font-semibold">{t("VoiceSettingsSection.latency")}</h4>
          <span className="text-[11px] text-faint">
            {metrics ? t("VoiceSettingsSection.turnsKept", { count: metrics.metrics.length }) : t("VoiceSettingsSection.loading")}
          </span>
          <Button
            className="ml-auto"
            size="sm"
            disabled={!metrics || metrics.metrics.length === 0}
            onClick={() => {
              void talkClient
                .clearMetrics()
                .then(setMetrics)
                .catch((reason) => setError(errorMessage(reason)));
            }}
          >
            <Trash2 size={13} />
            {t("VoiceSettingsSection.clear")}
          </Button>
        </div>
        <p className="mt-1 text-[11px] text-faint">
          {t("VoiceSettingsSection.durationsOnlyNoTranscriptNo")}
        </p>
        <dl className="mt-2 grid gap-2 text-[11px] sm:grid-cols-2">
          {[
            [t("VoiceSettingsSection.transcription"), stt],
            [t("VoiceSettingsSection.modelFirstToken"), firstToken],
            [t("VoiceSettingsSection.firstAudioOut"), firstAudio],
            [t("VoiceSettingsSection.endEnd"), endToEnd],
          ].map(([label, summary]) => (
            <div key={String(label)} className="flex justify-between gap-2">
              <dt className="text-muted">{String(label)}</dt>
              <dd className="tabular-nums">
                {summary && typeof summary === 'object'
                  ? t("VoiceSettingsSection.msMedianMsWorst", { median: summary.median, worst: summary.worst })
                  : '—'}
              </dd>
            </div>
          ))}
          <div className="flex justify-between gap-2">
            <dt className="text-muted">{t("VoiceSettingsSection.interrupted")}</dt>
            <dd className="tabular-nums">{metrics?.interruptCount ?? 0}</dd>
          </div>
          <div className="flex justify-between gap-2">
            <dt className="text-muted">{t("VoiceSettingsSection.fellBackText")}</dt>
            <dd className="tabular-nums">{metrics?.fallbackCount ?? 0}</dd>
          </div>
        </dl>
      </div>
        </>
      )}

      {note && <p className="mt-3 text-xs text-muted">{note}</p>}
      {error && (
        <p role="alert" className="mt-3 rounded-md border border-danger/40 bg-danger/10 p-2 text-xs text-danger">
          {shownError(error)}
        </p>
      )}

      <Button
        className="mt-4"
        size="sm"
        variant="primary"
        disabled={busy !== null}
        onClick={() => {
          void onSave(config, t("VoiceSettingsSection.talkSettingsSaved")).then(() =>
            talkClient.metrics().then(setMetrics).catch(() => undefined),
          );
        }}
      >
        <Save size={14} />
        {t("VoiceSettingsSection.saveTalkSettings")}
      </Button>
    </section>
  );
}
