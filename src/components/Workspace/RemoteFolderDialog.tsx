import { useEffect, useId, useState } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { X } from "lucide-react";

import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import { useSessionStore } from "../../store/sessionStore";
import { Button, IconButton } from "../ui";

const FIELD =
  "w-full rounded-md border border-border bg-surface px-2.5 py-1.5 text-sm text-foreground outline-none focus-visible:border-accent";

/** Chooses a folder on another computer for a chat that has not started. */
export function RemoteFolderDialog({ sessionId, onClose }: { sessionId: string; onClose: () => void }) {
  const { t } = useT();
  const id = useId();
  const [computers, setComputers] = useState<{ id: string; label: string }[] | null>(null);
  const [computer, setComputer] = useState("");
  const [path, setPath] = useState("");
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let closed = false;
    invoke<{ id: string; label: string }[]>("remote_computers").then(
      (found) => {
        if (closed) return;
        setComputers(found);
        setComputer(found[0]?.id ?? "");
      },
      (problem) => {
        if (!closed) setError(errorMessage(problem));
      },
    );
    return () => {
      closed = true;
    };
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [onClose]);

  const choose = async () => {
    const label = computers?.find((each) => each.id === computer)?.label ?? computer;
    setChecking(true);
    setError(null);
    try {
      const { folder } = await invoke<{ folder: string }>("remote_folder_check", { computer, path: path.trim() });
      useSessionStore.getState().setSessionRemoteWorkspace(sessionId, { computer, label, path: folder });
      onClose();
    } catch (problem) {
      setError(errorMessage(problem));
      setChecking(false);
    }
  };

  return createPortal(
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby={`${id}-title`}
      className="fixed inset-0 z-[100] flex items-center justify-center bg-black/35 p-4"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <form
        onSubmit={(event) => {
          event.preventDefault();
          void choose();
        }}
        className="flex max-h-full w-full max-w-lg flex-col overflow-hidden rounded-xl border border-border bg-background shadow-2xl"
      >
        <header className="flex items-center justify-between border-b border-border px-4 py-3">
          <h2 id={`${id}-title`} className="text-sm font-semibold text-foreground">
            {t("RemoteFolder.title")}
          </h2>
          <IconButton size="sm" type="button" onClick={onClose} aria-label={t("RemoteFolder.close")}>
            <X size={15} />
          </IconButton>
        </header>
        <div className="flex min-h-0 flex-col gap-4 overflow-y-auto px-4 py-4">
          {computers?.length === 0 ? (
            <p className="text-sm text-muted">{t("RemoteFolder.noComputers")}</p>
          ) : (
            <>
              <label className="flex flex-col gap-1 text-xs font-medium text-muted">
                {t("RemoteFolder.computer")}
                <select value={computer} onChange={(event) => setComputer(event.target.value)} className={FIELD}>
                  {computers?.map((each) => (
                    <option key={each.id} value={each.id}>
                      {each.label}
                    </option>
                  ))}
                </select>
              </label>
              <label className="flex flex-col gap-1 text-xs font-medium text-muted">
                {t("RemoteFolder.folder")}
                <input
                  autoFocus
                  required
                  value={path}
                  placeholder="~/project"
                  spellCheck={false}
                  onChange={(event) => setPath(event.target.value)}
                  className={`${FIELD} font-mono`}
                />
              </label>
              <p className="text-xs text-faint">{t("RemoteFolder.hint")}</p>
            </>
          )}
          {error && (
            <p role="alert" className="whitespace-pre-wrap break-words text-sm text-danger">
              {shownError(error)}
            </p>
          )}
        </div>
        <footer className="flex justify-end gap-2 border-t border-border px-4 py-3">
          <Button size="sm" type="submit" disabled={checking || !computer || !path.trim()}>
            {t(checking ? "RemoteFolder.connecting" : "RemoteFolder.use")}
          </Button>
        </footer>
      </form>
    </div>,
    document.body,
  );
}
