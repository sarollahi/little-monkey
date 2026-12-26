#!/usr/bin/env node
/**
 * Installs a release on this computer the way a user does, uses it, puts the next
 * one over it and uninstalls it, and checks what the system knows about it each
 * time: the list of programs, the start menu, the registry, `littlemonkey://`
 * links, and the user's data.
 *
 *     node scripts/system-install.mjs --artifacts <folder> --confirm-disposable \
 *       [--previous <folder> --previous-version <x.y.z>] [--version <x.y.z>]
 *
 * `install-smoke.mjs` looks into the installers and changes nothing. This one
 * changes the computer, with `sudo` on Linux, so it is for one that is thrown away
 * afterwards. It refuses where Little Monkey is installed or has data already.
 *
 * On Linux it needs a display, a message bus and a keychain:
 *
 *     scripts/with-fresh-keyring.sh xvfb-run -a node scripts/system-install.mjs …
 *
 * What it does not see: whether the window shows the right thing, the MSI, the RPM
 * and the AppImage, and the update from inside the app. The decisions are in
 * `scripts/lib/systemInstall.mjs` and are tested there without a system.
 */
import { execFileSync, spawnSync } from "node:child_process";
import { appendFileSync, existsSync, readFileSync, readdirSync, rmSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { OUTCOME, exitCodeFor, formatLeg, installPlanFor } from "./lib/installSmoke.mjs";
import {
  APP_NAME, LINK_SCHEME, describeEnd, desktopEntry, mainWindow, programOf, registryValues, testInstall,
} from "./lib/systemInstall.mjs";
import { unpack, walk } from "./lib/unpackInstaller.mjs";

const APP_ID = "com.littlemonkey.app";
const PROGRAM = "little-monkey";

function option(name) {
  const at = process.argv.indexOf(`--${name}`);
  return at < 0 ? undefined : process.argv[at + 1];
}

function stop(why) {
  console.error(why);
  process.exit(2);
}

/** What a program prints, or null when it fails or is not there. */
function ask(program, args) {
  const { status, stdout } = spawnSync(program, args, { encoding: "utf8", timeout: 120_000, windowsHide: true });
  return status === 0 ? stdout : null;
}

function lastWords(program) {
  const { status, signal, stderr, error } = spawnSync(program, [], {
    encoding: "utf8", timeout: 20_000, killSignal: "SIGKILL", stdio: ["ignore", "ignore", "pipe"],
  });
  if (error && error.code !== "ETIMEDOUT") return `started directly, it does not start: ${error.message}`;
  return describeEnd({ status, signal, stderr, stillRunning: error?.code === "ETIMEDOUT" });
}

const run = (program, args, options = {}) =>
  execFileSync(program, args, { stdio: "inherit", timeout: 600_000, ...options });

const cliVersion = (program) =>
  execFileSync(join(dirname(program), process.platform === "win32" ? "monkey-cli.exe" : "monkey-cli"), ["--version"], {
    encoding: "utf8", timeout: 60_000,
  });

/** Ends the app with a signal, and by force if it does not listen. */
async function endByName() {
  for (const signal of ["-TERM", "-KILL"]) {
    spawnSync("pkill", [signal, "-x", PROGRAM]);
    for (let tries = 0; tries < 20 && ask("pgrep", ["-x", PROGRAM]); tries += 1) await sleep(500);
  }
}

function linux() {
  const menu = "/usr/share/applications";
  let name = null;
  let files = [];
  const owned = () => (name && ask("dpkg", ["-L", name]) || "").split("\n").filter(Boolean);
  const entryFile = () => owned().find((path) => path.startsWith(`${menu}/`) && path.endsWith(".desktop"));
  const entryOf = (path) => {
    const values = desktopEntry(readFileSync(path, "utf8"));
    const program = programOf(values.Exec);
    const icons = owned().filter((file) => /\/icons\/.*\.(png|svg)$/.test(file) && basename(file).replace(/\.\w+$/, "") === values.Icon);
    const checked = spawnSync("desktop-file-validate", [path], { encoding: "utf8" });
    return {
      passed: /%[uU]/.test(values.Exec ?? ""),
      program: program && !program.startsWith("/") ? (ask("which", [program]) ?? "").trim() || program : program,
      icon: values.Icon?.startsWith("/") ? values.Icon : icons[0],
      problems: checked.error
        ? [`it could not be checked: ${checked.error.message}`]
        : `${checked.stdout}${checked.stderr}`.split("\n").filter((line) => line.includes("error:")),
    };
  };
  return {
    dataFolder: join(process.env.XDG_DATA_HOME || join(homedir(), ".local/share"), APP_ID),
    present: () => [`/usr/bin/${PROGRAM}`, `/opt/${PROGRAM}`].filter(existsSync),
    install(asset) {
      name = ask("dpkg-deb", ["-f", asset, "Package"])?.trim();
      if (!name) throw new Error(`${asset} is not a package`);
      run("sudo", ["env", "DEBIAN_FRONTEND=noninteractive", "apt-get", "install", "-y", asset]);
      files = owned();
    },
    version() {
      const [status, version] = (ask("dpkg-query", ["-W", "-f=${Status}|${Version}", name]) ?? "").split("|");
      return status === "install ok installed" ? version : null;
    },
    entry: () => (entryFile() ? entryOf(entryFile()) : null),
    // The scripts of the package system write this file after an install. Without
    // them the entry is there, and no link finds it.
    link() {
      const cache = join(menu, "mimeinfo.cache");
      if (!existsSync(cache)) return null;
      const line = readFileSync(cache, "utf8").split("\n").find((one) => one.startsWith(`x-scheme-handler/${LINK_SCHEME}=`));
      const path = line && join(menu, line.split("=")[1].split(";")[0]);
      return path && existsSync(path) ? entryOf(path) : null;
    },
    cliVersion,
    lastWords,
    exists: existsSync,
    start: () => run("gtk-launch", [basename(entryFile())], { timeout: 60_000 }),
    window: () => mainWindow(ask("xwininfo", ["-root", "-tree"]) ?? ""),
    running: () => Boolean(ask("pgrep", ["-x", PROGRAM])),
    stop: endByName,
    uninstall: () => run("sudo", ["env", "DEBIAN_FRONTEND=noninteractive", "apt-get", "remove", "-y", name]),
    leftovers() {
      const left = files.filter((path) => existsSync(path) && !statSync(path).isDirectory());
      return this.link() ? [...left, `the entry for ${LINK_SCHEME}:// links`] : left;
    },
  };
}

function windows() {
  const list = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
  const menu = join(process.env.APPDATA, "Microsoft\\Windows\\Start Menu\\Programs");
  const key = (path) => {
    const text = ask("reg", ["query", path]);
    return text === null ? null : registryValues(text);
  };
  const powershell = (script) =>
    execFileSync("powershell", ["-NoProfile", "-NonInteractive", "-Command", `$ErrorActionPreference='Stop'; ${script}`], {
      encoding: "utf8", timeout: 120_000,
    }).trim();
  const quoted = (text) => `'${text.replaceAll("'", "''")}'`;
  /** The app's line in Settings > Apps, for this user or for everybody. */
  const listed = () => {
    for (const root of ["HKCU", "HKLM"]) {
      const values = key(`${root}\\${list}\\${APP_NAME}`);
      if (values) return values;
    }
    return null;
  };
  const shortcuts = () =>
    [menu, join(process.env.ProgramData, "Microsoft\\Windows\\Start Menu\\Programs"), join(process.env.USERPROFILE, "Desktop"), join(process.env.PUBLIC, "Desktop")]
      .filter(existsSync)
      .flatMap((folder) => walk(folder).filter((path) => path.endsWith(`${APP_NAME}.lnk`)).map((path) => join(folder, path)));
  const inMenu = () => shortcuts().find((path) => path.includes("Start Menu"));
  const linkKey = `Software\\Classes\\${LINK_SCHEME}`;
  let folder = null;
  return {
    dataFolder: join(process.env.APPDATA, APP_ID),
    present: () => (listed() ? [`${APP_NAME} in the list of programs`] : shortcuts()),
    install(asset) {
      run(asset, ["/S"]);
      folder = programOf(listed()?.InstallLocation?.replace(/^([^"].*)$/, '"$1"'));
    },
    version: () => listed()?.DisplayVersion ?? null,
    entry() {
      const path = inMenu();
      if (!path) return null;
      const [program, icon] = powershell(
        `$s=(New-Object -ComObject WScript.Shell).CreateShortcut(${quoted(path)}); $s.TargetPath; $s.IconLocation`,
      ).split(/\r?\n/);
      // ",0" means the first icon of the program itself.
      return { program, icon: icon?.replace(/,-?\d+$/, "") || program, problems: [] };
    },
    link() {
      const command = key(`HKCU\\${linkKey}\\shell\\open\\command`) ?? key(`HKLM\\${linkKey}\\shell\\open\\command`);
      return command ? { program: programOf(command[""]), passed: command[""].includes("%1") } : null;
    },
    cliVersion,
    lastWords,
    exists: existsSync,
    start: () => powershell(`Start-Process -FilePath ${quoted(inMenu())}`),
    window: () =>
      powershell(`(Get-Process ${PROGRAM} -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle }).MainWindowTitle`)
        .split(/\r?\n/).find((title) => title === APP_NAME) ?? null,
    running: () => powershell(`(Get-Process ${PROGRAM} -ErrorAction SilentlyContinue | Measure-Object).Count`) !== "0",
    async stop() {
      spawnSync("taskkill", ["/F", "/T", "/IM", `${PROGRAM}.exe`], { stdio: "ignore" });
      for (let tries = 0; tries < 20 && this.running(); tries += 1) await sleep(500);
    },
    // Starts it when it does not run, as the app does.
    serviceProblem(program) {
      const answer = execFileSync(join(dirname(program), "monkey-cli.exe"), ["daemon", "ensure", "--json"], {
        encoding: "utf8", timeout: 180_000, stdio: ["ignore", "pipe", "pipe"],
      });
      return JSON.parse(answer).service_running ? null : `it is not running: ${answer.trim()}`;
    },
    uninstall() {
      const program = programOf(listed()?.UninstallString);
      if (!program) throw new Error("the list of programs does not say how to uninstall it");
      run(program, ["/S"]);
    },
    leftovers: () => [
      ...(listed() ? ["the line in the list of programs"] : []),
      ...shortcuts(),
      ...(key(`HKCU\\${linkKey}`) || key(`HKLM\\${linkKey}`) ? [`the entry for ${LINK_SCHEME}:// links`] : []),
      ...powershell("(Get-ScheduledTask LittleMonkeyDaemon* -ErrorAction SilentlyContinue).TaskName")
        .split(/\r?\n/).filter(Boolean).map((task) => `the task ${task}, which starts the background service`),
      ...(folder && existsSync(folder) ? walk(folder).map((path) => join(folder, path)) : []),
    ],
  };
}

function macOS() {
  const app = `/Applications/${APP_NAME}.app`;
  const about = (bundle = app) => {
    const text = ask("plutil", ["-convert", "json", "-o", "-", join(bundle, "Contents/Info.plist")]);
    return text && JSON.parse(text);
  };
  const script = (text) => execFileSync("osascript", ["-l", "JavaScript", "-e", text], { encoding: "utf8", timeout: 60_000 }).trim();
  const programIn = (bundle) => join(bundle, "Contents/MacOS", about(bundle).CFBundleExecutable);
  return {
    dataFolder: join(homedir(), "Library/Application Support", APP_ID),
    present: () => [app].filter(existsSync),
    install(asset) {
      // As the Finder does when somebody chooses Replace.
      rmSync(app, { recursive: true, force: true });
      const problem = unpack({ kind: "dmg", asset: basename(asset) }, dirname(asset), "/Applications");
      if (problem) throw new Error(problem);
    },
    version: () => about()?.CFBundleShortVersionString ?? null,
    entry() {
      const values = about();
      if (!values) return null;
      const icon = values.CFBundleIconFile && join(app, "Contents/Resources", values.CFBundleIconFile);
      return { program: programIn(app), icon: icon && !existsSync(icon) ? `${icon}.icns` : icon, problems: [] };
    },
    // macOS tells a running app about the link itself.
    link() {
      const bundle = script(
        `ObjC.import("AppKit"); const url = $.NSWorkspace.sharedWorkspace.URLForApplicationToOpenURL($.NSURL.URLWithString("${LINK_SCHEME}://test")); url.isNil() ? "" : url.path.js`,
      );
      return bundle && existsSync(bundle) ? { program: programIn(bundle), passed: true } : null;
    },
    signatureProblem() {
      for (const [what, args] of [
        ["its signature is not valid", ["--verify", "--deep", "--strict", app]],
        ["Apple has not notarized it", ["--verify", "-R=notarized", "--check-notarization", app]],
      ]) {
        const { status, stderr } = spawnSync("codesign", args, { encoding: "utf8", timeout: 120_000 });
        if (status !== 0) return `${what}: ${stderr?.trim()}`;
      }
      return null;
    },
    cliVersion,
    lastWords,
    exists: existsSync,
    start: () => run("open", ["-a", app], { timeout: 60_000 }),
    // The title of another program's window needs a permission; its owner does not.
    window: () =>
      script(
        `ObjC.import("CoreGraphics"); const all = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly, 0))); const own = all.find((w) => w.kCGWindowOwnerName === "${APP_NAME}" && w.kCGWindowLayer === 0 && w.kCGWindowBounds.Width >= 400); own ? own.kCGWindowOwnerName : ""`,
      ) || null,
    running: () => Boolean(ask("pgrep", ["-x", PROGRAM])),
    stop: endByName,
    uninstall: () => rmSync(app, { recursive: true }),
    leftovers: () => [app].filter(existsSync),
  };
}

const SYSTEMS = { linux, win32: windows, darwin: macOS };
const artifacts = option("artifacts");
if (!process.argv.includes("--confirm-disposable") || !artifacts || !SYSTEMS[process.platform]) {
  stop("Usage: node scripts/system-install.mjs --artifacts <folder> --confirm-disposable [--previous <folder> --previous-version <x.y.z>] [--version <x.y.z>]");
}

const system = SYSTEMS[process.platform]();
const here = [...system.present(), ...(existsSync(system.dataFolder) ? [system.dataFolder] : [])];
if (here.length > 0) stop(`Little Monkey is on this computer already (${here.join(", ")}). This test would change it, so it does nothing.`);

function installer(folder) {
  const plan = folder && existsSync(folder) ? installPlanFor(process.platform, readdirSync(folder)) : null;
  // The AppImage is not installed, it is only a file.
  return plan && plan.kind !== "appimage" ? join(resolve(folder), plan.asset) : null;
}

const current = installer(artifacts);
if (!current) stop(`There is no installer for ${process.platform} in ${artifacts}.`);
const previousVersion = option("previous-version");
const previous = previousVersion ? installer(option("previous")) : null;

const legs = [];
await testInstall(system, {
  current,
  version: option("version") ?? JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).version,
  previous,
  previousVersion,
  report(name, result) {
    legs.push({ ...result, name });
    const line = formatLeg(name, result);
    console.log(line);
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `- ${line}\n`);
  },
});
const failed = legs.filter((leg) => leg.outcome === OUTCOME.Fail).length;
console.log(`\n${legs.length} checks, ${failed} failed`);
process.exitCode = exitCodeFor(legs);
