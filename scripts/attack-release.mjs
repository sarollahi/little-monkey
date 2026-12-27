#!/usr/bin/env node
/**
 * Attacks the program that a release ships, from outside, and stops the release
 * when an attack gets through.
 *
 *     node scripts/attack-release.mjs --cli <monkey-cli> --confirm-disposable
 *     node scripts/attack-release.mjs --artifacts <folder> --strict --confirm-disposable
 *
 * It starts the real program in a private home, acts as the people and programs
 * that must not get in, and reports for every attack HELD, BREACH, BROKEN (the
 * test could not decide) or SKIPPED with a reason. Only HELD everywhere is a
 * pass; `--strict` counts SKIPPED as a failure too, which is how a release runs
 * it.
 *
 * `--artifacts` is the folder with the files of a release. The program then comes
 * out of its installer for this system, and the files that installed apps will
 * download as an update are checked too. `--only <text>` limits the run to
 * surfaces with that in their name.
 *
 * **This is not a penetration test.** It repeats attacks that somebody thought
 * of. docs/security.md says what it covers and what needs people from outside.
 *
 * `--confirm-disposable` says that this account may be used for it: pairing and
 * webhooks put entries into its keychain, below a profile of their own. On macOS
 * and Windows that profile is next to the real ones until the test ends.
 */
import { appendFileSync, existsSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { apiServer } from "./lib/attack/apiServer.mjs";
import { VERDICT, attackSurface } from "./lib/attack/harness.mjs";
import { hostileModelSurface } from "./lib/attack/hostileModel.mjs";
import { pairedServer, webhooks } from "./lib/attack/pairedServer.mjs";
import { updateFiles } from "./lib/attack/updates.mjs";
import { installPlanFor } from "./lib/installSmoke.mjs";
import { cliPath, unpack, walk } from "./lib/unpackInstaller.mjs";

function option(name) {
  const at = process.argv.indexOf(`--${name}`);
  return at < 0 ? undefined : process.argv[at + 1];
}

function stop(why) {
  console.error(why);
  process.exit(2);
}

const artifacts = option("artifacts") && resolve(option("artifacts"));
const scratch = mkdtempSync(join(tmpdir(), "lm-attacked-"));
process.on("exit", () => rmSync(scratch, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }));

/** The program from the installer that a user of this system gets. */
function installed() {
  const plan = installPlanFor(process.platform, readdirSync(artifacts));
  if (!plan) stop(`There is no installer for ${process.platform} in ${artifacts}.`);
  const problem = unpack(plan, artifacts, scratch);
  if (problem) stop(`${plan.asset} could not be unpacked: ${problem}`);
  console.log(`The program is from ${plan.asset}.\n`);
  return cliPath(scratch, walk(scratch));
}

if (!process.argv.includes("--confirm-disposable") || !(option("cli") || artifacts)) {
  stop("Usage: node scripts/attack-release.mjs (--cli <monkey-cli> | --artifacts <folder>) --confirm-disposable [--strict] [--only <surface>]");
}
const cli = option("cli") ? resolve(option("cli")) : installed();
if (!cli || !existsSync(cli)) stop("There is no monkey-cli to attack.");
const strict = process.argv.includes("--strict");
const only = option("only")?.toLowerCase();

const surfaces = [
  apiServer(cli),
  pairedServer(cli),
  webhooks(cli),
  hostileModelSurface(cli),
  updateFiles(artifacts),
].filter(({ name }) => !only || name.toLowerCase().includes(only));

const say = ({ surface, attack, verdict, detail }) =>
  console.log(`${verdict.padEnd(8)}${surface}: ${attack}${detail ? `\n        ${detail}` : ""}`);
// Side by side: each surface has its own installation and mostly waits.
const results = (await Promise.all(surfaces.map((surface) => attackSurface(surface, say)))).flat();

const count = (verdict) => results.filter((result) => result.verdict === verdict).length;
const summary = `${results.length} attacks: ${count(VERDICT.held)} held, ${count(VERDICT.breach)} got through, ${count(VERDICT.broken)} undecided, ${count(VERDICT.skipped)} skipped`;
console.log(`\n${summary}`);
if (process.env.GITHUB_STEP_SUMMARY) {
  const cell = (text) => text.replaceAll("|", "\\|");
  appendFileSync(
    process.env.GITHUB_STEP_SUMMARY,
    [
      `### Attacks on the shipped program (${process.platform})`,
      "",
      `${summary}. This is not a penetration test, see docs/security.md.`,
      "",
      "| Surface | Attack | Result |",
      "| --- | --- | --- |",
      ...results.map(({ surface, attack, verdict, detail }) => `| ${surface} | ${cell(attack)} | ${verdict}${detail ? `: ${cell(detail)}` : ""} |`),
      "",
    ].join("\n"),
  );
}
const passed = results.length > 0 && count(VERDICT.breach) === 0 && count(VERDICT.broken) === 0 && (!strict || count(VERDICT.skipped) === 0);
process.exitCode = passed ? 0 : 1;
