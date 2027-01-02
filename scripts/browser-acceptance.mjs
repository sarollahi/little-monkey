#!/usr/bin/env node
/**
 * Tries the browser extension in the browsers that are really installed here, with
 * the real program of the app at the other end. See docs/browser-acceptance.md.
 *
 *     node scripts/browser-acceptance.mjs --browsers chrome,firefox --require chrome
 */
import { execFileSync, spawnSync } from "node:child_process";
import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { keepsModels } from "./lib/browserAcceptance/appSide.mjs";
import { Chromium, findChromium } from "./lib/browserAcceptance/chromium.mjs";
import { Firefox, findFirefox } from "./lib/browserAcceptance/firefox.mjs";
import { EXIT_CODE, OUTCOME, USAGE, UsageError, markdownReport, outcomeOf, parseArguments, problemsOf, resultOf, shortReason, textReport } from "./lib/browserAcceptance/results.mjs";
import { Safari, findSafari } from "./lib/browserAcceptance/safari.mjs";
import { SCENARIOS } from "./lib/browserAcceptance/scenarios.mjs";
import { Stage } from "./lib/browserAcceptance/stage.mjs";

const ROOT = fileURLToPath(new URL("../", import.meta.url));
/** What a scenario can need of the app, and why it is not available without it. */
const APP = {
  ownModels: { has: keepsModels, without: "this app has one choice of model for all chats" },
};
/** What a report does not tell. */
const FOLDERS = [ROOT, tmpdir(), homedir()];
const DRIVERS = {
  chrome: { driver: Chromium, find: () => findChromium("chrome") },
  edge: { driver: Chromium, find: () => findChromium("edge") },
  firefox: { driver: Firefox, find: () => findFirefox() },
  safari: { driver: Safari, find: (options) => findSafari(options) },
};

const git = (...args) => {
  try {
    return execFileSync("git", args, { cwd: ROOT, encoding: "utf8" }).trim();
  } catch {
    return null;
  }
};

/** Lets as many go at the same time as the computer can carry. */
class Slots {
  constructor(free) {
    this.free = free;
    this.waiting = [];
  }

  async take(work) {
    if (this.free > 0) this.free -= 1;
    else await new Promise((go) => this.waiting.push(go));
    try {
      return await work();
    } finally {
      const next = this.waiting.shift();
      if (next) next();
      else this.free += 1;
    }
  }
}

async function tryScenario(scenario, { driver, found, program, keep }) {
  const started = Date.now();
  const result = (outcome, reason) => ({ id: scenario.id, outcome, ...(reason ? { reason } : {}), seconds: Math.round((Date.now() - started) / 100) / 10 });
  const part = APP[scenario.app];
  if (part && !part.has()) return result(OUTCOME.Missing, part.without);
  if (scenario.needs === "hands" && driver.withoutHands) return result(OUTCOME.Skipped, driver.withoutHands);
  let stage, error;
  try {
    stage = await Stage.start({ driver, found, program });
    await scenario.run(stage);
  } catch (problem) {
    error = problem;
  }
  if (stage) {
    const folder = keep && error ? stage.home : null;
    // A browser that does not end is a fault of the run, not of the extension.
    await stage.end({ keep: Boolean(folder) }).catch((problem) => { error ??= problem; });
    if (folder) console.log(`The folder of ${scenario.id} is ${folder}`);
  }
  return error ? result(OUTCOME.Failed, shortReason(error, [stage?.home, ...FOLDERS])) : result(OUTCOME.Passed);
}

async function tryBrowser(browser, scenarios, { program, keep, disposable, slots }) {
  const { driver, find } = DRIVERS[browser];
  let found;
  try {
    found = await find({ disposable });
  } catch (error) {
    // It is here and does not even tell its version.
    return { browser, version: null, outcome: OUTCOME.Failed, reason: shortReason(error, FOLDERS), scenarios: [] };
  }
  if (found.missing) return { browser, version: null, outcome: OUTCOME.Missing, reason: found.missing, scenarios: [] };
  if (found.untested) {
    const skipped = scenarios.map(({ id }) => ({ id, outcome: OUTCOME.Skipped, reason: found.untested, seconds: 0 }));
    return { browser, version: found.version, outcome: outcomeOf(skipped), scenarios: skipped };
  }
  const results = [];
  for (const [at, scenario] of scenarios.entries()) {
    results.push(slots.take(async () => {
      const result = await tryScenario(scenario, { driver, found, program, keep });
      console.log(`${result.outcome.padEnd(8)} ${browser} ${result.id} (${result.seconds} s)${result.reason ? `: ${result.reason}` : ""}`);
      return result;
    }));
    if (driver.oneAtATime) await results[at];
  }
  const done = await Promise.all(results);
  return { browser, version: found.version, outcome: outcomeOf(done), scenarios: done };
}

function versionOf(program) {
  const { status, stdout, stderr, error } = spawnSync(program, ["--version"], { encoding: "utf8", timeout: 60_000 });
  if (status !== 0) throw new UsageError(`${program} does not run here: ${shortReason(error ?? (stderr.trim() || `it ended with ${status}`))}`);
  return stdout.trim();
}

async function main() {
  const options = parseArguments(process.argv.slice(2), SCENARIOS.map(({ id }) => id));
  if (options.list) {
    for (const { id, area, title } of SCENARIOS) console.log(`${area.padEnd(13)} ${id.padEnd(16)} ${title}`);
    return 0;
  }
  const program = resolve(options.app ?? process.env.LITTLE_MONKEY_CLI ?? join(ROOT, "src-tauri/target/debug/monkey-cli"));
  if (!existsSync(program)) throw new UsageError(`There is no ${program}. Build it with "cargo build --bin monkey-cli" in src-tauri, or name one with --app.`);
  const version = versionOf(program);
  const scenarios = SCENARIOS.filter(({ id }) => options.scenarios.includes(id));
  const started = new Date();
  const slots = new Slots(options.jobs);
  const browsers = await Promise.all(options.browsers.map((browser) => tryBrowser(browser, scenarios, { ...options, program, slots })));
  const problems = problemsOf(browsers, options.require);
  const result = resultOf(browsers, problems);
  const report = {
    schema_version: 1,
    result,
    problems,
    started_at: started.toISOString(),
    finished_at: new Date().toISOString(),
    commit: git("rev-parse", "HEAD"),
    changed: git("status", "--porcelain") !== "",
    system: `${process.platform} ${process.arch}`,
    extension: { version: JSON.parse(readFileSync(join(ROOT, "extensions/little-monkey-chrome/manifest.json"), "utf8")).version },
    app: { version },
    required: options.require,
    scenarios: scenarios.map(({ id, area, title }) => ({ id, area, title })),
    browsers,
  };
  console.log(`\n${textReport(report)}`);
  if (options.report) writeFileSync(options.report, `${JSON.stringify(report, null, 2)}\n`);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${markdownReport(report)}\n`);
  return EXIT_CODE[result];
}

// Whoever ends the run must not find its browsers still there.
for (const signal of ["SIGINT", "SIGTERM"]) {
  process.once(signal, () => {
    void Stage.endAll().then(() => process.exit(130));
  });
}

main().then((code) => { process.exitCode = code; }, (error) => {
  if (!(error instanceof UsageError)) throw error;
  console.error(`${error.message}\n\n${USAGE}`);
  process.exitCode = 2;
});
