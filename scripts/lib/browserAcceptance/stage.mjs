/**
 * All that one scenario needs, made anew for each of them: a home, a profile, the
 * app's side, a website, a model and the browser. So nothing that one scenario
 * allowed or opened helps or hinders the next.
 */
import { mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { AppSide, keepsModels } from "./appSide.mjs";
import { AppWindow, MODELS } from "./appWindow.mjs";
import { startModel, startSite } from "./fixtures.mjs";
import { until } from "./wait.mjs";

/** The chat in the panel beside a page. */
class Chat {
  constructor(stage, page, tab) {
    Object.assign(this, { stage, page, tab });
  }

  async write(text) {
    await this.page.evaluate((words) => { document.querySelector("#text").value = words; }, text);
    await this.page.press("#send");
  }

  /** Writes `text` and returns the steps' results once the model is done with it. */
  async ask(text) {
    await this.write(text);
    await until(`the answer to "${text}" in the panel`, async () => {
      const shown = await this.shown();
      if (shown.wrong) throw new Error(`the panel says "${shown.wrong}"`);
      return shown.messages.at(-1) === `Done with ${text}`;
    }, { within: 60_000 });
    return this.stage.model.results(text);
  }

  shown() {
    return this.page.evaluate(() => {
      const text = (id) => document.getElementById(id).innerText.trim();
      const visible = (id) => document.getElementById(id).checkVisibility();
      return {
        messages: [...document.querySelectorAll(".message")].map((message) => message.innerText.trim()),
        written: document.getElementById("text").value,
        wrong: text("wrong"),
        missing: visible("missing"),
        connected: visible("detach"),
      };
    });
  }
}

/** The programs that run with `home` as their home folder, or one inside it. The
 * browser starts some by itself, and those can outlive it by moments. */
export function programsOf(home) {
  if (process.platform !== "linux") return [];
  return readdirSync("/proc").filter((name) => /^\d+$/.test(name)).map(Number).filter((pid) => {
    try {
      return readFileSync(`/proc/${pid}/environ`, "latin1").split("\0").some((entry) => entry === `HOME=${home}` || entry.startsWith(`HOME=${home}/`));
    } catch {
      return false;
    }
  });
}

export class Stage {
  /** Those that have not ended, for the case that somebody ends the run. */
  static open = new Set();
  static over = false;

  /** Ends all of them, and none can start after that. */
  static async endAll() {
    Stage.over = true;
    await Promise.allSettled([...Stage.open].map((stage) => stage.end()));
  }

  static async start({ driver, found, program }) {
    if (Stage.over) throw new Error("The run was ended");
    const stage = new Stage();
    try {
      stage.app = new AppSide({ program, home: stage.home, data: driver.data });
      stage.site = await startSite();
      stage.model = await startModel();
      stage.window = new AppWindow(stage.app, { models: MODELS, address: stage.model.url, ownModels: keepsModels() });
      // Somebody may have ended the run meanwhile.
      if (Stage.over) throw new Error("The run was ended");
      stage.browser = new driver(found, stage.app);
      await stage.browser.start();
    } catch (error) {
      await stage.end();
      throw error;
    }
    return stage;
  }

  constructor() {
    this.home = realpathSync(mkdtempSync(join(tmpdir(), "lmb-")));
    Stage.open.add(this);
  }

  async end({ keep = false } = {}) {
    if (!Stage.open.delete(this)) return;
    if (this.app) this.app.over = true;
    // What still runs would write into the folder.
    await this.browser?.close();
    await this.window?.close();
    await this.app?.close();
    await this.site?.close();
    await this.model?.close();
    await until("the end of every program", () => programsOf(this.home).length === 0, { within: 5_000 }).catch(() => {
      for (const pid of programsOf(this.home)) {
        try {
          process.kill(pid, "SIGKILL");
        } catch {
          // It has ended just now.
        }
      }
    });
    if (!keep) rmSync(this.home, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
  }

  /** Handed to scenarios on its own too, so it keeps its `this`. */
  isAllowed = (host) => this.browser.desk.evaluate((name) => chrome.permissions.contains({ origins: [`http://${name}/*`] }), host);

  /** Allows or withdraws a site, or all of them, in the popup, as the user does. */
  async change(tab, box, allow, host) {
    const popup = await this.browser.popup(tab);
    await until(`the box ${box}`, async () => (await popup.evaluate((selector) => document.querySelector(selector).checked, box)) === !allow);
    await popup.press(box);
    if (allow) await this.browser.answerBrowser("allow");
    await until(allow ? "the permission" : "the end of the permission", async () => (await this.isAllowed(host)) === allow);
    await popup.close();
  }

  /** Opens the panel beside `tab` and connects the two, which allows the site too. */
  async chatBeside(tab) {
    const page = await this.browser.panel(tab);
    await page.press("#attach");
    await this.browser.answerBrowser("allow");
    const chat = new Chat(this, page, tab);
    await until("the connection of the tab to the chat", async () => (await chat.shown()).connected);
    return chat;
  }
}
