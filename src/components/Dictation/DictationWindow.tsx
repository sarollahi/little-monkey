import { useEffect, useRef, useState } from "react";
import { Check, Copy, LoaderCircle, X } from "lucide-react";

import { blobToBase64 } from "../../lib/companionClient";
import { dictateAnywhere, record, type DictateView, type Recording } from "../../lib/dictateAnywhere";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import { Button, IconButton } from "../ui";

/** Ends a dictation that was forgotten. */
const LONGEST_RECORDING_MS = 5 * 60_000;
const SILENCE_SHOWN_MS = 1500;

type Shown =
  | { kind: "listening" | "writing" | "silence" }
  | { kind: "problem"; problem: string; text: string };

/**
 * The small window that listens while the user dictates into another app. It
 * follows the state in the backend, which a key press changes.
 */
export function DictationWindow() {
  const { t } = useT();
  const [shown, setShown] = useState<Shown | null>(null);
  const [copied, setCopied] = useState(false);
  const levelRef = useRef<HTMLSpanElement>(null);
  /** The latest state, for what is still under way when it changes. */
  const viewRef = useRef<DictateView>({ phase: "idle", number: 0 });
  const recordingRef = useRef<{ number: number; recording: Promise<Recording> } | null>(null);

  useEffect(() => {
    let disposed = false;
    let forgotten = 0;

    const fail = (number: number, problem: string, text = "") => {
      if (viewRef.current.number !== number) return;
      setCopied(false);
      setShown({ kind: "problem", problem, text });
      void dictateAnywhere.show().catch(() => undefined);
    };

    const write = async (number: number, recording: Promise<Recording>) => {
      const audio = await (await recording).finish();
      const written = await dictateAnywhere.write(number, await blobToBase64(audio), audio.type);
      if (written.outcome === "notTyped") fail(number, t("Dictate.notTyped", { problem: written.problem }), written.text);
      if (written.outcome === "silence" && viewRef.current.number === number) {
        setShown({ kind: "silence" });
        window.setTimeout(() => {
          if (viewRef.current.number === number) void dictateAnywhere.close();
        }, SILENCE_SHOWN_MS);
      }
    };

    const follow = async () => {
      const view = await dictateAnywhere.view();
      if (disposed) return;
      viewRef.current = view;
      const current = recordingRef.current;
      if (current && (current.number !== view.number || view.phase === "idle")) {
        recordingRef.current = null;
        void current.recording.then((recording) => recording.drop(), () => undefined);
      }
      window.clearTimeout(forgotten);
      if (view.phase === "listening" && recordingRef.current?.number !== view.number) {
        setShown({ kind: "listening" });
        const recording = record((level) => {
          levelRef.current?.style.setProperty("transform", `scale(${1 + level * 1.4})`);
        });
        recordingRef.current = { number: view.number, recording };
        recording.catch((reason) => fail(view.number, t("Dictate.microphoneFailed", { problem: errorMessage(reason) })));
        forgotten = window.setTimeout(() => void dictateAnywhere.finish(), LONGEST_RECORDING_MS);
      } else if (view.phase === "writing" && recordingRef.current) {
        const { number, recording } = recordingRef.current;
        recordingRef.current = null;
        setShown({ kind: "writing" });
        write(number, recording).catch((reason) => fail(number, t("Dictate.failed", { problem: errorMessage(reason) })));
      }
    };

    const changed = dictateAnywhere.onChanged(() => void follow());
    void changed.then(follow);
    return () => {
      disposed = true;
      window.clearTimeout(forgotten);
      void changed.then((stop) => stop());
    };
  }, [t]);

  const close = () => void dictateAnywhere.close();
  const copy = async (text: string) => {
    await navigator.clipboard.writeText(text);
    setCopied(true);
  };

  if (!shown) return null;
  if (shown.kind === "problem") {
    return (
      <main
        className="flex h-screen flex-col gap-2 border border-border bg-surface p-3 text-foreground"
        onKeyDown={(event) => event.key === "Escape" && close()}
      >
        <div className="flex items-start justify-between gap-2">
          <p role="alert" className="max-h-16 overflow-y-auto text-xs leading-relaxed text-danger">{shownError(shown.problem)}</p>
          <IconButton size="sm" autoFocus={!shown.text} aria-label={t("Dictate.close")} onClick={close}><X size={14} /></IconButton>
        </div>
        {shown.text && (
          <>
            <textarea
              readOnly
              aria-label={t("Dictate.text")}
              value={shown.text}
              className="min-h-0 flex-1 resize-none rounded-md border border-border bg-background p-2 text-sm outline-none focus:ring-1 focus:ring-accent"
            />
            <Button size="sm" variant="primary" autoFocus className="self-end" onClick={() => void copy(shown.text)}>
              {copied ? <Check size={14} /> : <Copy size={14} />}{copied ? t("Dictate.copied") : t("Dictate.copy")}
            </Button>
          </>
        )}
      </main>
    );
  }
  return (
    <main className="flex h-screen items-center gap-3 border border-border bg-surface px-4 text-foreground">
      {shown.kind === "writing"
        ? <LoaderCircle size={16} className="shrink-0 animate-spin text-muted" aria-hidden />
        : (
          <span aria-hidden className="flex h-4 w-4 shrink-0 items-center justify-center">
            <span ref={levelRef} className={`h-2.5 w-2.5 rounded-full transition-transform ${shown.kind === "listening" ? "bg-danger" : "bg-faint"}`} />
          </span>
        )}
      <p role="status" className="min-w-0 flex-1 truncate text-sm">{t(`Dictate.${shown.kind}`)}</p>
      {shown.kind === "listening" && (
        <Button size="sm" onClick={() => void dictateAnywhere.finish()}>{t("Dictate.done")}</Button>
      )}
      <IconButton size="sm" aria-label={t("Dictate.close")} onClick={close}><X size={14} /></IconButton>
    </main>
  );
}
