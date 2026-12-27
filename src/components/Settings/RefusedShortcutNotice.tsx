import { useT } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import type { RefusedShortcut } from "../../lib/refusedShortcuts";
import { acceleratorLabel } from "../../lib/shortcuts";

/** Says that a shortcut does nothing, and what to do instead. For the emergency
 * stop, which has no other keys to choose, `stopButton` names that way out. */
export function RefusedShortcutNotice({ refusal, stopButton, className = "" }: {
  refusal: RefusedShortcut | undefined;
  className?: string;
  stopButton?: "onThisPage" | "besideThis";
}) {
  const { t } = useT();
  if (!refusal) return null;
  const keys = acceleratorLabel(refusal.keys);
  const button = t("CompanionOverlay.emergencyStop");
  return (
    <div role="alert" className={`rounded-md border border-warning/50 bg-warning/10 px-3 py-2 text-xs leading-relaxed text-foreground ${className}`}>
      <p className="font-semibold">
        {refusal.taken ? t("RefusedShortcut.taken", { keys }) : t("RefusedShortcut.refused", { keys, reason: refusal.reason })}
      </p>
      <p className="mt-0.5">
        {stopButton === "onThisPage" ? t("RefusedShortcut.stopOnThisPage", { keys, button })
          : stopButton === "besideThis" ? t("RefusedShortcut.stopBesideThis", { keys, button })
          : t("RefusedShortcut.chooseAnother")}
      </p>
    </div>
  );
}
