import { useEffect, useId, useState } from "react";
import { Mic, Save } from "lucide-react";

import { dictateAnywhere, type DictateConfig, type DictateSettings } from "../../lib/dictateAnywhere";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { useRefusedShortcut } from "../../lib/refusedShortcuts";
import { Button } from "../ui";
import { RefusedShortcutNotice } from "./RefusedShortcutNotice";

/** Turns on dictation into other apps and says how to start it. */
export function DictateAnywhereCard() {
  const { t } = useT();
  const id = useId();
  const [settings, setSettings] = useState<DictateSettings | null>(null);
  const [shortcut, setShortcut] = useState("");
  const [error, setError] = useState<string | null>(null);
  const refusal = useRefusedShortcut("dictation");

  const take = (next: DictateSettings) => {
    setSettings(next);
    setShortcut(next.shortcut);
    setError(null);
  };
  useEffect(() => {
    dictateAnywhere.settings().then(take, (reason) => setError(errorMessage(reason)));
  }, []);
  const save = (config: DictateConfig) =>
    dictateAnywhere.save(config).then(take, (reason) => setError(errorMessage(reason)));

  return (
    <section className="flex flex-col gap-3 rounded-lg border border-border bg-surface p-4">
      <h3 className="flex items-center gap-2 text-sm font-semibold"><Mic size={16} />{t("DictateSettings.title")}</h3>
      {settings && (
        <>
          <div className="flex items-start gap-2">
            <input
              id={id}
              type="checkbox"
              className="mt-0.5 accent-accent"
              aria-describedby={`${id}-description`}
              checked={settings.enabled}
              onChange={(event) => void save({ enabled: event.target.checked, shortcut: settings.shortcut })}
            />
            <div>
              <label htmlFor={id} className="block text-xs font-medium text-foreground">{t("DictateSettings.enable")}</label>
              <p id={`${id}-description`} className="mt-0.5 text-xs leading-relaxed text-muted">{t("DictateSettings.enableDescription")}</p>
            </div>
          </div>
          {settings.needsCommand ? (
            <p className="text-xs leading-relaxed text-muted">
              {t("DictateSettings.command")} <code className="select-all rounded bg-background px-1 py-0.5 text-foreground">{settings.command}</code>
            </p>
          ) : (
            <form
              className="flex flex-col gap-2 sm:flex-row sm:items-end"
              onSubmit={(event) => {
                event.preventDefault();
                void save({ enabled: settings.enabled, shortcut: shortcut.trim() });
              }}
            >
              <label className="min-w-0 flex-1 text-xs text-muted">{t("DictateSettings.shortcut")}
                <input
                  className="mt-1 w-full rounded-md border border-border bg-background px-2.5 py-2 text-sm text-foreground outline-none focus:ring-1 focus:ring-accent"
                  value={shortcut}
                  onChange={(event) => setShortcut(event.target.value)}
                  placeholder={t("DictateAnywhereCard.altShiftD")}
                />
              </label>
              <Button size="sm" type="submit" disabled={!shortcut.trim() || shortcut.trim() === settings.shortcut}>
                <Save size={14} />{t("DictateSettings.saveShortcut")}
              </Button>
            </form>
          )}
          {!settings.needsCommand && <RefusedShortcutNotice refusal={refusal} />}
        </>
      )}
      {error && <p role="alert" className="text-xs text-danger">{shownError(error)}</p>}
    </section>
  );
}
