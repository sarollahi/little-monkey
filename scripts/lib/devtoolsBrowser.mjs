/**
 * The smallest DevTools client the browser checks need, without a driver
 * dependency: the engine is whichever Chrome or Chromium the machine already
 * has. `controllerBrowserPolicy.test.mjs` says why there is no library here.
 */
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync } from "node:fs";
import { rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const LAUNCH_TIMEOUT_MS = 30_000;
const CDP_COMMAND_TIMEOUT_MS = 15_000;
const SHUTDOWN_TIMEOUT_MS = 5_000;

/** A browser engine this machine already has. Never downloads one. */
export function findBrowser(env = process.env, exists = existsSync) {
  for (const named of [env.CHROME_PATH, env.PUPPETEER_EXECUTABLE_PATH]) {
    if (named && exists(named)) return named;
  }
  const candidates = {
    linux: [
      "/usr/bin/google-chrome",
      "/usr/bin/google-chrome-stable",
      "/usr/bin/chromium-browser",
      "/usr/bin/chromium",
    ],
    darwin: [
      "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
      "/Applications/Chromium.app/Contents/MacOS/Chromium",
    ],
    win32: [
      "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
      "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
    ],
  };
  return (candidates[process.platform] || []).find((path) => exists(path)) || null;
}

/**
 * Deletes a browser profile, waiting for Chrome's helper processes to let go.
 *
 * They outlive the main process for a moment and keep writing there, which
 * failed the run with ENOTEMPTY. This is called from `finally`, so throwing
 * would also replace the failure that matters; a leftover temporary directory
 * is worth a warning, never a verdict on the policy.
 */
async function removeProfile(profile) {
  try {
    await rm(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
  } catch (error) {
    console.warn(`left the browser profile behind: ${error.message}`);
  }
}

/**
 * The smallest DevTools client that can answer this question: launch, open one
 * page per URL, evaluate one expression in it, and shut down.
 */
export class Chrome {
  static async launch(executablePath) {
    const profile = mkdtempSync(join(tmpdir(), "little-monkey-browser-"));
    const child = spawn(
      executablePath,
      [
        "--headless=new",
        "--remote-debugging-port=0",
        `--user-data-dir=${profile}`,
        // Hosted runners have no user namespaces to sandbox into. Nothing
        // untrusted is loaded here: the page is this repository's own files.
        "--no-sandbox",
        "--disable-dev-shm-usage",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-extensions",
        "about:blank",
      ],
      { stdio: ["ignore", "ignore", "pipe"] },
    );
    try {
    const endpoint = await new Promise((resolve, reject) => {
      let stderr = "";
      const timer = setTimeout(
        () => reject(new Error(`the browser printed no DevTools endpoint:\n${stderr}`)),
        LAUNCH_TIMEOUT_MS,
      );
      child.stderr.setEncoding("utf8");
      child.stderr.on("data", (chunk) => {
        stderr += chunk;
        const match = stderr.match(/DevTools listening on (ws:\/\/\S+)/u);
        if (match) {
          clearTimeout(timer);
          resolve(match[1]);
        }
      });
      child.on("exit", (code) => {
        clearTimeout(timer);
        reject(new Error(`the browser exited with ${code} before listening:\n${stderr}`));
      });
    });
    const socket = new WebSocket(endpoint);
    await new Promise((resolve, reject) => {
      const timer = setTimeout(
        () => reject(new Error("timed out attaching to Chrome's DevTools socket")),
        LAUNCH_TIMEOUT_MS,
      );
      socket.addEventListener("open", () => { clearTimeout(timer); resolve(); }, { once: true });
      socket.addEventListener("error", () => {
        clearTimeout(timer);
        reject(new Error("could not attach to the browser"));
      }, { once: true });
    });
    return new Chrome(child, socket, profile);
    } catch (error) {
      // A launch/attachment failure happened before the caller received a
      // Chrome handle. Clean up here or Chromium keeps the CI process alive.
      child.kill("SIGKILL");
      await removeProfile(profile);
      throw error;
    }
  }

  constructor(child, socket, profile) {
    this.child = child;
    this.socket = socket;
    this.profile = profile;
    this.nextId = 0;
    this.pending = new Map();
    this.events = [];
    socket.addEventListener("message", (message) => {
      const frame = JSON.parse(message.data);
      if (frame.id !== undefined) {
        const settle = this.pending.get(frame.id);
        this.pending.delete(frame.id);
        if (!settle) return;
        clearTimeout(settle.timer);
        if (frame.error) settle.reject(new Error(`${frame.error.message} (${frame.error.code})`));
        else settle.resolve(frame.result);
        return;
      }
      for (const waiter of this.events.splice(0)) waiter(frame);
    });
    const failPending = () => {
      for (const waiter of this.pending.values()) {
        clearTimeout(waiter.timer);
        waiter.reject(new Error("DevTools WebSocket closed during an outstanding command"));
      }
      this.pending.clear();
    };
    socket.addEventListener("close", failPending);
    socket.addEventListener("error", failPending);
  }

  send(method, params = {}, sessionId) {
    const id = (this.nextId += 1);
    return new Promise((resolve, reject) => {
      // Without a per-command deadline, a crashed browser or lost CDP
      // response can hang the entire frontend CI until job-level timeout.
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`CDP ${method} timed out after ${CDP_COMMAND_TIMEOUT_MS}ms`));
      }, CDP_COMMAND_TIMEOUT_MS);
      this.pending.set(id, { resolve, reject, timer });
      try {
        this.socket.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }));
      } catch (error) {
        clearTimeout(timer);
        this.pending.delete(id);
        reject(error);
      }
    });
  }

  /**
   * Opens one page and hands it to `use`: `send` for any DevTools command,
   * `evaluate` for what an expression resolves to, `reload` to start it over.
   * `before` runs ahead of the page's own code, each time.
   */
  async withPage(url, use, { before } = {}) {
    const { targetId } = await this.send("Target.createTarget", { url: "about:blank" });
    try {
      const { sessionId } = await this.send("Target.attachToTarget", { targetId, flatten: true });
      const send = (method, params) => this.send(method, params, sessionId);
      await send("Page.enable");
      if (before) await send("Page.addScriptToEvaluateOnNewDocument", { source: before });
      // Runs `start` and waits for the page it loads, at most ten seconds.
      const load = async (start) => {
        const loaded = new Promise((resolve) => {
          const waitFor = (frame) => {
            if (frame.method === "Page.loadEventFired") resolve();
            else this.events.push(waitFor);
          };
          this.events.push(waitFor);
        });
        await start();
        let timer;
        const tooLong = new Promise((resolve) => { timer = setTimeout(resolve, 10_000); });
        await Promise.race([loaded, tooLong]);
        clearTimeout(timer);
      };
      await load(() => send("Page.navigate", { url }));
      const evaluate = async (expression) => {
        const answer = await send("Runtime.evaluate", {
          expression,
          awaitPromise: true,
          returnByValue: true,
        });
        assert.equal(
          answer.exceptionDetails,
          undefined,
          `the page threw: ${answer.exceptionDetails?.exception?.description || answer.exceptionDetails?.text}`,
        );
        return answer.result.value;
      };
      return await use({ send, evaluate, reload: () => load(() => send("Page.reload")) });
    } finally {
      await this.send("Target.closeTarget", { targetId }).catch(() => {});
    }
  }

  /** Loads one URL in its own page and returns what `expression` resolves to. */
  evaluate(url, expression) {
    return this.withPage(url, (page) => page.evaluate(expression));
  }

  async close() {
    try { this.socket.close(); } catch { /* already closed */ }
    // `exit` may have fired *before* cleanup. Listening only afterward
    // leaves a permanently unresolved promise and an eight-minute CI hang.
    if (this.child.exitCode === null && this.child.signalCode === null) {
      const exited = new Promise((resolve) => this.child.once("exit", () => resolve(true)));
      this.child.kill();
      const exitedSoon = await Promise.race([
        exited,
        new Promise((resolve) => {
          const timer = setTimeout(() => resolve(false), SHUTDOWN_TIMEOUT_MS);
          timer.unref();
        }),
      ]);
      if (!exitedSoon) {
        this.child.kill("SIGKILL");
        await Promise.race([
          exited,
          new Promise((resolve) => {
            const timer = setTimeout(resolve, SHUTDOWN_TIMEOUT_MS);
            timer.unref();
          }),
        ]);
      }
    }
    await removeProfile(this.profile);
  }
}
