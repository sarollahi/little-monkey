import { invoke } from "@tauri-apps/api/core";
import { useSessionStore } from "../store/sessionStore";
import { primaryRoot, useWorkspaceStore } from "../store/workspaceStore";
import type { RemoteWorkspace } from "./remoteWorkspace";

/**
 * The panels for files and changes show the folder of the open chat. That is the
 * open folder, or one on another computer. The answers are the same; only the
 * way to them differs. See `look_at` in src-tauri/src/bin/monkey-cli/remote_tools.rs.
 */
const VIEWS = {
  tool_list_dir: { view: "folder", of: "path" },
  tool_read_file: { view: "file", of: "path" },
  git_review: { view: "review", of: "mode" },
  git_changed_files: { view: "changed", of: null },
  git_file_diff: { view: "diff", of: "path" },
} as const;

export function lookInFolder<T>(remote: RemoteWorkspace | null, command: keyof typeof VIEWS, of = ""): Promise<T> {
  const { view, of: name } = VIEWS[command];
  return remote
    ? inTurn(() => invoke<T>("remote_folder_look", { view, computer: remote.computer, path: remote.path, of }))
    : invoke<T>(command, name ? { [name]: of } : undefined);
}

/** Each look is a connection of its own, and a computer refuses too many at once. */
const MOST_AT_ONCE = 3;
let open = 0;
const waiting: (() => void)[] = [];

async function inTurn<T>(work: () => Promise<T>): Promise<T> {
  // The one that ends hands its place on, so `open` stays as it is.
  if (open < MOST_AT_ONCE) open += 1;
  else await new Promise<void>((resolve) => waiting.push(resolve));
  try {
    return await work();
  } finally {
    const next = waiting.shift();
    if (next) next();
    else open -= 1;
  }
}

const openChatFolder = ({ sessions, activeSessionId }: ReturnType<typeof useSessionStore.getState>) =>
  sessions.find(({ id }) => id === activeSessionId)?.remoteWorkspace ?? null;

/** The folder of the open chat if it is on another computer, or `null`. */
export const useRemoteFolder = () => useSessionStore(openChatFolder);

/** The name that src-tauri/src/remote_connection.rs takes apart again. */
export const nameOfFolder = (remote: RemoteWorkspace | null, local: string) =>
  remote ? `${remote.computer}:${remote.path}` : local;

/** Whether the panels for files and changes have a folder to show. */
export const useHasShownFolder = () => {
  const remote = useRemoteFolder();
  return useWorkspaceStore((s) => Boolean(primaryRoot(s.roots))) || remote !== null;
};

/** Tells the folders that the panels can show apart, for what is kept about one. */
export const useShownFolder = () => {
  const remote = useRemoteFolder();
  return nameOfFolder(remote, useWorkspaceStore((s) => primaryRoot(s.roots)?.path ?? ""));
};

export const shownFolder = () =>
  nameOfFolder(openChatFolder(useSessionStore.getState()), primaryRoot(useWorkspaceStore.getState().roots)?.path ?? "");
