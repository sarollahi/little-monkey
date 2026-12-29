import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { extensionFiles, infoPlist, signing } from "./build-safari-extension.mjs";
import { checkPrograms, OUTCOME } from "./lib/installSmoke.mjs";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
const config = JSON.parse(read("src-tauri/tauri.conf.json"));
const entitlements = read("src-tauri/safari/Extension.entitlements");

test("Safari gets the files of the other browsers with a manifest of its own", () => {
  const files = extensionFiles();
  const bridge = read("src-tauri/src/chrome_bridge.rs");
  const listed = [...bridge.match(/extension_files!\[([^\]]+)\]/)[1].matchAll(/"([^"]+)"/g)].map(([, name]) => name);
  assert.deepEqual(files.map(([, to]) => to).sort(), listed.filter((name) => name !== "manifest.firefox.json").sort());
  assert.deepEqual(files.filter(([from, to]) => from !== to), [["manifest.safari.json", "manifest.json"]]);
});

test("the app has it at the place where macOS looks for it", () => {
  assert.equal(config.bundle.macOS.files["PlugIns/LittleMonkeySafari.appex"], "resources/safari/LittleMonkeySafari.appex");
  assert.match(config.build.beforeBuildCommand, /pnpm stage:safari && [^]*pnpm build$/);
  assert.equal(JSON.parse(read("package.json")).scripts["stage:safari"], "node scripts/build-safari-extension.mjs");
});

test("the install smoke test accepts the Safari executable and rejects extra programs beside it", () => {
  const [, executable] = infoPlist("1.2.3").match(/<key>CFBundleExecutable<\/key>\s*<string>([^<]+)<\/string>/);
  const bundle = `PlugIns/${executable}.appex`;
  assert.ok(config.bundle.macOS.files[bundle]);
  const folder = `${config.productName}.app/Contents/${bundle}/Contents/MacOS`;
  const program = `${folder}/${executable}`;
  const result = checkPrograms([program]);
  assert.equal(result.outcome, OUTCOME.Pass, result.reason);
  assert.equal(checkPrograms([program, `${folder}/extra-helper`]).outcome, OUTCOME.Fail);
});

test("app, extension and program agree on their names", () => {
  const plist = infoPlist("1.2.3");
  assert.doesNotMatch(plist, /VERSION/);
  assert.equal(plist.split("<string>1.2.3</string>").length, 3);
  // macOS wants the name of what is inside an app to start with that of the app.
  assert.ok(plist.includes(`<string>${config.identifier}.safari</string>`));
  assert.ok(read("src-tauri/src/chrome_bridge.rs").includes(`"${config.identifier}.safari"`));
  assert.ok(read("src-tauri/safari/Connections.swift").includes(`"safari-web-extension://${config.identifier}.safari"`));
});

test("it reaches the folder of the bridge and needs nothing that Apple has to grant", () => {
  assert.ok(entitlements.includes(`<string>/Library/Application Support/${config.identifier}/chrome/</string>`));
  const keys = [...entitlements.matchAll(/<key>([^<]+)<\/key>/g)].map(([, key]) => key);
  assert.deepEqual(keys, [
    "com.apple.security.app-sandbox",
    "com.apple.security.temporary-exception.files.home-relative-path.read-write",
    "com.apple.security.temporary-exception.files.home-relative-path.read-only",
  ]);
});

test("a release signature has what notarization asks for", () => {
  const real = signing("Developer ID Application: A (B)", "a.appex", "e.plist");
  assert.deepEqual(real, ["--force", "--options", "runtime", "--timestamp", "--entitlements", "e.plist", "--sign", "Developer ID Application: A (B)", "a.appex"]);
  assert.ok(!signing("-", "a.appex", "e.plist").includes("--timestamp"));
});
