/**
 * The accessibility audit in a real browser.
 *
 * Run with: pnpm a11y:browser (after `pnpm build`)
 *
 * The first half breaks one thing at a time and expects exactly the rule for
 * it: an audit that cannot fail proves nothing. The second half is the audit,
 * over every screen of the built app. `AUDIT_ONLY="Settings › Peers"` limits it
 * to the screens with that in their name.
 *
 * Skips with a reason without a browser or a build; `REQUIRE_BROWSER=1` turns
 * that into a failure, which is how CI runs it.
 */
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { after, before, describe, test } from "node:test";
import { fileURLToPath } from "node:url";

import {
  AuditedPage,
  BROWSER_A11Y_RULES,
  LOOKS,
  goTo,
  openApp,
  screensOf,
  serveBuiltApp,
} from "./browserAccessibility.mjs";
import { installAuditPage } from "./browserAccessibilityPage.mjs";
import { Chrome, findBrowser } from "./devtoolsBrowser.mjs";

const DIST = join(dirname(fileURLToPath(import.meta.url)), "../../dist");
/** Two browsers at once: a hosted runner has few cores, and more only wait. */
const PARTS = 2;
/** Fewer than this and the way through the app is broken, not the app complete. */
const FEWEST_SCREENS = 80;

const missing =
  (typeof WebSocket !== "function" && "this Node has no global WebSocket") ||
  (!findBrowser() && "no Chrome or Chromium on this machine (set CHROME_PATH)") ||
  (!existsSync(join(DIST, "index.html")) && "no built app in dist/ (run pnpm build)") ||
  null;

test("a browser and a built app are here", { skip: missing && process.env.REQUIRE_BROWSER !== "1" ? `SKIPPED: ${missing}` : false }, () => {
  assert.equal(missing, null, `REQUIRE_BROWSER=1 and ${missing}`);
});

/** Keeps Tab on the only button of an example's dialog. */
const STAYS = `onkeydown="if (event.key === 'Tab') { event.preventDefault(); yes.focus(); }"`;

/** `html` is wrong in the one way that `rule` names; `fixed` is the same without it. */
const EXAMPLES = [
  {
    rule: "contrast",
    html: '<p style="color:#999">Faint words</p>',
    fixed: '<p style="color:#666">Faint words</p>',
  },
  {
    name: "contrast of a translucent color on a tinted box",
    rule: "contrast",
    html: '<div style="background:rgb(220 38 38 / 10%)"><p style="color:rgb(220 38 38 / 80%)">Failed</p></div>',
    fixed: '<div style="background:rgb(220 38 38 / 10%)"><p style="color:rgb(153 27 27)">Failed</p></div>',
  },
  {
    name: "contrast of a faded parent",
    rule: "contrast",
    html: '<div style="opacity:.5"><p style="color:#333">Faded</p></div>',
    fixed: '<div style="opacity:.9"><p style="color:#333">Faded</p></div>',
  },
  {
    name: "contrast of a placeholder",
    rule: "contrast",
    html: '<style>::placeholder{color:#aaa}</style><input placeholder="Search">',
    fixed: '<style>::placeholder{color:#666}</style><input placeholder="Search">',
  },
  { rule: "control-name", html: "<select><option>1</option></select>", fixed: '<select aria-label="Size"><option>1</option></select>' },
  {
    rule: "reading-order",
    html: '<div style="display:flex;flex-direction:row-reverse"><p>First</p><p>Second</p></div>',
    fixed: '<div style="display:flex"><p>First</p><p>Second</p></div>',
  },
  {
    rule: "focus-order",
    html: '<button tabindex="0">One</button><button tabindex="1">Two</button>',
    fixed: "<button>One</button><button>Two</button>",
  },
  {
    rule: "focus-reaches-all",
    html: `<button>One</button><button id="last">Two</button><button>Three</button>
      <script>last.addEventListener("keydown", (event) => { if (event.key === "Tab") event.preventDefault(); })</script>`,
    fixed: "<button>One</button><button>Two</button><button>Three</button>",
  },
  {
    rule: "focus-visible-element",
    html: '<button style="position:absolute;left:-9999px">Away</button>',
    fixed: "<button>Here</button>",
  },
  {
    rule: "focus-indicator",
    html: "<style>button:focus{outline:none}</style><button>One</button>",
    fixed: "<style>button:focus{outline:none;box-shadow:0 0 0 2px #00f}</style><button>One</button>",
  },
  {
    rule: "focus-leaves-dialog",
    html: `<div role="dialog" aria-modal="true" aria-label="Question" tabindex="-1" id="dialog"><button>Yes</button></div>
      <button>Behind</button><script>dialog.focus()</script>`,
    fixed: `<div role="dialog" aria-modal="true" aria-label="Question" tabindex="-1" id="dialog" ${STAYS}><button id="yes">Yes</button></div>
      <button>Behind</button><script>dialog.focus()</script>`,
  },
  {
    name: "focus-leaves-dialog, with nothing behind it",
    rule: "focus-leaves-dialog",
    html: '<div role="dialog" aria-modal="true" aria-label="Question" tabindex="-1" id="dialog"><button>Yes</button></div><script>dialog.focus()</script>',
    fixed: `<div role="dialog" aria-modal="true" aria-label="Question" tabindex="-1" id="dialog" ${STAYS}><button id="yes">Yes</button></div><script>dialog.focus()</script>`,
  },
  {
    rule: "dialog-takes-focus",
    html: `<div role="dialog" aria-modal="true" aria-label="Question" ${STAYS}><button id="yes">Yes</button></div>`,
    fixed: `<div role="dialog" aria-modal="true" aria-label="Question" ${STAYS}><button id="yes">Yes</button></div><script>yes.focus()</script>`,
  },
  {
    rule: "live-region-timing",
    html: `<main id="app"></main><script>setTimeout(() => app.insertAdjacentHTML("beforeend", '<p role="status">Saved</p>'), 100)</script>`,
    fixed: `<main id="app"><p role="status"></p></main><script>setTimeout(() => { app.firstChild.textContent = "Saved"; }, 100)</script>`,
  },
  {
    rule: "live-region-nesting",
    html: '<div aria-live="polite"><p role="status">Saved</p></div>',
    fixed: '<div aria-live="polite"><p>Saved</p></div>',
  },
  {
    rule: "live-region-hidden",
    html: '<div aria-hidden="true"><p role="status">Saved</p></div>',
    fixed: '<div><p role="status">Saved</p></div>',
  },
];

describe("each rule", { skip: missing ? `SKIPPED: ${missing}` : false }, () => {
  let chrome;
  before(async () => {
    chrome = await Chrome.launch(findBrowser());
  });
  after(() => chrome?.close());

  async function rulesFor(body) {
    const page = `<!doctype html><html lang="en"><title>Example</title><body>${body}</body></html>`;
    return chrome.withPage(
      `data:text/html;charset=utf-8,${encodeURIComponent(page)}`,
      async (raw) => {
        const audited = new AuditedPage(raw);
        await audited.send("Emulation.setFocusEmulationEnabled", { enabled: true });
        await audited.settled();
        const { violations } = await audited.audit("example");
        return [...new Set(violations.map(({ rule }) => rule))];
      },
      { before: `(${installAuditPage})()` },
    );
  }

  test("has an example", () => {
    assert.deepEqual([...new Set(EXAMPLES.map(({ rule }) => rule))].sort(), [...BROWSER_A11Y_RULES].sort());
  });

  for (const { name, rule, html, fixed } of EXAMPLES) {
    test(`${name || rule}: finds it, and nothing once it is fixed`, async () => {
      assert.deepEqual(await rulesFor(html), [rule]);
      assert.deepEqual(await rulesFor(fixed), []);
    });
  }
});

function report({ screen, theme, rule, element, text, message }) {
  return `  ${screen}${theme ? ` (${theme})` : ""}: ${rule}: ${element}${text ? ` “${text}”` : ""} ${message}`;
}

describe("the app", { concurrency: PARTS, skip: missing ? `SKIPPED: ${missing}` : false }, () => {
  let app;
  before(async () => {
    app = await serveBuiltApp(DIST);
  });
  after(() => app?.close());

  for (let part = 0; part < PARTS; part += 1) {
    test(`every screen in every look, part ${part + 1} of ${PARTS}`, async (t) => {
      const chrome = await Chrome.launch(findBrowser());
      try {
        const results = await openApp(chrome, app.origin, async (page) => {
          const all = await screensOf(page);
          assert.ok(all.length >= FEWEST_SCREENS, `found only ${all.length} screens`);
          const only = process.env.AUDIT_ONLY;
          const mine = all.filter(({ name }) => !only || name.includes(only)).filter((_, index) => index % PARTS === part);
          const done = [];
          for (const screen of mine) {
            await goTo(page, screen);
            done.push(await page.audit(screen.name));
          }
          return done;
        });
        const sum = (key) => results.reduce((total, result) => total + result[key], 0);
        t.diagnostic(
          `${results.length} screens in ${LOOKS.length} looks: ${sum("checked")} texts measured, ` +
            `${sum("undecided")} on a picture and not decided, ${sum("stops")} stops of the Tab key`,
        );
        // A screen on which nothing was measured was not audited.
        for (const { screen, checked } of results) assert.ok(checked > 0, `nothing was measured on ${screen}`);
        const violations = results.flatMap((result) => result.violations);
        assert.equal(violations.length, 0, `${violations.length} accessibility defects:\n${violations.map(report).join("\n")}`);
      } finally {
        await chrome.close();
      }
    });
  }
});
