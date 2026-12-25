import { useEffect, useId, useRef, useState } from "react";
import { Coffee } from "lucide-react";

import { errorMessage } from "../../lib/errors";
import { useT } from "../../lib/i18n";
import {
  keepAwakeStatus,
  setKeepAwakeMode,
  type KeepAwakeMode,
  type KeepAwakeStatus,
} from "../../lib/keepAwake";

/** "While working" starts and stops by itself, so an open card looks again. */
const REFRESH_INTERVAL_MS = 5_000;

const MODES: KeepAwakeMode[] = ["off", "whileWorking", "always"];

const DESCRIPTION_KEYS: Record<KeepAwakeMode, string> = {
  off: "KeepAwakeCard.offDescription",
  whileWorking: "KeepAwakeCard.whileWorkingDescription",
  always: "KeepAwakeCard.alwaysDescription",
};

/**
 * Whether this computer may fall asleep while an agent works.
 *
 * It sits with the scheduled tasks because that is where it matters most: a
 * sleeping computer runs none of them.
 */
export function KeepAwakeCard() {
  const { t } = useT();
  const group = useId();
  const [status, setStatus] = useState<KeepAwakeStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  // Counts requests, so that a slow answer to an old one cannot put back the
  // choice that a newer one has replaced.
  const latest = useRef(0);

  const run = async (request: () => Promise<KeepAwakeStatus>) => {
    const id = ++latest.current;
    try {
      const next = await request();
      if (id !== latest.current) return;
      setStatus(next);
      setError(null);
    } catch (cause) {
      if (id === latest.current) setError(errorMessage(cause));
    }
  };

  useEffect(() => {
    void run(keepAwakeStatus);
    const timer = setInterval(() => void run(keepAwakeStatus), REFRESH_INTERVAL_MS);
    return () => {
      clearInterval(timer);
      latest.current += 1;
    };
  }, []);

  const problem = error ?? status?.error ?? null;

  return (
    <section className="flex flex-col gap-2 rounded-lg border border-border bg-surface px-3 py-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h3 className="flex items-center gap-2 text-sm font-medium text-foreground">
          <Coffee size={14} className="shrink-0 text-muted" />
          {t("KeepAwakeCard.title")}
        </h3>
        {status && (
          <div
            role="radiogroup"
            aria-label={t("KeepAwakeCard.title")}
            className="flex flex-wrap gap-0.5 rounded-lg border border-border bg-surface-2 p-0.5"
          >
            {MODES.map((mode) => (
              <label key={mode} className="cursor-pointer">
                <input
                  type="radio"
                  name={group}
                  className="peer sr-only"
                  checked={status.mode === mode}
                  onChange={() => void run(() => setKeepAwakeMode(mode))}
                />
                <span className="block whitespace-nowrap rounded-md px-2.5 py-1 text-xs font-medium text-muted transition-colors hover:text-foreground peer-checked:bg-surface peer-checked:text-foreground peer-checked:shadow-sm peer-focus-visible:ring-2 peer-focus-visible:ring-accent">
                  {t(`KeepAwakeCard.${mode}`)}
                </span>
              </label>
            ))}
          </div>
        )}
      </div>
      {status && <p className="text-xs leading-5 text-muted">{t(DESCRIPTION_KEYS[status.mode])}</p>}
      {status?.active && (
        <p role="status" className="text-xs text-success">
          {t("KeepAwakeCard.active")}
        </p>
      )}
      {problem && (
        <p role="alert" className="text-xs text-danger">
          {t("KeepAwakeCard.failed", { error: problem })}
        </p>
      )}
    </section>
  );
}
