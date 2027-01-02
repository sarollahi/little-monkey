/**
 * Safari, as far as a program can try it from outside. Nothing of the page or the
 * extension can be pressed there: Safari takes some presses of a program and not
 * others, and the extension's own windows cannot be reached at all. So only the
 * scenarios run that need no hands.
 *
 * It is the ordinary Safari of this computer, with the installed app in it, since
 * Safari takes the extension from nowhere else. That is why it is only tried where
 * somebody says that the computer is thrown away afterwards.
 */
import { execFileSync, spawnSync } from "node:child_process";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { sleep, until } from "./wait.mjs";

const EXTENSION = "com.littlemonkey.app.safari";
const SETTINGS = fileURLToPath(new URL("../safariSettings.jxa.js", import.meta.url));

function ask(...args) {
  const { status, stdout, stderr, error } = spawnSync("osascript", ["-l", "JavaScript", SETTINGS, ...args], { encoding: "utf8", timeout: 90_000 });
  if (error) throw error;
  if (status !== 0) throw new Error(stderr.trim());
  return JSON.parse(stdout);
}

const show = (address) => execFileSync("open", ["-a", "Safari", address], { timeout: 60_000 });
const isOpen = () => spawnSync("pgrep", ["-x", "Safari"]).status === 0;

async function quit() {
  if (!isOpen()) return;
  execFileSync("osascript", ["-e", 'quit app "Safari"'], { timeout: 60_000 });
  await until("the end of Safari", () => !isOpen());
}

/** Safari here as `{ name, version }`, with `untested` if it cannot be tried as it
 * is, or `{ missing }` with the reason. */
export async function findSafari({ platform = process.platform, disposable = false, settings = ask, version = readVersion, open = show } = {}) {
  if (platform !== "darwin") return { missing: "Safari exists on macOS only" };
  if (!disposable) return { missing: "it would be this computer's own Safari, so it is tried only with --confirm-disposable" };
  const found = { name: "Safari", version: version() };
  try {
    open("about:blank");
    settings("open");
    const row = settings("look", EXTENSION);
    if (!row) return { ...found, untested: "Safari does not list the extension of the installed app" };
    return row.on ? found : { ...found, untested: "the extension is not turned on in Safari" };
  } catch (error) {
    return { ...found, untested: `Safari's settings could not be read: ${error.message}` };
  }
}

function readVersion() {
  return execFileSync("defaults", ["read", "/Applications/Safari.app/Contents/Info.plist", "CFBundleShortVersionString"], { encoding: "utf8" }).trim();
}

export class Safari {
  static oneAtATime = true;
  static withoutHands = "it needs somebody to press something in Safari, which takes that from no program; see docs/browser-acceptance.md";
  /** The program that Safari starts has no other folder. */
  static data = join(homedir(), "Library/Application Support/com.littlemonkey.app");

  /** macOS does not know one.localhost. */
  host = "localhost";

  constructor({ name }, app) {
    Object.assign(this, { name, app });
  }

  async start() {
    await quit();
    // The app makes this folder, and the program refuses without it.
    this.app.setUpSafari();
    show("about:blank");
  }

  /** In a new tab, which is then the one in front. Its number stays unknown. */
  async open(url) {
    show(url);
    await sleep(1_000);
    return {};
  }

  close() {
    return quit();
  }
}
