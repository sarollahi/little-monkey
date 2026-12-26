/**
 * No component may read a store through a selector that builds its answer anew
 * on every call.
 *
 * A store hook compares what the selector returns with what it returned last
 * time. A new list is never the same as the last one, so the component renders
 * again, asks again and gets another new list, until React gives up with error
 * #185 and the error screen takes the panel's place. `useShallow` compares the
 * entries instead; for a missing list, one constant empty list does it.
 *
 * This reads the source, so it only knows what the text shows: selectors written
 * in place, and named ones (or functions that make one) from the same file or an
 * import.
 */
import { readdirSync, readFileSync } from "node:fs";
import { join, posix, relative, sep } from "node:path";
import ts from "typescript";
import { describe, expect, it } from "vitest";

/** Path relative to `src`, with forward slashes, to the text of the file. */
type Sources = Map<string, string>;

/** Methods that answer with a new list. */
const COPIES = new Set(["map", "filter", "flatMap", "flat", "slice", "concat", "toSorted", "toReversed", "toSpliced", "split"]);
/** Methods that answer with the list they were called on. */
const SAME_LIST = new Set(["sort", "reverse", "fill"]);
const COPIES_OF = new Set([
  "Object.keys", "Object.values", "Object.entries", "Object.fromEntries",
  "Array.from", "Array.of", "JSON.parse", "structuredClone",
]);

type FunctionNode = ts.ArrowFunction | ts.FunctionExpression | ts.FunctionDeclaration;

const isFunction = (node: ts.Node | undefined): node is FunctionNode =>
  node !== undefined && (ts.isArrowFunction(node) || ts.isFunctionExpression(node) || ts.isFunctionDeclaration(node));

/** The expression without brackets, casts and `!`. */
function bare(node: ts.Expression): ts.Expression {
  while (ts.isParenthesizedExpression(node) || ts.isAsExpression(node) || ts.isSatisfiesExpression(node) || ts.isNonNullExpression(node)) {
    node = node.expression;
  }
  return node;
}

/** Everything a function can return, leaving out the functions inside it. */
function returned(fn: FunctionNode): ts.Expression[] {
  if (!fn.body) return [];
  if (!ts.isBlock(fn.body)) return [fn.body];
  const found: ts.Expression[] = [];
  const visit = (node: ts.Node): void => {
    if (ts.isFunctionLike(node)) return;
    if (ts.isReturnStatement(node) && node.expression) found.push(node.expression);
    ts.forEachChild(node, visit);
  };
  visit(fn.body);
  return found;
}

function findFreshSelectors(sources: Sources): string[] {
  const parsed = new Map<string, ts.SourceFile>();
  const parse = (path: string): ts.SourceFile => {
    let file = parsed.get(path);
    if (!file) {
      file = ts.createSourceFile(path, sources.get(path)!, ts.ScriptTarget.Latest, true);
      parsed.set(path, file);
    }
    return file;
  };

  const importedFile = (from: string, specifier: ts.Expression): ts.SourceFile | undefined => {
    if (!ts.isStringLiteral(specifier) || !specifier.text.startsWith(".")) return undefined;
    const base = posix.join(posix.dirname(from), specifier.text);
    const path = [`${base}.ts`, `${base}.tsx`, `${base}/index.ts`, `${base}/index.tsx`, base].find((each) => sources.has(each));
    return path === undefined ? undefined : parse(path);
  };

  /** What `name` stands for among these statements, followed through imports. */
  const declaredIn = (statements: readonly ts.Statement[], name: string): ts.Node | undefined => {
    for (const statement of statements) {
      if (ts.isFunctionDeclaration(statement) && statement.name?.text === name) return statement;
      if (ts.isVariableStatement(statement)) {
        const variable = statement.declarationList.declarations.find((each) => ts.isIdentifier(each.name) && each.name.text === name);
        if (variable) return variable;
      }
      const links =
        ts.isImportDeclaration(statement) && statement.importClause?.namedBindings && ts.isNamedImports(statement.importClause.namedBindings)
          ? statement.importClause.namedBindings
          : ts.isExportDeclaration(statement) && statement.exportClause && ts.isNamedExports(statement.exportClause)
            ? statement.exportClause
            : undefined;
      const link = links?.elements.find((each) => each.name.text === name);
      const specifier = (statement as ts.ImportDeclaration | ts.ExportDeclaration).moduleSpecifier;
      if (link && specifier) {
        const target = importedFile(statement.getSourceFile().fileName, specifier);
        return target && declaredIn(target.statements, (link.propertyName ?? link.name).text);
      }
    }
    return undefined;
  };

  /** What a name stands for where it is used, looking outwards. */
  const declaration = (name: ts.Identifier): ts.Node | undefined => {
    for (let node: ts.Node = name; node; node = node.parent) {
      if (!ts.isBlock(node) && !ts.isSourceFile(node)) continue;
      const found = declaredIn(node.statements, name.text);
      if (found) return found;
    }
    return undefined;
  };

  const namedFunction = (name: ts.Identifier): FunctionNode | undefined => {
    const found = declaration(name);
    const value = found && ts.isVariableDeclaration(found) && found.initializer ? bare(found.initializer) : found;
    return isFunction(value) ? value : undefined;
  };

  const returnsFresh = (fn: FunctionNode, seen: Set<ts.Node>): boolean => {
    if (seen.has(fn)) return false;
    seen.add(fn);
    return returned(fn).some((value) => isFresh(value, fn, seen));
  };

  /** Whether running `within` again makes this expression a new object. */
  const isFresh = (expression: ts.Expression, within: FunctionNode, seen: Set<ts.Node>): boolean => {
    const node = bare(expression);
    const again = (each: ts.Expression) => isFresh(each, within, seen);
    if (ts.isArrayLiteralExpression(node) || ts.isObjectLiteralExpression(node) || ts.isNewExpression(node) || isFunction(node)) return true;
    if (ts.isConditionalExpression(node)) return again(node.whenTrue) || again(node.whenFalse);
    if (ts.isBinaryExpression(node)) {
      const operator = node.operatorToken.kind;
      if (operator === ts.SyntaxKind.AmpersandAmpersandToken) return again(node.right);
      if (operator === ts.SyntaxKind.QuestionQuestionToken || operator === ts.SyntaxKind.BarBarToken) return again(node.left) || again(node.right);
      return false;
    }
    if (ts.isIdentifier(node)) {
      // Only what the selector itself makes; anything outside it stays the same.
      const found = declaration(node);
      const own = found && ts.isVariableDeclaration(found) && found.getSourceFile() === within.getSourceFile() && found.pos >= within.pos && found.end <= within.end;
      return Boolean(own && found.initializer && again(found.initializer));
    }
    if (!ts.isCallExpression(node)) return false;
    const callee = bare(node.expression);
    if (COPIES_OF.has(callee.getText())) return true;
    if (ts.isPropertyAccessExpression(callee)) {
      if (COPIES.has(callee.name.text)) return true;
      if (SAME_LIST.has(callee.name.text)) return again(callee.expression);
      return callee.name.text === "reduce" && node.arguments.length > 1 && again(node.arguments[1]);
    }
    const called = isFunction(callee) ? callee : ts.isIdentifier(callee) ? namedFunction(callee) : undefined;
    return called !== undefined && returnsFresh(called, seen);
  };

  const isFreshSelector = (argument: ts.Expression): boolean => {
    const node = bare(argument);
    if (isFunction(node)) return returnsFresh(node, new Set());
    if (ts.isIdentifier(node)) {
      const fn = namedFunction(node);
      return fn !== undefined && returnsFresh(fn, new Set());
    }
    if (!ts.isCallExpression(node) || !ts.isIdentifier(node.expression) || node.expression.text === "useShallow") return false;
    // `selectQueue(sessionId)`: the selector is what the named function returns.
    const maker = namedFunction(node.expression);
    return maker !== undefined && returned(maker).map(bare).some((made) => isFunction(made) && returnsFresh(made, new Set()));
  };

  const hooks = new Set<string>();
  for (const [path, text] of sources) {
    if (!/from ["']zustand["']/.test(text)) continue;
    for (const statement of parse(path).statements) {
      if (!ts.isVariableStatement(statement)) continue;
      for (const { name, initializer } of statement.declarationList.declarations) {
        let made = initializer;
        while (made && ts.isCallExpression(made)) made = made.expression;
        if (made && ts.isIdentifier(made) && made.text === "create" && ts.isIdentifier(name)) hooks.add(name.text);
      }
    }
  }

  const offenders: string[] = [];
  const hookCall = new RegExp(`\\b(?:${[...hooks].join("|")})\\(`);
  for (const [path, text] of sources) {
    if (hooks.size === 0 || !hookCall.test(text)) continue;
    const file = parse(path);
    const visit = (node: ts.Node): void => {
      if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && hooks.has(node.expression.text) && node.arguments[0] && isFreshSelector(node.arguments[0])) {
        offenders.push(`${path}:${file.getLineAndCharacterOfPosition(node.getStart()).line + 1} ${node.expression.text}`);
      }
      ts.forEachChild(node, visit);
    };
    visit(file);
  }
  return offenders;
}

function appSources(): Sources {
  const src = join(process.cwd(), "src");
  return new Map(
    readdirSync(src, { recursive: true, withFileTypes: true })
      .filter((entry) => entry.isFile() && /\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name))
      .map((entry) => join(entry.parentPath, entry.name))
      .map((path) => [relative(src, path).split(sep).join("/"), readFileSync(path, "utf8")]),
  );
}

describe("the check", () => {
  const STORE = `
    import { create } from "zustand";
    export const useListStore = create<State>((set) => ({ list: [], byId: {} }));
    const EMPTY: Item[] = [];
    export function selectOpen(state: State) { return state.list.filter((item) => item.open); }
    export const selectNames = (state: State) => { const open = selectOpen(state); return open; };
    export const selectOf = (id: string) => (state: State) => state.byId[id] ?? [];
    export const selectOfStable = (id: string) => (state: State) => state.byId[id] ?? EMPTY;
    export const selectCount = (state: State) => selectOpen(state).length;
  `;
  const finds = (selector: string) =>
    findFreshSelectors(
      new Map([
        ["store/listStore.ts", STORE],
        ["store/index.ts", `export { selectOpen as selectOpenAgain } from "./listStore";`],
        [
          "components/List.tsx",
          `import { selectCount, selectNames, selectOf, selectOfStable, selectOpen, useListStore } from "../store/listStore";
           import { selectOpenAgain } from "../store";
           const NONE = [];
           export function List({ id }) { const value = useListStore(${selector}); return null; }`,
        ],
      ]),
    ).length > 0;

  it.each([
    "(state) => state.list.filter((item) => item.open)",
    "(state) => state.byId[id] ?? []",
    "(state) => (state.byId[id] || {}) as Item",
    "(state) => (id ? state.byId[id] : [])",
    "(state) => ({ list: state.list })",
    "(state) => [...state.list].sort()",
    "(state) => Object.values(state.byId)",
    "(state) => new Set(state.list)",
    "(state) => { const open = state.list?.filter(Boolean); return open; }",
    "(state) => { if (!id) return null; return state.list.map((item) => item.id); }",
    "(state) => state.list.reduce((all, item) => all, {})",
    "(state) => selectOpen(state)",
    "selectOpen",
    "selectOpenAgain",
    "selectNames",
    "selectOf(id)",
  ])("finds %s", (selector) => {
    expect(finds(selector)).toBe(true);
  });

  it.each([
    "",
    "(state) => state.list",
    "(state) => state.byId[id] ?? NONE",
    "(state) => state.byId[id] ?? null",
    "(state) => state.list.filter((item) => item.open).length",
    "(state) => state.list.find((item) => item.id === id)",
    "(state) => state.list.map((item) => item.id).join()",
    "(state) => state.list.reduce((sum, item) => sum + item.size, 0)",
    "selectCount",
    "selectOfStable(id)",
    "useShallow(selectOpen)",
    "useShallow((state) => state.list.filter((item) => item.open))",
  ])("lets %s pass", (selector) => {
    expect(finds(selector)).toBe(false);
  });
});

describe("store selectors in the app", () => {
  it("never build a new value on every call without useShallow", () => {
    expect(findFreshSelectors(appSources())).toEqual([]);
    // Reads the whole app, which takes a slow machine longer than the usual limit.
  }, 30_000);
});
