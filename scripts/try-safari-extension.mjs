#!/usr/bin/env node
/**
 * Installs the Mac app from its disk image, and turns its extension on in an
 * ordinary Safari: without Safari's test mode, and without "Allow unsigned
 * extensions". Then it looks whether the extension is still on when Safari is
 * started again.
 *
 *     node scripts/try-safari-extension.mjs --artifacts <folder> --confirm-disposable
 *
 * Only a release can pass, because Safari wants the app signed and notarized. It
 * installs the app and changes Safari's settings, so it is for a computer that is
 * thrown away afterwards, and it refuses where the app is installed already. It
 * needs Safari in English and the right to control it.
 *
 * What it does not see: the extension at work with the installed app.
 */
import { execFileSync, spawnSync } from "node:child_process";
import { appendFileSync, existsSync, readdirSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

import { exitCodeFor, formatLeg, installPlanFor } from "./lib/installSmoke.mjs";
import { SAFARI_RULE, trySafari } from "./lib/safariTrial.mjs";
import { unpack } from "./lib/unpackInstaller.mjs";

const APPLICATIONS = "/Applications";
const PAGE = fileURLToPath(new URL("./lib/safariSettings.jxa.js", import.meta.url));

const at = process.argv.indexOf("--artifacts");
const artifacts = at > 0 && process.argv[at + 1];
if (process.platform !== "darwin" || !artifacts || !process.argv.includes("--confirm-disposable")) {
  console.error("Usage, on a Mac: node scripts/try-safari-extension.mjs --artifacts <folder> --confirm-disposable");
  process.exit(2);
}
const plan = existsSync(artifacts) ? installPlanFor("darwin", readdirSync(artifacts)) : null;
if (!plan) {
  console.error(`There is no disk image in ${artifacts}.`);
  process.exit(2);
}

const about = (bundle) => JSON.parse(execFileSync("plutil", ["-convert", "json", "-o", "-", join(bundle, "Contents/Info.plist")], { encoding: "utf8" }));
function settings(...args) {
  const { status, stdout, stderr, error } = spawnSync("osascript", ["-l", "JavaScript", PAGE, ...args], { encoding: "utf8", timeout: 90_000 });
  if (error) throw error;
  // osascript puts the file and the kind of error before the words, and a number after them.
  if (status !== 0) throw new Error(stderr.trim().replace(/^.*?execution error: (Error: )*/s, "").replace(/ \(-?\d+\)$/, ""));
  return JSON.parse(stdout);
}
const open = (...args) => execFileSync("open", args, { stdio: "inherit", timeout: 60_000 });
let app, extension;

const legs = [];
await trySafari({
  install() {
    const before = new Set(readdirSync(APPLICATIONS));
    const image = resolve(artifacts, plan.asset);
    const problem = unpack({ kind: "dmg", asset: basename(image) }, dirname(image), APPLICATIONS);
    if (problem) throw new Error(problem);
    const added = readdirSync(APPLICATIONS).find((name) => name.endsWith(".app") && !before.has(name));
    if (!added) throw new Error("the app was installed before, so this is not a computer to try it on");
    app = join(APPLICATIONS, added);
  },
  extension() {
    const folder = join(app, "Contents/PlugIns");
    for (const name of existsSync(folder) ? readdirSync(folder) : []) {
      const { NSExtension, CFBundleIdentifier } = about(join(folder, name));
      if (!NSExtension?.NSExtensionPointIdentifier?.startsWith("com.apple.Safari.")) continue;
      extension = { id: CFBundleIdentifier, path: join(folder, name) };
      return extension.id;
    }
    return null;
  },
  ruleProblem() {
    const { status, stderr } = spawnSync("codesign", ["--verify", "--strict", `-R=${SAFARI_RULE}`, "--check-notarization", extension.path], { encoding: "utf8", timeout: 120_000 });
    return status === 0 ? null : stderr.trim();
  },
  // Safari learns of an extension when its app is started for the first time.
  async openApp() {
    open(app);
    await sleep(5_000);
  },
  async openSettings() {
    open("-a", "Safari", "about:blank");
    await sleep(3_000);
    settings("open");
  },
  look: () => settings("look", extension.id),
  async turnOn() {
    settings("press", extension.id);
    await sleep(1_500);
    return settings("question");
  },
  async restartSafari() {
    execFileSync("osascript", ["-e", 'quit app "Safari"'], { timeout: 60_000 });
    for (let tries = 0; tries < 20 && spawnSync("pgrep", ["-x", "Safari"]).status === 0; tries += 1) await sleep(500);
  },
}, {
  report(name, result) {
    legs.push({ ...result, name });
    const line = formatLeg(name, result);
    console.log(line);
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `- ${line}\n`);
  },
});
process.exitCode = exitCodeFor(legs);
