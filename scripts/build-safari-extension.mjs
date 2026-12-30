#!/usr/bin/env node
/**
 * Builds the app's own part in Safari: a small program (src-tauri/safari) with
 * the files of the browser extension. `bundle.macOS.files` in tauri.conf.json
 * puts it into the app.
 *
 *   node scripts/build-safari-extension.mjs          for `tauri build`
 *   node scripts/build-safari-extension.mjs --test   also runs it in its sandbox
 *
 * Tauri copies those files without signing them, and Apple wants everything
 * inside an app signed before the app itself. So this signs it, with the
 * identity that Tauri takes too, or for this computer only without one. It needs
 * no provisioning profile: none of its entitlements is one that Apple grants.
 */
import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve, sep } from "node:path";
import { argv, env, platform } from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = resolve(fileURLToPath(import.meta.url), "../..");
const SOURCE = join(ROOT, "src-tauri/safari");
const EXTENSION = join(ROOT, "extensions/little-monkey-chrome");
const OUT = join(ROOT, "src-tauri/resources/safari");
const NAME = "LittleMonkeySafari";
const ENTITLEMENTS = join(SOURCE, "Extension.entitlements");
/** Little Monkey needs Apple silicon. */
const TARGET = "arm64-apple-macos13.0";

const run = (program, ...args) => execFileSync(program, args, { stdio: "inherit" });

/** What Safari gets, by the name it has there. */
export function extensionFiles(folder = EXTENSION) {
  const names = readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile() && !/\.test\.js$|\.md$|^manifest\.json$|\.firefox\.(js|json)$/.test(entry.name))
    .map((entry) => relative(folder, join(entry.parentPath, entry.name)).split(sep).join("/"));
  return names.map((name) => [name, name === "manifest.safari.json" ? "manifest.json" : name]).sort();
}

export const infoPlist = (version, template = readFileSync(join(SOURCE, "Info.plist"), "utf8")) =>
  template.replaceAll("<string>VERSION</string>", `<string>${version}</string>`);

/** `codesign`'s arguments. Notarization asks for the hardened runtime and a time. */
export const signing = (identity, path, entitlements) => [
  "--force", "--options", "runtime",
  ...(identity === "-" ? [] : ["--timestamp"]),
  ...(entitlements ? ["--entitlements", entitlements] : []),
  "--sign", identity, path,
];

function build(identity) {
  const { version } = JSON.parse(readFileSync(join(ROOT, "src-tauri/tauri.conf.json"), "utf8"));
  const bundle = join(OUT, `${NAME}.appex`);
  const contents = join(bundle, "Contents");
  rmSync(OUT, { recursive: true, force: true });
  mkdirSync(join(contents, "MacOS"), { recursive: true });
  for (const [from, to] of extensionFiles()) {
    mkdirSync(dirname(join(contents, "Resources", to)), { recursive: true });
    cpSync(join(EXTENSION, from), join(contents, "Resources", to));
  }
  writeFileSync(join(contents, "Info.plist"), infoPlist(version));
  run("swiftc", "-O", "-warnings-as-errors", "-target", TARGET, "-module-name", NAME, "-parse-as-library",
    "-application-extension", "-Xlinker", "-e", "-Xlinker", "_NSExtensionMain",
    "-o", join(contents, "MacOS", NAME), join(SOURCE, "Handler.swift"), join(SOURCE, "Connections.swift"));
  run("codesign", ...signing(identity, bundle, ENTITLEMENTS));
  run("codesign", "--verify", "--strict", "--verbose=2", bundle);
  return bundle;
}

/**
 * Only Safari can start the real one. So the same code runs in a program with
 * the same entitlements, at the same place in an app, next to a stand-in for
 * monkey-cli. `applications` is where that app goes.
 */
function test(applications) {
  const app = join(applications, "Little Monkey Safari Test.app");
  const inside = join(app, "Contents/PlugIns/Test.app/Contents");
  try {
    for (const folder of [join(app, "Contents/MacOS"), join(inside, "MacOS")]) mkdirSync(folder, { recursive: true });
    const plist = infoPlist("1.0")
      .replace(/<key>NSExtension<\/key>\s*<dict>[^]*?<\/dict>/, "")
      .replace("XPC!", "APPL")
      .replace("com.littlemonkey.app.safari", "com.littlemonkey.app.safari-test")
      .replace(`<string>${NAME}</string>`, "<string>Test</string>");
    writeFileSync(join(inside, "Info.plist"), plist);
    const program = join(app, "Contents/MacOS/monkey-cli");
    run("swiftc", "-target", TARGET, "-o", program, join(SOURCE, "test/program.swift"));
    run("swiftc", "-target", TARGET, "-o", join(inside, "MacOS/Test"), join(SOURCE, "test/main.swift"), join(SOURCE, "Connections.swift"));
    run("codesign", ...signing("-", program));
    run("codesign", ...signing("-", dirname(inside), ENTITLEMENTS));
    // The app makes this folder before the extension can be in use.
    mkdirSync(join(env.HOME, "Library/Application Support/com.littlemonkey.app/chrome"), { recursive: true });
    console.log(`In ${applications}:`);
    run(join(inside, "MacOS/Test"));
  } finally {
    rmSync(app, { recursive: true, force: true });
  }
}

function main() {
  if (platform !== "darwin") return console.log("[build-safari-extension] not a Mac, skipping");
  console.log(`[build-safari-extension] built ${build(env.APPLE_SIGNING_IDENTITY || "-")}`);
  if (argv[2] !== "--test") return;
  const own = join(env.HOME, "Applications");
  mkdirSync(own, { recursive: true });
  for (const applications of ["/Applications", own]) test(applications);
}

if (argv[1] && import.meta.url === pathToFileURL(resolve(argv[1])).href) main();
