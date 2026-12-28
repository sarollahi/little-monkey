/**
 * No component writes a text for people straight into the code (roadmap K22).
 *
 * `keyLint.test.ts` sees a key that is missing and `localeSync.test.ts` a
 * missing translation. Neither sees a sentence that never became a key: it
 * stays English in every language. This file reads each component and fails on
 * such a text between the tags, in the attributes that people see or hear, and
 * in the choices between two texts.
 *
 * Give the text a key in `locales/enSettings.ts` (or `locales/enStart.ts` for a
 * part that is read at start) and write it in the ten languages. Something that
 * is the same in all of them, such as an example address, goes into `EXAMPLES`.
 */
import * as fs from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { describe, expect, it } from "vitest";

const SRC = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

/** The attributes that end up on the screen or in a screen reader. */
const SPOKEN = new Set([
  "alt", "aria-description", "aria-label", "aria-roledescription", "aria-valuetext", "cancelLabel", "confirmLabel",
  "description", "emptyText", "heading", "hint", "label", "message", "placeholder", "subtitle", "summary", "title", "tooltip",
]);

/** Names, formats and examples that no language translates. */
const EXAMPLES = new Set([
  "DOM", "SHA-256", "TLS", "URL", "null", "sherpa-onnx", "gpt-realtime-2.1", "marin", "gpt-image-1", "openai", "acme",
  "widgets", "main", "PROJ", "API_KEY", "cargo", "my-skill", "research-cluster", "owner/repository",
  "repo-index\ncustomer-docs", "search\nread_file", "sd_xl_base_1.0.safetensors", "monkey.example.com",
]);
/** An address, a path or a folder. */
const PLACE = /^(?:[a-z][a-z0-9+.-]*:\/\/|~?\/)\S*$|^[\w./-]+\/$/i;

/** The texts that an expression can turn into, without following variables. */
function textsOf(node: ts.Node | undefined): string[] {
  if (!node) return [];
  if (ts.isStringLiteralLike(node)) return [node.text];
  if (ts.isTemplateExpression(node)) {
    return [[node.head.text, ...node.templateSpans.map((span) => span.literal.text)].join(" ")];
  }
  if (ts.isParenthesizedExpression(node)) return textsOf(node.expression);
  if (ts.isConditionalExpression(node)) return [...textsOf(node.whenTrue), ...textsOf(node.whenFalse)];
  if (ts.isBinaryExpression(node)) {
    const operator = node.operatorToken.getText();
    // `open && "text"` shows its right side; `kind === "file"` shows nothing.
    if (operator === "&&") return textsOf(node.right);
    return /^(?:\?\?|\|\||\+)$/.test(operator) ? [...textsOf(node.left), ...textsOf(node.right)] : [];
  }
  return [];
}

export function fixedTexts(fileName: string, content: string): string[] {
  const source = ts.createSourceFile(fileName, content, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const found: string[] = [];
  const report = (node: ts.Node, text: string) => {
    const trimmed = text.trim().replace(/^[·:,()\s—-]+|[·:,()\s—-]+$/g, "");
    if (!/[A-Za-z]{3,}/.test(trimmed.replace(/&\w+;/g, "")) || EXAMPLES.has(trimmed) || PLACE.test(trimmed)) return;
    found.push(`${fileName}:${source.getLineAndCharacterOfPosition(node.getStart()).line + 1} ${JSON.stringify(trimmed)}`);
  };
  const visit = (node: ts.Node) => {
    if (ts.isJsxElement(node) && /^(?:code|kbd|pre|style)$/.test(node.openingElement.tagName.getText())) {
      visit(node.openingElement);
      return;
    }
    if (ts.isJsxText(node)) report(node, node.text);
    if (ts.isJsxExpression(node) && !ts.isJsxAttribute(node.parent)) {
      for (const text of textsOf(node.expression)) report(node, text);
    }
    if (ts.isJsxAttribute(node) && SPOKEN.has(node.name.getText())) {
      const value = node.initializer;
      for (const text of textsOf(value && ts.isJsxExpression(value) ? value.expression : value)) report(node, text);
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return found;
}

describe("texts written straight into a component", () => {
  it("are found between tags, in attributes and in choices", () => {
    const sample = `export const A = () => <div title="Close the panel">
      Hello there {busy ? "Working" : say("A.idle")} {open && "Opened"} {kind === "file" && <b>{say("A.b")}</b>}
      <input placeholder="https://example.com" aria-label={say("A.c")} /> <code>git status</code> SHA-256 · {n}
    </div>;`;
    expect(fixedTexts("A.tsx", sample)).toEqual([
      'A.tsx:1 "Close the panel"',
      'A.tsx:2 "Hello there"',
      'A.tsx:2 "Working"',
      'A.tsx:2 "Opened"',
    ]);
  });

  it("are in no component", () => {
    const files = fs.readdirSync(SRC, { recursive: true, encoding: "utf8" })
      .filter((file) => file.endsWith(".tsx") && !file.endsWith(".test.tsx"));
    expect(files.length).toBeGreaterThan(200);
    expect(files.flatMap((file) => fixedTexts(file, fs.readFileSync(path.join(SRC, file), "utf8")))).toEqual([]);
  }, 60_000);
});
