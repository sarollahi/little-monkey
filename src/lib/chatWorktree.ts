/**
 * Starting a chat in its own Git worktree: a folder and a branch of its own,
 * so that several chats can work on one repository without getting in each
 * other's way. See `src-tauri/src/chat_worktrees.rs`.
 */
import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import { sessionMessages } from "../store/sessionStore";
import { useWorkspaceStore } from "../store/workspaceStore";

/** Chats without messages that are to start in a new worktree. The value is
 * the worktree once it exists, for when only opening it failed. */
export const useWorktreeWishStore = create<{ wishes: Record<string, true | string> }>(() => ({ wishes: {} }));

export function wishForWorktree(sessionId: string, wish: true | string | null): void {
  useWorktreeWishStore.setState(({ wishes }) => {
    const { [sessionId]: _, ...others } = wishes;
    return { wishes: wish ? { ...others, [sessionId]: wish } : others };
  });
}

/** Makes and opens the worktree if one was asked for. Everything that sends a
 * chat's first message calls this right before; when it throws, the message
 * must not be sent. */
export async function startInWorktree(sessionId: string, message: string): Promise<void> {
  const wish = useWorktreeWishStore.getState().wishes[sessionId];
  if (!wish) return;
  if (sessionMessages(sessionId).length === 0) {
    let path = wish;
    if (path === true) {
      path = (await invoke<{ path: string }>("chat_worktree_create", { name: message })).path;
      wishForWorktree(sessionId, path);
    }
    await useWorkspaceStore.getState().openPrimary(path);
  }
  wishForWorktree(sessionId, null);
}
