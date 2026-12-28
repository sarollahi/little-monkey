import { useId } from "react";

import { useT } from "../../lib/i18n";
import { useTrayStore } from "../../lib/tray";

function Choice({ label, description, checked, disabled, onChange }: {
  label: string;
  description: string;
  checked: boolean;
  disabled: boolean;
  onChange: (checked: boolean) => void;
}) {
  const id = useId();
  return (
    <div className="flex items-start gap-2">
      <input
        id={id}
        type="checkbox"
        className="mt-0.5 accent-accent"
        aria-describedby={`${id}-description`}
        checked={checked}
        disabled={disabled}
        onChange={(event) => onChange(event.target.checked)}
      />
      <div className={disabled ? "opacity-60" : undefined}>
        <label htmlFor={id} className="block text-xs font-medium text-foreground">{label}</label>
        <p id={`${id}-description`} className="mt-0.5 text-xs leading-relaxed text-muted">{description}</p>
      </div>
    </div>
  );
}

/** The icon in the system tray, and what closing the window does. */
export function TrayCard() {
  const { t } = useT();
  const { showIcon, keepRunning, available, error, choose } = useTrayStore();
  const missing = available === false;
  return (
    <section className="flex flex-col gap-3 rounded-lg border border-border bg-surface p-4">
      <h3 className="text-sm font-semibold">{t("Tray.title")}</h3>
      <Choice
        label={t("Tray.showIcon")}
        description={t("Tray.showIconDescription")}
        checked={showIcon && !missing}
        disabled={missing}
        onChange={(checked) => choose({ showIcon: checked })}
      />
      <Choice
        label={t("Tray.keepRunning")}
        description={t("Tray.keepRunningDescription")}
        checked={keepRunning && showIcon && !missing}
        disabled={!showIcon || missing}
        onChange={(checked) => choose({ keepRunning: checked })}
      />
      {missing && <p className="text-xs text-muted">{t("Tray.unavailable")}</p>}
      {error && <p role="alert" className="text-xs text-danger">{t("Tray.failed", { error })}</p>}
    </section>
  );
}
