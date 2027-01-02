import { create } from "zustand";

/** A line of a file of the open folder, to show in the Files tab. */
export interface FilePlace {
  path: string;
  line: number;
}

interface FilePlaceStore {
  /** A new object each time, so that asking for the same line again shows it again. */
  place: FilePlace | null;
  show: (place: FilePlace) => void;
  /** The Files tab has it. */
  taken: () => void;
}

export const useFilePlaceStore = create<FilePlaceStore>((set) => ({
  place: null,
  show: ({ path, line }) => set({ place: { path, line } }),
  taken: () => set({ place: null }),
}));
