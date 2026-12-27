import { useCallback, useEffect, useState } from "react";

import { Button, StatusPill } from "../ui";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { restoreMemories } from "../../lib/memoryStudio";
import { revisionLabel } from "../../lib/revisionLabels";
import {
  MCP_CONFIG_KIND,
  MCP_SERVER_KIND,
  MEMORY_GLOBAL_ENTITY,
  MEMORY_KIND,
  PROMPT_ENTRY_KIND,
  PROMPT_LIBRARY_KIND,
  RULES_KIND,
  WORKFLOW_KIND,
  listChanges,
  type ChangeEntry,
  type ChangeSet,
} from "../../store/configRevisionStore";
import { RevisionHistoryPanel } from "./RevisionHistoryPanel";

const KINDS: Record<string, string> = {
  [RULES_KIND]: "ChangesPanel.rules",
  [MEMORY_KIND]: "ChangesPanel.memory",
  [PROMPT_ENTRY_KIND]: "ChangesPanel.prompt",
  [PROMPT_LIBRARY_KIND]: "ChangesPanel.prompts",
  [WORKFLOW_KIND]: "ChangesPanel.workflow",
  [MCP_SERVER_KIND]: "ChangesPanel.server",
  [MCP_CONFIG_KIND]: "ChangesPanel.servers",
};
/** Saving one prompt or server also saves the document it is in. The document is
 * shown only when it says something its parts do not: that one was removed. */
const DOCUMENT_OF: Record<string, string> = {
  [PROMPT_LIBRARY_KIND]: PROMPT_ENTRY_KIND,
  [MCP_CONFIG_KIND]: MCP_SERVER_KIND,
};
const PAGE = 50;
/** `config_revisions::MAX_CHANGE_SETS`. */
const MOST = 500;

/** The entries of one change worth a line, of one kind if one was picked. */
export function shownEntries(change: ChangeSet, kind: string): ChangeEntry[] {
  return change.entries.filter(
    (entry) =>
      (kind === "" || entry.kind === kind || DOCUMENT_OF[entry.kind] === kind) &&
      !change.entries.some((other) => other.kind === DOCUMENT_OF[entry.kind]),
  );
}

const keyOf = (entry: ChangeEntry) => `${entry.kind}/${entry.entityId}/${entry.revision.revisionId}`;

/** Everything the user changed or the app learned, across all pages of Settings
 * and in one order: what the history of a single entry cannot show. */
export function ChangesPanel() {
  const { t } = useT();
  const [changes, setChanges] = useState<ChangeSet[] | null>(null);
  const [limit, setLimit] = useState(PAGE);
  const [kind, setKind] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setChanges(await listChanges(null, limit));
      setError(null);
    } catch (reason) {
      setError(errorMessage(reason));
    }
  }, [limit]);
  useEffect(() => {
    void load();
  }, [load]);

  function nameOf(entry: ChangeEntry): string {
    if (entry.kind in DOCUMENT_OF) return "";
    if (entry.kind === RULES_KIND) return entry.entityId.replace(/^(global|project):/, "");
    if (entry.entityId === MEMORY_GLOBAL_ENTITY) return t("ChangesPanel.allProjects");
    return entry.title ?? entry.entityId;
  }

  const shown = (changes ?? [])
    .map((change) => ({ change, entries: shownEntries(change, kind) }))
    .filter(({ entries }) => entries.length > 0);

  return (
    <div className="flex flex-col gap-3 py-2">
      <p className="text-xs text-muted">{t("ChangesPanel.intro")}</p>
      <select
        value={kind}
        aria-label={t("ChangesPanel.show")}
        onChange={(event) => setKind(event.target.value)}
        className="w-fit rounded-md border border-border bg-surface px-2 py-1 text-xs text-foreground"
      >
        <option value="">{t("ChangesPanel.everything")}</option>
        {Object.keys(KINDS)
          .filter((id) => !(id in DOCUMENT_OF))
          .map((id) => (
            <option key={id} value={id}>
              {t(KINDS[id])}
            </option>
          ))}
      </select>
      {error && (
        <p role="alert" className="text-xs text-danger">
          {shownError(error)}
        </p>
      )}
      {changes !== null && shown.length === 0 && <p className="text-xs text-muted">{t("ChangesPanel.empty")}</p>}
      <ul className="flex flex-col gap-2">
        {shown.map(({ change, entries }) => (
          <li key={change.changeId ?? keyOf(entries[0])} className="rounded-lg border border-border bg-background p-2.5">
            <time dateTime={new Date(change.createdAt).toISOString()} className="text-xs text-muted">
              {new Date(change.createdAt).toLocaleString()}
            </time>
            {entries.map((entry) => {
              const key = keyOf(entry);
              const name = nameOf(entry);
              const kindName = entry.kind in KINDS ? t(KINDS[entry.kind]) : entry.kind;
              return (
                <div key={key} className="mt-1.5 flex flex-col gap-2">
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0 text-sm text-foreground">
                      <StatusPill>{kindName}</StatusPill>{" "}
                      <span className="break-words">{name}</span>
                      <p className="break-words text-xs text-muted">
                        {revisionLabel(t, entry.revision.label === `Edited ${name}` ? "Edited" : entry.revision.label)}
                      </p>
                    </div>
                    <Button
                      size="sm"
                      variant="ghost"
                      aria-expanded={open === key}
                      aria-label={t("ChangesPanel.compareOf", { name: name || kindName })}
                      onClick={() => setOpen(open === key ? null : key)}
                    >
                      {t("ChangesPanel.compare")}
                    </Button>
                  </div>
                  {open === key && (
                    <>
                      {entry.kind !== MEMORY_KIND && (
                        <p className="text-xs text-muted">{t("ChangesPanel.restoreOnItsPage")}</p>
                      )}
                      <RevisionHistoryPanel
                        kind={entry.kind}
                        entityId={entry.entityId}
                        title={name || kindName}
                        onRestore={
                          entry.kind === MEMORY_KIND
                            ? async (snapshot) => {
                                const project = entry.entityId === MEMORY_GLOBAL_ENTITY ? null : entry.entityId;
                                await restoreMemories(project, snapshot);
                                await load();
                              }
                            : undefined
                        }
                      />
                    </>
                  )}
                </div>
              );
            })}
          </li>
        ))}
      </ul>
      {(changes?.length ?? 0) >= limit && limit < MOST && (
        <Button size="sm" variant="secondary" className="self-start" onClick={() => setLimit(MOST)}>
          {t("ChangesPanel.older")}
        </Button>
      )}
    </div>
  );
}
