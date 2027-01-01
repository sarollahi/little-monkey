import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

import { useT, shownError } from "../../lib/i18n";
import { isChanged, toEditor, toFile, useFileDraftStore, type FileDraft } from "../../store/fileDraftStore";
import { Button } from "../ui";

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** Edits a text file of the workspace. The draft stays in the store until it
 * is saved or given up. */
export function TextFileEditor({
  path,
  draftId,
  draft,
  line = null,
  onDone,
}: {
  path: string;
  draftId: string;
  draft: FileDraft;
  /** Where to put the cursor, if the file was opened at a line. */
  line?: number | null;
  /** Called once the draft is gone, with what the file holds, or `null` when
   * it should be read again. */
  onDone: (content: string | null) => void;
}) {
  const { t } = useT();
  const { setDraft, dropDraft } = useFileDraftStore.getState();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** What the file holds now, when that is not what was opened. */
  const [other, setOther] = useState<string | null>(null);
  const changed = isChanged(draft);
  const field = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const editor = field.current;
    if (!editor || line === null) return;
    const lines = editor.value.split("\n");
    const before = lines.slice(0, line - 1);
    const start = before.reduce((length, text) => length + text.length + 1, 0);
    editor.setSelectionRange(start, start + (lines[line - 1]?.length ?? 0));
    // No line is wrapped, so all are of the same height.
    editor.scrollTop = (before.length / lines.length) * editor.scrollHeight - editor.clientHeight / 2;
  }, [line]);

  const finish = (content: string | null) => {
    dropDraft(draftId);
    onDone(content);
  };

  const save = async (opened: string) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    const content = toFile(draft);
    try {
      if (await invoke<boolean>("file_save", { path, opened, content })) finish(content);
      else setOther(await invoke<string>("tool_read_file", { path }));
    } catch (reason) {
      setError(messageOf(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <textarea
        ref={field}
        autoFocus
        aria-label={t("TextFileEditor.label", { path })}
        spellCheck={false}
        readOnly={busy}
        value={draft.text}
        onChange={(event) => setDraft(draftId, { ...draft, text: event.target.value })}
        onKeyDown={(event) => {
          if (event.key.toLowerCase() !== "s" || !(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) return;
          event.preventDefault();
          event.stopPropagation();
          if (changed && other === null) void save(draft.opened);
        }}
        className="min-h-0 flex-1 resize-none overflow-auto whitespace-pre bg-background p-3 font-mono text-[11px] leading-relaxed text-foreground outline-none"
      />
      {error && (
        <p role="alert" className="shrink-0 px-3 pt-2 text-xs text-danger">
          {shownError(error)}
        </p>
      )}
      {other === null ? (
        <div className="flex shrink-0 items-center gap-2 px-3 py-2">
          <Button size="sm" variant="primary" disabled={!changed || busy} onClick={() => void save(draft.opened)}>
            {t("TextFileEditor.save")}
          </Button>
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => finish(null)}>
            {t(changed ? "TextFileEditor.discard" : "TextFileEditor.cancel")}
          </Button>
        </div>
      ) : (
        <div role="alert" className="flex shrink-0 flex-wrap items-center gap-2 px-3 py-2 text-xs text-foreground">
          <span className="min-w-40 flex-1">{t("TextFileEditor.changedElsewhere")}</span>
          <Button size="sm" variant="secondary" disabled={busy} onClick={() => finish(other)}>
            {t("TextFileEditor.useTheirs")}
          </Button>
          <Button size="sm" variant="danger" disabled={busy} onClick={() => void save(other)}>
            {t("TextFileEditor.useMine")}
          </Button>
        </div>
      )}
    </div>
  );
}

/** A draft of `content`. */
export const newDraft = (content: string): FileDraft => ({ opened: content, text: toEditor(content) });
