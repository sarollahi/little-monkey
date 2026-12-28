// @vitest-environment jsdom
import { expect, it } from "vitest";
import { markdown } from "./markdown.js";

function html(text) {
  const shown = document.createElement("div");
  shown.append(...markdown(text));
  return shown.innerHTML;
}

it("shows what answers are made of", () => {
  expect(html("# Prices\nOne **bold** and *soft* `a*b*c`\nnext line")).toBe(
    "<h3>Prices</h3><p>One <strong>bold</strong> and <em>soft</em> <code>a*b*c</code><br>next line</p>",
  );
  expect(html("- one\n  - inner\n- two\n\n3. three\n4. four")).toContain("<ul><li>one<ul><li>inner</li></ul></li><li>two</li>");
  expect(html("3. three\n4. four")).toBe('<ol start="3"><li>three</li><li>four</li></ol>');
  expect(html("> said\n> so\n\n---")).toBe("<blockquote><p>said<br>so</p></blockquote><hr>");
  expect(html("```js\nif (a < b) {}\n\n# no heading\n```\nafter")).toBe("<pre><code>if (a &lt; b) {}\n\n# no heading</code></pre><p>after</p>");
  expect(html("| a | b |\n|---|:-:|\n| 1 | `x` \\| y |\nafter")).toBe(
    '<div class="wide"><table><tr><th>a</th><th>b</th></tr><tr><td>1</td><td><code>x</code> | y</td></tr></table></div><p>after</p>',
  );
  expect(html("a | b")).toBe("<p>a | b</p>");
  // Still being written.
  expect(html("```\nhalf")).toBe("<pre><code>half</code></pre>");
  expect(html("2 * 3 * 4 and snake_case_name")).toBe("<p>2 * 3 * 4 and snake_case_name</p>");
});

it("links only to websites", () => {
  expect(html("[Shop](https://shop.example/a?b=1)")).toBe(
    '<p><a href="https://shop.example/a?b=1" target="_blank" rel="noreferrer" title="https://shop.example/a?b=1">Shop</a></p>',
  );
  expect(html("See https://shop.example/a.")).toContain('>https://shop.example/a</a>.');
  for (const text of ["[A](https://wiki.example/A_(b))", "(https://wiki.example/A_(b))"]) {
    expect(html(text), text).toContain('href="https://wiki.example/A_(b)"');
  }
  for (const address of ["javascript:alert(1)", "data:text/html,hi", "file:///etc/passwd", "chrome://settings"]) {
    expect(html(`[Press](${address})`), address).toBe("<p>Press</p>");
  }
});

it("loads nothing and runs nothing that an answer contains", () => {
  const shown = html('![x](https://evil.example/?q=secret) <img src=x onerror=alert(1)> <script>alert(1)</script>');
  expect(shown).not.toMatch(/<(img|script|iframe|object)/);
  expect(shown).toContain("&lt;img");
});

it("takes a long answer in little time", () => {
  const started = performance.now();
  html(`${"*a ".repeat(3000)}\n${"[".repeat(3000)}\n${"`".repeat(3000)}\n${"**".repeat(3000)}`);
  expect(performance.now() - started).toBeLessThan(2000);
});
