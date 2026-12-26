import { translate } from "./index";
import "./settingsTexts";

/**
 * A state, a kind or another fixed word that the app names in its data, such
 * as `needs_reconciliation`, in the chosen language. A word that `Words` does
 * not know is shown as it is, with spaces for the underscores.
 */
export function wordFor(value: string): string {
  const key = `Words.${value.replace(/[^A-Za-z0-9]+/g, "_")}`;
  const word = translate(key);
  return word === key ? value.replace(/_/g, " ") : word;
}
