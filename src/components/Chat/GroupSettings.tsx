import { useEffect, useId, useState } from "react";
import { createPortal } from "react-dom";
import { useShallow } from "zustand/react/shallow";
import { Trash2, X } from "lucide-react";

import { EMPTY_PROJECT, MAX_GROUP_INSTRUCTIONS } from "../../lib/groupProject";
import { useT } from "../../lib/i18n";
import { useSessionStore, type SessionGroup } from "../../store/sessionStore";
import { useSessionListViewStore } from "../../store/sessionListViewStore";
import { useStackStore } from "../../store/stackStore";
import { primaryRoot, useWorkspaceStore } from "../../store/workspaceStore";
import { Button, IconButton } from "../ui";
import { DEFAULT_SESSION_LIST_PREFS } from "./sessionListView";

const FIELD =
  "w-full rounded-md border border-border bg-surface px-2.5 py-1.5 text-sm text-foreground outline-none focus-visible:border-accent";

/** Name of a group and what its chats share. Without a `group`, makes one. */
export function GroupSettings({ group, onClose }: { group: SessionGroup | null; onClose: () => void }) {
  const { t } = useT();
  const id = useId();
  const [name, setName] = useState(group?.name ?? "");
  const [project, setProject] = useState(group?.project ?? EMPTY_PROJECT);
  const [confirming, setConfirming] = useState(false);
  const stacks = useStackStore(useShallow((state) => state.stacks));
  const recent = useWorkspaceStore((state) => state.recent);
  const open = useWorkspaceStore((state) => primaryRoot(state.roots)?.path);

  useEffect(() => {
    void useStackStore.getState().refresh();
    // The list of folders is a convenience: without it, the open one is offered.
    useWorkspaceStore.getState().refreshRecent().catch(() => {});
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

  const folders = [...new Set([project.workspacePath, open, ...recent.map((entry) => entry.path)])].filter(
    (path): path is string => Boolean(path),
  );

  const save = () => {
    const { createGroup, updateGroup } = useSessionStore.getState();
    if (group) updateGroup(group.id, name, project);
    else {
      createGroup(name, project);
      // A new group has no chats, so a list that is filtered or sorted by
      // something else would not show it.
      const { status, environments, groupBy } = DEFAULT_SESSION_LIST_PREFS;
      useSessionListViewStore.getState().setPrefs({ status, environments, groupBy });
    }
    onClose();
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
          if (name.trim()) save();
        }}
        className="flex max-h-full w-full max-w-lg flex-col overflow-hidden rounded-xl border border-border bg-background shadow-2xl"
      >
        <header className="flex items-center justify-between border-b border-border px-4 py-3">
          <h2 id={`${id}-title`} className="text-sm font-semibold text-foreground">
            {t(group ? "GroupSettings.title" : "GroupSettings.newTitle")}
          </h2>
          <IconButton size="sm" type="button" onClick={onClose} aria-label={t("GroupSettings.close")}>
            <X size={15} />
          </IconButton>
        </header>

        <div className="flex min-h-0 flex-col gap-4 overflow-y-auto px-4 py-4">
          <label className="flex flex-col gap-1 text-xs font-medium text-muted">
            {t("GroupSettings.name")}
            <input autoFocus required value={name} onChange={(event) => setName(event.target.value)} className={FIELD} />
          </label>

          <div className="flex flex-col gap-1">
            <label htmlFor={`${id}-instructions`} className="text-xs font-medium text-muted">
              {t("GroupSettings.instructions")}
            </label>
            <textarea
              id={`${id}-instructions`}
              aria-describedby={`${id}-instructions-hint`}
              rows={6}
              maxLength={MAX_GROUP_INSTRUCTIONS}
              value={project.instructions}
              onChange={(event) => setProject({ ...project, instructions: event.target.value })}
              className={`${FIELD} resize-y`}
            />
            <p id={`${id}-instructions-hint`} className="text-xs text-faint">
              {t("GroupSettings.instructionsHint")}
            </p>
          </div>

          <div className="flex flex-col gap-1">
            <label htmlFor={`${id}-folder`} className="text-xs font-medium text-muted">
              {t("GroupSettings.folder")}
            </label>
            <select
              id={`${id}-folder`}
              aria-describedby={`${id}-folder-hint`}
              value={project.workspacePath ?? ""}
              onChange={(event) => setProject({ ...project, workspacePath: event.target.value || null })}
              className={FIELD}
            >
              <option value="">{t("GroupSettings.anyFolder")}</option>
              {folders.map((path) => (
                <option key={path} value={path}>
                  {path}
                </option>
              ))}
            </select>
            <p id={`${id}-folder-hint`} className="text-xs text-faint">
              {t("GroupSettings.folderHint")}
            </p>
          </div>

          {stacks.length > 0 && (
            <fieldset className="flex flex-col gap-1">
              <legend className="mb-1 text-xs font-medium text-muted">{t("GroupSettings.knowledge")}</legend>
              {stacks.map((stack) => (
                <label key={stack.id} className="flex cursor-pointer items-center gap-2 text-sm text-foreground">
                  <input
                    type="checkbox"
                    checked={project.stackIds.includes(stack.id)}
                    onChange={(event) =>
                      setProject({
                        ...project,
                        stackIds: event.target.checked
                          ? [...project.stackIds, stack.id]
                          : project.stackIds.filter((each) => each !== stack.id),
                      })
                    }
                    className="accent-accent"
                  />
                  <span className="truncate">{stack.name}</span>
                </label>
              ))}
              <p className="text-xs text-faint">{t("GroupSettings.knowledgeHint")}</p>
            </fieldset>
          )}
        </div>

        <footer className="flex items-center gap-2 border-t border-border px-4 py-3">
          {group && (
            <Button
              type="button"
              size="sm"
              variant={confirming ? "danger" : "ghost"}
              onClick={() => {
                if (!confirming) return setConfirming(true);
                useSessionStore.getState().deleteGroup(group.id);
                onClose();
              }}
            >
              <Trash2 size={13} />
              {t(confirming ? "GroupSettings.confirmDelete" : "GroupSettings.delete")}
            </Button>
          )}
          <span className="flex-1" />
          <Button type="button" size="sm" variant="ghost" onClick={onClose}>
            {t("GroupSettings.cancel")}
          </Button>
          <Button type="submit" size="sm" variant="primary" disabled={!name.trim()}>
            {t(group ? "GroupSettings.save" : "GroupSettings.create")}
          </Button>
        </footer>
      </form>
    </div>,
    document.body,
  );
}
