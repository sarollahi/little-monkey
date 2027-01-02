import { invoke } from "@tauri-apps/api/core";

export interface ChromeExtensionView {
  /** The folder to load into Chrome, once it is set up. */
  folder: string | null;
  /** The same for Firefox. */
  firefox_folder: string | null;
  /** Whether it is set up for Safari, which has it from the app. */
  safari: boolean;
  /** The browsers on this computer that the extension runs in. */
  browsers: string[];
  connected: boolean;
  /** Whether the agent may take pictures and use mouse and keyboard there. */
  control: boolean;
}

/** A browser whose panel may answer the agent's questions. */
export interface PairedBrowser {
  name: string;
  since_ms: number;
}

export const chromeExtension = {
  view: () => invoke<ChromeExtensionView>("chrome_extension_view"),
  setUp: () => invoke<ChromeExtensionView>("chrome_extension_set_up"),
  setControl: (on: boolean) => invoke<ChromeExtensionView>("chrome_extension_set_control", { on }),
  showInSafari: () => invoke<void>("chrome_extension_show_in_safari"),
  /** A code to type into the panel. It is shown and never saved anywhere. */
  pairingCode: () => invoke<string>("chrome_pairing_code"),
  pairedBrowsers: () => invoke<PairedBrowser[]>("chrome_paired_browsers"),
  unpairBrowsers: () => invoke<void>("chrome_unpair_browsers"),
  remove: () => invoke<ChromeExtensionView>("chrome_extension_remove"),
};
