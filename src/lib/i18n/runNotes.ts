import { useLocaleStore } from "../../store/localeStore";
import { shownError, TRANSLATIONS, translate } from "./index";
import { DEFAULT_LOCALE } from "./locales";
import { wordFor } from "./words";

/**
 * The notes in a run's record, in the chosen language.
 *
 * The record is written once and in English: its entries are hashed, the
 * command line reads them and a bug report quotes them. So the notes are
 * translated where they are shown, which covers the runs that exist already.
 * `locales/runNotes.ts` has each note as its writer puts it down. A note is
 * looked up in there together with its values, such as the number of files.
 *
 * What is not in there is shown as it is: an answer of the model, the output of
 * a check, a reason that somebody typed.
 */

type Kind = "RunNote" | "RunQuestion" | "RunPart";

interface Template {
  key: string;
  /** The fixed texts: one more than there are values between them. */
  texts: string[];
  names: string[];
  /** How much of it is fixed. */
  fixed: number;
  /** Whether it only adds something to another note. */
  adds: boolean;
}

const NUMBERS = new Set([
  "bytes", "calls", "cloned", "code", "count", "kb", "limit", "milestones", "more", "ms", "number", "percent", "results", "tokens", "tools", "total",
]);
/** What a command came to. */
const STATES = new Set(["passed", "failed", "cancelled", "inconclusive", "not_run", "timed out"]);
/** The most places that are tried for the values of one text. */
const MAX_TRIES = 2_000;

let templates: Record<Kind, Template[]> | undefined;

/** The notes as they are written. They arrive with the first other language. */
function templatesOf(kind: Kind): Template[] {
  if (templates) return templates[kind];
  const english = Object.entries(TRANSLATIONS[DEFAULT_LOCALE] ?? {});
  const read = (of: Kind): Template[] =>
    english
      .filter(([key]) => key.startsWith(`${of}.`))
      .map(([key, text]) => {
        const pieces = text.split(/\{\{(\w+)\}\}/);
        const texts = pieces.filter((_, index) => index % 2 === 0);
        const names = pieces.filter((_, index) => index % 2 === 1);
        return { key, texts, names, fixed: texts.join("").length, adds: names[0] === "note" || names[0] === "question" };
      })
      // What was added is taken off first. Then the longest is the most exact.
      .sort((left, right) => Number(right.adds) - Number(left.adds) || right.fixed - left.fixed);
  const all = { RunNote: read("RunNote"), RunQuestion: read("RunQuestion"), RunPart: read("RunPart") };
  if (all.RunNote.length > 0) templates = all;
  return all[kind];
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** `Fri 1 Jan 2027`, or two such days with "to" between them. */
function daysOf(text: string): string | undefined {
  const days = text.split(" to ").map((day) => {
    const [, date, month, year] = /^[A-Z][a-z]{2} (\d{1,2}) ([A-Z][a-z]{2}) (\d{4})$/.exec(day) ?? [];
    const index = MONTHS.indexOf(month);
    return index < 0 ? undefined : new Date(Number(year), index, Number(date));
  });
  const [first, last] = days;
  if (!first || days.length > 2 || (days.length === 2 && !last)) return undefined;
  const format = new Intl.DateTimeFormat(useLocaleStore.getState().locale, { weekday: "short", day: "numeric", month: "short", year: "numeric" });
  return last ? `${format.format(first)} – ${format.format(last)}` : format.format(first);
}

/**
 * The value for a placeholder as it is shown, or nothing if it cannot be that
 * value. The name says which ones can: a number, a word without spaces, a part
 * or a note that is known itself. Any other name takes any text.
 */
function valueOf(name: string, text: string): string | undefined {
  if (text === "" || text !== text.trim()) return undefined;
  if (NUMBERS.has(name)) return /^-?\d[\d.,\s]*$/.test(text) ? text : undefined;
  if (name.startsWith("part")) return known(text, "RunPart");
  switch (name) {
    case "note": return known(text, "RunNote");
    case "question": return known(text, "RunQuestion");
    case "when": return daysOf(text);
    case "state": return STATES.has(text) ? wordFor(text) : undefined;
    case "word": return /^[\w-]+$/.test(text) ? wordFor(text) : undefined;
    case "address": return /^\S*[.:/]\S*$/.test(text) ? text : undefined;
    case "connector": return /^(?:mcp|connector)_\S+$/.test(text) ? text : undefined;
    case "amount": case "site": case "step": case "target": case "tool": return /\s/.test(text) ? undefined : text;
    default: return text;
  }
}

/** The values of `text` if it reads like the template. */
function read(template: Template, text: string): Record<string, string> | undefined {
  const { texts, names } = template;
  const last = texts[texts.length - 1];
  if (names.length === 0) return text === texts[0] ? {} : undefined;
  if (text.length <= template.fixed || !text.startsWith(texts[0]) || !text.endsWith(last)) return undefined;
  const end = text.length - last.length;
  const values: Record<string, string> = {};
  let tries = 0;
  // A value can contain the fixed text that follows it, such as the name of a
  // button with " on " in it, so every place where that text stands is tried.
  const from = (start: number, index: number): boolean => {
    const next = index === names.length - 1;
    for (let stop = next ? end : text.indexOf(texts[index + 1], start); stop >= start && stop <= end; stop = text.indexOf(texts[index + 1], stop + 1)) {
      if (++tries > MAX_TRIES) return false;
      const value = valueOf(names[index], text.slice(start, stop));
      if (value !== undefined && (next || from(stop + texts[index + 1].length, index + 1))) {
        values[names[index]] = value;
        return true;
      }
      if (next) return false;
    }
    return false;
  };
  return from(texts[0].length, 0) ? values : undefined;
}

function known(text: string, kind: Kind): string | undefined {
  for (const template of templatesOf(kind)) {
    const values = read(template, text);
    if (values) return translate(template.key, values);
  }
  return undefined;
}

/** How an autonomous task ended, in front of its summary: `FAILED: …`. */
const OUTCOME = /^(RUNNING|SUCCEEDED|FAILED|PARTIALLY_COMPLETED|WAITING_APPROVAL|WAITING_USER|CANCELLED|BUDGET_EXHAUSTED|EXECUTION_TARGET_LOST|VERIFICATION_FAILED|DELIVERY_FAILED): ([^]+)$/;

function translated(text: string, ...kinds: Kind[]): string | undefined {
  if (useLocaleStore.getState().locale === DEFAULT_LOCALE) return undefined;
  const note = text.trim();
  for (const kind of kinds) {
    const whole = known(note, kind);
    if (whole !== undefined) return whole;
  }
  const [, outcome, summary] = OUTCOME.exec(note) ?? [];
  if (outcome) {
    const word = wordFor(outcome.toLowerCase());
    return `${word.charAt(0).toLocaleUpperCase()}${word.slice(1)}: ${translated(summary, ...kinds) ?? summary}`;
  }
  // A note on its own line, with the model's own words below it.
  const line = note.indexOf("\n");
  if (line < 0) return undefined;
  const first = known(note.slice(0, line).trimEnd(), "RunNote");
  return first === undefined ? undefined : first + note.slice(line);
}

/** A note from a run's record: a reason, a summary, a label or a status. */
export function noteFor(text: string): string {
  return translated(text, "RunNote") ?? text;
}

/** What the user was asked, or is asked now. */
export function questionFor(text: string): string {
  return translated(text, "RunQuestion", "RunNote") ?? text;
}

/** Why a run failed: a note if it is one, and otherwise an error with its cause. */
export function failureFor(text: string): string {
  return translated(text, "RunNote") ?? shownError(text);
}
