import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import ReactMarkdown from "react-markdown";
import { describe, expect, it } from "vitest";

import { REMARK_PLUGINS } from "./Markdown";
import { splitMarkdownBlocks } from "./markdownBlocks";

/** React hoists an image's preload tag to the front of whatever it renders. */
const html = (text: string) =>
  renderToStaticMarkup(createElement(ReactMarkdown, { remarkPlugins: REMARK_PLUGINS }, text)).replace(/<link rel="preload"[^>]*>/g, "");
/** Blocks are siblings either way; only the newline between them can differ. */
const whole = (text: string) => html(text).replace(/\n+/g, "\n").trim();
const pieces = (text: string) =>
  splitMarkdownBlocks(text).map(html).filter((part) => part !== "").join("\n").replace(/\n+/g, "\n").trim();

describe("splitMarkdownBlocks", () => {
  it("cuts between finished blocks and loses no text", () => {
    const text = "# Title\n\nFirst.\n\n```ts\nconst a = 1;\n\nconst b = 2;\n```\n\nLast";
    expect(splitMarkdownBlocks(text)).toEqual([
      "# Title\n\n",
      "First.\n\n",
      "```ts\nconst a = 1;\n\nconst b = 2;\n```\n\n",
      "Last",
    ]);
  });

  it("changes only the last piece while a reply grows", () => {
    const text = "One.\n\nTwo.\n\n- a\n- b\n\nThree is still being wri";
    const before = splitMarkdownBlocks(text);
    const after = splitMarkdownBlocks(`${text}tten`);
    expect(after.slice(0, -1)).toEqual(before.slice(0, -1));
  });

  it.each([
    ["a loose list", "- a\n\n- b\n\n  more b\n\n- c"],
    ["a numbered list", "1. a\n\n2. b\n\ntext"],
    ["code indented under a list", "- a\n\n      code\n\n- b"],
    ["a link defined later", "See [docs].\n\nMore.\n\n[docs]: https://e.x"],
    ["a definition inside a quote", "See [docs].\n\n> [docs]: https://e.x"],
    ["a definition whose name wraps", "See [the docs].\n\n[the\ndocs]: https://e.x"],
    ["a comment with blank lines", "a\n\n<!-- x\n\n# not a title\n\n-->\n\nb"],
    ["preformatted HTML", "a\n\n<pre>\n\n# x\n\n</pre>\n\nb"],
    ["a fence left open by the end of a list", "1. x\n   ```\nout\n\n```\n\n# in code\n\n```\n\nend"],
    ["an unfinished fence", "a\n\n```py\nx = 1\n\ny = 2"],
    ["a longer closing fence", "```\na\n\n````\n\nb"],
    ["an empty list item after indented code", "    code\n\n+\na"],
    ["a fence marker inside HTML", "<div>\n~~~\n\n```\na\n\nb"],
    ["a definition after a fence that a list may have ended", "[docs]\n\n1. x\n   ```\nout\n\n[docs]: https://e.x"],
    ["a definition after HTML that hides a fence", "[docs]\n\n<div>\n```\n\n[docs]: https://e.x"],
    ["a fence left open at the end of a list item", "a\n\n1. ```html\n\n\nb"],
    ["HTML after a list item's text", "- item\ntext\n</pre>\n\n</div>"],
    ["a table between paragraphs", "a\n\n| x | y |\n| - | - |\n| 1 | 2 |\n\nb"],
    ["a footnote", "Said[^1].\n\nMore.\n\n[^1]: Where.\n\n    And when.\n\nend"],
    ["a formula with blank lines", "a\n\n$$\nx\n\n# y\n$$\n\nb"],
    ["a bracketed formula with blank lines", "a\n\n\\[\nx\n\n- y \\]\n\nb"],
    ["a formula that is never closed", "a\n\n$$\nx\n\n# y"],
    ["a formula in a list item", "- $$\n  x\n\n  y\n  $$\n\nb"],
    ["two dollars that open nothing", "$$x$$ is\n\n# title\n\n$$ y $$ z"],
    ["Windows line ends", "a\r\n\r\nb\r\n\r\n- c\r\n\r\n- d"],
  ])("renders %s the same as uncut", (_name, text) => {
    expect(pieces(text)).toBe(whole(text));
    expect(splitMarkdownBlocks(text).join("")).toBe(text);
  });

  it("keeps its cuts while a link is being typed", () => {
    expect(splitMarkdownBlocks("One.\n\n- [docs](https://e.x)\n- [do")).toHaveLength(2);
  });

  it("still cuts a reply whose code has lines that look like link definitions", () => {
    const text = "One.\n\n```ts\n[\n  [key]: value,\n]\n```\n\nTwo.";
    expect(splitMarkdownBlocks(text)).toHaveLength(3);
  });

  it("renders the same as uncut for random Markdown", () => {
    const parts = [
      "text", "more *text*", "# head", "- item", "* star", "1. one", "2) two", "  nested", "    deep", "      code",
      "> quote", "> - q", "```", "```ts", "~~~", "````", "   ```", "  ~~~", "- ```", "`a` ```", "---", "===", "***",
      "<div>", "</div>", "<span>", "<!-- c", "-->", "<pre>", "</pre>", "[a]: https://e.x", "[a]", "[b", "[c\\]d]: https://e.x", "[c\\]d]", "> - [a]: https://e.x", "    [a]: https://e.x", " ```", "2. ```html", "- [a]: https://e.x",
      "> [a]: https://e.x", "\\", "a  ", "| a | b |", "\t- tab", "&amp;", "![i](x.png)", "+", "1.", "", "", "", "", "", "",
    ];
    let seed = 20261224;
    const next = () => {
      seed = (seed * 1103515245 + 12345) % 2147483648;
      return seed / 2147483648;
    };
    let cuts = 0;
    for (let round = 0; round < 600; round += 1) {
      // A definition or an open bracket rules out every cut, so half the texts have neither.
      const pool = round % 2 ? parts : parts.filter((part) => !part.includes("["));
      const text = Array.from({ length: 3 + Math.floor(next() * 14) }, () => pool[Math.floor(next() * pool.length)]).join("\n");
      const blocks = splitMarkdownBlocks(text);
      cuts += blocks.length - 1;
      if (pieces(text) !== whole(text)) throw new Error(`differs for ${JSON.stringify(text)}\n${pieces(text)}\n--- uncut\n${whole(text)}`);
    }
    // Agreeing because nothing was ever cut would prove nothing.
    expect(cuts).toBeGreaterThan(100);
  }, 30_000);
});
