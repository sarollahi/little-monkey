import { invoke } from "@tauri-apps/api/core";

/** Mirrors `StorageKind` in `src-tauri/src/storage_usage.rs`. */
export type StorageKind =
  | "models"
  | "engines"
  | "chats"
  | "undoHistory"
  | "worktrees"
  | "studio"
  | "knowledge"
  | "extensions"
  | "updates"
  | "backups"
  | "backgroundService"
  | "webview"
  | "otherProfiles"
  | "other";

export interface StorageEntry {
  kind: StorageKind;
  bytes: number;
  /** The largest file or folder of this kind. */
  path: string;
}

export interface StorageReport {
  root: string;
  totalBytes: number;
  /** Largest first. */
  entries: StorageEntry[];
  /** `null` when the system does not say. */
  freeBytes: number | null;
  /** Files that could not be measured. */
  unreadable: number;
}

export interface StorageCleanup {
  removed: number;
  kept: number;
}

export const storageReport = () => invoke<StorageReport>("storage_report");

/** What can be deleted from the storage page itself. The rest is managed where
 * the app knows what is in use. */
export const STORAGE_CLEANUPS: Partial<Record<StorageKind, () => Promise<StorageCleanup>>> = {
  undoHistory: () => invoke<StorageCleanup>("storage_clear_undo_history"),
  worktrees: () => invoke<StorageCleanup>("storage_clear_worktrees"),
};

export const revealInFileManager = (path: string) => invoke<void>("reveal_in_finder", { path });
