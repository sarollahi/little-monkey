import { useCallback, useEffect, useSyncExternalStore } from "react";
import { useLocaleStore } from "../../store/localeStore";
import { DEFAULT_LOCALE, LOCALES, type LocaleCode } from "./locales";
import { en } from "./locales/en";
import { causeOf } from "./causes";

export { LOCALES, DEFAULT_LOCALE };
export type { LocaleCode };

export const TRANSLATIONS: Partial<Record<LocaleCode, Record<string, string>>> = {
  "en-US": en,
};

/** One language from its two files. They are two so that neither chunk passes the size limit of the build. */
async function joined(...parts: Promise<Record<string, string>>[]): Promise<Record<string, string>> {
  return Object.assign({}, ...(await Promise.all(parts)));
}

const localeLoaders: Record<LocaleCode, () => Promise<Record<string, string>>> = {
  "en-US": async () => en,
  "fr-FR": () => joined(import("./locales/fr").then((file) => file.fr), import("./locales/frSettings").then((file) => file.frSettings)),
  "de-DE": () => joined(import("./locales/de").then((file) => file.de), import("./locales/deSettings").then((file) => file.deSettings)),
  "hi-IN": () => joined(import("./locales/hi").then((file) => file.hi), import("./locales/hiSettings").then((file) => file.hiSettings)),
  "id-ID": () => joined(import("./locales/id").then((file) => file.id), import("./locales/idSettings").then((file) => file.idSettings)),
  "it-IT": () => joined(import("./locales/it").then((file) => file.it), import("./locales/itSettings").then((file) => file.itSettings)),
  "ja-JP": () => joined(import("./locales/ja").then((file) => file.ja), import("./locales/jaSettings").then((file) => file.jaSettings)),
  "ko-KR": () => joined(import("./locales/ko").then((file) => file.ko), import("./locales/koSettings").then((file) => file.koSettings)),
  "pt-BR": () => joined(import("./locales/pt").then((file) => file.pt), import("./locales/ptSettings").then((file) => file.ptSettings)),
  "es-419": () => joined(import("./locales/es419").then((file) => file.es419), import("./locales/es419Settings").then((file) => file.es419Settings)),
  "es-ES": () => joined(import("./locales/esES").then((file) => file.esES), import("./locales/esESSettings").then((file) => file.esESSettings)),
};

/** The notes of a run as they are written, to recognise them by: see `runNotes.ts`. English shows them as they are. */
async function loadRunNotes(): Promise<void> {
  Object.assign(en, (await import("./locales/runNotes")).runNotes);
}

const localeLoads = new Map<LocaleCode, Promise<void>>();
const listeners = new Set<() => void>();
let translationsRevision = 0;

/**
 * Loads one locale exactly once. Startup awaits this before the first render
 * and `useT` also invokes it for later in-app locale changes.
 */
export function loadLocaleTranslations(locale: LocaleCode): Promise<void> {
  if (TRANSLATIONS[locale]) return Promise.resolve();
  const inFlight = localeLoads.get(locale);
  if (inFlight) return inFlight;

  const load = Promise.all([localeLoaders[locale](), locale === DEFAULT_LOCALE ? undefined : loadRunNotes()])
    .then(([dict]) => {
      TRANSLATIONS[locale] = dict;
      translationsRevision += 1;
      for (const listener of listeners) listener();
    })
    .catch((error: unknown) => {
      console.error(`Failed to load translations for ${locale}:`, error);
    })
    .finally(() => {
      localeLoads.delete(locale);
    });
  localeLoads.set(locale, load);
  return load;
}

function subscribeToTranslations(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function translationSnapshot(): number {
  return translationsRevision;
}

type TranslateVars = Record<string, string | number>;

/** The placeholders that carry the text of an error into a sentence. */
const ERROR_VARS = new Set(["error", "skillError", "cause", "problem", "reason", "e"]);

/** Texts whose `reason` is no error but what a model, a recording or a catalog says about its own suggestion. */
const NO_ERROR_IN = /\.(modelRationale|retiredTooltip\w+)$|DraftReview\.wait$/;

function interpolate(locale: LocaleCode, key: string, template: string, vars?: TranslateVars): string {
  if (!vars) return template;
  const explains = !NO_ERROR_IN.test(key);
  return template.replace(/\{\{(\w+)\}\}/g, (match, name: string) => {
    if (!(name in vars)) return match;
    const value = String(vars[name]);
    return explains && ERROR_VARS.has(name) ? explained(locale, value) : value;
  });
}

function lookUp(locale: LocaleCode, key: string, vars?: TranslateVars): string {
  const fallback = TRANSLATIONS[DEFAULT_LOCALE] ?? en;
  return interpolate(locale, key, TRANSLATIONS[locale]?.[key] ?? fallback[key] ?? key, vars);
}

/**
 * An error with its cause in the chosen language and the original text behind
 * it. The text comes back as it is in English, when no cause is recognised,
 * and when it was explained before.
 */
function explained(locale: LocaleCode, text: string): string {
  const dict = TRANSLATIONS[locale];
  if (locale === DEFAULT_LOCALE || !dict) return text;
  const key = causeOf(text);
  const cause = key ? dict[key] : undefined;
  const frame = dict["ErrorCause.withDetails"];
  if (!cause || !frame || text.includes(cause)) return text;
  return frame.replace(/\{\{(\w+)\}\}/g, (_, part: string) => (part === "cause" ? cause : text.trim()));
}

/**
 * An error the way a person should see it: use it where the text of an error
 * is put on the screen. The app itself keeps the original text, because code
 * compares it and logs carry it.
 */
export function shownError<T>(error: T): T | string {
  return typeof error === "string" ? explained(useLocaleStore.getState().locale, error) : error;
}

/**
 * `t` for code that is no component: a helper that a component calls while it
 * renders, or a message of a store. It gives the text in the language of this
 * moment, so call it when the text is needed and keep the key, not the text.
 */
export function translate(key: string, vars?: TranslateVars): string {
  return lookUp(useLocaleStore.getState().locale, key, vars);
}

/**
 * Translation hook: keys are `"ComponentName.thing"` namespaced per source
 * file so two files can never collide. Falls back to the English string
 * (then the raw key) for anything missing in the active locale's dict, so a
 * partial translation never renders blank.
 *
 * `t` keeps its identity until the language or its loaded strings change, so
 * it can sit in a dependency list. A new function per render would undo every
 * `useCallback` and `memo` it reaches, the chat transcript included.
 */
export function useT() {
  const locale = useLocaleStore((state) => state.locale);
  useSyncExternalStore(subscribeToTranslations, translationSnapshot, translationSnapshot);
  useEffect(() => {
    void loadLocaleTranslations(locale);
  }, [locale]);
  const fallback = TRANSLATIONS[DEFAULT_LOCALE] ?? en;
  const dict = TRANSLATIONS[locale] ?? fallback;

  const t = useCallback((key: string, vars?: TranslateVars): string => {
    const template = dict[key] ?? fallback[key] ?? key;
    return interpolate(locale, key, template, vars);
  }, [dict, fallback, locale]);

  return { t, locale };
}

export default useT;
