/**
 * Every field in the source has a name for a screen reader.
 *
 * The browser audit (`scripts/lib/browserAccessibility.mjs`) asks the browser for
 * the names, but only of what a screen shows without data. This reads the
 * source, so a field that appears after three clicks counts as well.
 *
 * A placeholder counts as a name because browsers use it as one. Spread
 * attributes are not followed, nor is any component except `Select`.
 */
import { describe, expect, it } from "vitest";
import * as fs from "node:fs";
import * as path from "node:path";
import ts from "typescript";

/** `Select` is the Studio's own: its plain field has the label of whoever uses it. */
const FIELDS = new Set(["input", "select", "textarea", "Select"]);
const WRAPPERS = new Set(["Select"]);
const NAMING = new Set(["aria-label", "aria-labelledby", "title", "placeholder"]);
/** Not shown, or opened by a button of its own that carries the name. */
const UNNAMED_TYPES = new Set(["hidden", "file"]);

function attributesOf(element: ts.JsxOpeningLikeElement): Map<string, ts.JsxAttribute> | null {
  const found = new Map<string, ts.JsxAttribute>();
  for (const attribute of element.attributes.properties) {
    if (ts.isJsxSpreadAttribute(attribute)) return null;
    found.set(attribute.name.getText(), attribute);
  }
  return found;
}

function isInWrapper(field: ts.Node): boolean {
  for (let node = field.parent; node; node = node.parent) {
    if (ts.isFunctionDeclaration(node)) return WRAPPERS.has(node.name?.text ?? "");
  }
  return false;
}

/** Whether a label around the field has more in it than the field and a space. */
function isLabelled(field: ts.Node): boolean {
  let inner: ts.Node = field;
  for (let node = field.parent; node; inner = node, node = node.parent) {
    if (!ts.isJsxElement(node)) continue;
    const name = node.openingElement.tagName.getText();
    if (name !== "label" && !/Label$|Field$/.test(name)) continue;
    if (name !== "label") return true;
    return node.children.some((child) => {
      if (child === inner) return false;
      if (ts.isJsxText(child)) return child.text.replace(/&nbsp;|\s/g, "").length > 0;
      if (ts.isJsxExpression(child)) return child.expression !== undefined;
      return true;
    });
  }
  return false;
}

export function unnamedFields(fileName: string, source: string): string[] {
  const file = ts.createSourceFile(fileName, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const labelled = new Set<string>();
  const collect = (node: ts.Node) => {
    if (ts.isJsxAttribute(node) && node.name.getText() === "htmlFor" && node.initializer) {
      labelled.add(node.initializer.getText());
    }
    ts.forEachChild(node, collect);
  };
  collect(file);
  const found: string[] = [];
  const visit = (node: ts.Node) => {
    if ((ts.isJsxSelfClosingElement(node) || ts.isJsxOpeningElement(node)) && FIELDS.has(node.tagName.getText())) {
      const attributes = attributesOf(node);
      const type = attributes?.get("type")?.initializer?.getText().replace(/["{}']/g, "") ?? "";
      const id = attributes?.get("id")?.initializer?.getText();
      const isNamed =
        attributes === null ||
        isInWrapper(node) ||
        UNNAMED_TYPES.has(type) ||
        Array.from(NAMING).some((name) => attributes.has(name)) ||
        (id !== undefined && labelled.has(id)) ||
        isLabelled(ts.isJsxOpeningElement(node) ? node.parent : node);
      if (!isNamed) {
        const { line } = file.getLineAndCharacterOfPosition(node.getStart());
        found.push(`${fileName}:${line + 1} <${node.tagName.getText()}>`);
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(file);
  return found;
}

function sources(folder: string): string[] {
  return fs.readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(folder, entry.name);
    if (entry.isDirectory()) return sources(full);
    return entry.name.endsWith(".tsx") && !entry.name.includes(".test.") ? [full] : [];
  });
}

describe("fields", () => {
  it("finds a field without a name and accepts every way of giving one", () => {
    const fields = (jsx: string) => unnamedFields("x.tsx", `const x = <>${jsx}</>;`).length;
    expect(fields("<select value={a} />")).toBe(1);
    expect(fields("<label>&nbsp;<input /></label>")).toBe(1);
    expect(fields('<label htmlFor="b">Name</label><input id="a" />')).toBe(1);
    expect(fields("<label>{t(key)}<input /></label>")).toBe(0);
    expect(fields("<label><span>Name</span><select /></label>")).toBe(0);
    expect(fields('<label htmlFor="a">Name</label><input id="a" />')).toBe(0);
    expect(fields("<label htmlFor={`${id}-a`}>Name</label><input id={`${id}-a`} />")).toBe(0);
    expect(fields("<input aria-label={t(key)} />")).toBe(0);
    expect(fields('<input type="hidden" />')).toBe(0);
    expect(fields("<input {...props} />")).toBe(0);
  });

  it("all have a name", () => {
    const root = path.resolve(__dirname, "..");
    const files = sources(root);
    expect(files.length).toBeGreaterThan(200);
    const found = files.flatMap((file) =>
      unnamedFields(path.relative(root, file), fs.readFileSync(file, "utf8")),
    );
    expect(found, `fields without a name:\n${found.join("\n")}`).toEqual([]);
  });
});
