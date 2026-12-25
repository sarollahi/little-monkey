import { Children, isValidElement, lazy, Suspense, useMemo, type MouseEvent, type ReactNode } from "react";
import ReactMarkdown, { type Components, type Options } from "react-markdown";
import remarkGfm from "remark-gfm";

import { useT } from "../../lib/i18n";
import remarkChatMath from "./remarkChatMath";

// Loaded with the first formula: most chats never have one.
const KatexFormula = lazy(() => import("./KatexFormula"));

/** One tilde stays as written: "~5 minutes" is not the start of crossed-out text. */
export const REMARK_PLUGINS: NonNullable<Options["remarkPlugins"]> = [[remarkGfm, { singleTilde: false }], remarkChatMath];

/** Flattens a `<code>` element's React children back into the plain text it
 * was rendered from — react-markdown gives a fenced code block's body as a
 * single string child in the overwhelming majority of cases, but this walks
 * arrays/nested elements defensively rather than assuming that shape. */
export function flattenToString(node: ReactNode): string {
  if (typeof node === "string") return node;
  if (typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(flattenToString).join("");
  if (isValidElement(node)) return flattenToString((node.props as { children?: ReactNode }).children);
  return "";
}

function Formula({ source, display }: { source: string; display: boolean }) {
  return (
    <Suspense fallback={<code>{source}</code>}>
      <KatexFormula source={source} display={display} />
    </Suspense>
  );
}

/** The `<code>` inside a `<pre>`, which is how Markdown writes a block of code. */
export function codeInside(children: ReactNode): { className?: string; children?: ReactNode } | null {
  const only = Children.count(children) === 1 ? Children.only(children) : null;
  return isValidElement(only) ? (only.props as { className?: string; children?: ReactNode }) : null;
}

/** A `$$` block or a fence tagged `math`, or null for any other block. */
export function mathBlock(children: ReactNode): ReactNode | null {
  const code = codeInside(children);
  if (!code || !/(?:^|\s)language-math(?:\s|$)/.test(code.className ?? "")) return null;
  return <div className="my-4"><Formula source={flattenToString(code.children).trim()} display /></div>;
}

/** A footnote's link leads within its own message, not to a page. */
function followWithin(event: MouseEvent<HTMLAnchorElement>, id: string): void {
  event.preventDefault();
  const message = event.currentTarget.closest(".prose");
  const target = [...(message?.querySelectorAll("[id]") ?? [])].find((element) => element.id === id);
  target?.scrollIntoView({ block: "nearest" });
}

/**
 * `react-markdown` component overrides. Styling itself comes from the
 * `@tailwindcss/typography` `prose` classes applied to the wrapping element —
 * these overrides only adjust behavior (external links open in a new tab, wide
 * tables scroll, formulas are drawn) rather than appearance.
 */
export const markdownComponents: Components = {
  a: ({ children, href, node: _node, ...footnote }) => href?.startsWith("#")
    ? <a {...footnote} href={href} onClick={(event) => followWithin(event, decodeURIComponent(href.slice(1)))}>{children}</a>
    : <a href={href} target="_blank" rel="noreferrer">{children}</a>,
  table: ({ children }) => <div className="overflow-x-auto"><table>{children}</table></div>,
  code: ({ className, children }) => /(?:^|\s)language-math(?:\s|$)/.test(className ?? "")
    ? <Formula source={flattenToString(children).trim()} display={/math-display/.test(className ?? "")} />
    : <code className={className}>{children}</code>,
  pre: ({ children }) => mathBlock(children) ?? <pre>{children}</pre>,
};

/** Markdown with tables, task lists, crossed-out text, footnotes and math. */
export default function Markdown({ children, components = markdownComponents }: { children: string; components?: Components }) {
  const { t } = useT();
  const footnoteLabels = useMemo<NonNullable<Options["remarkRehypeOptions"]>>(() => ({
    footnoteLabel: t("Markdown.footnotes"),
    footnoteBackLabel: (reference, repeat) =>
      t("Markdown.backToReference", { number: `${reference + 1}${repeat > 1 ? `-${repeat}` : ""}` }),
  }), [t]);
  return (
    <ReactMarkdown remarkPlugins={REMARK_PLUGINS} remarkRehypeOptions={footnoteLabels} components={components}>
      {children}
    </ReactMarkdown>
  );
}
