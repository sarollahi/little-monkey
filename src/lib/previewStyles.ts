import { compile } from "tailwindcss";
import tailwind from "tailwindcss/index.css?raw";

/** The Tailwind classes that `source` uses, as a style sheet. Every word of it
 * is tried: Tailwind passes over those that are no class. */
export async function tailwindStyles(source: string): Promise<string> {
  const compiler = await compile(tailwind);
  return compiler.build([...new Set(source.split(/[\s"'`]+/))].filter((word) => word !== "" && word.length < 200));
}
