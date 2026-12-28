/**
 * What has to be true after a real install, upgrade and uninstall, and the order
 * in which `scripts/system-install.mjs` finds out.
 *
 * The three systems differ in how they answer and not in what is asked, so a
 * system is an object with the methods below, and everything here also runs
 * against made-up ones with something broken (`systemInstall.test.mjs`). A check
 * that no broken system fails would be a check that sees nothing.
 *
 * A system has:
 *
 *   dataFolder            where the app keeps what belongs to the user
 *   install(asset)        installs it the way a user does; throws if that fails
 *   version()             the version in the system's list of programs, or null
 *   entry()               { program, icon, problems } of the start menu, or null
 *   link()                { program, passed } for littlemonkey:// links, or null;
 *                         passed says whether the program is told which link
 *   signatureProblem?()   why the system would warn about the app, or null
 *   cliVersion(program)   what the CLI beside the program says about itself
 *   exists(path)          whether there is a file
 *   start()               starts the app through the start menu entry
 *   window()              the title of its main window, or null
 *   running()             whether the app runs
 *   lastWords?(program)   what the program says when it is started without the
 *                         start menu and ends, for the report of a failed start
 *   stop()                ends it
 *   serviceProblem?(program)  starts the background service of the CLI beside the
 *                         program if it does not run; why it does not, or null
 *   uninstall()           removes it the way a user does
 *   leftovers()           what is still there of it, apart from the user's data
 */
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { OUTCOME, checkDataSurvived, checkVersion } from "./installSmoke.mjs";

export const APP_NAME = "Little Monkey";
export const LINK_SCHEME = "littlemonkey";
const TEST_FILE = "install-test.txt";

const pass = (reason) => ({ outcome: OUTCOME.Pass, reason });
const fail = (reason) => ({ outcome: OUTCOME.Fail, reason });
const skip = (reason) => ({ outcome: OUTCOME.Skip, reason });

/** The keys of a `.desktop` file's main group. */
export function desktopEntry(text) {
  const values = {};
  let main = false;
  for (const line of text.split(/\r?\n/)) {
    if (line.startsWith("[")) main = line.trim() === "[Desktop Entry]";
    const at = line.indexOf("=");
    if (main && at > 0 && !line.startsWith("#")) values[line.slice(0, at).trim()] = line.slice(at + 1).trim();
  }
  return values;
}

/** The program in a command such as `"C:\a b\c.exe" "%1"` or `c %U`. */
export function programOf(command) {
  const match = /^\s*(?:"([^"]+)"|(\S+))/.exec(command ?? "");
  return match ? (match[1] ?? match[2]) : null;
}

/** The values that `reg query` prints for one key. `(Default)` is "". */
export function registryValues(text) {
  const values = {};
  for (const line of text.split(/\r?\n/)) {
    const match = /^ {4}(.*?) {4}REG_\w+(?: {4}(.*))?$/.exec(line);
    // The name of the default value is in the system's language.
    if (match) values[/^\(.*\)$/.test(match[1]) ? "" : match[1]] = match[2] ?? "";
  }
  return values;
}

/** The title of the app's main window in what `xwininfo -root -tree` prints. */
export function mainWindow(text) {
  // GTK also makes small helper windows, some with the name of the program.
  for (const [, title, width] of text.matchAll(/^\s*0x[0-9a-f]+ "(.*?)": .*?(\d+)x\d+[+-]/gm)) {
    if (title === APP_NAME && Number(width) >= 400) return title;
  }
  return null;
}

async function within(ms, step, ask) {
  const end = Date.now() + ms;
  for (;;) {
    const answer = await ask();
    if (answer || Date.now() >= end) return answer;
    await sleep(step);
  }
}

/**
 * How a program ended, in one line. A program without a console says nothing to
 * anybody who starts it from the start menu, and "it is not running" is no help to
 * somebody who has to repair a release.
 */
export function describeEnd({ status, signal, stderr = "", stillRunning = false }) {
  if (stillRunning) return "started directly, it keeps running";
  // Windows answers with codes such as 0xC0000135, which nobody knows in decimal.
  const code = status > 255 || status < 0 ? `0x${(status >>> 0).toString(16).toUpperCase()}` : status;
  const meaning = { "0xC0000135": ", a library that it needs is missing", "0xC0000409": ", it stopped itself", "0xC0000005": ", it crashed" }[code] ?? "";
  const lines = stderr.split(/\r?\n/).map((line) => line.trim()).filter(Boolean).slice(-8);
  return `started directly, it ended with ${signal ?? `code ${code}${meaning}`}${lines.length > 0 ? ` and said: ${lines.join(" | ")}` : " and said nothing"}`;
}

/** Starts the app from the start menu and waits for a window that stays. */
async function checkStart(system, { startMs, stayMs, stepMs }) {
  try {
    await system.start();
    const title = await within(startMs, stepMs, () => system.window());
    if (!title) {
      if (await system.running()) return fail(`the app runs, but shows no window after ${startMs / 1000} seconds`);
      return fail(`the app is not running after it was started from the start menu${await lastWords(system)}`);
    }
    await sleep(stayMs);
    if (!(await system.running())) {
      return fail(`the app ended by itself after it had shown its window${await lastWords(system)}`);
    }
    const own = existsSync(system.dataFolder)
      ? readdirSync(system.dataFolder).filter((name) => name !== TEST_FILE)
      : [];
    if (own.length === 0) return fail(`the app stored nothing in ${system.dataFolder}`);
    return pass(`the app starts from the start menu, shows its window and keeps running`);
  } finally {
    await system.stop();
  }
}

async function lastWords(system) {
  try {
    const words = await system.lastWords?.((await system.entry())?.program);
    return words ? `; ${words}` : "";
  } catch (error) {
    return `; why is not known: ${error.message}`;
  }
}

async function serviceProblem(system) {
  try {
    return await system.serviceProblem((await system.entry())?.program);
  } catch (error) {
    return `it did not start: ${String(error.stderr || error.message).trim()}`;
  }
}

async function checkEntry(system) {
  const entry = await system.entry();
  if (!entry) return fail("the start menu has no entry for the app");
  const problems = [...(entry.problems ?? [])];
  if (!entry.program || !(await system.exists(entry.program))) {
    problems.push(`it starts ${entry.program ?? "nothing"}, which does not exist`);
  }
  if (!entry.icon || !(await system.exists(entry.icon))) {
    problems.push(`its icon ${entry.icon ?? ""} does not exist`);
  }
  return problems.length > 0
    ? fail(`the start menu entry is broken: ${problems.join("; ")}`)
    : pass(`the start menu entry starts ${entry.program}`);
}

/**
 * Installs the previous release, uses it, installs this one over it, checks what
 * the system knows about it, uses it, and uninstalls it.
 *
 * Without a previous release it starts with this one, and says that the upgrade
 * was not tested. What is wrong with the *previous* release does not fail this
 * one, except that it could not be installed.
 */
export async function testInstall(system, { current, version, previous, previousVersion, report, patience = {} }) {
  const times = { startMs: 120_000, stayMs: 10_000, stepMs: 1_000, settleMs: 60_000, ...patience };
  const leg = async (name, check) => {
    let result;
    try {
      result = await check();
    } catch (error) {
      result = fail(String(error?.message ?? error).trim());
    }
    report(name, result);
    return result.outcome === OUTCOME.Pass;
  };

  const testFile = join(system.dataFolder, TEST_FILE);
  const written = `written before ${version} was installed`;
  const data = () => checkDataSurvived(written, existsSync(testFile) ? readFileSync(testFile, "utf8") : null);

  if (previous) {
    const ready = await leg(`install ${previousVersion}`, async () => {
      await system.install(previous);
      return checkVersion(await system.version(), previousVersion);
    });
    if (!ready) return;
    const used = await checkStart(system, times).catch((error) => fail(error.message));
    report(
      `use ${previousVersion}`,
      used.outcome === OUTCOME.Pass ? used : skip(`only the test's own file stands for the user's data, because ${used.reason}`),
    );
    if (system.serviceProblem) {
      // An installer cannot replace a program that runs, and this one runs
      // without a window that somebody could close.
      const problem = await serviceProblem(system);
      report(
        `background service of ${previousVersion}`,
        problem ? skip(`the upgrade does not have to replace it while it runs, because ${problem}`) : pass("it runs during the upgrade"),
      );
    }
  } else {
    report("upgrade", skip("there is no previous release for this system to upgrade from"));
  }
  mkdirSync(system.dataFolder, { recursive: true });
  writeFileSync(testFile, written);

  const installed = await leg(previous ? "upgrade" : "install", async () => {
    await system.install(current);
    return checkVersion(await system.version(), version);
  });
  if (!installed) return;
  await leg("data after the install", data);
  if (system.signatureProblem) {
    await leg("signature", async () => {
      const problem = await system.signatureProblem();
      return problem ? fail(problem) : pass("the system accepts the app's signature");
    });
  }
  await leg("start menu entry", () => checkEntry(system));
  await leg("command line", async () => checkVersion(await system.cliVersion((await system.entry())?.program), version));
  await leg("start", () => checkStart(system, times));
  await leg("data after the start", data);
  if (system.serviceProblem) {
    await leg("background service", async () => {
      const problem = await serviceProblem(system);
      return problem ? fail(problem) : pass("it runs, also when the app is closed");
    });
  }
  await leg("links", async () => {
    // macOS notices a new app by itself, a little later.
    const link = await within(times.settleMs, times.stepMs, () => system.link());
    if (!link) return fail(`nothing opens ${LINK_SCHEME}:// links`);
    const own = (await system.entry())?.program;
    if (link.program !== own) return fail(`${LINK_SCHEME}:// links open ${link.program}, not ${own}`);
    if (!link.passed) return fail(`${LINK_SCHEME}:// links open the app without telling it which link it was`);
    return pass(`${LINK_SCHEME}:// links open the app`);
  });

  await leg("uninstall", async () => {
    await system.uninstall();
    // The uninstaller on Windows goes on after the program that was started ends.
    let left = [];
    await within(times.settleMs, times.stepMs, async () => (left = await system.leftovers()).length === 0);
    return left.length > 0 ? fail(`still there: ${left.slice(0, 8).join(", ")}`) : pass("nothing of the app is left");
  });
  await leg("data after the uninstall", data);
}
