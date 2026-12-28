/** A folder on another computer, or in WSL, that a chat works in. Mirrors
 * `RemoteWorkspaceSnapshot` in src-tauri/src/recipes.rs, which also goes with
 * each turn: how to reach the computer is looked up when the turn runs. */
export interface RemoteWorkspace {
  /** `ssh:` and the id of an execution target, or `wsl:` and a distribution. */
  computer: string;
  label: string;
  path: string;
}

/** For stored chats, which can come from another version or a damaged file. */
export function asRemoteWorkspace(value: unknown): RemoteWorkspace | null {
  if (typeof value !== "object" || value === null) return null;
  const { computer, label, path } = value as Record<string, unknown>;
  return typeof computer === "string" && typeof label === "string" && typeof path === "string"
    ? { computer, label, path }
    : null;
}

export const NOT_ON_ANOTHER_COMPUTER =
  "This chat works in a folder on another computer. Comparing models and crews only work with folders on this one.";
