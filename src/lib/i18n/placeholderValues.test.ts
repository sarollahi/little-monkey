/**
 * Every `{{placeholder}}` gets its value where the text is used (roadmap K22).
 *
 * `localeSync.test.ts` reads the texts and cannot know whether a component
 * gives the value: `t("Foo.count")` for "{{count}} files" shows the braces to
 * the person. This file reads the calls of `t()` and `translate()` in the
 * source and compares the names they pass with those in the English text.
 * `<Phrase text={t(…)} parts={…} />` passes the names in `parts` as well.
 *
 * - A text named in a call, also in a choice between two, needs its values in
 *   **that** call.
 * - A text that only a built key reaches, such as `` t(`Foo.${kind}`) ``, needs
 *   them in **one** call that can reach it. Which of the keys a call really
 *   builds is not to be seen here.
 * - A text with a placeholder that is named outside a call, in a table of keys
 *   for example, is reported, because nobody can say what it is given. Name it
 *   in the call, or add it to `GIVEN_ELSEWHERE` after a look at the place.
 */
import * as fs from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { describe, expect, it } from "vitest";

import { en } from "./locales/enAll";

const SRC = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

/** Texts that are named outside a call and get every value all the same. */
const GIVEN_ELSEWHERE = new Set([
  // Two tables of errors in KeyboardShortcutsPanel.tsx; both calls give `shortcut` to whichever error it is.
  "KeyboardShortcutsPanel.reservedShortcutError",
  // `explained` in i18n/index.ts puts the cause and the details in itself.
  "ErrorCause.withDetails",
]);

/** Files with a call whose values are put together at run time, so their names cannot be read. */
const VALUES_AT_RUN_TIME = new Set([
  // `problemText` passes on what the Rust side says about a problem.
  "lib/loraTraining.ts",
  // `known` reads the values out of the note itself; `runNotes.test.ts` checks that none is left open.
  "lib/i18n/runNotes.ts",
]);

interface Call {
  site: string;
  /** The keys written out in the call. */
  keys: string[];
  /** What a key built in the call looks like. */
  built: RegExp[];
  /** The names that get a value, or null if they cannot be read. */
  given: Set<string> | null;
}

/** The names in an object written out in the code; null for anything else. */
function namesIn(node: ts.Expression | undefined): Set<string> | null {
  if (!node) return new Set();
  if (!ts.isObjectLiteralExpression(node)) return null;
  const names = new Set<string>();
  for (const property of node.properties) {
    if (!property.name || ts.isComputedPropertyName(property.name)) return null;
    names.add(property.name.text);
  }
  return names;
}

/** The `parts` of the `Phrase` that a call gives its text to, if it does. */
function partsAround(call: ts.Node): Set<string> | null {
  let node = call.parent;
  while (ts.isConditionalExpression(node) || ts.isParenthesizedExpression(node)) node = node.parent;
  if (!ts.isJsxExpression(node) || !ts.isJsxAttribute(node.parent)) return new Set();
  const element = node.parent.parent.parent;
  if (element.tagName.getText() !== "Phrase") return new Set();
  for (const attribute of element.attributes.properties) {
    if (ts.isJsxAttribute(attribute) && attribute.name.getText() === "parts") {
      const value = attribute.initializer;
      return value && ts.isJsxExpression(value) ? namesIn(value.expression) : null;
    }
  }
  return new Set();
}

const escaped = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Reads one file: its calls, and the keys from `wanted` in quotes that are in none of them. */
function usesIn(file: string, content: string, wanted: ReadonlyMap<string, string[]>) {
  const source = ts.createSourceFile(file, content, ts.ScriptTarget.Latest, true, file.endsWith("x") ? ts.ScriptKind.TSX : ts.ScriptKind.TS);
  const siteOf = (node: ts.Node) => `${file}:${source.getLineAndCharacterOfPosition(node.getStart()).line + 1}`;
  const calls: Call[] = [];
  const outside: { key: string; site: string }[] = [];
  const inCall = new Set<ts.Node>();

  const readKey = (node: ts.Expression, call: Call): void => {
    if (ts.isStringLiteralLike(node)) {
      inCall.add(node);
      call.keys.push(node.text);
    } else if (ts.isTemplateExpression(node)) {
      const rest = node.templateSpans.map((span) => `.+${escaped(span.literal.text)}`).join("");
      call.built.push(new RegExp(`^${escaped(node.head.text)}${rest}$`));
    } else if (ts.isParenthesizedExpression(node)) {
      readKey(node.expression, call);
    } else if (ts.isConditionalExpression(node)) {
      readKey(node.whenTrue, call);
      readKey(node.whenFalse, call);
    } else if (ts.isBinaryExpression(node) && /^(?:\?\?|\|\|)$/.test(node.operatorToken.getText())) {
      readKey(node.left, call);
      readKey(node.right, call);
    }
  };

  const visit = (node: ts.Node) => {
    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && /^(?:t|translate)$/.test(node.expression.text) && node.arguments.length > 0) {
      const values = namesIn(node.arguments[1]);
      const parts = partsAround(node);
      const call: Call = { site: siteOf(node), keys: [], built: [], given: values && parts && new Set([...values, ...parts]) };
      readKey(node.arguments[0], call);
      calls.push(call);
    } else if (ts.isStringLiteralLike(node) && !inCall.has(node) && wanted.has(node.text)) {
      outside.push({ key: node.text, site: siteOf(node) });
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return { calls, outside };
}

/** What is wrong in these files, and the files with a call that cannot be read. */
export function withoutValues(files: [name: string, content: string][], texts: Record<string, string>) {
  const wanted = new Map<string, string[]>();
  for (const [key, text] of Object.entries(texts)) {
    const names = [...text.matchAll(/\{\{(\w+)\}\}/g)].map((match) => match[1]);
    if (names.length > 0) wanted.set(key, [...new Set(names)]);
  }
  const missingIn = (key: string, { given }: Call) => (given ? wanted.get(key)!.filter((name) => !given.has(name)) : []);
  const say = (key: string, call: Call) => `${call.site} ${key} without ${missingIn(key, call).join(", ")}`;

  // Most files neither call t() nor name a text; reading those as well takes twice as long.
  const areas = [...new Set([...wanted.keys()].map((key) => escaped(key.split(".")[0])))].join("|");
  const worthReading = new RegExp(`\\b(?:t|translate)\\(|["'\`](?:${areas})\\.`);
  const uses = files.filter(([, content]) => worthReading.test(content))
    .map(([file, content]) => ({ file, ...usesIn(file, content, wanted) }));
  const calls = uses.flatMap((use) => use.calls);
  const problems: string[] = [];
  const named = new Set<string>();
  for (const call of calls) {
    for (const key of call.keys.filter((candidate) => wanted.has(candidate))) {
      named.add(key);
      if (missingIn(key, call).length > 0) problems.push(say(key, call));
    }
  }
  for (const { key, site } of uses.flatMap((use) => use.outside)) {
    if (GIVEN_ELSEWHERE.has(key)) continue;
    named.add(key);
    problems.push(`${site} ${key} is named outside a call`);
  }
  const building = calls.filter((call) => call.built.length > 0);
  for (const key of wanted.keys()) {
    if (named.has(key)) continue;
    const reaching = building.filter((call) => call.built.some((pattern) => pattern.test(key)));
    if (reaching.length > 0 && reaching.every((call) => missingIn(key, call).length > 0)) {
      problems.push(...reaching.map((call) => say(key, call)));
    }
  }
  return { problems, unread: uses.filter((use) => use.calls.some((call) => call.given === null)).map((use) => use.file) };
}

describe("the values of placeholders", () => {
  it("are missed in a call, a choice, a phrase, a built key and a table", () => {
    const texts = {
      "A.files": "{{count}} files",
      "A.copied": "Copied {{count}} of {{total}}",
      "A.run": "Run {{command}} in {{folder}}",
      "A.end.failed": "{{tool}} failed",
      "A.end.stopped": "Stopped",
      "A.say.hello": "Hello {{name}}",
      "A.late": "{{minutes}} minutes late",
      "A.plain": "No value",
    };
    const sample = (code: string) => withoutValues([["A.tsx", code]], texts);

    expect(sample('t("A.files"); t("A.copied", { count }); t("A.plain");').problems).toEqual([
      "A.tsx:1 A.files without count",
      "A.tsx:1 A.copied without total",
    ]);
    expect(sample('t("A.files", { count: 1 }); t("A.copied", { count, "total": n });').problems).toEqual([]);
    expect(sample('t(one ? "A.plain" : "A.files"); translate(key ?? "A.late");').problems).toEqual([
      "A.tsx:1 A.files without count",
      "A.tsx:1 A.late without minutes",
    ]);
    expect(sample('<Phrase text={t("A.run", { folder })} parts={{ command: <code>ls</code> }} />').problems).toEqual([]);
    expect(sample('<Phrase text={t("A.run")} parts={{ command: <code>ls</code> }} />').problems).toEqual(["A.tsx:1 A.run without folder"]);
    expect(sample('<p title={t("A.run", { folder })}>{b}</p>').problems).toEqual(["A.tsx:1 A.run without command"]);
    // A built key: one call that gives the value is enough, none is not.
    expect(sample("t(`A.end.${state}`);").problems).toEqual(["A.tsx:1 A.end.failed without tool"]);
    expect(sample("t(`A.${key}`, { tool, name }); t(`A.say.${word}`); t(`A.end.${state}`);").problems).toEqual([
      "A.tsx:1 A.files without count",
      "A.tsx:1 A.copied without count, total",
      "A.tsx:1 A.run without command, folder",
      "A.tsx:1 A.late without minutes",
    ]);
    expect(sample('const WORDS = { late: "A.late", plain: "A.plain" }; t(WORDS[word], { minutes });').problems).toEqual([
      "A.tsx:1 A.late is named outside a call",
    ]);
    expect(sample('t("A.files", values);')).toEqual({ problems: [], unread: ["A.tsx"] });
    expect(sample('t("A.files", { ...values });').unread).toEqual(["A.tsx"]);
  });

  it("are given wherever the app uses a text", () => {
    const files = fs.readdirSync(SRC, { recursive: true, encoding: "utf8" })
      .map((file) => file.split(path.sep).join("/"))
      .filter((file) => /\.tsx?$/.test(file) && !/\.test\.tsx?$/.test(file) && !file.startsWith("lib/i18n/locales/"))
      .map((file): [string, string] => [file, fs.readFileSync(path.join(SRC, file), "utf8")]);
    expect(files.length).toBeGreaterThan(500);
    const { problems, unread } = withoutValues(files, en);
    expect(problems, "the app shows {{name}} to the person here; give t() the value").toEqual([]);
    expect(unread.filter((file) => !VALUES_AT_RUN_TIME.has(file)), "the names of the values cannot be read here; write them out in the call").toEqual([]);
  }, 60_000);
});
