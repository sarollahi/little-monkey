import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { test } from "node:test";
import { checkVersionSince, extensionVersion, packageExtension } from "./package-chrome-extension.mjs";

const FOLDER = "extensions/little-monkey-chrome";

/** The names in a zip, read from its central directory. */
function namesIn(file) {
  const zip = readFileSync(file);
  const end = zip.lastIndexOf(Buffer.from("PK\x05\x06", "latin1"));
  let at = zip.readUInt32LE(end + 16);
  return Array.from({ length: zip.readUInt16LE(end + 10) }, () => {
    const name = zip.readUInt16LE(at + 28);
    const text = zip.toString("utf8", at + 46, at + 46 + name);
    at += 46 + name + zip.readUInt16LE(at + 30) + zip.readUInt16LE(at + 32);
    return text;
  }).filter((name) => !name.endsWith("/"));
}

function temporary(context) {
  const folder = mkdtempSync(join(tmpdir(), "lm-chrome-extension-"));
  context.after(() => rmSync(folder, { recursive: true, force: true }));
  return folder;
}

/** A repository with an extension 1.0.0 in it, and a way to commit to it. */
function repository(context) {
  const root = temporary(context);
  const git = (...args) => execFileSync("git", ["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", ...args], { cwd: root });
  const commit = (files) => {
    for (const [name, content] of Object.entries(files)) writeFileSync(join(root, FOLDER, name), content);
    git("add", "--all");
    git("commit", "--quiet", "--message", "change");
  };
  git("init", "--quiet");
  git("commit", "--quiet", "--allow-empty", "--message", "without an extension");
  git("tag", "before");
  mkdirSync(join(root, FOLDER), { recursive: true });
  commit({ "manifest.json": manifest("1.0.0"), "page.js": "1", "page.test.js": "1", "README.md": "1" });
  git("tag", "released");
  return { root, commit };
}
const manifest = (version) => JSON.stringify({ version });

test("the package holds exactly the files that the app brings along", (context) => {
  const file = packageExtension(temporary(context));
  assert.equal(basename(file), `little-monkey-chrome-${extensionVersion()}.zip`);
  const bridge = readFileSync(new URL("../src-tauri/src/chrome_bridge.rs", import.meta.url), "utf8");
  const listed = [...bridge.match(/extension_files!\[([^\]]+)\]/)[1].matchAll(/"([^"]+)"/g)].map(([, name]) => name);
  assert.deepEqual(namesIn(file).sort(), listed.sort());
});

test("only committed files get into the package", (context) => {
  const { root } = repository(context);
  writeFileSync(join(root, FOLDER, "leftover.js"), "1");
  assert.deepEqual(namesIn(packageExtension(temporary(context), root)).sort(), ["manifest.json", "page.js"]);
});

test("a changed extension needs a higher version than the last release", (context) => {
  const { root, commit } = repository(context);
  assert.match(checkVersionSince("before", root), /is new/);
  assert.match(checkVersionSince("released", root), /did not change/);

  commit({ "page.test.js": "2", "README.md": "2" });
  assert.match(checkVersionSince("released", root), /did not change/);

  commit({ "page.js": "2" });
  assert.throws(() => checkVersionSince("released", root), /Raise "version"[^]*page\.js/);
  commit({ "manifest.json": manifest("0.9.9") });
  assert.throws(() => checkVersionSince("released", root), /from 1\.0\.0 to 0\.9\.9/);
  commit({ "manifest.json": manifest("1.0.10") });
  assert.match(checkVersionSince("released", root), /from 1\.0\.0 to 1\.0\.10/);
});

test("a version that a browser would refuse is refused", (context) => {
  const { root, commit } = repository(context);
  for (const version of ["", "1.0.0-beta", "1.2.3.4.5", "1.70000"]) {
    commit({ "manifest.json": manifest(version) });
    assert.throws(() => extensionVersion(root), /not a version/, version);
  }
});
