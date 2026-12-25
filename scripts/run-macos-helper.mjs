#!/usr/bin/env node
/**
 * Runs one macOS check on the Macs of the helper repository and waits for it.
 * Exits 0 only if the check passed there. `ci.yml` and `macos-check.yml` call
 * it; the reasons and the setup are in docs/macos-ci-helper.md.
 */
import { randomUUID } from "node:crypto";
import { appendFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { pathToFileURL } from "node:url";

export const HELPER_REPOSITORY = "AA-Box/little-monkey-ci";
const WORKFLOW = "macos.yml";
/** The first two have an action of their own. `macos-check` runs the others. */
export const CHECKS = [
  "rust-tests",
  "computer-use-e2e",
  "cargo-lock",
  "channel-secure-store",
  "imessage-harness",
  "local-whisper",
  "mlx-hardware",
  "sd-runtime",
  "sd-rust-compile",
  "wake-word-bundle",
  "wake-word-runtime",
];
const LOG_LINES = 200;
/** Before this version, starting a workflow does not say which run it started. */
const API_VERSION = "2026-03-10";

class HelperError extends Error {}

/** Settings from the environment, checked before anything is sent. */
export function readSettings(env) {
  const settings = {
    api: env.MACOS_HELPER_API || "https://api.github.com",
    token: env.MACOS_HELPER_TOKEN || "",
    check: env.MACOS_HELPER_CHECK || "",
    sha: env.MACOS_HELPER_SHA || "",
    group: env.MACOS_HELPER_GROUP || "",
    saveCache: env.MACOS_HELPER_SAVE_CACHE === "true",
    runner: env.MACOS_HELPER_RUNNER || "macos-latest",
    minutes: env.MACOS_HELPER_MINUTES || "180",
  };
  if (!settings.token) throw new HelperError("MACOS_HELPER_TOKEN is not set.");
  if (!CHECKS.includes(settings.check)) throw new HelperError(`Unknown check: ${settings.check}`);
  if (!/^[0-9a-f]{40}$/.test(settings.sha)) throw new HelperError(`Not a full commit id: ${settings.sha}`);
  if (!/^[\w-]+$/.test(settings.group)) throw new HelperError(`Unusable group: ${settings.group}`);
  if (!/^macos-[\w-]+$/.test(settings.runner)) throw new HelperError(`Not a macOS runner: ${settings.runner}`);
  if (!/^[1-9]\d{0,2}$/.test(settings.minutes)) throw new HelperError(`Unusable time limit: ${settings.minutes}`);
  return settings;
}

/**
 * Starts the check, waits for it and returns its conclusion with the run's
 * address. Brief API trouble does not fail a check that may run for an hour.
 */
export async function runOnHelper(settings, { pollMs = 30_000, retryMs = 10_000, log = console.log, signal } = {}) {
  const root = `${settings.api}/repos/${HELPER_REPOSITORY}/actions`;
  const call = async (path, { method = "GET", body, abort = signal } = {}) => {
    const response = await fetch(root + path, {
      method,
      body: body && JSON.stringify(body),
      headers: {
        Accept: "application/vnd.github+json",
        Authorization: `Bearer ${settings.token}`,
        "User-Agent": "little-monkey-ci",
        "X-GitHub-Api-Version": API_VERSION,
      },
      signal: abort ? AbortSignal.any([abort, AbortSignal.timeout(60_000)]) : AbortSignal.timeout(60_000),
    });
    if (response.ok) return response;
    // A run that was just started can be missing for a moment, so a 404 to a read
    // is worth another try. To a start it means that the token has no access.
    const refusals = method === "GET" ? [401, 403] : [401, 403, 404];
    const refused = refusals.includes(response.status) && response.headers.get("x-ratelimit-remaining") !== "0";
    const error = new Error(`GitHub answered ${response.status} to ${method} ${path}`);
    error.refused = refused;
    throw error;
  };
  const withRetries = async (attempts, action) => {
    for (let attempt = 1; ; attempt += 1) {
      try {
        return await action();
      } catch (error) {
        if (signal?.aborted) throw error;
        if (error.refused || attempt >= attempts) throw error;
        log(`${error.message}. Trying again.`);
        await sleep(retryMs, undefined, { signal });
      }
    }
  };

  let started;
  try {
    // A retry can start the check twice. Both runs share a group, so the helper
    // cancels the earlier one, and the later one is the one waited for here.
    started = await withRetries(5, async () =>
      (await call(`/workflows/${WORKFLOW}/dispatches`, {
        method: "POST",
        body: {
          ref: "main",
          inputs: {
            check: settings.check,
            sha: settings.sha,
            group: settings.group,
            save_cache: String(settings.saveCache),
            runner: settings.runner,
            timeout_minutes: settings.minutes,
          },
        },
      })).json());
  } catch (error) {
    if (!error.refused) throw error;
    throw new HelperError(
      `${error.message}. MACOS_HELPER_TOKEN may have expired. Replace it, or delete the secret to use this account's own Macs.`,
    );
  }
  const id = started.workflow_run_id;
  if (!Number.isSafeInteger(id)) throw new HelperError("GitHub did not say which run it started.");
  const url = `https://github.com/${HELPER_REPOSITORY}/actions/runs/${id}`;
  log(`Started ${settings.check} for ${settings.sha}: ${url}`);

  try {
    let last;
    for (;;) {
      const run = await withRetries(30, async () => (await call(`/runs/${id}`)).json());
      if (run.status !== last) log(`${new Date().toISOString()} ${run.status}`);
      last = run.status;
      if (run.status === "completed") {
        const failure = run.conclusion === "success" ? "" : await describeFailure(call, id).catch((error) => error.message);
        return { conclusion: run.conclusion, url, failure };
      }
      await sleep(pollMs, undefined, { signal });
    }
  } catch (error) {
    // Nobody is waiting any more, so do not hold a Mac for the result.
    await call(`/runs/${id}/cancel`, { method: "POST", abort: null }).catch(() => {});
    throw error;
  }
}

/** The failed steps and the end of their log, so the reason is visible here. */
async function describeFailure(call, id) {
  const { jobs } = await (await call(`/runs/${id}/jobs`)).json();
  const parts = [];
  for (const job of jobs.filter((job) => job.conclusion !== "success" && job.conclusion !== "skipped")) {
    const steps = (job.steps ?? []).filter((step) => step.conclusion === "failure").map((step) => step.name);
    parts.push(`${job.name}: ${job.conclusion}${steps.length ? ` in "${steps.join('", "')}"` : ""}`);
    if (!steps.length) continue;
    const text = await call(`/jobs/${job.id}/logs`).then((log) => log.text()).catch((error) => error.message);
    parts.push(text.trimEnd().split("\n").slice(-LOG_LINES).join("\n"));
  }
  return parts.join("\n");
}

async function main() {
  const stop = new AbortController();
  for (const name of ["SIGINT", "SIGTERM"]) process.on(name, () => stop.abort());
  try {
    const settings = readSettings(process.env);
    const { conclusion, url, failure } = await runOnHelper(settings, { signal: stop.signal });
    if (process.env.GITHUB_STEP_SUMMARY) {
      appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${settings.check} on macOS: **${conclusion}** ([log](${url}))\n`);
    }
    if (failure) {
      // The log is another job's output. Its lines must not act as workflow
      // commands in this one.
      const token = randomUUID();
      console.log(`::stop-commands::${token}\n${failure}\n::${token}::`);
    }
    if (conclusion !== "success") throw new HelperError(`${settings.check} ended as "${conclusion}": ${url}`);
    console.log(`${settings.check} passed.`);
  } catch (error) {
    console.log(`::error::${stop.signal.aborted ? "Cancelled, and the helper run with it." : error.message}`);
    process.exitCode = 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
