// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("./KatexFormula", () => ({
  default: ({ source, display }: { source: string; display: boolean }) => (
    <span data-testid={display ? "block" : "inline"}>{source}</span>
  ),
}));

import Markdown from "./Markdown";

afterEach(cleanup);

/** What was drawn as a formula, and all the text around it. */
async function draw(text: string) {
  const { container } = render(<Markdown>{text}</Markdown>);
  // The formula view is loaded on demand, so its first use takes a moment.
  await act(async () => { await import("./KatexFormula"); });
  const read = (kind: string) => [...container.querySelectorAll(`[data-testid=${kind}]`)].map((node) => node.textContent);
  return { inline: read("inline"), block: read("block"), text: container.textContent };
}

describe("math", () => {
  it.each([
    ["between dollars", "so $x^2$ is", ["x^2"], []],
    ["between brackets", "so \\(x^2\\), or", ["x^2"], []],
    ["with commands in brackets", "\\(\\frac{a}{b}\\) and \\(\\{a\\}\\)", ["\\frac{a}{b}", "\\{a\\}"], []],
    ["after one that was never closed", "so \\(x and \\(y\\)", ["y"], []],
    ["with rows spaced by hand", "\\[ a \\\\[2pt] b \\]", [], ["a \\\\[2pt] b"]],
    ["over two lines", "so \\(a +\nb\\) is", ["a +\nb"], []],
    ["in a table", "| f |\n| - |\n| $x$ |", ["x"], []],
    ["next to punctuation", "($x$), $y$-axis", ["x", "y"], []],
    ["on its own line", "so\n\n$$x^2$$\n\nis", [], ["x^2"]],
    ["on its own line in brackets", "so\n\n\\[ x^2 \\]\n\nis", [], ["x^2"]],
    ["as a block", "so\n$$\nx\n$$\nis", [], ["x"]],
    ["as a block in brackets, with a line like a list", "so\n\\[\na\n- b \\\\\n+ c\n\\]\nis", [], ["a\n- b \\\\\n+ c"]],
    ["as a block closed on its last line", "\\[\nx = 2 \\]\n\nand *more*", [], ["x = 2"]],
    ["as a block in a list", "1. so\n   \\[\n   x\n   \\]\n2. b", [], ["x"]],
    ["as a fence", "```math\nx\n```", [], ["x"]],
  ])("is drawn %s", async (_where, text, inline, block) => {
    const drawn = await draw(text);
    expect([drawn.inline, drawn.block]).toEqual([inline, block]);
    expect(drawn.text).not.toContain("$");
  });

  it.each([
    ["prices", "It went from $5 to $10, or $5-$10, about US$5 and $6/month."],
    ["prices with emphasis", "From **$5** to **$10**."],
    ["shell variables", "Add $HOME/bin:$PATH and $USER"],
    ["one dollar", "A $ sign"],
    ["code", "Run `echo $a$ \\(x\\)`"],
    ["an unfinished formula", "so \\(x^2 and"],
  ])("is not seen in %s", async (_what, text) => {
    const drawn = await draw(text);
    expect([drawn.inline, drawn.block]).toEqual([[], []]);
  });

  it("is not seen in a code block", async () => {
    const drawn = await draw("```sh\n\\[\n$$\n$a$\n```");
    expect([drawn.inline, drawn.block]).toEqual([[], []]);
    expect(drawn.text).toContain("\\[\n$$\n$a$");
  });

  it("goes on with the text after a block", async () => {
    await draw("\\[\nx\n\\]\n\nand *more*");
    expect(screen.getByText("more").tagName).toBe("EM");
  });
});

describe("GitHub's additions", () => {
  it("draws a table that scrolls by itself", () => {
    render(<Markdown>{"| a | b |\n| - | - |\n| 1 | 2 |"}</Markdown>);
    expect(screen.getByRole("table").parentElement?.className).toContain("overflow-x-auto");
    expect(screen.getAllByRole("cell").map((cell) => cell.textContent)).toEqual(["1", "2"]);
  });

  it("draws task lists and crossed-out text, but leaves approximations alone", () => {
    const { container } = render(<Markdown>{"- [x] done\n- [ ] ~~never~~\n\nTakes ~5 min, or ~10~ min"}</Markdown>);
    expect(screen.getAllByRole<HTMLInputElement>("checkbox").map((box) => box.checked)).toEqual([true, false]);
    expect([...container.querySelectorAll("del")].map((node) => node.textContent)).toEqual(["never"]);
  });

  it("keeps a footnote's link inside the message", () => {
    const { container } = render(<div className="prose"><Markdown>{"Said[^1].\n\n[^1]: Where."}</Markdown></div>);
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = function scroll() { scrolled(this.textContent?.trim()); };
    const link = container.querySelector<HTMLAnchorElement>("sup a")!;
    expect(link.target).toBe("");
    expect(fireEvent.click(link)).toBe(false);
    expect(scrolled.mock.calls[0][0]).toMatch(/^Where\./);
    fireEvent.click(screen.getByRole("link", { name: "Back to reference 1" }));
    expect(scrolled).toHaveBeenCalledTimes(2);
  });
});
