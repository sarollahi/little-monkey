import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { test } from "node:test";
import { checkVersionSince, extensionVersion, packageExtension } from "./package-chrome-extension.mjs";

const FOLDER = "extensions/little-monkey-chrome";

/** The files in a zip with their sizes, read from its central directory. */
function filesIn(file) {
  const zip = readFileSync(file);
  const end = zip.lastIndexOf(Buffer.from("PK\x05\x06", "latin1"));
  let at = zip.readUInt32LE(end + 16);
  return Array.from({ length: zip.readUInt16LE(end + 10) }, () => {
    const name = zip.readUInt16LE(at + 28);
    const text = zip.toString("utf8", at + 46, at + 46 + name);
    const size = zip.readUInt32LE(at + 24);
    at += 46 + name + zip.readUInt16LE(at + 30) + zip.readUInt16LE(at + 32);
    return { name: text, size };
  }).filter(({ name }) => !name.endsWith("/"));
}
const namesIn = (file) => filesIn(file).map(({ name }) => name);
const sizeIn = (file, wanted) => filesIn(file).find(({ name }) => name === wanted).size;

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

test("the packages hold exactly the files that the app brings along", (context) => {
  const bridge = readFileSync(new URL("../src-tauri/src/chrome_bridge.rs", import.meta.url), "utf8");
  const listed = [...bridge.match(/extension_files!\[([^\]]+)\]/)[1].matchAll(/"([^"]+)"/g)].map(([, name]) => name);
  for (const browser of ["chrome", "firefox"]) {
    const file = packageExtension(temporary(context), browser);
    assert.equal(basename(file), `little-monkey-${browser}-${extensionVersion()}.zip`);
    const expected = listed.filter((name) => !name.includes(".firefox.")
      && (browser !== "firefox" || !["control.js", "inspect.js"].includes(name)));
    assert.deepEqual(namesIn(file).sort(), expected.sort(), browser);
  }
});

test("each browser gets its own manifest, tools and panel opener under the shared names", (context) => {
  const { root, commit } = repository(context);
  const firefox = JSON.stringify({ version: "1.0.0", "of-firefox": 'é "quoted"\n' }, null, 2) + "\n";
  commit({
    "manifest.firefox.json": firefox, "manifest.safari.json": manifest("1.0.0"),
    "tools.js": "chrome", "tools.firefox.js": "firefox",
    "open-panel.js": "sidePanel", "open-panel.firefox.js": "sidebarAction",
    "control.js": "debugger", "inspect.js": "debugger",
  });
  // Its contents, which are stored or packed: sizes are enough to tell them apart.
  for (const [browser, content] of [["chrome", manifest("1.0.0")], ["firefox", firefox]]) {
    const file = packageExtension(temporary(context), browser, root);
    const isFirefox = browser === "firefox";
    const shared = ["manifest.json", "open-panel.js", "page.js", "tools.js"];
    assert.deepEqual(namesIn(file).sort(), isFirefox ? shared : [...shared, "control.js", "inspect.js"].sort());
    assert.equal(sizeIn(file, "tools.js"), (isFirefox ? "firefox" : "chrome").length);
    assert.equal(sizeIn(file, "open-panel.js"), (isFirefox ? "sidebarAction" : "sidePanel").length);
    assert.equal(sizeIn(file, "manifest.json"), Buffer.byteLength(content), browser);
  }
});

test("only committed files get into the package", (context) => {
  const { root } = repository(context);
  writeFileSync(join(root, FOLDER, "leftover.js"), "1");
  assert.deepEqual(namesIn(packageExtension(temporary(context), "chrome", root)).sort(), ["manifest.json", "page.js"]);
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
