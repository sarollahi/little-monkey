import { memo, useMemo } from "react";
import katex from "katex";
import "katex/dist/katex.min.css";

/** One formula. What KaTeX cannot read, such as a formula that is still being
 * written, stays visible as the text it is. */
export default memo(function KatexFormula({ source, display }: { source: string; display: boolean }) {
  const html = useMemo(() => {
    try {
      return katex.renderToString(source, { displayMode: display, strict: "ignore", maxSize: 50 });
    } catch {
      return null;
    }
  }, [display, source]);
  if (html === null) return <code>{source}</code>;
  return (
    <span
      className={display ? "block overflow-x-auto overflow-y-hidden" : undefined}
      // KaTeX escapes its input, and without `trust` it writes no links or HTML.
      dangerouslySetInnerHTML={{ __html: html }}
    />
  );
});
