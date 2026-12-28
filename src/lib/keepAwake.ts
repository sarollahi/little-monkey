import { invoke } from "@tauri-apps/api/core";

/** Mirrors `keep_awake.rs`'s `KeepAwakeMode`. */
export type KeepAwakeMode = "off" | "whileWorking" | "always";

/** Mirrors `keep_awake.rs`'s `KeepAwakeStatus`. */
export interface KeepAwakeStatus {
  mode: KeepAwakeMode;
  /** Whether the computer is being kept awake at this moment. */
  active: boolean;
  /** Why it is not, when the mode asks for it. */
  error: string | null;
}

export function keepAwakeStatus(): Promise<KeepAwakeStatus> {
  return invoke<KeepAwakeStatus>("keep_awake_status");
}

export function setKeepAwakeMode(mode: KeepAwakeMode): Promise<KeepAwakeStatus> {
  return invoke<KeepAwakeStatus>("keep_awake_set_mode", { mode });
}
