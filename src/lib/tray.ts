import { useEffect } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { create } from "zustand";

import { errorMessage } from "./errors";
import { useT } from "./i18n";

const STORAGE_KEY = "little-monkey-tray";

interface TrayChoice {
  showIcon: boolean;
  /** Closing the main window only hides it. Has no effect without the icon. */
  keepRunning: boolean;
}

interface TrayState extends TrayChoice {
  /** Whether this desktop has a place for the icon; `null` while unknown. */
  available: boolean | null;
  error: string | null;
  choose: (change: Partial<TrayChoice>) => void;
}

function storedChoice(): TrayChoice {
  try {
    const stored = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "{}") as Partial<TrayChoice>;
    return { showIcon: stored.showIcon !== false, keepRunning: stored.keepRunning === true };
  } catch {
    return { showIcon: true, keepRunning: false };
  }
}

export const useTrayStore = create<TrayState>((set, get) => ({
  ...storedChoice(),
  available: null,
  error: null,
  choose: (change) => {
    set(change);
    const { showIcon, keepRunning } = get();
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify({ showIcon, keepRunning }));
    } catch {
      // It still holds until the app is closed.
    }
  },
}));

/** Keeps the icon and its menu in step with the settings and the language. */
export function useTray(): void {
  const { t } = useT();
  const showIcon = useTrayStore((state) => state.showIcon);
  const keepRunning = useTrayStore((state) => state.keepRunning);
  const openLabel = t("Tray.open");
  const askLabel = t("Tray.ask");
  const quitLabel = t("Tray.quit");
  useEffect(() => {
    if (!isTauri() || getCurrentWindow().label !== "main") return;
    invoke<boolean>("tray_configure", {
      settings: { showIcon, keepRunning, openLabel, askLabel, quitLabel },
    }).then(
      (available) => useTrayStore.setState({ available, error: null }),
      (error: unknown) => useTrayStore.setState({ error: errorMessage(error) }),
    );
  }, [showIcon, keepRunning, openLabel, askLabel, quitLabel]);
}
