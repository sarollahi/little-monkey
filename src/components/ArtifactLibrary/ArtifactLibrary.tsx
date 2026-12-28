import { useEffect, useMemo, useState } from "react";
import { Archive, Loader2, Search, X } from "lucide-react";

import type { ArtifactKind } from "../../lib/artifacts";
import { collectArtifacts, type LibraryArtifact } from "../../lib/artifactLibrary";
import { useT } from "../../lib/i18n";
import { useArtifactStore } from "../../store/artifactStore";
import { useLocaleStore } from "../../store/localeStore";
import { sessionDisplayTitle, useSessionStore, type ChatSession } from "../../store/sessionStore";
import { IconButton, SegmentedControl, StatusPill } from "../ui";
import { ArtifactThumbnail } from "./ArtifactThumbnail";

type KindFilter = "all" | ArtifactKind;
const KINDS: KindFilter[] = ["all", "html", "react", "markdown", "table", "svg", "mermaid", "code"];

/** Everything the chats have made that the side panel can show, newest first. */
export function ArtifactLibrary({ onClose }: { onClose: () => void }) {
  const { t } = useT();
  const locale = useLocaleStore((state) => state.locale);
  const sessions = useSessionStore((state) => state.sessions);
  const [artifacts, setArtifacts] = useState<LibraryArtifact[] | null>(null);
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<KindFilter>("all");
  const [withArchived, setWithArchived] = useState(false);

  useEffect(() => collectArtifacts(sessions, setArtifacts), [sessions]);

  const shown = useMemo(() => {
    const chats = new Map<string, ChatSession>(sessions.map((session) => [session.id, session]));
    const wanted = query.trim().toLowerCase();
    return (artifacts ?? []).flatMap((artifact) => {
      const chat = chats.get(artifact.sessionId);
      if (!chat || (chat.archived && !withArchived)) return [];
      if (kind !== "all" && artifact.kind !== kind) return [];
      const title = artifact.title ?? t("ArtifactLibrary.untitled");
      const chatTitle = sessionDisplayTitle(chat);
      if (wanted && !`${title}\n${chatTitle}`.toLowerCase().includes(wanted)) return [];
      return [{ artifact, title, chatTitle, archived: chat.archived }];
    });
  }, [artifacts, sessions, query, kind, withArchived, t]);

  const open = (artifact: LibraryArtifact) => {
    useSessionStore.getState().switchSession(artifact.sessionId);
    useArtifactStore.getState().open(artifact.sessionId, artifact.ref);
    onClose();
  };

  const day = new Intl.DateTimeFormat(locale, { dateStyle: "medium" });

  return (
    <section className="flex min-h-0 flex-1 flex-col" aria-labelledby="artifact-library-title">
      <header className="shrink-0 border-b border-border px-4 py-3">
        <div className="flex items-center justify-between gap-3">
          <div>
            <h1 id="artifact-library-title" className="text-base font-semibold text-foreground">
              {t("ArtifactLibrary.title")}
            </h1>
            <p className="text-xs text-muted">{t("ArtifactLibrary.subtitle")}</p>
          </div>
          <IconButton size="sm" onClick={onClose} aria-label={t("ArtifactLibrary.close")}>
            <X size={16} />
          </IconButton>
        </div>
        <div className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-2">
          <label className="flex min-w-48 flex-1 items-center gap-2 rounded-lg border border-border bg-surface px-3 focus-within:ring-2 focus-within:ring-accent">
            <Search size={15} className="shrink-0 text-faint" />
            <input
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              data-focus-ring="custom"
              aria-label={t("ArtifactLibrary.search")}
              placeholder={t("ArtifactLibrary.search")}
              className="h-9 min-w-0 flex-1 bg-transparent text-sm outline-none placeholder:text-faint"
            />
          </label>
          <SegmentedControl
            items={KINDS.map((id) => ({ id, label: t(`ArtifactLibrary.kind.${id}`) }))}
            active={kind}
            onChange={setKind}
            ariaLabel={t("ArtifactLibrary.kind")}
          />
          <label className="flex cursor-pointer items-center gap-1.5 text-xs text-muted">
            <input type="checkbox" checked={withArchived} onChange={(event) => setWithArchived(event.target.checked)} />
            {t("ArtifactLibrary.archived")}
          </label>
        </div>
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto p-4 [overscroll-behavior:contain]">
        {artifacts === null ? (
          <Loader2 size={18} className="mx-auto mt-8 animate-spin text-faint" aria-label={t("ArtifactLibrary.loading")} />
        ) : shown.length === 0 ? (
          <p className="mx-auto max-w-md p-8 text-center text-sm text-faint">
            {t(artifacts.length === 0 ? "ArtifactLibrary.empty" : "ArtifactLibrary.noMatch")}
          </p>
        ) : (
          <ul className="grid grid-cols-[repeat(auto-fill,minmax(210px,1fr))] gap-3">
            {shown.map(({ artifact, title, chatTitle, archived }) => (
              <li
                key={artifact.key}
                className="relative overflow-hidden rounded-lg border border-border bg-surface transition-colors focus-within:ring-2 focus-within:ring-accent hover:border-foreground/25"
              >
                <ArtifactThumbnail artifact={artifact} />
                <div className="flex flex-col gap-1 px-3 py-2">
                  <div className="flex items-center gap-2">
                    {/* The button covers the whole card. */}
                    <button
                      type="button"
                      onClick={() => open(artifact)}
                      data-focus-ring="custom"
                      title={title}
                      className="min-w-0 flex-1 cursor-pointer truncate text-left text-sm font-medium text-foreground outline-none after:absolute after:inset-0"
                    >
                      {title}
                    </button>
                    {artifact.versions > 1 && (
                      <StatusPill tone="neutral">
                        {t("ArtifactLibrary.versions", { count: artifact.versions })}
                      </StatusPill>
                    )}
                  </div>
                  <div className="flex items-center gap-1.5 text-xs text-faint">
                    {archived && <Archive size={11} className="shrink-0" />}
                    <span className="min-w-0 flex-1 truncate" title={chatTitle}>
                      {chatTitle}
                    </span>
                    <span className="shrink-0">{day.format(artifact.at)}</span>
                  </div>
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  );
}
