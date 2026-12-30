#!/usr/bin/env node
/**
 * Packs the browser extension for a GitHub release, under its own version.
 *
 *   node scripts/package-chrome-extension.mjs --out <folder>
 *   node scripts/package-chrome-extension.mjs --check-since <tag of the last release>
 *
 * An installed extension reloads when the version on the disk is not the one it
 * runs (`other_edition` in chrome_bridge.rs). Different files under the same
 * version would never reach it, so `--check-since` refuses them.
 */
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { argv } from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = resolve(fileURLToPath(import.meta.url), "../..");
const FOLDER = "extensions/little-monkey-chrome";
/** Notes and tests are for people who work on it, not for a browser. */
const LEFT_OUT = [":(exclude,glob)**/*.md", ":(exclude,glob)**/*.test.js"];

const git = (root, ...args) =>
  execFileSync("git", args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });

/** What Chrome accepts: one to four numbers up to 65535. */
function numbers(version) {
  const parts = /^\d+(\.\d+){0,3}$/.test(version ?? "") ? version.split(".").map(Number) : [];
  if (!parts.length || parts.some((part) => part > 65535)) {
    throw new Error(`"${version}" is not a version that a browser accepts`);
  }
  return [...parts, 0, 0, 0].slice(0, 4);
}

export function extensionVersion(root = ROOT, commit = "HEAD") {
  const { version } = JSON.parse(git(root, "show", `${commit}:${FOLDER}/manifest.json`));
  numbers(version);
  return version;
}

/**
 * Packs what is committed, so that a leftover file cannot get into a release.
 * Match write_extension in chrome_bridge.rs. Firefox has its own manifest,
 * tools and sidebar. Safari is bundled by build-safari-extension.mjs.
 */
export function packageExtension(out, browser = "chrome", root = ROOT) {
  mkdirSync(out, { recursive: true });
  const file = join(resolve(out), `little-monkey-${browser}-${extensionVersion(root)}.zip`);
  const own = [];
  const exclude = ["manifest.safari.json", "manifest.firefox.json", "tools.firefox.js", "open-panel.firefox.js"];
  if (browser === "firefox") {
    exclude.push("control.js", "inspect.js");
    for (const name of ["manifest.json", "tools.js", "open-panel.js"]) {
      const source = name.replace(".", ".firefox.");
      own.push(`--add-virtual-file=${name}:${git(root, "show", `HEAD:${FOLDER}/${source}`)}`);
      exclude.push(name);
    }
  }
  const others = exclude.map((name) => `:(exclude)${name}`);
  git(root, "archive", "--format=zip", "--output", file, ...own, `HEAD:${FOLDER}`, "--", ".", ...others, ...LEFT_OUT);
  return file;
}

/** Throws when the extension changed since `tag` and its version did not go up. */
export function checkVersionSince(tag, root = ROOT) {
  const now = extensionVersion(root);
  const changed = git(root, "diff", "--name-only", tag, "HEAD", "--", FOLDER, ...LEFT_OUT);
  if (!changed) return `the browser extension ${now} did not change since ${tag}`;
  if (!git(root, "ls-tree", tag, "--", `${FOLDER}/manifest.json`)) {
    return `the browser extension ${now} is new since ${tag}`;
  }
  const before = extensionVersion(root, tag);
  const [old, next] = [numbers(before), numbers(now)];
  const first = old.findIndex((part, index) => part !== next[index]);
  if (first < 0 || next[first] < old[first]) {
    throw new Error(
      `The browser extension changed since ${tag}, but its version went from ${before} to ${now}. ` +
        `Raise "version" in ${FOLDER}/manifest.json. Changed:\n${changed}`,
    );
  }
  return `the browser extension went from ${before} to ${now} since ${tag}`;
}

function main() {
  const [option, value] = argv.slice(2);
  if (option === "--out" && value) for (const browser of ["chrome", "firefox"]) console.log(packageExtension(value, browser));
  else if (option === "--check-since" && value) console.log(checkVersionSince(value));
  else throw new Error("Usage: node scripts/package-chrome-extension.mjs --out <folder> | --check-since <tag>");
}

if (argv[1] && import.meta.url === pathToFileURL(resolve(argv[1])).href) {
  try {
    main();
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
