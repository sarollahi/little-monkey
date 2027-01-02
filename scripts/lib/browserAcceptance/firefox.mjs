/**
 * Drives Firefox through Marionette, which is a part of every Firefox. Pages in
 * the popup and in the sidebar are no tabs for it, so they are reached from the
 * browser's own side, which is also where its questions are.
 */
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createConnection } from "node:net";
import { join } from "node:path";

import { Tabs } from "./tabs.mjs";
import { sleep, until } from "./wait.mjs";

const PROGRAMS = ["/usr/lib/firefox/firefox", "/opt/firefox/firefox", "/usr/bin/firefox"];
const COMMAND_TIMEOUT = 20_000;

const PREFERENCES = {
  "marionette.port": 0,
  // With the usual ones for automation, it always claims to have the focus.
  "remote.prefs.recommended": false,
  "app.normandy.enabled": false,
  "app.update.disabledForTesting": true,
  "browser.aboutwelcome.enabled": false,
  "browser.safebrowsing.malware.enabled": false,
  "browser.safebrowsing.phishing.enabled": false,
  "browser.safebrowsing.update.enabled": false,
  "browser.search.update": false,
  "browser.shell.checkDefaultBrowser": false,
  "browser.startup.homepage_override.mstone": "ignore",
  "browser.startup.page": 0,
  "datareporting.healthreport.uploadEnabled": false,
  "datareporting.policy.dataSubmissionEnabled": false,
  "extensions.update.enabled": false,
  "intl.locale.requested": "en-US",
  "network.captive-portal-service.enabled": false,
  "network.connectivity-service.enabled": false,
  "services.settings.server": "http://127.0.0.1:1/",
  "termsofuse.bypassNotification": true,
  "toolkit.telemetry.reportingpolicy.firstRun": false,
};

/** The browser here, as `{ name, program, version }`, or `{ missing }` with the reason. */
export async function findFirefox({ platform = process.platform, exists = existsSync } = {}) {
  if (platform !== "linux") return { missing: "the suite drives this browser on Linux only" };
  const program = PROGRAMS.find((path) => exists(path));
  if (!program) return { missing: "it is not installed here" };
  return { name: "Firefox", program, version: execFileSync(program, ["--version"], { encoding: "utf8" }).trim().replace(/^\D+/, "") };
}

/** Runs in the page's process and answers the calls of {@link Page}. */
const IN_PAGE = `
addMessageListener("acceptance:run", ({ data: { id, code, press } }) => {
  (async () => {
    if (!press) {
      const box = Components.utils.Sandbox(content, { sandboxPrototype: content, wantXrays: false });
      return JSON.stringify(await Components.utils.evalInSandbox(code, box)) ?? "null";
    }
    const utils = content.windowUtils;
    for (const type of ["mousedown", "mouseup"]) {
      if (utils.sendMouseEvent) utils.sendMouseEvent(type, press.x, press.y, 0, 1, 0);
      else content.synthesizeMouseEvent(type, press.x, press.y, { button: 0, clickCount: 1 }, {});
    }
    return "null";
  })().then((value) => sendAsyncMessage("acceptance:done", { id, value }),
    (error) => sendAsyncMessage("acceptance:done", { id, error: String(error) }));
});`;

/** Every page of the extension, wherever the browser shows it. */
const FIND_PAGES = `
const pagesOf = (origin) => {
  const found = [];
  const look = (window) => {
    for (const browser of window.document.querySelectorAll("browser")) {
      const address = browser.currentURI?.spec ?? "";
      if (address.startsWith(origin)) found.push(browser);
      else if (!browser.isRemoteBrowser && browser.contentWindow) look(browser.contentWindow);
    }
  };
  for (const window of Services.wm.getEnumerator("navigator:browser")) look(window);
  return found;
};`;

class Page {
  constructor(browser, id) {
    Object.assign(this, { browser, id });
  }

  /**
   * The browser may still move a page to another place while it opens, and then
   * nobody there answers any more. So it first asks whether anybody is there, and
   * an unanswered question is an error soon enough to ask again.
   */
  run(data, within = 15_000) {
    return this.browser.inBrowser(`${FIND_PAGES}
      const [origin, id, data, script, within] = args;
      const { clearTimeout, setTimeout } = ChromeUtils.importESModule("resource://gre/modules/Timer.sys.mjs");
      const page = pagesOf(origin).find((one) => one.browsingContext.id === id);
      if (!page) throw new Error("The page is closed");
      const manager = page.messageManager;
      const ask = (question, patience) => new Promise((done, failed) => {
        const number = String(Math.random());
        const listen = ({ data: answer }) => {
          if (answer.id !== number) return;
          stop();
          if (answer.error) failed(new Error(answer.error));
          else done(answer.value);
        };
        const stop = () => {
          clearTimeout(timer);
          manager.removeMessageListener("acceptance:done", listen);
        };
        const timer = setTimeout(() => { stop(); failed(new Error("The page did not answer")); }, patience);
        manager.addMessageListener("acceptance:done", listen);
        manager.sendAsyncMessage("acceptance:run", { ...question, id: number });
      });
      const there = () => ask({ code: "1" }, 1000).catch(() => null);
      if (page.acceptance !== manager || !await there()) {
        manager.loadFrameScript("data:application/javascript;charset=utf-8," + encodeURIComponent(script), false);
        if (!await there()) throw new Error("The page does not answer yet");
        page.acceptance = manager;
      }
      return ask(data, within);`, this.browser.origin, this.id, data, IN_PAGE, within).then(JSON.parse);
  }

  evaluate(action, ...args) {
    return this.run({ code: `(${action})(...${JSON.stringify(args)})` });
  }

  /** A press with the mouse: only that lets an extension ask for a permission. */
  async press(selector) {
    const press = await until(`a place to press on ${selector}`, () => this.evaluate((wanted) => {
      const element = document.querySelector(wanted);
      if (!element || element.disabled || !element.checkVisibility()) return null;
      element.scrollIntoView({ block: "center" });
      const { left, top, width, height } = element.getBoundingClientRect();
      return width && height ? { x: left + Math.min(width / 2, 60), y: top + height / 2 } : null;
    }, selector));
    await this.run({ press });
  }

  /** As the page itself does it. */
  async close() {
    await this.evaluate(() => void setTimeout(() => window.close()));
  }
}

export class Firefox extends Tabs {
  /** `app` is the {@link AppSide}. */
  constructor({ name, program }, app) {
    super();
    Object.assign(this, { name, program, app });
    this.profile = join(app.home, "profile");
  }

  async start() {
    this.app.register("firefox", join(this.app.home, ".mozilla/native-messaging-hosts"));
    const folder = this.app.stageExtension("firefox");
    mkdirSync(this.profile, { recursive: true });
    writeFileSync(join(this.profile, "user.js"), Object.entries(PREFERENCES)
      .map((entry) => `user_pref(${entry.map((part) => JSON.stringify(part)).join(", ")});\n`).join(""));
    this.child = spawn(this.program, [
      // Without a window, so nothing of this is ever seen on the user's screen.
      "--headless", "--no-remote", "--new-instance", "--marionette", "--remote-allow-system-access",
      "--profile", this.profile, "about:blank",
    ], { env: { ...this.app.env, MOZ_REMOTE_ALLOW_SYSTEM_ACCESS: "1" }, stdio: "ignore" });
    this.exited = new Promise((done) => this.child.once("exit", (code, signal) => done(signal ?? code)));
    await this.connect();
    await this.send("WebDriver:NewSession", {});
    await this.send("Marionette:SetContext", { value: "chrome" });
    const { value: id } = await this.send("Addon:Install", { path: folder, temporary: true });
    if (id !== this.app.facts.firefoxId) throw new Error(`The browser calls the extension ${id}, and the app lets in ${this.app.facts.firefoxId}`);
    this.extensionId = id;
    this.origin = await this.inBrowser(`return "moz-extension://" + WebExtensionPolicy.getByID(args[0]).mozExtensionHostname + "/";`, id);
    this.desk = await this.openDesk();
  }

  async connect() {
    const file = join(this.profile, "MarionetteActivePort");
    const port = await until("the start of the browser", () => {
      if (this.child.exitCode !== null) throw new Error(`The browser ended with ${this.child.exitCode}`);
      return existsSync(file) && Number(readFileSync(file, "utf8"));
    }, { within: 40_000 });
    this.socket = createConnection(port, "127.0.0.1");
    this.next = 0;
    this.waiting = new Map();
    let rest = Buffer.alloc(0);
    const greeted = new Promise((done, failed) => {
      this.socket.once("error", failed);
      this.socket.on("data", (part) => {
        rest = Buffer.concat([rest, part]);
        for (let colon = rest.indexOf(":"); colon > 0; colon = rest.indexOf(":")) {
          const end = colon + 1 + Number(rest.subarray(0, colon));
          if (rest.length < end) return;
          const message = JSON.parse(rest.subarray(colon + 1, end));
          rest = rest.subarray(end);
          if (Array.isArray(message)) this.receive(message);
          else done();
        }
      });
    });
    void this.exited.then((reason) => {
      for (const { failed } of this.waiting.values()) failed(new Error(`The browser ended with ${reason}`));
      this.waiting.clear();
    });
    await greeted;
    this.socket.on("error", () => {});
  }

  receive([, id, error, result]) {
    const waiting = this.waiting.get(id);
    if (!waiting) return;
    this.waiting.delete(id);
    clearTimeout(waiting.timer);
    if (error) waiting.failed(new Error(`${waiting.name}: ${error.message}`));
    else waiting.done(result);
  }

  send(name, params) {
    return new Promise((done, failed) => {
      const id = (this.next += 1);
      const timer = setTimeout(() => {
        this.waiting.delete(id);
        failed(new Error(`${name} was not answered`));
      }, COMMAND_TIMEOUT);
      this.waiting.set(id, { done, failed, timer, name });
      const text = JSON.stringify([0, id, name, params]);
      this.socket.write(`${Buffer.byteLength(text)}:${text}`);
    });
  }

  /** Runs `script` with `args` on the browser's own side. */
  async inBrowser(script, ...args) {
    const { value } = await this.send("WebDriver:ExecuteAsyncScript", {
      script: `const done = arguments[arguments.length - 1];
        (async (...args) => { ${script} })(...[...arguments].slice(0, -1))
          .then((value) => done({ value }), (error) => done({ error: String(error) }));`,
      args,
      newSandbox: true,
    });
    if (value.error) throw new Error(value.error);
    return value.value;
  }

  async openDesk() {
    const id = await this.inBrowser(`
      const window = Services.wm.getMostRecentWindow("navigator:browser");
      const tab = window.gBrowser.addTab(args[0], { triggeringPrincipal: Services.scriptSecurityManager.getSystemPrincipal() });
      for (let tries = 0; tries < 100 && !tab.linkedBrowser.currentURI.spec.startsWith(args[0]); tries += 1) {
        await new Promise((done) => window.setTimeout(done, 100));
      }
      return tab.linkedBrowser.browsingContext.id;`, `${this.origin}icons/32.png`);
    const desk = new Page(this, id);
    await until("the extension's own page", () => desk.evaluate(() => Boolean(globalThis.chrome?.tabs)));
    return desk;
  }

  pagesOf(name) {
    return this.inBrowser(`${FIND_PAGES} return pagesOf(args[0]).map(({ browsingContext }) => browsingContext.id);`, this.origin + name);
  }

  async extensionPage(name, known) {
    const id = await until(`the extension's ${name}`, async () => (await this.pagesOf(name)).find((one) => !known.includes(one)));
    const page = new Page(this, id);
    await until(`the text of ${name}`, () => page.run({ code: "document.readyState === 'complete' && document.body.innerText.trim().length > 0" }, 2_000));
    return page;
  }

  /** What opens when somebody clicks the icon while `tab` is in front. */
  async popup(tab) {
    await this.front(tab);
    const known = await this.pagesOf("popup.html");
    await this.inBrowser(`
      const { ExtensionParent } = ChromeUtils.importESModule("resource://gre/modules/ExtensionParent.sys.mjs");
      const { extension } = WebExtensionPolicy.getByID(args[0]);
      const { browserActionFor, windowTracker } = ExtensionParent.apiManager.global;
      browserActionFor(extension).triggerAction(windowTracker.getWindow(args[1]));`, this.extensionId, tab.windowId);
    return this.extensionPage("popup.html", known);
  }

  /** The extension's question about a site, in the popup or in a window of its own. */
  question() {
    return until("the extension's question about a site", async () => {
      for (const id of await this.pagesOf("popup.html")) {
        const page = new Page(this, id);
        if (await page.evaluate(() => document.querySelector("#wanted")?.checkVisibility())) return page;
      }
      return null;
    });
  }

  /** The chat beside the page, opened as the user does it. */
  async panel(tab) {
    const popup = await this.popup(tab);
    const known = await this.pagesOf("panel.html");
    await popup.press("#beside");
    return this.extensionPage("panel.html", known);
  }

  /** Says `allow` or `deny` to the browser's own question, and returns its text. */
  answerBrowser(answer) {
    return until(`the answer "${answer}" to the browser's own question`, () => this.inBrowser(`
      // Not of the window: that one may close once it has its answer.
      const { setTimeout } = ChromeUtils.importESModule("resource://gre/modules/Timer.sys.mjs");
      for (const window of Services.wm.getEnumerator("navigator:browser")) {
        const shown = window.document.getElementById("addon-webext-permissions-notification");
        const panel = shown?.closest("panel");
        if (panel?.state !== "open") continue;
        const text = shown.textContent.replace(/\\s+/g, " ").trim();
        // It ignores a click that comes right after it has appeared.
        await new Promise((done) => setTimeout(done, 700));
        (args[0] === "allow" ? shown.button : shown.secondaryButton).click();
        await new Promise((done) => setTimeout(done, 200));
        return !window.closed && panel.state === "open" ? null : [text];
      }
      return null;`, answer));
  }

  /** Ends the extension's event page, as the browser does when it is idle. */
  async stopWorker() {
    await this.inBrowser(`
      const { extension } = WebExtensionPolicy.getByID(args[0]);
      if (extension.backgroundState !== "running") throw new Error("The extension has no event page that runs, but one that is " + extension.backgroundState);
      await extension.terminateBackground({ ignoreDevToolsAttached: true, disableResetIdleForTest: true });`, this.extensionId);
  }

  async close() {
    if (this.child && this.child.exitCode === null && this.child.signalCode === null) {
      this.child.kill();
      if (!await Promise.race([this.exited.then(() => true), sleep(8_000)])) this.child.kill("SIGKILL");
      await this.exited;
    }
    this.socket?.destroy();
  }
}
