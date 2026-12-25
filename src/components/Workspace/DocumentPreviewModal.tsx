import { useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { X } from "lucide-react";

import { IconButton } from "../ui";
import { useT } from "../../lib/i18n";
import { DocumentPreview } from "./DocumentPreview";

/** The same preview in nearly the whole window. */
export function DocumentPreviewModal({ path, onClose }: { path: string; onClose: () => void }) {
  const { t } = useT();
  const dialog = useRef<HTMLDivElement>(null);

  useEffect(() => {
    dialog.current?.focus();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      onClose();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

  return createPortal(
    <div
      ref={dialog}
      tabIndex={-1}
      className="fixed inset-0 z-[100] flex items-center justify-center bg-black/35 p-4 outline-none"
      role="dialog"
      aria-modal="true"
      aria-label={path}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="flex h-full w-full max-w-6xl flex-col overflow-hidden rounded-2xl border border-border bg-background shadow-2xl">
        <div className="flex shrink-0 items-center gap-3 border-b border-border px-4 py-2">
          <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted">{path}</span>
          <IconButton size="sm" variant="ghost" onClick={onClose} aria-label={t("FileTree.closeButton")}>
            <X size={15} />
          </IconButton>
        </div>
        <div className="min-h-0 flex-1">
          <DocumentPreview path={path} />
        </div>
      </div>
    </div>,
    document.body,
  );
}
