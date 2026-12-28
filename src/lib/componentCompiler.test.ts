import { createElement } from "react";
import * as React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { compileComponent, ComponentError } from "./componentCompiler";

/** Compiles, runs and draws a component the way the preview does. */
function draw(source: string, props: Record<string, unknown> = {}, modules: Record<string, unknown> = {}): string {
  const { code } = compileComponent(source);
  const exported: Record<string, unknown> = {};
  const known: Record<string, unknown> = { react: { ...React, default: React }, ...modules };
  const all = new Proxy(known, { get: (found, name: string) => found[name] ?? {} });
  new Function("$modules", "$exports", "React", code)(all, exported, React);
  return renderToStaticMarkup(createElement(exported.default as React.FC, props));
}

describe("compileComponent", () => {
  it("draws tags, attributes, text and lists like React's own compiler", () => {
    expect(draw(`
      import React, { useState } from "react";
      const items = ["a", "b"];
      export default function App() {
        const [n] = useState(2);
        const more = { title: "x", "data-k": 1 };
        return (
          <>
            <h1 className="p-4 flex" {...more}>Total: {n} &amp; more</h1>
            {/* a note */}
            <label htmlFor="q" hidden>
              two
              lines
            </label>
            <ul>{items.map((item) => <li key={item}>{item.toUpperCase()}</li>)}</ul>
            <input disabled value={\`\${n}\`} readOnly />
            {n > 1 ? <b>many</b> : null}{" "}
            <svg viewBox="0 0 1 1"><path d="M0 0" strokeWidth={2} /></svg>
          </>
        );
      }`)).toBe('<h1 class="p-4 flex" title="x" data-k="1">Total: 2 &amp; more</h1><label for="q" hidden="">two lines</label><ul><li>A</li><li>B</li></ul>'
        + '<input disabled="" readOnly="" value="2"/><b>many</b> <svg viewBox="0 0 1 1"><path d="M0 0" stroke-width="2"></path></svg>');
  });

  it("leaves types out", () => {
    expect(draw(`
      import { useMemo, type FC, useState } from "react";
      import type { Thing } from "./things";
      import { Kind } from "./kinds";
      interface Row { id: number; name?: string }
      type Pair<T> = [T, T];
      declare const outside: string;
      enum Size { Small, Large = 5, Huge, Named = "n" }
      function first<T extends Row>(rows: T[], or?: T): T { return rows[0] ?? or!; }
      const twice = <T,>(value: T): Pair<T> => [value, value];
      const pick = ({ a, b = 2 }: { a: number; b?: number }, ...rest: number[]): number => a + b + rest.length;
      class Store<T> extends Map<string, T> implements Iterable<unknown> {
        private readonly size2?: number = 7;
        static label: string = "store";
        public get(key: string): T | undefined { return super.get(key) as T | undefined; }
        total(this: Store<T>): number { return this.size2! + 1; }
      }
      const App: FC<{ rows?: Row[] }> = ({ rows = [{ id: 1, name: "one" }] satisfies Row[] }) => {
        const [kind, setKind] = useState<Kind | null>(null);
        const row = useMemo<Row>(() => first<Row>(rows), [rows]);
        let later!: string; later = "z";
        const sum = ((1, 2) as number) + pick({ a: 1 }, 1, 1);
        return <p title={(row as Row).name!}>{twice(row.id).join()} {Size.Huge} {Size[5]} {Size.Named} {sum} {later} {new Store().total()} {Store.label} {String(kind)}</p>;
      };
      export default App;`)).toBe('<p title="one">1,1 6 Large n 7 z 8 store null</p>');
  });

  it("names the packages that are really used", () => {
    expect(compileComponent(`
      import React from "react"; import { Sun, type LucideIcon } from "lucide-react"; import * as d3 from "d3";
      import { Props } from "./types"; import { Bar } from "recharts"; import "./style.css";
      export default (p: Props) => <Bar><Sun /></Bar>;`).imports).toEqual(["react", "lucide-react", "recharts", "./style.css"]);
  });

  it("understands the other ways to hand over a component", () => {
    const hello = "<i>hi</i>";
    expect(draw("const A = () => <i>hi</i>;\nexport { A as default };")).toBe(hello);
    expect(draw("export default () => <i>hi</i>")).toBe(hello);
    expect(draw("export default class extends React.Component { render() { return <i>hi</i>; } }")).toBe(hello);
    expect(draw("import { memo } from 'react';\nexport const B = 1;\nexport default memo(function A() { return <i>hi</i>; });")).toBe(hello);
    const parts = { "ui-kit": { Card: { Title: ({ children }: { children: string }) => createElement("i", null, children) } } };
    expect(draw("import * as Ui from 'ui-kit';\nexport default function A() { return <Ui.Card.Title>hi</Ui.Card.Title>; }", {}, parts)).toBe(hello);
  });

  it("says what is wrong", () => {
    expect(() => compileComponent("export default function A() { return <div>; }")).toThrow(ComponentError);
    expect(() => compileComponent("export * from './a';")).toThrow('export * from "./a"');
  });
});
