/** Dictation into whatever app is in front. The state is kept by
 * `src-tauri/src/dictate_anywhere.rs`; its window records and shows it. */
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import { openMicrophone } from "./microphoneAccess";

export type DictatePhase = "idle" | "listening" | "writing" | "showing";

export interface DictateView {
  phase: DictatePhase;
  /** Counts the dictations. */
  number: number;
}

export type DictateWritten =
  | { outcome: "typed" | "silence" | "closed" }
  | { outcome: "notTyped"; text: string; problem: string };

export interface DictateConfig {
  enabled: boolean;
  shortcut: string;
}

export interface DictateSettings extends DictateConfig {
  /** Only the system can reserve a key here, so the user binds `command`. */
  needsCommand: boolean;
  command: string;
}

export const dictateAnywhere = {
  view: () => invoke<DictateView>("dictate_anywhere_view"),
  finish: () => invoke<void>("dictate_anywhere_finish"),
  close: () => invoke<void>("dictate_anywhere_close"),
  /** Makes room for a message, and lets the window be used. */
  show: () => invoke<void>("dictate_anywhere_show"),
  write: (number: number, audioBase64: string, mediaType: string) =>
    invoke<DictateWritten>("dictate_anywhere_write", { number, audioBase64, mediaType }),
  onChanged: (listener: () => void): Promise<UnlistenFn> => listen("dictate-anywhere://changed", listener),
  settings: () => invoke<DictateSettings>("dictate_anywhere_settings"),
  save: ({ enabled, shortcut }: DictateConfig) =>
    invoke<DictateSettings>("dictate_anywhere_save", { config: { enabled, shortcut } }),
};

export interface Recording {
  /** Ends it and returns what was recorded. */
  finish: () => Promise<Blob>;
  /** Ends it and drops what was recorded. */
  drop: () => void;
}

/** Records until told to stop. `onLevel` gets the loudness, from 0 to 1. */
export async function record(onLevel: (level: number) => void): Promise<Recording> {
  const stream = await openMicrophone({ audio: { echoCancellation: true, noiseSuppression: true }, video: false });
  const release = () => stream.getTracks().forEach((track) => track.stop());
  try {
    const mimeType = ["audio/webm;codecs=opus", "audio/webm"].find((type) => MediaRecorder.isTypeSupported(type));
    const recorder = new MediaRecorder(stream, mimeType ? { mimeType } : undefined);
    const chunks: Blob[] = [];
    recorder.ondataavailable = (event) => {
      if (event.data.size > 0) chunks.push(event.data);
    };
    const stopMeter = meter(stream, onLevel);
    const stop = () => {
      stopMeter();
      if (recorder.state !== "inactive") recorder.stop();
      release();
    };
    recorder.start(250);
    return {
      finish: () => new Promise((resolve, reject) => {
        recorder.onstop = () => resolve(new Blob(chunks, { type: recorder.mimeType || "audio/webm" }));
        recorder.onerror = () => reject(new Error("The recording failed"));
        stop();
      }),
      drop: stop,
    };
  } catch (error) {
    release();
    throw error;
  }
}

/** Only shows that something is heard, so a browser that cannot tell is fine. */
function meter(stream: MediaStream, onLevel: (level: number) => void): () => void {
  let context: AudioContext;
  try {
    context = new AudioContext();
  } catch {
    return () => {};
  }
  const analyser = context.createAnalyser();
  analyser.fftSize = 512;
  context.createMediaStreamSource(stream).connect(analyser);
  const samples = new Uint8Array(analyser.fftSize);
  const timer = window.setInterval(() => {
    analyser.getByteTimeDomainData(samples);
    let sum = 0;
    for (const sample of samples) sum += ((sample - 128) / 128) ** 2;
    // Speech is quiet as a number: about 0.02 to 0.2.
    onLevel(Math.min(1, Math.sqrt(sum / samples.length) * 5));
  }, 80);
  return () => {
    window.clearInterval(timer);
    void context.close().catch(() => undefined);
  };
}
