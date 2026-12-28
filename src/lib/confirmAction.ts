import { isTauri } from "@tauri-apps/api/core";
import { confirm } from "@tauri-apps/plugin-dialog";

/**
 * Asks before something that is hard to undo. True only if the user agreed.
 *
 * Do not use `window.confirm` for this. In the desktop app the dialog plugin
 * replaces it with a function that returns a promise, which every `if` takes
 * for a yes, and that shows nothing.
 */
export async function confirmAction(message: string): Promise<boolean> {
  if (!isTauri()) return window.confirm(message);
  try {
    return await confirm(message, { title: "Little Monkey", kind: "warning" });
  } catch (error) {
    // An unanswered question is a no.
    console.error("Failed to ask for confirmation", error);
    return false;
  }
}
