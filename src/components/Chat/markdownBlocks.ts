/**
 * Cuts a Markdown reply into pieces that can be rendered on their own.
 *
 * A reply being streamed grows at the end, but `react-markdown` parses a whole
 * string or nothing, so every chunk used to parse the entire reply again. Cut
 * at the blank lines between top-level blocks, only the last piece changes from
 * one chunk to the next and the finished ones can be skipped.
 *
 * The pieces must render exactly like the uncut text, so a cut is made only
 * where Markdown guarantees the two sides cannot affect each other. Anywhere in
 * doubt the text stays in one piece, which costs speed and nothing else.
 */

/** Opens and closes a code block, or a formula between lines of `$$`. */
const FENCE_RE = /^( {0,3})(`{3,}|~{3,}|\${2,})(.*)$/;
/** A formula from a line with just `\[` to a line that ends in `\]`; see
 * `remarkChatMath.ts`. A backslash takes the next character with it. */
const BRACKET_OPEN_RE = /^( {0,3})\\\[[ \t]*$/;
const BRACKET_CLOSE_RE = /^(?:[^\\]|\\(?!\][ \t]*$).)*\\\][ \t]*$/;
const LIST_ITEM_RE = /^\s*(?:[-*+]|\d{1,9}[.)])(?:\s|$)/;
/** A fence on a list item's own line, which ends with the item if not before. */
const LIST_FENCE_RE = /^\s*(?:(?:[-*+]|\d{1,9}[.)])\s+)+(?:```|~~~|\$\$|\\\[)/;
/** `[name]: url` is looked up from anywhere in the reply, so no cut is safe.
 * Only outside code, where such a line is just an array or a computed key.
 * A name may wrap onto the next line, so a line that leaves one open counts
 * too; one still being typed at the very end of the reply does not. */
const DEFINITION_RE = /^(?:[ \t>]|[-*+][ \t]|\d{1,9}[.)][ \t])*\[(?:\\.|[^\]\\\n])*(?:\]:|\\?\n)/m;
/** HTML that runs past blank lines until its own closing marker. */
const RAW_HTML_RE = /^(?:[ \t>]|[-*+][ \t]|\d{1,9}[.)][ \t])*<(?:!|\?|(?:script|pre|style|textarea)\b)/i;
/** Any other HTML runs to the next blank line. */
const HTML_RE = /^(?:[ \t>]|[-*+][ \t]|\d{1,9}[.)][ \t])*<[a-z/]/i;

export function splitMarkdownBlocks(content: string): string[] {
  const blocks: string[] = [];
  let blockStart = 0;
  let fence: { marker: string; length: number; indent: number } | null = null;
  let afterBlank = false;
  /** Whether this piece has a list that the next item could belong to. */
  let hasList = false;
  /** Whether the last line with text could be indented code. Straight after
   * that, the parser is stricter about what may start a list or HTML. */
  let afterIndentedCode = false;
  let maybeHtml = false;
  let lineStart = 0;
  /** Set where only a real parser could go on: the rest stays one piece. */
  let unsure = false;

  while (lineStart < content.length) {
    const newline = content.indexOf("\n", lineStart);
    const lineEnd = newline === -1 ? content.length : newline;
    const line = content.slice(lineStart, lineEnd).replace(/\r$/, "");
    const blank = line.trim() === "";

    if (fence) {
      // An indented fence may belong to a list item, which a line further left
      // ends together with the fence. Which one it was takes a real parser.
      if (!blank && line.search(/[^ ]/) < fence.indent) {
        unsure = true;
        break;
      }
      const close = FENCE_RE.exec(line);
      const closed = fence.marker === "\\["
        ? BRACKET_CLOSE_RE.test(line)
        : close?.[2][0] === fence.marker && close[2].length >= fence.length && close[3].trim() === "";
      if (closed) fence = null;
    } else if (!blank) {
      if (DEFINITION_RE.test(content.slice(lineStart, lineEnd + 1))) return [content];
      if (RAW_HTML_RE.test(line) || LIST_FENCE_RE.test(line)) {
        unsure = true;
        break;
      }
      const listItem = LIST_ITEM_RE.test(line);
      // Indented text can belong to the block above it, even after a blank line.
      const joinsAbove =
        /^\s/.test(line) || (listItem && hasList) || (afterIndentedCode && (listItem || line.startsWith("<")));
      if (afterBlank && lineStart > blockStart && !joinsAbove) {
        blocks.push(content.slice(blockStart, lineStart));
        blockStart = lineStart;
        hasList = false;
      }
      hasList ||= listItem;
      afterIndentedCode = /^(?: {4}| {0,3}\t)/.test(line);
      maybeHtml ||= HTML_RE.test(line);
      const open = FENCE_RE.exec(line);
      const bracket = BRACKET_OPEN_RE.exec(line);
      // A fence cannot have its own marker after it, except for tildes; that is
      // inline code or an inline formula.
      if (bracket || (open && (open[2][0] === "~" || !open[3].includes(open[2][0])))) {
        // Inside HTML this is text, but whether that is HTML takes a parser.
        if (maybeHtml) {
          unsure = true;
          break;
        }
        fence = open
          ? { marker: open[2][0], length: open[2].length, indent: open[1].length }
          : { marker: "\\[", length: 1, indent: bracket![1].length };
      }
    }

    if (blank) maybeHtml = false;
    afterBlank = blank;
    lineStart = lineEnd + 1;
  }

  const rest = content.slice(blockStart);
  if (unsure && DEFINITION_RE.test(rest)) return [content];
  blocks.push(rest);
  return blocks;
}
