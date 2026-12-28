import { useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";

import { Button } from "../ui";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";

/** `FoldersAbove` in `src-tauri/src/workspace_shell.rs`. */
type FoldersAbove = "not_needed" | "closed" | "open";

/** Lets Git, Node and npm work in the agent's commands, which on Windows only an
 * administrator can allow. Nothing on other systems, where they work anyway. */
export function CommandsOnWindows() {
  const { t } = useT();
  const [folders, setFolders] = useState<FoldersAbove | null>(null);
  const [changing, setChanging] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!isTauri() || !navigator.userAgent.includes("Windows")) return;
    invoke<FoldersAbove>("command_folders_get").then(setFolders, (reason) => setError(errorMessage(reason)));
  }, []);

  const change = async () => {
    setChanging(true);
    setError(null);
    try {
      setFolders(await invoke<FoldersAbove>("command_folders_set", { open: folders === "closed" }));
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setChanging(false);
    }
  };

  if ((folders === null || folders === "not_needed") && error === null) return null;
  return (
    <section>
      <h3 className="mb-1 text-xs font-semibold uppercase tracking-wide text-faint">{t("CommandsOnWindows.heading")}</h3>
      <div className="flex flex-col gap-2 rounded-lg border border-border bg-background px-3 py-2.5">
        {folders !== null && (
          <div className="flex items-start gap-3">
            <p className="min-w-0 flex-1 text-xs text-muted">
              {t(folders === "closed" ? "CommandsOnWindows.closed" : "CommandsOnWindows.open")}
            </p>
            <Button size="sm" disabled={changing} onClick={() => void change()}>
              {t(folders === "closed" ? "CommandsOnWindows.allow" : "CommandsOnWindows.close")}
            </Button>
          </div>
        )}
        {error !== null && (
          <p role="alert" className="break-words text-xs text-danger">
            {shownError(error)}
          </p>
        )}
      </div>
    </section>
  );
}
