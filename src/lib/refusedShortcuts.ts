/** The shortcuts for the whole computer that the system did not give to the app.
 * `src-tauri/src/global_keys.rs` keeps the list. */
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface RefusedShortcut {
  purpose: "emergencyStop" | "companion" | "commandPalette" | "dictation";
  /** As in the settings: "CommandOrControl+Shift+K". */
  keys: string;
  /** Another program has it. Otherwise `reason` says what the system answered. */
  taken: boolean;
  reason: string;
}

/**
 * The refusal of one shortcut, as long as it lasts. Asking makes the app try
 * again, so a user who closes the other program and comes back sees it end.
 */
export function useRefusedShortcut(purpose: RefusedShortcut["purpose"]): RefusedShortcut | undefined {
  const [refused, setRefused] = useState<RefusedShortcut[]>([]);
  useEffect(() => {
    let mounted = true;
    const take = (list: RefusedShortcut[]) => {
      if (mounted) setRefused(list);
    };
    const ask = () => void invoke<RefusedShortcut[]>("refused_shortcuts").then(take, () => undefined);
    const listening = listen<RefusedShortcut[]>("global-shortcuts://refused", (event) => take(event.payload))
      .catch(() => () => undefined);
    ask();
    window.addEventListener("focus", ask);
    return () => {
      mounted = false;
      window.removeEventListener("focus", ask);
      void listening.then((stop) => stop());
    };
  }, []);
  return refused.find((refusal) => refusal.purpose === purpose);
}
