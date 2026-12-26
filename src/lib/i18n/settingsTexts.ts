/**
 * Adds the texts of the Settings window to the English ones. A module that
 * uses any of them imports this file, so that they arrive with its code and
 * the app does not read them at every start (`keyLint.test.ts` checks it).
 */
import { en } from "./locales/en";
import { enSettings } from "./locales/enSettings";

Object.assign(en, enSettings);
