/**
 * Drives Google Chrome and Microsoft Edge, through the DevTools protocol on a
 * pipe: branded browsers load an extension from a folder only that way.
 */
import { execFileSync, spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { join } from "node:path";

import { Desktop, missingForQuestions } from "./desktop.mjs";
import { Tabs } from "./tabs.mjs";
import { sleep, until } from "./wait.mjs";

const BROWSERS = {
  chrome: { name: "Google Chrome", programs: ["/usr/bin/google-chrome", "/usr/bin/google-chrome-stable"] },
  edge: { name: "Microsoft Edge", programs: ["/usr/bin/microsoft-edge", "/usr/bin/microsoft-edge-stable"] },
};
const COMMAND_TIMEOUT = 20_000;
const BUTTONS = { allow: "Allow", deny: "Deny" };

/** The browser here, as `{ name, program, version }`, or `{ missing }` with the reason. */
export async function findChromium(key, { platform = process.platform, exists = existsSync } = {}) {
  if (platform !== "linux") return { missing: "the suite drives this browser on Linux only" };
  const { name, programs } = BROWSERS[key];
  const program = programs.find((path) => exists(path));
  if (!program) return { missing: "it is not installed here" };
  const unanswered = await missingForQuestions();
  if (unanswered) return { missing: `nobody can answer the browser's own questions here: ${unanswered}` };
  return { name, program, version: execFileSync(program, ["--version"], { encoding: "utf8" }).trim().replace(/^\D+/, "") };
}

/** A page, as far as the scenarios need one. */
class Page {
  constructor(browser, target, session) {
    Object.assign(this, { browser, target, session });
  }

  send(method, params) {
    return this.browser.send(method, params, this.session);
  }

  async evaluate(action, ...args) {
    const { result, exceptionDetails } = await this.send("Runtime.evaluate", {
      expression: `(${action})(...${JSON.stringify(args)})`, awaitPromise: true, returnByValue: true,
    });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  }

  /** A press with the mouse: only that lets an extension ask for a permission. */
  async press(selector) {
    const { x, y } = await until(`a place to press on ${selector}`, () => this.evaluate((wanted) => {
      const element = document.querySelector(wanted);
      if (!element || element.disabled || !element.checkVisibility()) return null;
      element.scrollIntoView({ block: "center" });
      const { left, top, width, height } = element.getBoundingClientRect();
      return width && height ? { x: left + Math.min(width / 2, 60), y: top + height / 2 } : null;
    }, selector));
    for (const type of ["mousePressed", "mouseReleased"]) {
      await this.send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
    }
  }

  async close() {
    await this.browser.send("Target.closeTarget", { targetId: this.target }).catch(() => {});
  }
}

export class Chromium extends Tabs {
  /** `app` is the {@link AppSide}. */
  constructor({ name, program }, app) {
    super();
    Object.assign(this, { name, program, app });
    this.profile = join(app.home, "profile");
    this.tabTargets = new Map();
  }

  async start() {
    this.desktop = new Desktop(join(this.app.home, "bus"), this.app.env);
    await this.desktop.start();
    if (this.closed) throw new Error("The run was ended");
    this.app.register("chrome", join(this.profile, "NativeMessagingHosts"));
    this.child = spawn(this.program, [
      // Without a window, so nothing of this is ever seen on the user's screen.
      "--headless=new", "--remote-debugging-pipe", "--enable-unsafe-extension-debugging",
      `--user-data-dir=${this.profile}`, "--window-size=1280,900", "--lang=en-US",
      // Its buttons are only then in the accessibility tree.
      "--force-renderer-accessibility",
      "--no-first-run", "--no-default-browser-check", "--password-store=basic", "--use-mock-keychain",
      "--disable-background-networking", "--disable-component-update", "--disable-sync", "--disable-gpu", "--disable-dev-shm-usage",
      "about:blank",
    ], { env: this.desktop.env, stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] });
    this.exited = new Promise((done) => this.child.once("exit", (code, signal) => done(signal ?? code)));
    this.next = 0;
    this.waiting = new Map();
    let rest = "";
    this.child.stdio[4].setEncoding("utf8").on("data", (part) => {
      const frames = (rest + part).split("\0");
      rest = frames.pop();
      for (const frame of frames) this.receive(JSON.parse(frame));
    });
    this.child.stdio[3].on("error", () => {});
    void this.exited.then((reason) => {
      for (const { failed } of this.waiting.values()) failed(new Error(`The browser ended with ${reason}`));
      this.waiting.clear();
    });
    const folder = this.app.stageExtension("chrome");
    const { id } = await this.send("Extensions.loadUnpacked", { path: folder });
    if (id !== this.app.facts.extensionId) throw new Error(`The browser calls the extension ${id}, and the app lets in ${this.app.facts.extensionId}`);
    this.origin = `chrome-extension://${id}/`;
    this.extensionId = id;
    this.desk = await this.openDesk();
  }

  receive({ id, result, error }) {
    const waiting = this.waiting.get(id);
    if (!waiting) return;
    this.waiting.delete(id);
    clearTimeout(waiting.timer);
    if (error) waiting.failed(new Error(`${waiting.method}: ${error.message}`));
    else waiting.done(result);
  }

  send(method, params = {}, sessionId) {
    return new Promise((done, failed) => {
      const id = (this.next += 1);
      const timer = setTimeout(() => {
        this.waiting.delete(id);
        failed(new Error(`${method} was not answered`));
      }, COMMAND_TIMEOUT);
      this.waiting.set(id, { done, failed, timer, method });
      this.child.stdio[3].write(`${JSON.stringify({ id, method, params, sessionId })}\0`);
    });
  }

  async targets() {
    return (await this.send("Target.getTargets", { filter: [{}] })).targetInfos;
  }

  async attach(targetId) {
    const { sessionId } = await this.send("Target.attachToTarget", { targetId, flatten: true });
    return new Page(this, targetId, sessionId);
  }

  /** A page of the extension with nothing in it, from where tabs and windows are
   * opened and looked up by the numbers that the extension uses. */
  async openDesk() {
    const { targetId } = await this.send("Target.createTarget", { url: `${this.origin}icons/32.png`, newWindow: true });
    const desk = await this.attach(targetId);
    await until("the extension's own page", () => desk.evaluate(() => Boolean(globalThis.chrome?.tabs)));
    return desk;
  }

  /** The tab as DevTools calls it, which stays the same wherever the tab goes. */
  async opened(tab, url) {
    const target = await until(`the tab with ${url}`, async () => (await this.targets()).find((one) => one.type === "tab" && one.url === url));
    this.tabTargets.set(tab.id, target.targetId);
  }

  async pagesOf(name) {
    return (await this.targets()).filter(({ type, url }) => ["page", "other"].includes(type) && url.startsWith(this.origin + name));
  }

  async extensionPage(name, known) {
    const { targetId } = await until(`the extension's ${name}`, async () => (await this.pagesOf(name)).find((one) => !known.includes(one.targetId)));
    const page = await this.attach(targetId);
    await until(`the text of ${name}`, () => page.evaluate(() => document.readyState === "complete" && document.body.innerText.trim().length > 0));
    return page;
  }

  /** What opens when somebody clicks the icon while `tab` is in front. */
  async popup(tab) {
    await this.front(tab);
    const known = (await this.pagesOf("popup.html")).map(({ targetId }) => targetId);
    await this.send("Extensions.triggerAction", { id: this.extensionId, targetId: this.tabTargets.get(tab.id) });
    return this.extensionPage("popup.html", known);
  }

  /** The extension's question about a site, in the popup or in a window of its own. */
  question() {
    return until("the extension's question about a site", async () => {
      for (const { targetId } of await this.pagesOf("popup.html")) {
        const page = await this.attach(targetId);
        if (await page.evaluate(() => document.querySelector("#wanted")?.checkVisibility())) return page;
      }
      return null;
    });
  }

  /** The chat beside the page, opened as the user does it. */
  async panel(tab) {
    const popup = await this.popup(tab);
    const known = (await this.pagesOf("panel.html")).map(({ targetId }) => targetId);
    await popup.press("#beside");
    return this.extensionPage("panel.html", known);
  }

  /** Says `allow` or `deny` to the browser's own question, and returns its text. */
  answerBrowser(answer) {
    return this.desktop.answer("Little Monkey", BUTTONS[answer]);
  }

  /** Ends the extension's worker, as the browser does when it is idle or stuck. */
  async stopWorker() {
    const workers = (await this.targets()).filter(({ type, url }) => type === "service_worker" && url.startsWith(this.origin));
    if (!workers.length) throw new Error("The extension has no worker that runs");
    for (const { targetId } of workers) await this.send("Target.closeTarget", { targetId });
    await until("the end of the worker", async () => !(await this.targets()).some(({ targetId }) => workers.some((one) => one.targetId === targetId)));
  }

  async close() {
    this.closed = true;
    if (this.child && this.child.exitCode === null && this.child.signalCode === null) {
      void this.send("Browser.close").catch(() => {});
      if (!await Promise.race([this.exited.then(() => true), sleep(5_000)])) this.child.kill("SIGKILL");
      await this.exited;
    }
    this.desktop?.close();
  }
}
