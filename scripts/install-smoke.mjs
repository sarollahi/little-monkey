#!/usr/bin/env node
/**
 * Clean-machine install and upgrade smoke test (roadmap K22).
 *
 * Run against a directory of release artifacts:
 *
 *     node scripts/install-smoke.mjs --artifacts <dir> [--previous <dir>]
 *
 * It installs the built package into a scratch prefix — never onto the runner
 * — and asserts that the install produced the binaries a user would get and no
 * other programs, that the CLI it ships reports this release's version, and
 * (when a previous release's artifacts are supplied) that installing over it
 * keeps the user's data directory intact.
 *
 * `--check-api-startup --confirm-disposable` also starts the packaged API
 * server in fresh profiles. Only use it on a disposable account, because the
 * real CLI uses the system keychain.
 *
 * # The contract, and it is the whole point
 *
 * **Every leg reports `PASS`, `FAIL`, or `SKIPPED(reason)`. There is no silent
 * pass.** Not every installer is exercised — the Windows MSI is not, and the first
 * release ever has nothing to upgrade from — and nothing is installed into the
 * system (`system-install.mjs` does that), so the honest answer is often "not covered
 * here", and this says that out loud, in the log and in the job summary. A
 * release gate that goes green because it found nothing to install is worse
 * than no gate.
 *
 * In release mode (`--require-clean`), a skipped clean install exits non-zero.
 * Other skips remain visible but do not silently claim an executed test. Failing
 * the release because a leg was not applicable would train everyone to ignore
 * it.
 *
 * The decisions live in `scripts/lib/installSmoke.mjs` so they are unit-tested
 * without an installer (`pnpm test:install-smoke`); this file is the I/O.
 */
import { execFileSync } from "node:child_process";
import {
  appendFileSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import {
  OUTCOME,
  checkDataSurvived,
  checkPayload,
  checkPrograms,
  checkVersion,
  expectedPayload,
  exitCodeFor,
  formatLeg,
  installPlanFor,
  upgradePlan,
} from "./lib/installSmoke.mjs";
import { cliPath, programsIn, unpack, walk } from "./lib/unpackInstaller.mjs";

function arg(name) {
  const index = process.argv.indexOf(`--${name}`);
  return index >= 0 ? process.argv[index + 1] : undefined;
}

const artifactsDir = arg("artifacts") && resolve(arg("artifacts"));
const previousDir = arg("previous") && resolve(arg("previous"));
const platform = process.platform;
const legs = [];
const requireClean = process.argv.includes("--require-clean");
const requireUpgrade = requireClean && Boolean(arg("previous-version"));

function report(name, result) {
  legs.push({ ...result, name });
  const line = formatLeg(name, result);
  console.log(line);
  // Also to the job summary, so a skip is visible without opening the log —
  // the failure mode this guards is a skip nobody ever reads.
  if (process.env.GITHUB_STEP_SUMMARY) {
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, `- ${line}\n`);
  }
}

async function main() {
  const checkApi = process.argv.includes("--check-api-startup");
  if (checkApi && !process.argv.includes("--confirm-disposable")) {
    throw new Error("--check-api-startup requires --confirm-disposable");
  }
  const releaseVersion = JSON.parse(
    readFileSync(resolve("src-tauri/tauri.conf.json"), "utf8"),
  ).version;

  if (!artifactsDir || !existsSync(artifactsDir)) {
    report("clean install", {
      outcome: OUTCOME.Skip,
      reason: `no artifact directory to install from (--artifacts ${JSON.stringify(artifactsDir)})`,
    });
    report("upgrade", {
      outcome: OUTCOME.Skip,
      reason: "the clean-install leg did not run, so there is nothing to upgrade",
    });
    process.exitCode = exitCodeFor(legs, { requireClean, requireUpgrade });
    return;
  }

  const assets = readdirSync(artifactsDir);
  const plan = installPlanFor(platform, assets);
  if (!plan) {
    report("clean install", {
      outcome: OUTCOME.Skip,
      reason: `no installable artifact for ${platform} among ${assets.length} asset(s): ${assets.join(", ") || "none"}`,
    });
    report("upgrade", {
      outcome: OUTCOME.Skip,
      reason: "the clean-install leg did not run, so there is nothing to upgrade",
    });
    process.exitCode = exitCodeFor(legs, { requireClean, requireUpgrade });
    return;
  }

  const scratch = mkdtempSync(join(tmpdir(), "little-monkey-install-smoke-"));
  try {
    const prefix = join(scratch, "install");
    const failure = unpack(plan, artifactsDir, prefix);
    if (failure) {
      report("clean install", { outcome: OUTCOME.Fail, reason: failure });
      process.exitCode = exitCodeFor(legs, { requireClean, requireUpgrade });
    return;
    }

    const installed = walk(prefix);
    // Matched on suffix: a `.deb` unpacks under `usr/...`, a `.dmg` copy lands
    // under `Little Monkey.app/...`, and the expected paths describe the tail.
    const expected = expectedPayload(platform);
    const found = expected.filter((want) => installed.some((path) => path.endsWith(want)));
    report("clean install", checkPayload(found, expected));
    report(
      "programs",
      plan.kind === "appimage"
        ? { outcome: OUTCOME.Skip, reason: "an AppImage also carries programs of the system it was built on" }
        : checkPrograms(programsIn(prefix, installed)),
    );

    const cli = cliPath(prefix, installed);
    if (!cli) {
      report("installed CLI version", {
        outcome: OUTCOME.Fail,
        reason: "the install produced no monkey CLI to run",
      });
    } else {
      try {
        const reported = execFileSync(cli, ["--version"], { encoding: "utf8", timeout: 60_000 });
        report("installed CLI version", checkVersion(reported, releaseVersion));
      } catch (error) {
        report("installed CLI version", {
          outcome: OUTCOME.Fail,
          reason: `the installed CLI could not be run: ${error.message}`,
        });
      }
    }

    if (checkApi && cli) {
      // Exercise the same fresh profiles and readiness check as the release.
      const { apiServer } = await import("./lib/attack/apiServer.mjs");
      const server = apiServer(cli);
      const started = Date.now();
      let target;
      try {
        target = await server.start();
        await server.control(target);
        report("API startup", { outcome: OUTCOME.Pass, reason: `both profiles answered in ${Date.now() - started} ms` });
      } catch (error) {
        report("API startup", { outcome: OUTCOME.Fail, reason: error.message });
      } finally {
        if (target) await server.stop(target);
      }
    }

    // --- upgrade -------------------------------------------------------
    const previousAssets = previousDir && existsSync(previousDir) ? readdirSync(previousDir) : [];
    const previousPlan = previousAssets.length ? installPlanFor(platform, previousAssets) : null;
    const upgrade = upgradePlan({
      previousVersion: arg("previous-version") ?? (previousAssets.length ? "previous" : null),
      previousAsset: previousPlan?.asset ?? null,
      currentVersion: releaseVersion,
    });
    if (upgrade.outcome === OUTCOME.Skip) {
      report("upgrade", upgrade);
      process.exitCode = exitCodeFor(legs, { requireClean, requireUpgrade });
    return;
    }

    const upgradePrefix = join(scratch, "upgrade");
    const previousFailure = unpack(previousPlan, previousDir, upgradePrefix);
    if (previousFailure) {
      report("upgrade", {
        outcome: OUTCOME.Fail,
        reason: `the previous release would not unpack: ${previousFailure}`,
      });
      process.exitCode = exitCodeFor(legs, { requireClean, requireUpgrade });
    return;
    }

    // Stand-in for the user's data directory, placed inside the install prefix
    // precisely because that is the layout an installer is most likely to wipe.
    const dataFile = join(upgradePrefix, "user-data-canary.txt");
    const canary = `conversation written before the upgrade at ${releaseVersion}`;
    writeFileSync(dataFile, canary);

    const overFailure = unpack(plan, artifactsDir, upgradePrefix);
    if (overFailure) {
      report("upgrade", {
        outcome: OUTCOME.Fail,
        reason: `installing over the previous release failed: ${overFailure}`,
      });
      process.exitCode = exitCodeFor(legs, { requireClean, requireUpgrade });
    return;
    }

    const after = existsSync(dataFile) ? readFileSync(dataFile, "utf8") : null;
    report("upgrade", checkDataSurvived(canary, after));

    const upgraded = walk(upgradePrefix);
    const upgradedFound = expected.filter((want) => upgraded.some((path) => path.endsWith(want)));
    report("upgraded payload", checkPayload(upgradedFound, expected));
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }

  process.exitCode = exitCodeFor(legs, { requireClean, requireUpgrade });
    return;
}

await main();
