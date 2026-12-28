import { create } from "zustand";

/** A text file being edited in the Files tab. */
export interface FileDraft {
  /** The file as it was read, to notice when something else changed it. */
  opened: string;
  /** What the editor shows. Its lines always end in "\n". */
  text: string;
}

interface FileDraftStore {
  /** Kept here, not in the tab, so that an edit survives a look at another
   * file, panel or folder. */
  drafts: Readonly<Record<string, FileDraft>>;
  setDraft: (key: string, draft: FileDraft) => void;
  dropDraft: (key: string) => void;
}

export const useFileDraftStore = create<FileDraftStore>((set) => ({
  drafts: {},
  setDraft: (key, draft) => set((state) => ({ drafts: { ...state.drafts, [key]: draft } })),
  dropDraft: (key) =>
    set((state) => {
      const { [key]: _dropped, ...drafts } = state.drafts;
      return { drafts };
    }),
}));

export const draftKey = (root: string, path: string) => `${root}\n${path}`;

/** How the lines of a file end, or `null` when they end in different ways: an
 * editor would make them all the same, and change lines nobody touched. */
export function lineEnd(content: string): "\n" | "\r\n" | null {
  if (!content.includes("\r")) return "\n";
  return /(^|[^\r])\n|\r(?!\n)/.test(content) ? null : "\r\n";
}

export const toEditor = (content: string) => content.replaceAll("\r\n", "\n");

/** The draft as it goes into the file. */
export function toFile({ opened, text }: FileDraft): string {
  return lineEnd(opened) === "\r\n" ? text.replaceAll("\n", "\r\n") : text;
}

export const isChanged = (draft: FileDraft) => toFile(draft) !== draft.opened;
