/**
 * Turns the source of one React component (JSX, with or without types) into
 * plain JavaScript that a preview can run: types are left out, tags become
 * `React.createElement` calls, and imports and exports become reads from
 * `$modules` and writes to `$exports`.
 *
 * The parser does the hard part. What it finds is written back piece by piece,
 * so everything that needs no change stays as the model wrote it.
 */
import { parse } from "@babel/parser";

interface Node {
  type: string;
  start: number;
  end: number;
  // The parser's own shapes; every use below checks `type` first.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  [key: string]: any;
}

export interface CompiledComponent {
  code: string;
  /** The packages the code really uses. */
  imports: string[];
}

/** Something the preview cannot run, said in the words of the source. */
export class ComponentError extends Error {}

const TYPE_ONLY = new Set([
  "TSTypeAnnotation", "TSTypeParameterDeclaration", "TSTypeParameterInstantiation", "TSInterfaceDeclaration",
  "TSTypeAliasDeclaration", "TSDeclareFunction", "TSDeclareMethod", "TSModuleDeclaration", "TSIndexSignature",
  "TSClassImplements", "TSInterfaceHeritage", "TSExpressionWithTypeArguments",
]);
/** `value as Type` and the like: what stays is the value. */
const TYPED_VALUE = new Set(["TSAsExpression", "TSSatisfiesExpression", "TSNonNullExpression", "TSInstantiationExpression", "TSTypeAssertion"]);
const SKIPPED_KEYS = new Set(["type", "start", "end", "loc", "extra", "errors", "leadingComments", "innerComments", "trailingComments"]);

const isNode = (value: unknown): value is Node =>
  typeof value === "object" && value !== null && typeof (value as Node).type === "string" && typeof (value as Node).start === "number";

const isTypeOnly = (node: Node) => TYPE_ONLY.has(node.type) || node.declare === true || node.abstract === true && node.type !== "ClassDeclaration";

/** Text between tags the way React reads it: line breaks and the spaces around
 * them do not count, spaces within a line do. */
function tagText(text: string): string {
  const lines = text.split(/\r\n|\n|\r/);
  const last = lines.reduce((found, line, index) => (/[^ \t]/.test(line) ? index : found), 0);
  return lines.map((line, index) => {
    let kept = line.replace(/\t/g, " ");
    if (index > 0) kept = kept.replace(/^ +/, "");
    if (index < lines.length - 1) kept = kept.replace(/ +$/, "");
    return kept && index !== last ? `${kept} ` : kept;
  }).join("");
}

class Writer {
  /** The names each package was imported under. */
  readonly packages = new Map<string, string[]>();
  /** Every name that is left once the types are gone. */
  readonly used = new Set<string>(["React"]);
  private readonly source: string;

  constructor(source: string) {
    this.source = source;
  }

  /** The node as JavaScript. */
  write(node: Node): string {
    if (isTypeOnly(node)) return "";
    if (TYPED_VALUE.has(node.type)) return this.write(node.expression);
    switch (node.type) {
      // Its own range takes in the `?` and the type of a parameter.
      case "Identifier":
        this.used.add(node.name);
        return node.name;
      case "JSXElement": return this.element(node);
      case "JSXFragment": return this.call("React.Fragment", "null", node.children);
      case "ImportDeclaration": return this.import(node);
      case "ExportDefaultDeclaration": return this.defaultExport(node);
      case "ExportNamedDeclaration": return this.namedExport(node);
      case "ExportAllDeclaration": throw new ComponentError(`export * from "${node.source.value}"`);
      case "TSEnumDeclaration": return this.enum(node);
      case "TSParameterProperty": throw new ComponentError(this.source.slice(node.start, node.end));
      case "ClassDeclaration":
      case "ClassExpression": return this.class(node);
      case "ClassProperty":
      case "ClassPrivateProperty":
      case "ClassAccessorProperty":
      case "ClassMethod":
      case "ClassPrivateMethod": return this.member(node);
      default: return this.copy(node);
    }
  }

  /** The source of a node with its parts written anew. */
  private copy(node: Node, from = node.start): string {
    const parts: Node[] = [];
    for (const [key, value] of Object.entries(node)) {
      if (SKIPPED_KEYS.has(key)) continue;
      // `{ a }` names the same place twice.
      if (key === "key" && node.shorthand) continue;
      for (const part of Array.isArray(value) ? value : [value]) if (isNode(part) && part.start >= from) parts.push(part);
    }
    parts.sort((a, b) => a.start - b.start);
    let text = "";
    let at = from;
    for (const part of parts) {
      if (part.start < at) continue;
      // `this` as a parameter only gives it a type.
      if (part === node.params?.[0] && part.name === "this") {
        text += this.source.slice(at, part.start);
        at = part.end + (/^\s*,/.exec(this.source.slice(part.end))?.[0].length ?? 0);
        continue;
      }
      // The `!` or `?` between a name and its type.
      const between = this.source.slice(at, part.start);
      text += (part.type === "TSTypeAnnotation" ? between.replace(/[!?]\s*$/, "") : between) + this.write(part);
      at = part.end;
    }
    return text + this.source.slice(at, node.end);
  }

  private element(node: Node): string {
    const { name, attributes } = node.openingElement as { name: Node; attributes: Node[] };
    const props = attributes.map((attribute) => {
      if (attribute.type === "JSXSpreadAttribute") return `...${this.write(attribute.argument)}`;
      const key = JSON.stringify(this.tagName(attribute.name).replace(/^"|"$/g, ""));
      const value = attribute.value as Node | null;
      if (!value) return `${key}: true`;
      if (value.type === "StringLiteral") return `${key}: ${JSON.stringify(value.value.replace(/\s*\n\s*/g, " "))}`;
      return `${key}: ${this.write(value.type === "JSXExpressionContainer" ? value.expression : value)}`;
    });
    const plain = name.type === "JSXIdentifier" && /^[a-z]|-/.test(name.name);
    const tag = this.tagName(name);
    return this.call(plain ? JSON.stringify(tag) : tag, props.length ? `{${props.join(", ")}}` : "null", node.children);
  }

  private tagName(name: Node): string {
    if (name.type === "JSXMemberExpression") return `${this.tagName(name.object)}.${name.property.name}`;
    if (name.type === "JSXNamespacedName") return JSON.stringify(`${name.namespace.name}:${name.name.name}`);
    this.used.add(name.name);
    return name.name;
  }

  private call(tag: string, props: string, children: Node[]): string {
    const written = children.flatMap((child) => {
      if (child.type === "JSXText") {
        const text = tagText(child.value);
        return text ? [JSON.stringify(text)] : [];
      }
      if (child.type === "JSXSpreadChild") return [`...${this.write(child.expression)}`];
      if (child.type !== "JSXExpressionContainer") return [this.write(child)];
      return child.expression.type === "JSXEmptyExpression" ? [] : [this.write(child.expression)];
    });
    return `React.createElement(${[tag, props, ...written].join(", ")})`;
  }

  private import(node: Node): string {
    if (node.importKind === "type" || node.importKind === "typeof") return "";
    const from = `$modules[${JSON.stringify(node.source.value)}]`;
    const names = this.packages.get(node.source.value) ?? [];
    this.packages.set(node.source.value, names);
    // Without names it is there for what it does.
    if (node.specifiers.length === 0) names.push("React");
    return node.specifiers.map((specifier: Node) => {
      const local: string = specifier.local.name;
      if (specifier.importKind === "type" || specifier.importKind === "typeof") return "";
      names.push(local);
      // Several imports may give React the name it already has here.
      if (local === "React" && node.source.value === "react") return "";
      if (specifier.type === "ImportNamespaceSpecifier") return `const ${local} = ${from};`;
      const imported = specifier.type === "ImportDefaultSpecifier" ? "default" : (specifier.imported.name ?? specifier.imported.value);
      return `const ${local} = ${from}[${JSON.stringify(imported)}];`;
    }).join(" ");
  }

  private defaultExport(node: Node): string {
    const what = node.declaration as Node;
    if (isTypeOnly(what)) return "";
    if (/^(Function|Class)Declaration$/.test(what.type) && what.id) return `${this.write(what)}\n$exports.default = ${what.id.name};`;
    return `$exports.default = ${this.write(what)};`;
  }

  private namedExport(node: Node): string {
    if (node.exportKind === "type") return "";
    if (node.source) throw new ComponentError(`export … from "${node.source.value}"`);
    if (!node.declaration) {
      return node.specifiers
        .filter((specifier: Node) => specifier.exportKind !== "type")
        .map((specifier: Node) => `$exports[${JSON.stringify(specifier.exported.name ?? specifier.exported.value)}] = ${this.write(specifier.local)};`)
        .join(" ");
    }
    const what = node.declaration as Node;
    if (isTypeOnly(what)) return "";
    const names: string[] = what.type === "VariableDeclaration"
      ? what.declarations.filter((one: Node) => one.id.type === "Identifier").map((one: Node) => one.id.name)
      : [what.id.name];
    return `${this.write(what)}\n${names.map((name) => `$exports[${JSON.stringify(name)}] = ${name};`).join(" ")}`;
  }

  /** `enum` is the one type that also exists when the code runs. */
  private enum(node: Node): string {
    const name = node.id.name;
    let previous: string | null = null;
    const members = (node.members ?? node.body?.members ?? []).map((member: Node) => {
      const key = JSON.stringify(member.id.name ?? member.id.value);
      const value = member.initializer ? this.write(member.initializer) : previous === null ? "0" : `${name}[${previous}] + 1`;
      previous = key;
      return member.initializer?.type === "StringLiteral" ? `${name}[${key}] = ${value};` : `${name}[${name}[${key}] = ${value}] = ${key};`;
    });
    return `var ${name} = {}; ${members.join(" ")}`;
  }

  private class(node: Node): string {
    const parent = node.superClass ? ` extends ${this.write(node.superClass)}` : "";
    return `class${node.id ? ` ${node.id.name}` : ""}${parent} ${this.write(node.body)}`;
  }

  private member(node: Node): string {
    // `private readonly`, and the `?` or `!` after the name, are for the reader.
    const before = this.source.slice(node.start, node.key.start - (node.computed ? 1 : 0))
      .replace(/\b(public|private|protected|readonly|override)\b\s*/g, "");
    const opening = node.computed ? "[" : "";
    const rest = this.copy(node, node.key.start);
    const nameEnd = this.write(node.key).length + (node.computed ? 1 : 0);
    return before + opening + rest.slice(0, nameEnd) + rest.slice(nameEnd).replace(/^\s*[!?](?=\s*(?:[(=;]|$))/, "");
  }
}

export function compileComponent(source: string): CompiledComponent {
  let program: Node;
  try {
    program = parse(source, {
      sourceType: "module",
      plugins: ["jsx", "typescript"],
      createParenthesizedExpressions: true,
      allowReturnOutsideFunction: true,
    }).program as unknown as Node;
  } catch (error) {
    throw new ComponentError(error instanceof Error ? error.message : String(error));
  }
  const writer = new Writer(source);
  const code = writer.write(program);
  // An import of nothing but types looks like any other one.
  const used = [...writer.packages].filter(([, names]) => names.some((name) => writer.used.has(name)));
  return { code, imports: used.map(([name]) => name) };
}
