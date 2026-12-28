import { useEffect, useRef, useState } from "react";
import { join, tempDir } from "@tauri-apps/api/path";
import { writeTextFile } from "@tauri-apps/plugin-fs";
import { openPath } from "@tauri-apps/plugin-opener";
import { Check, Copy, ExternalLink, RefreshCw, Save, X } from "lucide-react";

import { ContextMenu, IconButton, Tabs } from "../ui";
import { ArtifactCode, DocumentText, PagePreview, TableOfData } from "./artifactPreviews";
import { useArtifactStore, type ArtifactPaneTab } from "../../store/artifactStore";
import { fileFormats, saveArtifact, type FileFormat } from "../../lib/artifactFiles";
import { artifactVersions, extractArtifacts, findArtifact, type ArtifactRef } from "../../lib/artifacts";
import { errorMessage } from "../../lib/errors";
import { makePage } from "../../lib/previewPage";
import { sessionMessages, useSessionStore } from "../../store/sessionStore";
import { useT } from "../../lib/i18n";

/**
 * Right-panel artifact preview — rendered by `App.tsx`'s workspace `<aside>`
 * in place of `FileTree`/`DiffViewer` whenever `artifactStore.active` is set
 * (see that store's doc comment). Reads NOTHING from `artifactStore` beyond
 * `active`/`tab`: every actual `ArtifactBlock` (title/kind/content) is
 * re-derived from `sessionMessages(active.sessionId)` via
 * `extractArtifacts`/`findArtifact` on every render, so an edit, revert, or
 * compaction that changes the transcript can never leave this pane showing
 * stale content (see the design doc's "transcript-derived state" framing).
 *
 * How each kind is drawn, and what a page may do, is in `artifactPreviews.tsx`.
 */
export function ArtifactPane() {
  const { t } = useT();
  const active = useArtifactStore((s) => s.active);
  const tab = useArtifactStore((s) => s.tab);
  const setTab = useArtifactStore((s) => s.setTab);
  const close = useArtifactStore((s) => s.close);
  const activeSessionId = useSessionStore((s) => s.activeSessionId);
  const splitSessionId = useSessionStore((s) => s.splitSessionId);

  const [selectedRef, setSelectedRef] = useState<ArtifactRef | null>(null);
  const [copyState, setCopyState] = useState<"idle" | "copied">("idle");
  const [saveError, setSaveError] = useState<string | null>(null);
  const [openInBrowserError, setOpenInBrowserError] = useState<string | null>(null);
  const [refreshKey, setRefreshKey] = useState(0);
  const [choosingFormat, setChoosingFormat] = useState(false);
  const saveRef = useRef<HTMLDivElement>(null);

  const blocks = active ? extractArtifacts(sessionMessages(active.sessionId), (n) => t("ArtifactPane.untitledArtifact", { n })) : [];
  const clicked = active ? findArtifact(blocks, active.ref) : null;
  const versions = clicked ? artifactVersions(blocks, clicked) : [];
  // Falls back to `clicked` whenever `selectedRef` no longer resolves (a
  // transcript truncate/revert removed that specific version, e.g. via
  // checkpoint restore) but the artifact the user actually clicked Preview
  // on is still perfectly valid — the version-reset effect below only
  // re-defaults `selectedRef` when the *opened* artifact identity changes,
  // not on every transcript edit, so without this fallback a still-valid
  // `clicked` artifact would incorrectly render as "no longer available"
  // just because some OTHER, later version it wasn't even showing got
  // removed. `selectedRef && findArtifact(...)` deliberately short-circuits
  // to `null` (not `undefined`) on a stale ref so `||` reaches `clicked`.
  const block = (selectedRef && findArtifact(blocks, selectedRef)) || clicked;

  // A fresh `open()` (a new session/ref) defaults the version selector to
  // the NEWEST artifact sharing that title, per the design doc's "v1..vN
  // (newest default)" — not necessarily the exact fence that was clicked,
  // since successive fences under the same title are almost always later
  // revisions of the same document the user wants to see the latest of. The
  // dropdown still lets them step back to any older version, including the
  // one they actually clicked.
  useEffect(() => {
    if (!active || versions.length === 0) {
      setSelectedRef(null);
      return;
    }
    setSelectedRef(versions[versions.length - 1].ref);
    // Only reset when the *opened* artifact identity changes — switching
    // versions via the dropdown below must not be undone by this effect
    // re-running for unrelated reasons.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active?.sessionId, active?.ref.messageIndex, active?.ref.blockIndex]);

  useEffect(() => {
    setCopyState("idle");
    setSaveError(null);
  }, [active?.sessionId, active?.ref.messageIndex, active?.ref.blockIndex, selectedRef?.messageIndex, selectedRef?.blockIndex]);

  // "Session switch" cleanup per the design doc's LIFECYCLE section: this
  // pane is shared by the main chat and the split pane (see
  // `ActiveArtifact.sessionId`'s doc comment in `artifactStore.ts`), so an
  // open artifact stays valid as long as EITHER pane still shows its owning
  // session. Once neither does (that session was switched away from
  // entirely, e.g. the split pane closed or the main pane navigated
  // elsewhere), auto-close so a stale artifact doesn't linger.
  useEffect(() => {
    if (!active) return;
    if (active.sessionId !== activeSessionId && active.sessionId !== splitSessionId) {
      close();
    }
  }, [active, activeSessionId, splitSessionId, close]);

  useEffect(() => {
    if (!choosingFormat) return;
    const close = (event: Event) => {
      if (event instanceof KeyboardEvent ? event.key === "Escape" : !saveRef.current?.contains(event.target as Node)) setChoosingFormat(false);
    };
    window.addEventListener("pointerdown", close);
    window.addEventListener("keydown", close);
    return () => {
      window.removeEventListener("pointerdown", close);
      window.removeEventListener("keydown", close);
    };
  }, [choosingFormat]);

  if (!active) return null;

  if (!block) {
    return (
      <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 p-6 text-center">
        <p className="text-sm text-faint">{t("ArtifactPane.noLongerAvailable")}</p>
        <IconButton size="sm" onClick={close} aria-label={t("ArtifactPane.close")}>
          <X size={16} />
        </IconButton>
      </div>
    );
  }

  const versionIndex = versions.findIndex(
    (v) => v.ref.messageIndex === block.ref.messageIndex && v.ref.blockIndex === block.ref.blockIndex
  );

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(block.content);
      setCopyState("copied");
      setTimeout(() => setCopyState("idle"), 1500);
    } catch {
      // Clipboard permission denied/unavailable — nothing more to do than
      // silently leave the button at "idle"; there's no destructive fallback.
    }
  };

  const formats = fileFormats(block);
  // Human-initiated (the user picked this exact path in a native save dialog)
  // — not permission-gated, same precedent as the app's `git_commit` / other
  // explicitly-user-triggered writes.
  const handleSaveAs = async (format: FileFormat) => {
    setSaveError(null);
    setChoosingFormat(false);
    try {
      await saveArtifact(block, format);
    } catch (err) {
      setSaveError(errorMessage(err));
    }
  };

  const isPage = block.kind === "html" || block.kind === "svg" || block.kind === "mermaid" || block.kind === "react";
  // "Open in browser" writes the very page the preview shows to a temp file.
  // Human-initiated as well; opens with the OS's default handler for `.html`.
  const handleOpenInBrowser = async () => {
    setOpenInBrowserError(null);
    try {
      const page = await makePage(block.kind, block.content);
      const path = await join(await tempDir(), `little-monkey-artifact-${crypto.randomUUID()}.html`);
      await writeTextFile(path, page);
      await openPath(path);
    } catch (err) {
      setOpenInBrowserError(errorMessage(err));
    }
  };

  const tabs = [
    { id: "preview", label: t("ArtifactPane.previewTab") },
    { id: "code", label: t("ArtifactPane.codeTab") },
  ];

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 flex-col gap-2 border-b border-border px-3 py-2">
        <div className="flex items-center justify-between gap-2">
          <span className="min-w-0 truncate text-sm font-medium text-foreground" title={block.title}>
            {block.title}
          </span>
          <div className="flex shrink-0 items-center gap-1">
            <IconButton size="sm" onClick={() => setRefreshKey((k) => k + 1)} aria-label={t("ArtifactPane.refresh")}>
              <RefreshCw size={14} />
            </IconButton>
            <IconButton size="sm" onClick={() => void handleCopy()} aria-label={t("ArtifactPane.copyCode")}>
              {copyState === "copied" ? <Check size={14} /> : <Copy size={14} />}
            </IconButton>
            <div ref={saveRef} className="relative">
              <IconButton
                size="sm"
                onClick={() => (formats.length > 1 ? setChoosingFormat((open) => !open) : void handleSaveAs(formats[0]))}
                aria-label={t("ArtifactPane.saveAs")}
                aria-expanded={formats.length > 1 ? choosingFormat : undefined}
              >
                <Save size={14} />
              </IconButton>
              {choosingFormat && (
                <ContextMenu
                  className="right-0 top-full mt-1"
                  entries={formats.map((format) => ({
                    label: `${format.name} (.${format.extension})`,
                    onClick: () => void handleSaveAs(format),
                  }))}
                />
              )}
            </div>
            {isPage && (
              <IconButton size="sm" onClick={() => void handleOpenInBrowser()} aria-label={t("ArtifactPane.openInBrowser")}>
                <ExternalLink size={14} />
              </IconButton>
            )}
            <IconButton size="sm" onClick={close} aria-label={t("ArtifactPane.close")}>
              <X size={14} />
            </IconButton>
          </div>
        </div>

        <div className="flex items-center justify-between gap-2">
          {block.kind === "code" ? <span /> : <Tabs tabs={tabs} active={tab} onChange={(id) => setTab(id as ArtifactPaneTab)} />}
          {versions.length > 1 && (
            <select
              value={versionIndex >= 0 ? versionIndex : versions.length - 1}
              onChange={(event) => setSelectedRef(versions[Number(event.target.value)].ref)}
              aria-label={t("ArtifactPane.versionSelectorAriaLabel")}
              className="shrink-0 cursor-pointer rounded-md border border-border bg-surface-2 px-2 py-1 text-xs text-foreground"
            >
              {versions.map((version, index) => (
                <option key={`${version.ref.messageIndex}-${version.ref.blockIndex}`} value={index}>
                  {t("ArtifactPane.versionLabel", { n: index + 1 })}
                </option>
              ))}
            </select>
          )}
        </div>

        {saveError && <p className="text-xs text-danger">{t("ArtifactPane.saveError", { error: saveError })}</p>}
        {openInBrowserError && <p className="text-xs text-danger">{t("ArtifactPane.openInBrowserError", { error: openInBrowserError })}</p>}
      </div>

      {/* A new version, or Refresh, starts it all over. */}
      <div key={`${block.ref.messageIndex}-${block.ref.blockIndex}-${block.ref.fingerprint}-${refreshKey}`} className="min-h-0 flex-1 overflow-auto">
        {tab === "code" || block.kind === "code" ? (
          <ArtifactCode block={block} />
        ) : block.kind === "markdown" ? (
          <DocumentText content={block.content} />
        ) : block.kind === "table" ? (
          <TableOfData content={block.content} lang={block.lang} />
        ) : (
          <PagePreview block={block} />
        )}
      </div>
    </div>
  );
}

export default ArtifactPane;
