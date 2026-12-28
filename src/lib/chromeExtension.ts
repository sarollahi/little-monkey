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

export const chromeExtension = {
  view: () => invoke<ChromeExtensionView>("chrome_extension_view"),
  setUp: () => invoke<ChromeExtensionView>("chrome_extension_set_up"),
  setControl: (on: boolean) => invoke<ChromeExtensionView>("chrome_extension_set_control", { on }),
  showInSafari: () => invoke<void>("chrome_extension_show_in_safari"),
  remove: () => invoke<ChromeExtensionView>("chrome_extension_remove"),
};
