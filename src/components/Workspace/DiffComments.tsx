import { useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Pencil, Send, Trash2, Wrench } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { useT } from "../../lib/i18n";
import { sendFirst } from "../../lib/messageQueue";
import { anchorOf, formatDiffComments, isOn, useDiffCommentStore, type DiffComment } from "../../store/diffCommentStore";
import { useSessionStore } from "../../store/sessionStore";
import { primaryRoot, useWorkspaceStore } from "../../store/workspaceStore";
import { Button, IconButton } from "../ui";
import type { DiffLine } from "./DiffViewer";

/** The chat comments go to: the one that is open, if it takes messages. */
export function useOpenChat() {
  const { t } = useT();
  // Only its id and title: the chat itself changes with every word of an answer.
  const session = useSessionStore(useShallow((s) => {
    const open = s.sessions.find((candidate) => candidate.id === s.activeSessionId);
    return open && !open.recoveryOnly ? { id: open.id, title: open.title } : null;
  }));
  return {
    session,
    send: (comments: readonly DiffComment[], intro: string) => {
      if (session) sendFirst(session.id, formatDiffComments(comments, intro, t("DiffComments.oldLine")), true);
    },
  };
}

export const useRoot = () => useWorkspaceStore((s) => primaryRoot(s.roots)?.path ?? "");

function Editor({ initial = "", onSave, onCancel }: { initial?: string; onSave: (text: string) => void; onCancel: () => void }) {
  const { t } = useT();
  const [text, setText] = useState(initial);
  const save = () => { if (text.trim()) onSave(text.trim()); };
  return (
    <div className="flex flex-col gap-1.5">
      <textarea
        autoFocus
        rows={2}
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.stopPropagation();
            onCancel();
          } else if (event.key === "Enter" && (event.ctrlKey || event.metaKey) && !event.nativeEvent.isComposing) {
            event.preventDefault();
            save();
          }
        }}
        aria-label={t("DiffComments.label")}
        placeholder={t("DiffComments.placeholder")}
        className="w-full resize-y rounded-md border border-border bg-background px-2 py-1.5 text-sm text-foreground outline-none focus:border-accent"
      />
      <div className="flex justify-end gap-1.5">
        <Button size="sm" variant="ghost" onClick={onCancel}>{t("DiffComments.cancel")}</Button>
        <Button size="sm" variant="primary" disabled={!text.trim()} onClick={save}>{t("DiffComments.save")}</Button>
      </div>
    </div>
  );
}

function Comment({ comment, moved = false }: { comment: DiffComment; moved?: boolean }) {
  const { t } = useT();
  const { edit, remove } = useDiffCommentStore.getState();
  const { session, send } = useOpenChat();
  const [editing, setEditing] = useState(false);
  if (editing) {
    return (
      <Editor
        initial={comment.text}
        onSave={(text) => { edit(comment.id, text); setEditing(false); }}
        onCancel={() => setEditing(false)}
      />
    );
  }
  const label = moved ? t("DiffComments.moved", { line: comment.line }) : comment.by === "review" ? t("ReviewChanges.finding") : null;
  return (
    <div data-comment={comment.id} className="flex flex-wrap items-center gap-1 rounded-md aria-[current=true]:outline-2 aria-[current=true]:outline-offset-4 aria-[current=true]:outline-accent">
      {/* With a label, the text gets the full width below it: the panel can be narrow. */}
      <p className={`min-w-0 whitespace-pre-wrap break-words text-sm text-foreground ${label ? "order-last basis-full" : "flex-1"}`}>{comment.text}</p>
      {label && <p className="min-w-0 flex-1 truncate text-[11px] text-faint" title={label}>{label}</p>}
      {comment.by === "review" && (
        <Button size="sm" variant="secondary" disabled={!session} title={session?.title} onClick={() => { send([comment], t("ReviewChanges.fixIntro")); remove(comment.id); }}>
          <Wrench size={12} /> {t("ReviewChanges.fix")}
        </Button>
      )}
      <IconButton size="sm" variant="ghost" aria-label={t("DiffComments.edit")} title={t("DiffComments.edit")} onClick={() => setEditing(true)}>
        <Pencil size={12} />
      </IconButton>
      <IconButton size="sm" variant="ghost" aria-label={t("DiffComments.remove")} title={t("DiffComments.remove")} onClick={() => remove(comment.id)}>
        <Trash2 size={12} />
      </IconButton>
    </div>
  );
}

const Box = ({ children }: { children: ReactNode }) => (
  <div className="flex flex-col gap-2 border-y border-border bg-surface px-3 py-2 font-sans">{children}</div>
);

/** Up and down move between the lines of a diff; only the first line of each
 * change is a tab stop. */
function moveFocus(event: KeyboardEvent<HTMLButtonElement>): void {
  const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
  if (!step) return;
  event.preventDefault();
  const buttons = [...event.currentTarget.closest("[data-diff]")?.querySelectorAll<HTMLElement>("[data-diff-line]") ?? []];
  buttons[buttons.indexOf(event.currentTarget) + step]?.focus();
}

export interface DiffComments {
  /** The number of a line, as a button that adds a comment to it. */
  number: (line: DiffLine, side: "old" | "new", tabStop: boolean) => ReactNode;
  /** What belongs below a line: its comments and the editor for a new one. */
  below: (line: DiffLine) => ReactNode;
  has: (line: DiffLine) => boolean;
  /** Comments on lines that are not in the diff any more. */
  moved: ReactNode;
}

const NUMBER_CLASSES = "w-10 shrink-0 select-none whitespace-nowrap pr-2 text-right text-muted";

/** `path` is null for a diff that cannot be commented on. */
export function useDiffComments(path: string | null, lines: readonly DiffLine[]): DiffComments {
  const { t } = useT();
  const root = useRoot();
  // Only this file's: a comment must not redraw every other file's diff.
  const comments = useDiffCommentStore(useShallow((s) =>
    path === null ? [] : s.comments.filter((comment) => comment.root === root && comment.path === path)));
  const [target, setTarget] = useState<DiffLine | null>(null);
  const opener = useRef<HTMLElement | null>(null);
  const isTarget = (line: DiffLine) => {
    if (!target) return false;
    const [a, b] = [anchorOf(target), anchorOf(line)];
    return a.side === b.side && a.line === b.line && a.code === b.code;
  };
  const close = () => {
    setTarget(null);
    opener.current?.focus();
  };
  const gone = comments.filter((comment) => !lines.some((line) => isOn(comment, line)));

  return {
    number: (line, side, tabStop) => {
      const number = side === "old" ? line.oldLineNo : line.newLineNo;
      // An unchanged line has two numbers and one place for comments.
      if (path === null || number === null || side !== anchorOf(line).side) return <span className={NUMBER_CLASSES}>{number ?? ""}</span>;
      return (
        <button
          type="button"
          data-diff-line
          tabIndex={tabStop ? 0 : -1}
          onKeyDown={moveFocus}
          onClick={(event) => {
            opener.current = event.currentTarget;
            setTarget(line);
          }}
          aria-label={t(side === "old" ? "DiffComments.addOld" : "DiffComments.add", { line: number })}
          className={`${NUMBER_CLASSES} flex cursor-pointer items-start justify-end hover:bg-accent hover:text-accent-foreground focus-visible:bg-accent focus-visible:text-accent-foreground focus-visible:outline-none`}
        >
          {number}
        </button>
      );
    },
    has: (line) => isTarget(line) || comments.some((comment) => isOn(comment, line)),
    below: (line) => {
      const own = comments.filter((comment) => isOn(comment, line));
      const writing = path !== null && isTarget(line);
      if (own.length === 0 && !writing) return null;
      return (
        <Box>
          {own.map((comment) => <Comment key={comment.id} comment={comment} />)}
          {writing && (
            <Editor
              onSave={(text) => {
                useDiffCommentStore.getState().add({ root, path, ...anchorOf(line), text });
                close();
              }}
              onCancel={close}
            />
          )}
        </Box>
      );
    },
    moved: gone.length > 0 && <Box>{gone.map((comment) => <Comment key={comment.id} comment={comment} moved />)}</Box>,
  };
}

/** Sends every comment on this workspace's changes to the open chat. */
export function DiffCommentBar() {
  const { t } = useT();
  const root = useRoot();
  const own = useDiffCommentStore(useShallow((s) => s.comments.filter((comment) => comment.root === root)));
  const { session, send } = useOpenChat();
  if (own.length === 0) return null;
  const clear = () => useDiffCommentStore.getState().clear(root);

  return (
    <div className="flex shrink-0 items-center gap-2 border-t border-border bg-surface px-3 py-2 text-sm">
      <span role="status" className="min-w-0 flex-1 truncate text-muted">
        {t(own.length === 1 ? "DiffComments.countOne" : "DiffComments.count", { count: own.length })}
      </span>
      <Button size="sm" variant="ghost" onClick={clear}>{t("DiffComments.discard")}</Button>
      <Button
        size="sm"
        variant="primary"
        disabled={!session}
        title={session?.title}
        onClick={() => {
          send(own, t("DiffComments.intro"));
          clear();
        }}
      >
        <Send size={13} /> {t("DiffComments.send")}
      </Button>
    </div>
  );
}
