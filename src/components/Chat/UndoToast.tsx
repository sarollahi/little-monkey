import { useEffect, useState } from "react";
import { X } from "lucide-react";
import { useT } from "../../lib/i18n";
import { useSessionStore } from "../../store/sessionStore";
import { Button, IconButton } from "../ui";

const VISIBLE_MS = 10_000;

/** Offers to bring back a chat that was just deleted or cleared. */
export function UndoToast() {
  const { t } = useT();
  const undoable = useSessionStore((s) => s.undoableSession);
  const undo = useSessionStore((s) => s.undoSession);
  const forget = useSessionStore((s) => s.forgetUndoableSession);
  const [held, setHeld] = useState(false);

  useEffect(() => {
    if (!undoable || held) return;
    const timer = setTimeout(forget, VISIBLE_MS);
    return () => clearTimeout(timer);
  }, [undoable, held, forget]);
  // It can go away under the pointer, without an event for that.
  useEffect(() => { if (!undoable) setHeld(false); }, [undoable]);

  return (
    <div role="status" className="pointer-events-none fixed inset-x-0 top-14 z-50 flex justify-center px-4">
      {undoable && (
        <div
          onPointerEnter={() => setHeld(true)}
          onPointerLeave={() => setHeld(false)}
          onFocus={() => setHeld(true)}
          onBlur={() => setHeld(false)}
          className="pointer-events-auto flex max-w-md items-center gap-2 rounded-xl border border-border bg-surface py-1.5 pl-3 pr-1.5 text-sm text-foreground shadow-lg"
        >
          <span className="min-w-0 truncate">
            {t(undoable.kind === "deleted" ? "UndoToast.deleted" : "UndoToast.cleared", { title: undoable.session.title })}
          </span>
          <Button size="sm" variant="secondary" className="shrink-0" onClick={undo}>{t("UndoToast.undo")}</Button>
          <IconButton size="sm" variant="ghost" aria-label={t("UndoToast.dismiss")} title={t("UndoToast.dismiss")} onClick={forget}>
            <X size={13} />
          </IconButton>
        </div>
      )}
    </div>
  );
}
