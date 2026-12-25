import { create } from "zustand";
import type { DiffLine } from "../components/Workspace/DiffViewer";

/** A comment on one line of a diff, waiting to be sent to the agent. */
export interface DiffComment {
  id: string;
  /** The workspace folder the diff is of. */
  root: string;
  path: string;
  /** Removed lines are numbered as in the old file, all others as in the new one. */
  side: "old" | "new";
  line: number;
  /** The line as it was, to recognize it and to quote it. */
  code: string;
  text: string;
  /** Set when a model wrote it while reviewing the changes. */
  by?: "review";
}

export function anchorOf(line: DiffLine): Pick<DiffComment, "side" | "line" | "code"> {
  return line.type === "removed"
    ? { side: "old", line: line.oldLineNo ?? 0, code: line.text }
    : { side: "new", line: line.newLineNo ?? 0, code: line.text };
}

export function isOn(comment: DiffComment, line: DiffLine): boolean {
  const anchor = anchorOf(line);
  return comment.line === anchor.line && comment.side === anchor.side && comment.code === anchor.code;
}

interface DiffCommentStore {
  comments: DiffComment[];
  add: (comment: Omit<DiffComment, "id">) => void;
  edit: (id: string, text: string) => void;
  remove: (id: string) => void;
  /** Removes a workspace's comments, or only those a review wrote. */
  clear: (root: string, by?: DiffComment["by"]) => void;
}

export const useDiffCommentStore = create<DiffCommentStore>((set) => ({
  comments: [],
  add: (comment) => set((state) => ({ comments: [...state.comments, { ...comment, id: crypto.randomUUID() }] })),
  edit: (id, text) => set((state) => ({
    comments: state.comments.map((comment) => (comment.id === id ? { ...comment, text } : comment)),
  })),
  remove: (id) => set((state) => ({ comments: state.comments.filter((comment) => comment.id !== id) })),
  clear: (root, by) => set((state) => ({
    comments: state.comments.filter((comment) => comment.root !== root || (by !== undefined && comment.by !== by)),
  })),
}));

const MAX_CODE_CHARS = 300;

/** The comments as one message to the agent. */
export function formatDiffComments(
  comments: readonly DiffComment[],
  intro: string,
  oldLine: string,
): string {
  const sorted = [...comments].sort((a, b) => a.path.localeCompare(b.path) || a.line - b.line);
  return [intro, ...sorted.map(({ path, side, line, code, text }) => {
    const fence = "`".repeat(Math.max(3, ...[...code.matchAll(/`+/g)].map(([run]) => run.length + 1)));
    return `**\`${path}:${line}\`**${side === "old" ? ` (${oldLine})` : ""}\n${fence}\n${code.slice(0, MAX_CODE_CHARS)}\n${fence}\n${text}`;
  })].join("\n\n");
}
