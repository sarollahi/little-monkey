/**
 * Drives the accessibility audit over the built app in a real browser.
 *
 * `browserAccessibilityPage.mjs` measures one state of the page; this opens the
 * states: the start screen, both main views, every tab of the settings and
 * every entry of the app menu, in light and in dark.
 *
 * What it covers and what it does not is in docs/accessibility.md. In short:
 * the native core is absent here, so a screen shows what it has without data,
 * and a pass is not a WCAG conformance claim.
 */
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join, normalize, sep } from "node:path";

import { installAuditPage } from "./browserAccessibilityPage.mjs";

/** Every rule the browser half can fire, for the docs and the report. */
export const BROWSER_A11Y_RULES = [
  "contrast",
  "control-name",
  "reading-order",
  "focus-order",
  "focus-reaches-all",
  "focus-visible-element",
  "focus-indicator",
  "focus-leaves-dialog",
  "dialog-takes-focus",
  "live-region-timing",
  "live-region-nesting",
  "live-region-hidden",
];

/**
 * The looks a person can choose. Contrast is measured in each of them, because
 * a colour that reads well as indigo can be too light as amber.
 */
export const LOOKS = ["light", "dark"].flatMap((theme) => [
  ...["indigo", "blue", "teal", "rose", "amber"].map((accent) => ({ theme, accent, contrast: "normal" })),
  { theme, accent: "indigo", contrast: "high" },
]);

/** Far more stops than any screen has; reaching it means Tab never ends. */
const MAX_TAB_STOPS = 400;

const CONTENT_TYPES = {
  ".css": "text/css; charset=utf-8",
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".png": "image/png",
  ".svg": "image/svg+xml",
  ".wasm": "application/wasm",
  ".woff2": "font/woff2",
};

/** Serves the built app on a port of its own. */
export function serveBuiltApp(folder) {
  const root = normalize(folder);
  const server = createServer(async (request, response) => {
    const path = decodeURIComponent(new URL(request.url, "http://localhost").pathname);
    const file = normalize(join(root, path === "/" ? "index.html" : path));
    try {
      if (!file.startsWith(root + sep)) throw new Error("outside the built app");
      const body = await readFile(file);
      response.writeHead(200, {
        "content-type": CONTENT_TYPES[extname(file)] || "application/octet-stream",
      });
      response.end(body);
    } catch {
      response.writeHead(404);
      response.end();
    }
  });
  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () =>
      resolve({
        origin: `http://127.0.0.1:${server.address().port}`,
        close: () => {
          server.closeAllConnections?.();
          return new Promise((done) => server.close(done));
        },
      }),
    );
  });
}

/**
 * Stands in for the native core, which only exists inside the app: windows and
 * events answer, and every other command is refused the way a missing core
 * refuses it.
 */
function installMissingCore(chats) {
  let next = 1;
  localStorage.setItem("little-monkey-locale", "en");
  // `goTo` leaves the step of the first setup here; without one it is finished.
  const step = sessionStorage.getItem("audited-setup-step");
  localStorage.setItem(
    "little-monkey-onboarding",
    JSON.stringify({ hasCompletedOnboarding: step === null, currentStep: Number(step), selectedTemplateId: null }),
  );
  window.isTauri = true;
  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { windowLabel: "main", label: "main" },
    },
    plugins: { path: { sep: "/", delimiter: ":" } },
    transformCallback: (callback) => {
      const id = next++;
      window[`_${id}`] = callback;
      return id;
    },
    unregisterCallback: () => {},
    convertFileSrc: (path) => path,
    invoke: async (command) => {
      if (command === "sessions_load") return JSON.stringify(chats);
      if (command === "plugin:event|listen") return next++;
      if (/^plugin:window\|is_/.test(command)) return false;
      if (command === "plugin:app|version") return "0.0.0";
      throw new Error(`no native core in this audit: ${command}`);
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
}

/** One chat with everything an answer can contain, so the most used screen is not audited empty. */
const CHATS = {
  activeSessionId: "audit-chat",
  sessions: [
    {
      id: "audit-chat",
      title: "Why does the login test fail?",
      createdAt: 1_750_000_000_000,
      updatedAt: 1_750_000_060_000,
      messages: [
        { role: "user", content: "Why does the login test fail? See `auth.ts`.", at: 1_750_000_000_000 },
        {
          role: "assistant",
          content: "I'll look at the file first.",
          at: 1_750_000_010_000,
          tool_calls: [
            { id: "call-1", type: "function", function: { name: "read_file", arguments: '{"path":"src/auth.ts"}' } },
          ],
        },
        { role: "tool", tool_call_id: "call-1", content: "export const expires = 60;" },
        {
          role: "assistant",
          at: 1_750_000_020_000,
          chapter: "The cause",
          content: [
            "## The token expires too early",
            "",
            "The **test** waits *61 seconds*, and `expires` is 60. See [the documentation](https://example.com/tokens).",
            "",
            "1. Raise the limit.",
            "2. Run the test again.",
            "",
            "> Tokens are checked on every request.",
            "",
            "| Setting | Before | After |",
            "| --- | --- | --- |",
            "| `expires` | 60 | 120 |",
            "",
            "```ts",
            "// How long a token is valid, in seconds",
            "export const expires: number = 120;",
            'if (!token) throw new Error("missing");',
            "```",
            "",
            "```diff",
            "-export const expires = 60;",
            "+export const expires = 120;",
            "```",
          ].join("\n"),
        },
        { role: "user", content: "Thanks, please change it.", at: 1_750_000_050_000 },
        { role: "assistant", content: "Done. The test passes now.", at: 1_750_000_060_000 },
      ],
    },
    {
      id: "audit-chat-2",
      title: "Plan the release",
      createdAt: 1_749_000_000_000,
      updatedAt: 1_749_000_060_000,
      pinned: true,
      unread: true,
      messages: [{ role: "user", content: "Plan the release.", at: 1_749_000_000_000 }],
    },
  ],
  groups: [],
  crews: [],
};

export const BEFORE_THE_APP = `(${installMissingCore})(${JSON.stringify(CHATS)});(${installAuditPage})();`;

/** One open page and the ways the audit moves through it. */
export class AuditedPage {
  constructor({ send, evaluate, reload }) {
    this.send = send;
    this.evaluate = evaluate;
    this.reload = reload;
  }

  /** Runs `body` in the page with `args`, and returns what it returns. */
  run(body, ...args) {
    return this.evaluate(`(${body})(...${JSON.stringify(args)})`);
  }

  /** Sets one of `LOOKS` the way the app does (`applyAppearance` in src/lib/theme.ts). */
  async look({ theme, accent, contrast }) {
    await this.send("Emulation.setEmulatedMedia", {
      features: [
        { name: "prefers-color-scheme", value: theme },
        { name: "prefers-reduced-motion", value: "reduce" },
      ],
    });
    await this.run(
      (wanted) =>
        new Promise((resolve) => {
          const root = document.documentElement;
          root.dataset.accent = wanted.accent;
          root.dataset.contrast = wanted.contrast;
          // Two frames: the theme follows the media query, then the page is drawn.
          requestAnimationFrame(() =>
            requestAnimationFrame(() => {
              window.__a11yAudit.settle();
              resolve();
            }),
          );
        }),
      { theme, accent, contrast },
    );
  }

  async press(key, { code = key, keyCode, modifiers = 0, text } = {}) {
    const event = { key, code, windowsVirtualKeyCode: keyCode, modifiers };
    await this.send("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", text, ...event });
    await this.send("Input.dispatchKeyEvent", { type: "keyUp", ...event });
  }

  tab() {
    return this.press("Tab", { keyCode: 9 });
  }

  escape() {
    return this.press("Escape", { keyCode: 27 });
  }

  /** Waits until the page has stopped changing, so a loading state is not what is measured. */
  settled(quiet = 150, limit = 4000) {
    return this.run(
      (quietFor, giveUpAfter) =>
        new Promise((resolve) => {
          const done = () => {
            observer.disconnect();
            clearTimeout(timer);
            clearTimeout(deadline);
            window.__a11yAudit.settle();
            requestAnimationFrame(() => resolve());
          };
          let timer = setTimeout(done, quietFor);
          const deadline = setTimeout(done, giveUpAfter);
          const observer = new MutationObserver(() => {
            clearTimeout(timer);
            timer = setTimeout(done, quietFor);
          });
          observer.observe(document, { childList: true, subtree: true, characterData: true });
        }),
      quiet,
      limit,
    );
  }

  /** Controls that the browser's own accessibility tree has no name for. */
  async unnamedControls() {
    const roles = new Set([
      "button", "link", "textbox", "searchbox", "combobox", "listbox", "checkbox", "radio", "switch",
      "slider", "spinbutton", "tab", "menuitem", "menuitemcheckbox", "menuitemradio", "option",
      "treeitem", "dialog", "alertdialog",
    ]);
    const { nodes } = await this.send("Accessibility.getFullAXTree");
    const unnamed = nodes.filter(
      (node) => !node.ignored && roles.has(node.role?.value) && !String(node.name?.value || "").trim(),
    );
    const violations = [];
    for (const node of unnamed) {
      const { node: element } = await this.send("DOM.describeNode", { backendNodeId: node.backendDOMNodeId });
      const attributes = Object.fromEntries(
        Array.from({ length: (element.attributes || []).length / 2 }, (_, index) => element.attributes.slice(index * 2, index * 2 + 2)),
      );
      violations.push({
        rule: "control-name",
        element: `${element.localName}.${(attributes.class || "").split(/\s+/).slice(0, 6).join(".")}`,
        text: "",
        message: `is a ${node.role.value} without a name`,
      });
    }
    return violations;
  }

  async walkFocus() {
    const { violations, count } = await this.run(() => window.__a11yAudit.startFocusWalk());
    for (let stop = 0; stop < MAX_TAB_STOPS; stop += 1) {
      await this.tab();
      const step = await this.run(() => window.__a11yAudit.readFocus());
      violations.push(...step.violations);
      if (step.done) break;
    }
    const end = await this.run(() => window.__a11yAudit.finishFocusWalk());
    return { violations: [...violations, ...end.violations], expected: count, reached: end.reached };
  }

  /** Every rule over what is open now. */
  async audit(screen) {
    const found = [];
    const add = (violations, theme) => found.push(...violations.map((violation) => ({ screen, theme, ...violation })));
    const totals = { checked: 0, undecided: 0, stops: 0 };
    for (const look of LOOKS) {
      await this.look(look);
      const contrast = await this.run(() => window.__a11yAudit.checkContrast());
      totals.checked += contrast.checked;
      totals.undecided += contrast.undecided;
      add(contrast.violations, `${look.theme}, ${look.contrast === "high" ? "high contrast" : look.accent}`);
    }
    await this.look(LOOKS[0]);
    add(await this.run(() => window.__a11yAudit.checkStructure()));
    add(await this.unnamedControls());
    const focus = await this.walkFocus();
    totals.stops = focus.reached;
    add(focus.violations);
    add(await this.run(() => window.__a11yAudit.takeLateRegions()));
    return { screen, violations: found, ...totals };
  }
}

// --- the way through the app ----------------------------------------------------

const SETTINGS = '[role="dialog"][aria-labelledby="settings-modal-title"]';

/** Clicks the shown button named `name` inside `within`; says whether there was one. */
function clickNamed(name, within) {
  const button = [...document.querySelectorAll(`${within} button`)].find(
    (candidate) =>
      candidate.checkVisibility() &&
      (candidate.getAttribute("aria-label") === name || candidate.innerText.trim() === name),
  );
  button?.focus();
  button?.click();
  return Boolean(button);
}

/** Opens the app in one page, in a window of a fixed size. */
export async function openApp(chrome, origin, use) {
  return chrome.withPage(
    `${origin}/`,
    async (raw) => {
      const page = new AuditedPage(raw);
      await page.send("Emulation.setFocusEmulationEnabled", { enabled: true });
      await page.send("Emulation.setDeviceMetricsOverride", {
        width: 1280,
        height: 860,
        deviceScaleFactor: 1,
        mobile: false,
      });
      await page.settled();
      await page.look(LOOKS[0]);
      return use(page);
    },
    { before: BEFORE_THE_APP },
  );
}

async function click(page, name, within = "body") {
  if (!(await page.run(clickNamed, name, within))) throw new Error(`no button named "${name}" in ${within}`);
  await page.settled();
}

async function openAppMenu(page) {
  await page.run(() => document.querySelector('[aria-controls="app-menu"]').click());
  await page.settled(40);
}

/** The entries of the app menu as `[group or null, name]`, read from the menu itself. */
export async function appMenuEntries(page) {
  await openAppMenu(page);
  const groups = await page.run(() =>
    [...document.querySelectorAll("#app-menu button[aria-expanded]")].map((button) => button.innerText.trim()),
  );
  const top = await page.run(() =>
    [...document.querySelectorAll("#app-menu > button")].map((button) => button.innerText.trim()),
  );
  const entries = top.map((name) => [null, name]);
  for (const group of groups) {
    await click(page, group, "#app-menu");
    const names = await page.run(
      (label) => [...document.querySelectorAll(`#app-menu [role="group"][aria-label="${label}"] button`)].map((button) => button.innerText.trim()),
      group,
    );
    entries.push(...names.map((name) => [group, name]));
  }
  await page.escape();
  return entries;
}

/** Entries that leave the app, start it over or only change the language. */
const NOT_A_SCREEN = /^(Settings|Get help|Restart onboarding)$/;

/** `ONBOARDING_STEPS` in src/store/onboardingStore.ts. */
const SETUP_STEPS = ["welcome", "model", "workspace", "safety", "template", "finish"];

/** Every screen of the app as a name and the steps to it. */
export async function screensOf(page) {
  const entries = (await appMenuEntries(page)).filter(
    ([group, name]) => group !== "Language" && !NOT_A_SCREEN.test(name),
  );
  await openAppMenu(page);
  await click(page, "Settings", "#app-menu");
  const tabs = await page.run(
    (settings) => [...document.querySelectorAll(`${settings} nav button`)].map((button) => button.innerText.trim()),
    SETTINGS,
  );
  await page.escape();
  return [
    ...SETUP_STEPS.map((step, index) => ({ name: `First setup › ${step}`, setupStep: index, steps: [] })),
    { name: "Chat", steps: [] },
    { name: "Studio", steps: [["body", "Studio"]] },
    { name: "App menu", steps: ["menu"] },
    ...tabs.map((tab) => ({ name: `Settings › ${tab}`, steps: ["menu", ["#app-menu", "Settings"], [`${SETTINGS} nav`, tab]] })),
    ...entries.map(([group, name]) => ({
      name: `Menu › ${name}`,
      steps: ["menu", ...(group ? [["#app-menu", group]] : []), ["#app-menu", name]],
    })),
  ];
}

/** Starts the app over and goes to one screen, so that no screen inherits another's state. */
export async function goTo(page, screen) {
  await page.run((step) => {
    if (step === undefined || step === null) sessionStorage.removeItem("audited-setup-step");
    else sessionStorage.setItem("audited-setup-step", String(step));
  }, screen.setupStep ?? null);
  await page.reload();
  await page.run(
    (selector) =>
      new Promise((resolve) => {
        const look = () => (document.querySelector(selector) ? resolve() : setTimeout(look, 20));
        look();
      }),
    // The sidebar's app menu, or the first setup, which has no sidebar.
    screen.setupStep === undefined ? '[aria-controls="app-menu"]' : "#root button",
  );
  await page.settled();
  for (const step of screen.steps) {
    if (step === "menu") await openAppMenu(page);
    else await click(page, step[1], step[0]);
  }
}
