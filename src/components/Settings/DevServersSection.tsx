import { useCallback, useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { Pencil, Plus, Trash2 } from "lucide-react";

import { Button, IconButton } from "../ui";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";

/** `DevServer` in `src-tauri/src/dev_servers.rs`. */
interface DevServer {
  name: string;
  command: string;
  folder: string;
  port: number;
}

interface Suggestion extends Omit<DevServer, "port"> {
  port: number | null;
  source: string;
}

interface ProjectDevServers {
  project: string;
  servers: DevServer[];
  suggestions: Suggestion[];
}

/** `ServerAccount` in `src-tauri/src/dev_servers.rs`. */
type ServerAccount = "not_needed" | "missing" | "set_up";

interface Draft {
  /** The place in the list of the one being changed; `null` for a new one. */
  index: number | null;
  name: string;
  command: string;
  folder: string;
  port: string;
}

const EMPTY: Draft = { index: null, name: "", command: "", folder: "", port: "" };
const INPUT =
  "h-8 w-full min-w-0 rounded-md border border-border bg-surface px-2 text-sm text-foreground focus:outline-none focus:ring-2 focus:ring-accent";

function parsePort(text: string): number | null {
  const port = /^\d+$/.test(text.trim()) ? Number(text) : 0;
  return port >= 1 && port <= 65_535 ? port : null;
}

/** What a dev server may do on Windows, and the account that tools such as Next.js
 * need there. */
function OnWindows() {
  const { t } = useT();
  const [account, setAccount] = useState<ServerAccount | null>(null);
  const [changing, setChanging] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!isTauri()) return;
    invoke<ServerAccount>("dev_server_account_get").then(setAccount, (reason) => setError(errorMessage(reason)));
  }, []);

  const change = async () => {
    setChanging(true);
    setError(null);
    try {
      setAccount(await invoke<ServerAccount>("dev_server_account_set", { wanted: account === "missing" }));
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setChanging(false);
    }
  };

  return (
    <>
      <p className="text-xs text-muted">{t("DevServers.onWindows")}</p>
      {account !== null && (
        <div className="flex items-start gap-3">
          <p className="min-w-0 flex-1 text-xs text-muted">
            {t(account === "missing" ? "DevServers.accountMissing" : "DevServers.accountReady")}
          </p>
          <Button size="sm" disabled={changing} onClick={() => void change()}>
            {t(account === "missing" ? "DevServers.setUp" : "DevServers.removeAccount")}
          </Button>
        </div>
      )}
      {error !== null && (
        <p role="alert" className="break-words text-xs text-danger">
          {shownError(error)}
        </p>
      )}
    </>
  );
}

/** The dev servers of the open project, which the agent starts by name. What the
 * project's own files say is only a suggestion: it counts once it is saved. */
export function DevServersSection({ rootsVersion }: { rootsVersion: number }) {
  const { t } = useT();
  const [project, setProject] = useState<ProjectDevServers | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setProject(await invoke<ProjectDevServers>("dev_servers_get"));
      setError(null);
    } catch (reason) {
      setProject(null);
      setError(errorMessage(reason));
    }
  }, []);

  useEffect(() => {
    // Another project's servers must not be saved for this one.
    setDraft(null);
    setProject(null);
    if (isTauri()) void load();
  }, [load, rootsVersion]);

  const save = async (servers: DevServer[]) => {
    try {
      await invoke("dev_servers_save", { servers });
      setDraft(null);
      await load();
    } catch (reason) {
      setError(errorMessage(reason));
    }
  };

  const port = draft === null ? null : parsePort(draft.port);
  const complete = draft !== null && draft.name.trim() !== "" && draft.command.trim() !== "" && port !== null;
  const saveDraft = () => {
    if (!project || !draft || port === null || !complete) return;
    const server = { name: draft.name, command: draft.command, folder: draft.folder, port };
    const servers = [...project.servers];
    if (draft.index === null) servers.push(server);
    else servers[draft.index] = server;
    void save(servers);
  };

  const field = (key: "name" | "command" | "folder" | "port", placeholder: string, className = "") => (
    <label className={`flex min-w-0 flex-col gap-1 text-xs text-muted ${className}`}>
      {t(`DevServers.${key}`)}
      <input
        type="text"
        inputMode={key === "port" ? "numeric" : undefined}
        value={draft?.[key] ?? ""}
        placeholder={placeholder}
        spellCheck={false}
        onChange={(event) => setDraft((current) => current && { ...current, [key]: event.target.value })}
        className={`${INPUT} ${key === "name" ? "" : "font-mono text-xs"}`}
      />
    </label>
  );

  return (
    <div className="flex flex-col gap-2.5 py-2.5">
      <p className="text-xs text-muted">{t("DevServers.description")}</p>
      {navigator.userAgent.includes("Windows") && <OnWindows />}
      {error !== null && (
        <p role="alert" className="break-words text-xs text-danger">
          {shownError(error)}
        </p>
      )}
      {project !== null && (
        <>
          {project.servers.length === 0 && draft === null && (
            <p className="text-xs text-faint">{t("DevServers.empty")}</p>
          )}
          {project.servers.map((server, index) => (
            <div key={server.name} className="flex items-center gap-2 border-t border-border pt-2.5">
              <div className="min-w-0 flex-1">
                <p className="truncate text-sm font-medium text-foreground">
                  {server.name} <span className="font-normal text-muted">{t("DevServersSection.localhost", { port: server.port })}</span>
                </p>
                <p className="truncate font-mono text-xs text-muted" title={server.command}>
                  {server.folder ? `${server.folder}: ${server.command}` : server.command}
                </p>
              </div>
              <IconButton
                size="sm"
                aria-label={t("DevServers.edit", { name: server.name })}
                title={t("DevServers.edit", { name: server.name })}
                onClick={() => setDraft({ ...server, index, port: String(server.port) })}
              >
                <Pencil size={14} />
              </IconButton>
              <IconButton
                size="sm"
                aria-label={t("DevServers.remove", { name: server.name })}
                title={t("DevServers.remove", { name: server.name })}
                onClick={() => void save(project.servers.filter((other) => other !== server))}
              >
                <Trash2 size={14} />
              </IconButton>
            </div>
          ))}
          {draft !== null ? (
            <form
              className="flex flex-col gap-2 border-t border-border pt-2.5"
              onSubmit={(event) => {
                event.preventDefault();
                saveDraft();
              }}
            >
              <div className="grid grid-cols-[1fr_6rem] gap-2">
                {field("name", "web")}
                {field("port", "5173")}
              </div>
              {field("command", "npm run dev")}
              {field("folder", "apps/web")}
              <div className="flex gap-2">
                <Button size="sm" variant="primary" type="submit" disabled={!complete}>
                  {t("DevServers.save")}
                </Button>
                <Button size="sm" type="button" onClick={() => setDraft(null)}>
                  {t("DevServers.cancel")}
                </Button>
              </div>
            </form>
          ) : (
            <div>
              <Button size="sm" onClick={() => setDraft(EMPTY)}>
                <Plus size={12} />
                {t("DevServers.add")}
              </Button>
            </div>
          )}
          {project.suggestions.length > 0 && (
            <div className="flex flex-col gap-1.5 border-t border-border pt-2.5">
              <p className="text-xs text-muted">{t("DevServers.suggestions")}</p>
              {project.suggestions.map((suggestion) => (
                <div key={`${suggestion.source} ${suggestion.name}`} className="flex items-center gap-2">
                  <p className="min-w-0 flex-1 truncate text-xs text-muted" title={suggestion.command}>
                    <span className="font-mono text-foreground">{suggestion.command}</span> · {suggestion.source}
                  </p>
                  <Button
                    size="sm"
                    aria-label={t("DevServers.useNamed", { name: suggestion.name })}
                    onClick={() =>
                      setDraft({
                        index: null,
                        name: suggestion.name,
                        command: suggestion.command,
                        folder: suggestion.folder,
                        port: suggestion.port === null ? "" : String(suggestion.port),
                      })
                    }
                  >
                    {t("DevServers.use")}
                  </Button>
                </div>
              ))}
            </div>
          )}
        </>
      )}
    </div>
  );
}
