/**
 * Run with: pnpm test:install-smoke
 *
 * A made-up system stands in for apt, setup.exe and the Applications folder. With
 * nothing broken every check passes, and every way to break it is noticed by the
 * check that is there for it.
 */
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { OUTCOME } from "./installSmoke.mjs";
import { describeEnd, desktopEntry, mainWindow, programOf, registryValues, testInstall } from "./systemInstall.mjs";

const PATIENCE = { startMs: 40, stayMs: 5, stepMs: 5, settleMs: 40 };

/** A system on which everything works, changed by `broken`. */
function madeUp(folder, broken = {}) {
  const dataFolder = join(folder, "data");
  let installed = null;
  let runs = false;
  const system = {
    dataFolder,
    install: (asset) => { installed = asset; },
    version: () => installed,
    entry: () => installed && { program: "/app/little-monkey", icon: "/app/icon.png", problems: [] },
    link: () => installed && { program: "/app/little-monkey", passed: true },
    signatureProblem: () => null,
    serviceProblem: () => null,
    cliVersion: () => `little-monkey ${installed}`,
    exists: (path) => ["/app/little-monkey", "/app/icon.png"].includes(path),
    start: () => {
      runs = true;
      mkdirSync(dataFolder, { recursive: true });
      writeFileSync(join(dataFolder, "app.db"), "");
    },
    window: () => (runs ? "Little Monkey" : null),
    running: () => runs,
    stop: () => { runs = false; },
    uninstall: () => { installed = null; },
    leftovers: () => (installed ? ["/app/little-monkey"] : []),
  };
  return Object.assign(system, typeof broken === "function" ? broken(system) : broken);
}

async function run(broken, { previous = "1.0.0" } = {}) {
  const folder = mkdtempSync(join(tmpdir(), "lm-made-up-"));
  const legs = {};
  try {
    await testInstall(madeUp(folder, broken), {
      current: "2.0.0", version: "2.0.0", previous, previousVersion: previous,
      report: (name, result) => { legs[name] = result; }, patience: PATIENCE,
    });
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
  return legs;
}

const failed = (legs) => Object.keys(legs).filter((name) => legs[name].outcome === OUTCOME.Fail);

test("a system on which everything works passes every check", async () => {
  const legs = await run();
  assert.deepEqual(
    Object.entries(legs).filter(([, leg]) => leg.outcome !== OUTCOME.Pass),
    [],
  );
  assert.equal(Object.keys(legs).length, 14);
});

test("without a previous release the upgrade is reported as skipped", async () => {
  const legs = await run({}, { previous: null });
  assert.equal(legs.upgrade.outcome, OUTCOME.Skip);
  assert.equal(legs.install.outcome, OUTCOME.Pass);
  assert.deepEqual(failed(legs), []);
});

const wipe = (system) => rmSync(system.dataFolder, { recursive: true, force: true });
const BROKEN = {
  "the installer fails": ["upgrade", (system) => {
    const { install } = system;
    return { install: (asset) => { if (asset === "2.0.0") throw new Error("exit code 1"); install(asset); } };
  }],
  "the old version stays": ["upgrade", (system) => {
    const { install } = system;
    return { install: (asset) => { if (asset === "1.0.0") install(asset); } };
  }],
  "the installer deletes the user's data": ["data after the install", (system) => {
    const { install } = system;
    return { install: (asset) => { wipe(system); install(asset); } };
  }],
  "the system does not trust the app": ["signature", { signatureProblem: () => "not notarized" }],
  "there is no start menu entry": ["start menu entry", { entry: () => null }],
  "the entry starts a program that is not there": ["start menu entry", { entry: () => ({ program: "/old/app", icon: "/app/icon.png" }) }],
  "the entry has no icon": ["start menu entry", { entry: () => ({ program: "/app/little-monkey", icon: null }) }],
  "the entry is not valid": ["start menu entry", { entry: () => ({ program: "/app/little-monkey", icon: "/app/icon.png", problems: ["no Name"] }) }],
  "the command line is an old one": ["command line", { cliVersion: () => "little-monkey 1.0.0" }],
  "the app does not start": ["start", { start: () => {} }],
  "the app shows no window": ["start", { window: () => null }],
  "the app ends after a moment": ["start", (system) => ({ window: () => { system.stop(); return "Little Monkey"; } })],
  "the app stores nothing": ["start", (system) => {
    let runs = false;
    return { start: () => { wipe(system); runs = true; }, window: () => (runs ? "Little Monkey" : null), running: () => runs, stop: () => { runs = false; } };
  }],
  "the app deletes data when it starts": ["data after the start", (system) => {
    const { start } = system;
    return { start: () => { wipe(system); start(); } };
  }],
  "the background service does not run": ["background service", { serviceProblem: () => "it is not running" }],
  "the background service does not start": ["background service", { serviceProblem: () => { throw new Error("access denied"); } }],
  "links open nothing": ["links", { link: () => null }],
  "links open another program": ["links", { link: () => ({ program: "/old/app", passed: true }) }],
  "links open the app without the link": ["links", { link: () => ({ program: "/app/little-monkey", passed: false }) }],
  "the uninstaller leaves the program": ["uninstall", { uninstall: () => {} }],
  "the uninstaller deletes the user's data": ["data after the uninstall", (system) => {
    const { uninstall } = system;
    return { uninstall: () => { uninstall(); wipe(system); } };
  }],
};

for (const [what, [leg, broken]] of Object.entries(BROKEN)) {
  test(`it is noticed when ${what}`, async () => {
    const legs = await run(broken);
    assert.ok(failed(legs).includes(leg), `failed: ${failed(legs).join(", ") || "nothing"}`);
  });
}

test("a previous release that does not start is no fault of this one", async () => {
  const legs = await run((system) => {
    const { start } = system;
    return { start: () => { if (system.version() !== "1.0.0") start(); } };
  });
  assert.equal(legs["use 1.0.0"].outcome, OUTCOME.Skip);
  assert.deepEqual(failed(legs), []);
});

test("a failed start says how the program ended", async () => {
  const start = () => {};
  const said = await run({ start, lastWords: (program) => `${program} said: no library` });
  assert.match(said.start.reason, /not running.*; \/app\/little-monkey said: no library$/);
  const unknown = await run({ start, lastWords: () => { throw new Error("no rights"); } });
  assert.match(unknown.start.reason, /not running.*; why is not known: no rights$/);

  assert.match(describeEnd({ status: 101, stderr: "thread 'main' panicked:\r\nno shortcut\r\n" }), /code 101 and said: thread 'main' panicked: \| no shortcut$/);
  assert.match(describeEnd({ status: 3221225781 }), /code 0xC0000135, a library that it needs is missing and said nothing$/);
  assert.match(describeEnd({ status: null, signal: "SIGSEGV" }), /ended with SIGSEGV/);
  assert.match(describeEnd({ status: null, signal: "SIGKILL", stillRunning: true }), /keeps running$/);
});

test("the answers of the systems are read correctly", () => {
  const entry = desktopEntry("[Desktop Entry]\nName=Little Monkey\nExec=little-monkey %U\nIcon=little-monkey\n\n[Desktop Action New]\nExec=other\n");
  assert.deepEqual(entry, { Name: "Little Monkey", Exec: "little-monkey %U", Icon: "little-monkey" });
  assert.equal(programOf(entry.Exec), "little-monkey");
  assert.equal(programOf('"C:\\Users\\a b\\little-monkey.exe" "%1"'), "C:\\Users\\a b\\little-monkey.exe");
  assert.equal(programOf(""), null);

  const values = registryValues([
    "", "HKEY_CURRENT_USER\\Software\\Classes\\littlemonkey",
    "    (Standard)    REG_SZ    URL:com.littlemonkey.app protocol",
    "    URL Protocol    REG_SZ    ",
    "    DisplayVersion    REG_SZ    1.13.0", "    EstimatedSize    REG_DWORD    0x1f", "",
  ].join("\r\n"));
  assert.deepEqual(values, {
    "": "URL:com.littlemonkey.app protocol", "URL Protocol": "", DisplayVersion: "1.13.0", EstimatedSize: "0x1f",
  });

  const helper = '     0x200001 "Little Monkey": ("little-monkey" "Little-monkey")  10x10+10+10  +10+10\n';
  assert.equal(mainWindow(helper), null);
  assert.equal(mainWindow(`${helper}     0x200003 "Little Monkey": ("little-monkey" "Little-monkey")  1440x800+80+100  +80+100\n`), "Little Monkey");
});

test("both Windows installers end the background service by the name that it has", () => {
  const read = (path) => readFileSync(new URL(`../../src-tauri/${path}`, import.meta.url), "utf8");
  const { nsis, wix } = JSON.parse(read("tauri.conf.json")).bundle.windows;
  const [, name] = read("src/bin/monkey-cli/daemon/service.rs").match(/const WINDOWS_TASK: &str = "(\w+)"/);
  const setup = read(nsis.installerHooks);
  const msi = read(wix.fragmentPaths[0]);
  for (const text of [setup, msi]) {
    // With the star, because every profile but the first adds its own name.
    assert.ok(text.includes(`Get-ScheduledTask ${name}* -EA 0|Stop-ScheduledTask`));
    assert.ok(text.includes(`Get-ScheduledTask ${name}* -EA 0|Unregister-ScheduledTask`));
  }
  // The .msi only takes in what is named here, and says nothing when it is not.
  assert.deepEqual(wix.componentGroupRefs, [msi.match(/ComponentGroup Id="(\w+)"/)[1]]);
  // The setup deletes the folders of older versions, whatever is bundled.
  for (const pattern of JSON.parse(read("tauri.conf.json")).bundle.resources) {
    assert.ok(setup.includes(`"$INSTDIR\\${pattern.replace("/**/*", "").replaceAll("/", "\\")}"`), pattern);
  }
});
