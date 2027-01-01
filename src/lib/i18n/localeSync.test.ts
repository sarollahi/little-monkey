/**
 * Every language says everything the app can say (roadmap K22).
 *
 * `keyLint.test.ts` checks that a key used in the code exists in English. This
 * file checks the other ten languages against English, and it FAILS the build:
 *
 * 1. **Key sets are identical.** A key renamed in English used to leave ten
 *    languages pointing at one that no longer existed, silently.
 * 2. **Placeholders match, per key.** A translation that drops a brace from
 *    `{{count}}` renders the literal text `{count}` in the UI: invisible to
 *    everyone who does not read that language, and the single most likely
 *    translation defect.
 * 3. **No value is empty.** An empty string is a blank label.
 * 4. **Every key has a text of the language's own.** For a long time a new
 *    feature could arrive with its English texts alone, and half of the app
 *    ended up English in every language. Now its texts come in all languages,
 *    or the check says which are missing. A text that is rightly the same
 *    everywhere, such as a product name, is still written down in each one.
 * 5. **Every placeholder is one that `t()` fills.** It knows `{{count}}` only.
 *    Check 2 does not see a `{count}` that English has as well, and the app
 *    shows it as it is written. This one reads English too.
 *
 * What it cannot check is that a translation is *good*. It does catch the
 * shortcut of copying the English sentence into every language.
 */
import { describe, expect, it } from "vitest";

import { en } from "./locales/enAll";
import { ALL_TRANSLATIONS } from "./allTranslations";
import { LOCALES, DEFAULT_LOCALE, type LocaleCode } from "./locales";
import { deTranslatedKeys } from "./locales/de";
import { deSettings } from "./locales/deSettings";
import { es419TranslatedKeys } from "./locales/es419";
import { es419Settings } from "./locales/es419Settings";
import { esESTranslatedKeys } from "./locales/esES";
import { esESSettings } from "./locales/esESSettings";
import { frTranslatedKeys } from "./locales/fr";
import { frSettings } from "./locales/frSettings";
import { hiTranslatedKeys } from "./locales/hi";
import { hiSettings } from "./locales/hiSettings";
import { idTranslatedKeys } from "./locales/id";
import { idSettings } from "./locales/idSettings";
import { itTranslatedKeys } from "./locales/it";
import { itSettings } from "./locales/itSettings";
import { jaTranslatedKeys } from "./locales/ja";
import { jaSettings } from "./locales/jaSettings";
import { koTranslatedKeys } from "./locales/ko";
import { koSettings } from "./locales/koSettings";
import { ptTranslatedKeys } from "./locales/pt";
import { ptSettings } from "./locales/ptSettings";

/** Every `{{placeholder}}` a string carries, as a set. */
function placeholdersOf(value: string): Set<string> {
  return new Set([...value.matchAll(/\{\{(\w+)\}\}/g)].map((match) => match[1]));
}

const TRANSLATED_KEYS: Partial<Record<LocaleCode, readonly string[]>> = {
  "de-DE": [...deTranslatedKeys, ...Object.keys(deSettings)],
  "es-419": [...es419TranslatedKeys, ...Object.keys(es419Settings)],
  "es-ES": [...esESTranslatedKeys, ...Object.keys(esESSettings)],
  "fr-FR": [...frTranslatedKeys, ...Object.keys(frSettings)],
  "hi-IN": [...hiTranslatedKeys, ...Object.keys(hiSettings)],
  "id-ID": [...idTranslatedKeys, ...Object.keys(idSettings)],
  "it-IT": [...itTranslatedKeys, ...Object.keys(itSettings)],
  "ja-JP": [...jaTranslatedKeys, ...Object.keys(jaSettings)],
  "ko-KR": [...koTranslatedKeys, ...Object.keys(koSettings)],
  "pt-BR": [...ptTranslatedKeys, ...Object.keys(ptSettings)],
};

const baseKeys = Object.keys(en);
const others = LOCALES.map((locale) => locale.code).filter((code) => code !== DEFAULT_LOCALE);

describe("every locale carries the base's key set", () => {
  it("has a base worth comparing against", () => {
    // A base that somehow parsed to nothing would make every assertion below
    // pass vacuously, which is the one way this gate could go quietly useless.
    expect(baseKeys.length).toBeGreaterThan(1000);
    expect(others.length).toBe(10);
  });

  for (const code of others) {
    describe(code, () => {
      const dict = ALL_TRANSLATIONS[code as LocaleCode];

      it("is missing none of the base's keys", () => {
        const missing = baseKeys.filter((key) => !(key in dict));
        expect(
          missing.slice(0, 20),
          `${code} is missing ${missing.length} key(s); run the locale through the en base`,
        ).toEqual([]);
      });

      it("carries no key the base does not have", () => {
        // An extra key is a rename that only landed on one side, or a typo.
        // Either way nothing reads it and it will never be shown.
        const extra = Object.keys(dict).filter((key) => !(key in en));
        expect(extra.slice(0, 20), `${code} has ${extra.length} key(s) the base does not`).toEqual(
          [],
        );
      });

      it("keeps every placeholder the base's string carries", () => {
        const broken: string[] = [];
        for (const key of baseKeys) {
          const wanted = placeholdersOf(en[key]);
          const got = placeholdersOf(dict[key] ?? "");
          const missing = [...wanted].filter((name) => !got.has(name));
          const invented = [...got].filter((name) => !wanted.has(name));
          if (missing.length || invented.length) {
            broken.push(
              `${key}: missing {{${missing.join("}}, {{")}}}${
                invented.length ? ` invented {{${invented.join("}}, {{")}}}` : ""
              }`,
            );
          }
        }
        expect(
          broken.slice(0, 20),
          `${code} has ${broken.length} key(s) whose placeholders do not match the base — ` +
            "a dropped brace renders as literal text in the UI",
        ).toEqual([]);
      });

      it("has no empty value", () => {
        const blank = Object.entries(dict)
          .filter(([, value]) => value.trim() === "")
          .map(([key]) => key);
        expect(blank.slice(0, 20), `${code} has ${blank.length} blank value(s)`).toEqual([]);
      });
    });
  }
});

/** Longer texts that are rightly the same in every language: code and commands. */
const SAME_EVERYWHERE = new Set([
  "ModelfileStudio.textareaPlaceholder",
  "ProductionDebug.verificationPlaceholder",
]);

describe("every language has its own texts", () => {
  for (const code of others) {
    it(`${code} translates every key`, () => {
      const own = new Set(TRANSLATED_KEYS[code as LocaleCode] ?? []);
      const missing = baseKeys.filter((key) => !own.has(key));
      expect(
        missing.slice(0, 20),
        `${code} shows English for ${missing.length} text(s); add them to its files in locales/`,
      ).toEqual([]);
    });
  }

  it("does not repeat an English sentence in all of them", () => {
    const copied = baseKeys.filter((key) => {
      const words = en[key].replace(/\{\{?\w+\}?\}/g, " ").match(/(?<!\S)[A-Za-z][a-z']+(?=[\s.,:;!?…]|$)/g);
      return (
        (words?.length ?? 0) >= 3 &&
        !SAME_EVERYWHERE.has(key) &&
        others.every((code) => ALL_TRANSLATIONS[code as LocaleCode][key] === en[key])
      );
    });
    expect(copied, "these read the same as English in every language").toEqual([]);
  });
});

/** Texts with a placeholder that `t()` leaves alone, because the component puts the value in itself. */
const FILLED_BY_THE_COMPONENT: Record<string, string> = {
  // `CollapsedBar` in ReviewPanel.tsx is given the text and the number of lines, and replaces `{count}`.
  "ReviewPanel.unmodifiedLines": "{count}",
};

/**
 * What is left in a text of placeholders that `t()` does not fill: `{count}`,
 * `{{count}`, `{{ count }}`. An example in JSON has quotes in its braces and is
 * no placeholder.
 */
function unfilledIn(value: string): string {
  return (value.replace(/\{\{\w+\}\}/g, "").match(/\{+[^{}"]+\}+/g) ?? []).join(" ");
}

describe("every placeholder is one that t() fills", () => {
  it("knows a placeholder from an example in JSON", () => {
    expect(unfilledIn("Release all {count}")).toBe("{count}");
    expect(unfilledIn("{{count} of {{ total }}, {{done}}")).toBe("{{count} {{ total }}");
    expect(unfilledIn('{{count}} times {"path": "src/index.ts"}')).toBe("");
  });

  for (const { code } of LOCALES) {
    it(`in ${code}`, () => {
      const dict = ALL_TRANSLATIONS[code];
      // An exception that no longer applies is reported as well.
      const wrong = [...new Set([...baseKeys, ...Object.keys(FILLED_BY_THE_COMPONENT)])]
        .filter((key) => unfilledIn(dict[key] ?? "") !== (FILLED_BY_THE_COMPONENT[key] ?? ""))
        .map((key) => `${key}: ${dict[key]}`);
      expect(wrong, "the app shows these braces as they are; write {{name}} with two on each side").toEqual([]);
    });
  }
});

describe("the way a person is addressed", () => {
  /** What a click sends to the model, which is spoken to as a chat partner. */
  const TO_THE_MODEL = /^(?:ChatWindow\.continuePrompt|NewPullRequest\.askAgentMessage|PullRequestBar\.\w+Message|TestsPanel\.fixMessage)$/;
  /** A path in an example. */
  const PATH = /\/du\//;

  it("is the formal one in German everywhere", () => {
    const german = ALL_TRANSLATIONS["de-DE"];
    const informal = Object.keys(german).filter(
      (key) => !TO_THE_MODEL.test(key) && !PATH.test(german[key]) && /(?<![-\w])(?:du|dich|dir|dein(?:e[nmrs]?)?)(?!\w)/i.test(german[key]),
    );
    expect(informal, "these say “du” where the rest of the app says “Sie”").toEqual([]);
  });
});
