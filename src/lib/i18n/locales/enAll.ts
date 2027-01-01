import { en as start } from "./en";
import { enSettings } from "./enSettings";
import { runNotes } from "./runNotes";

/** Every English text: what each other language is built on and checked against. */
export const en: Record<string, string> = { ...start, ...enSettings, ...runNotes };
