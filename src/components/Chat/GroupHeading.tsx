import { lazy, Suspense, useState, type ReactNode } from "react";
import { FolderPlus, Plus, Settings2 } from "lucide-react";

import { errorMessage } from "../../lib/errors";
import { useT } from "../../lib/i18n";
import { useExternalConversationStore } from "../../store/externalConversationStore";
import { useSessionStore, type SessionGroup } from "../../store/sessionStore";
import { primaryRoot, useWorkspaceStore } from "../../store/workspaceStore";
import { IconButton } from "../ui";

const GroupSettings = lazy(() => import("./GroupSettings").then(({ GroupSettings }) => ({ default: GroupSettings })));

const ACTION =
  "shrink-0 rounded p-0.5 text-faint hover:bg-surface-2 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent";

/** Starts a chat in `group`, in the folder the group is for. */
async function startChat(group: SessionGroup): Promise<void> {
  const folder = group.project?.workspacePath;
  const { roots, openPrimary } = useWorkspaceStore.getState();
  // The chat belongs in that folder: without it, there is no chat.
  if (folder && primaryRoot(roots)?.path !== folder) await openPrimary(folder);
  useExternalConversationStore.getState().select(null);
  useSessionStore.getState().newSessionInGroup(group.id);
}

/** The heading of a group's section, with what can be done with the group. */
export function GroupHeading({
  group,
  heading,
  action,
  empty,
}: {
  group: SessionGroup;
  heading: (action: ReactNode) => ReactNode;
  /** Another button that belongs on the row, after the group's own. */
  action?: ReactNode;
  empty: boolean;
}) {
  const { t } = useT();
  const [settings, setSettings] = useState(false);
  const [error, setError] = useState<string | null>(null);

  return (
    <>
      {heading(
        <span className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            className={ACTION}
            aria-label={t("GroupHeading.newChat", { name: group.name })}
            title={t("GroupHeading.newChat", { name: group.name })}
            onClick={() => {
              setError(null);
              startChat(group).catch((reason) => setError(errorMessage(reason)));
            }}
          >
            <Plus size={13} />
          </button>
          <button
            type="button"
            className={ACTION}
            aria-label={t("GroupHeading.settings", { name: group.name })}
            title={t("GroupHeading.settings", { name: group.name })}
            onClick={() => setSettings(true)}
          >
            <Settings2 size={13} />
          </button>
          {action}
        </span>,
      )}
      {error && (
        <p role="alert" className="px-3 pb-2 text-xs text-danger">
          {t("GroupHeading.folderError", { error })}
        </p>
      )}
      {empty && <p className="px-3 pb-2 text-xs text-faint">{t("GroupHeading.empty")}</p>}
      {settings && (
        <Suspense fallback={null}>
          <GroupSettings group={group} onClose={() => setSettings(false)} />
        </Suspense>
      )}
    </>
  );
}

/** Makes a group before there is a chat to put in it. */
export function NewGroupButton() {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <IconButton
        variant="secondary"
        onClick={() => setOpen(true)}
        aria-label={t("GroupSettings.newTitle")}
        title={t("GroupSettings.newTitle")}
        className="shrink-0"
      >
        <FolderPlus size={16} />
      </IconButton>
      {open && (
        <Suspense fallback={null}>
          <GroupSettings group={null} onClose={() => setOpen(false)} />
        </Suspense>
      )}
    </>
  );
}
