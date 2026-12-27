import { useEffect, useState } from "react";
import { History } from "lucide-react";

import { Button } from "../ui";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { clearMemoryHistory, restoreMemories } from "../../lib/memoryStudio";
import { MEMORY_GLOBAL_ENTITY, MEMORY_KIND, listVersionedEntities } from "../../store/configRevisionStore";
import { RevisionHistoryPanel } from "./RevisionHistoryPanel";

const projectOf = (entity: string) => (entity === MEMORY_GLOBAL_ENTITY ? null : entity);

/** The history of what was learned: one per project and one for all projects.
 * The choice comes from the history itself, so a project whose memories were all
 * forgotten can still get them back. */
export function MemoryHistory({ changedBy, onRestored }: { changedBy: unknown; onRestored: () => Promise<void> }) {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  const [entities, setEntities] = useState<string[]>([]);
  const [chosen, setChosen] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    let current = true;
    listVersionedEntities(MEMORY_KIND).then(
      (found) => current && setEntities(found),
      (reason) => current && setError(errorMessage(reason)),
    );
    return () => {
      current = false;
    };
  }, [open, changedBy]);

  const entity = chosen !== null && entities.includes(chosen) ? chosen : (entities[0] ?? null);
  const nameOf = (id: string) => projectOf(id) ?? t("ChangesPanel.allProjects");

  async function clear(id: string) {
    setError(null);
    setConfirming(false);
    try {
      await clearMemoryHistory(projectOf(id));
      setEntities((all) => all.filter((other) => other !== id));
    } catch (reason) {
      setError(errorMessage(reason));
    }
  }

  return (
    <section className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" variant="secondary" aria-expanded={open} onClick={() => setOpen(!open)}>
          <History size={14} />
          {t("MemoryHistory.button")}
        </Button>
        <span className="text-xs text-muted">{t("MemoryHistory.hint")}</span>
      </div>
      {error && (
        <p role="alert" className="text-xs text-danger">
          {shownError(error)}
        </p>
      )}
      {open && entity === null && <p className="text-xs text-muted">{t("ChangesPanel.empty")}</p>}
      {open && entity !== null && (
        <>
          <div className="flex flex-wrap items-center gap-2">
            {entities.length > 1 && (
              <select
                value={entity}
                aria-label={t("MemoryHistory.project")}
                onChange={(event) => {
                  setChosen(event.target.value);
                  setConfirming(false);
                }}
                className="min-w-0 max-w-full rounded-md border border-border bg-surface px-2 py-1 text-xs text-foreground"
              >
                {entities.map((id) => (
                  <option key={id} value={id}>
                    {nameOf(id)}
                  </option>
                ))}
              </select>
            )}
            {confirming ? (
              <>
                <span className="text-xs text-danger">{t("MemoryHistory.clearQuestion")}</span>
                <Button size="sm" variant="ghost" onClick={() => setConfirming(false)}>
                  {t("MemoryStudioPanel.cancelButton")}
                </Button>
                <Button size="sm" variant="danger" onClick={() => void clear(entity)}>
                  {t("MemoryHistory.clear")}
                </Button>
              </>
            ) : (
              <Button size="sm" variant="ghost" onClick={() => setConfirming(true)}>
                {t("MemoryHistory.clear")}
              </Button>
            )}
          </div>
          <RevisionHistoryPanel
            key={entity}
            kind={MEMORY_KIND}
            entityId={entity}
            title={nameOf(entity)}
            onRestore={async (snapshot) => {
              await restoreMemories(projectOf(entity), snapshot);
              await onRestored();
            }}
          />
        </>
      )}
    </section>
  );
}
