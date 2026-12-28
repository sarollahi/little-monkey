/**
 * Shows an answer with its headings, lists, tables, code and links. Every part becomes
 * text of an element, never HTML. Pictures stay links, because loading one
 * would tell its server whatever a page talked the model into putting there.
 */
const FENCE = /^\s*(`{3,}|~{3,})/;
const HEADING = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/;
const ITEM = /^(\s*)(?:[-*+]|(\d{1,9})[.)])\s+(.*)$/;
const QUOTE = /^\s{0,3}>\s?/;
const RULE = /^\s{0,3}([-*_])(?:\s*\1){2,}\s*$/;
const BELOW_TABLE_HEAD = /^\s*\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)*\|?\s*$/;
/** An address may have brackets of its own, as Wikipedia's do. */
const INLINE = /(`+)(.+?)\1(?!`)|\*\*(.+?)\*\*|\*([^\s*](?:[^*]*[^\s*])?)\*|!?\[([^\]]*)\]\(((?:[^\s()]|\([^\s()]*\))+)(?:\s+"[^"]*")?\)|(https?:\/\/(?:\([^\s()]*\)|[^\s<>"'()\]])*(?:\([^\s()]*\)|[^\s<>"'()\].,;:!?]))/;

function element(name, ...children) {
  const made = document.createElement(name);
  made.append(...children);
  return made;
}

function link(address, children) {
  if (!/^https?:\/\//i.test(address)) return children;
  const made = element("a", ...children);
  made.href = address;
  made.target = "_blank";
  made.rel = "noreferrer";
  made.title = address;
  return [made];
}

function inline(text) {
  const parts = [];
  let rest = text;
  while (rest) {
    const found = INLINE.exec(rest);
    if (!found) break;
    const [all, , code, bold, italic, label, address, plain] = found;
    if (found.index) parts.push(rest.slice(0, found.index));
    if (code !== undefined) parts.push(element("code", code.trim()));
    else if (bold !== undefined) parts.push(element("strong", ...inline(bold)));
    else if (italic !== undefined) parts.push(element("em", ...inline(italic)));
    else if (plain !== undefined) parts.push(...link(plain, [plain]));
    else parts.push(...link(address, label ? [label] : [address]));
    rest = rest.slice(found.index + all.length);
  }
  if (rest) parts.push(rest);
  return parts;
}

function row(name, line) {
  const cells = line.trim().replace(/^\||(?<!\\)\|$/g, "").split(/(?<!\\)\|/);
  return element("tr", ...cells.map((cell) => element(name, ...inline(cell.trim().replaceAll("\\|", "|")))));
}

/** Lines that belong together keep their breaks: answers use them on purpose. */
const lines = (all) => all.flatMap((line, index) => index ? [element("br"), ...inline(line)] : inline(line));

export function markdown(text) {
  const all = text.split("\n");
  const made = [];
  let paragraph = [];
  /** The list being written, with the depth of its items. */
  let lists = [];
  const end = () => {
    if (paragraph.length) made.push(element("p", ...lines(paragraph)));
    paragraph = [];
    lists = [];
  };
  for (let at = 0; at < all.length; at += 1) {
    const line = all[at];
    const fence = FENCE.exec(line)?.[1];
    const heading = HEADING.exec(line);
    const item = ITEM.exec(line);
    if (fence) {
      end();
      const code = [];
      // One that is still being written has no end yet.
      while (at + 1 < all.length && !all[at + 1].trim().startsWith(fence)) code.push(all[at += 1]);
      at += 1;
      made.push(element("pre", element("code", code.join("\n"))));
    } else if (!line.trim()) {
      if (paragraph.length) end();
    } else if (RULE.test(line)) {
      end();
      made.push(element("hr"));
    } else if (heading) {
      end();
      made.push(element(`h${Math.min(heading[1].length + 2, 6)}`, ...inline(heading[2])));
    } else if (QUOTE.test(line)) {
      end();
      const quoted = [line.replace(QUOTE, "")];
      while (at + 1 < all.length && QUOTE.test(all[at + 1])) quoted.push(all[at += 1].replace(QUOTE, ""));
      made.push(element("blockquote", ...markdown(quoted.join("\n"))));
    } else if (line.includes("|") && all[at + 1]?.includes("|") && BELOW_TABLE_HEAD.test(all[at + 1])) {
      end();
      const rows = [row("th", line)];
      at += 1;
      while (all[at + 1]?.includes("|")) rows.push(row("td", all[at += 1]));
      // In a box of its own, because a wide one has to scroll.
      const box = element("div", element("table", ...rows));
      box.className = "wide";
      made.push(box);
    } else if (item) {
      if (paragraph.length) end();
      const [, { length: depth }, number, content] = item;
      while (lists.length && depth < lists.at(-1).depth) lists.pop();
      let list = lists.at(-1);
      if (!list || depth > list.depth + 1) {
        const opened = element(number ? "ol" : "ul");
        if (number) opened.start = Number(number);
        if (list?.element.lastChild) list.element.lastChild.append(opened);
        else made.push(opened);
        list = { element: opened, depth };
        lists.push(list);
      }
      list.element.append(element("li", ...inline(content)));
    } else if (lists.length && /^\s/.test(line)) {
      lists.at(-1).element.lastChild.append(element("br"), ...inline(line.trim()));
    } else {
      lists = [];
      paragraph.push(line);
    }
  }
  end();
  return made;
}
