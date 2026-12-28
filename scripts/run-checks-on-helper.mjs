#!/usr/bin/env node
/**
 * Runs a list of checks in the helper repository, all at the same time.
 * `helper-checks.yml` calls it; the reasons and the setup are in
 * docs/ci-helper.md.
 *
 * With HELPER_WAIT=true it waits for them and exits 0 only if every one passed.
 * Otherwise it only starts them, and scripts/report-heavy-checks.mjs reports the
 * result.
 */
import { randomUUID } from "node:crypto";
import { appendFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { pathToFileURL } from "node:url";

import { connect, HELPER_REPOSITORY, readLabel, setStatus } from "./report-heavy-checks.mjs";

const WORKFLOW = "checks.yml";
const LOG_LINES = 200;
/** Before this version, starting a workflow does not say which run it started. */
const API_VERSION = "2026-03-10";

class HelperError extends Error {}

/** Settings from the environment, checked before anything is sent. */
export function readSettings(env) {
  const settings = {
    api: env.MACOS_HELPER_API || "https://api.github.com",
    token: env.MACOS_HELPER_TOKEN || "",
    checks: env.HELPER_CHECKS || "",
    label: env.HELPER_LABEL || "Checks",
    sha: env.HELPER_SHA || "",
    group: env.HELPER_GROUP || "",
    saveCache: env.HELPER_SAVE_CACHE === "true",
    wait: env.HELPER_WAIT === "true",
  };
  if (!settings.token) throw new HelperError("MACOS_HELPER_TOKEN is not set.");
  if (!/^[0-9a-f]{40}$/.test(settings.sha)) throw new HelperError(`Not a full commit id: ${settings.sha}`);
  if (!/^[\w-]+$/.test(settings.group)) throw new HelperError(`Unusable group: ${settings.group}`);
  let checks;
  try {
    checks = JSON.parse(settings.checks);
  } catch {
    // Reported below, like every other list that cannot be used.
  }
  if (!Array.isArray(checks) || !checks.length) throw new HelperError(`Not a list of checks: ${settings.checks}`);
  return settings;
}

/**
 * Starts the checks and returns the address of their run. If it is to wait for
 * them, it also returns the conclusion of the whole run and its jobs. Brief API
 * trouble does not fail checks that may run for an hour.
 */
export async function runOnHelper(settings, { pollMs = 60_000, retryMs = 10_000, log = console.log, signal } = {}) {
  const root = `${settings.api}/repos/${HELPER_REPOSITORY}/actions`;
  const call = async (path, { method = "GET", body, abort = signal, refusals = [401, 403, 404] } = {}) => {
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
    // A retry can start the checks twice. Both runs share a group, so the helper
    // cancels the earlier one, and the later one is the one waited for here.
    started = await withRetries(5, async () =>
      (await call(`/workflows/${WORKFLOW}/dispatches`, {
        method: "POST",
        body: {
          ref: "main",
          inputs: {
            label: settings.label,
            checks: settings.checks,
            sha: settings.sha,
            group: settings.group,
            save_cache: String(settings.saveCache),
          },
        },
      })).json());
  } catch (error) {
    if (!error.refused) throw error;
    throw new HelperError(
      `${error.message}. MACOS_HELPER_TOKEN may have expired. Replace it, or delete the secret to use this account's own runners.`,
    );
  }
  const id = started.workflow_run_id;
  if (!Number.isSafeInteger(id)) throw new HelperError("GitHub did not say which run it started.");
  const url = `https://github.com/${HELPER_REPOSITORY}/actions/runs/${id}`;
  log(`Started ${JSON.parse(settings.checks).length} checks for ${settings.sha}: ${url}`);
  if (!settings.wait) return { url };

  // The helper has one job for commits that may save caches and one for all
  // others, and skips the one that does not apply.
  const readJobs = async () =>
    (await (await call(`/runs/${id}/jobs?per_page=100`)).json()).jobs.filter((job) => job.conclusion !== "skipped");
  const reported = new Set();
  // Someone who watches this job sees a failure when it happens, not when the
  // slowest check is done. Only the run itself decides the result.
  const report = (jobs) => {
    for (const job of jobs.filter((job) => job.status === "completed" && !reported.has(job.id))) {
      reported.add(job.id);
      log(`${job.conclusion === "success" ? "passed" : job.conclusion}: ${job.name}${minutes(job)} ${job.html_url ?? ""}`.trimEnd());
    }
  };

  try {
    let last;
    for (;;) {
      // GitHub can answer 404 for a run it started a moment ago. That says
      // nothing about the token, which has just started this very run.
      const run = await withRetries(30, async () => (await call(`/runs/${id}`, { refusals: [401, 403] })).json());
      if (run.status !== last) log(`${new Date().toISOString()} ${run.status}`);
      last = run.status;
      if (run.status === "completed") {
        // The run has its result. Trouble with the details must not change it.
        const jobs = await withRetries(3, readJobs).catch((error) => (log(error.message), []));
        report(jobs);
        const failure = run.conclusion === "success" ? "" : await describeFailure(call, jobs);
        return { conclusion: run.conclusion, url, failure, jobs };
      }
      report(await readJobs().catch(() => []));
      await sleep(pollMs, undefined, { signal });
    }
  } catch (error) {
    // Nobody is waiting any more, so do not hold runners for the result.
    await call(`/runs/${id}/cancel`, { method: "POST", abort: null }).catch(() => {});
    throw error;
  }
}

/** How long a job ran, once it is known. */
function minutes({ started_at, completed_at }) {
  const length = Date.parse(completed_at) - Date.parse(started_at);
  return length >= 0 ? ` (${Math.ceil(length / 60_000)} min)` : "";
}

/** The failed steps and the end of their log, so the reason is visible here. */
async function describeFailure(call, jobs) {
  const parts = [];
  for (const job of jobs.filter((job) => job.conclusion !== "success")) {
    const steps = (job.steps ?? []).filter((step) => step.conclusion === "failure").map((step) => step.name);
    parts.push(`${job.name}: ${job.conclusion}${steps.length ? ` in "${steps.join('", "')}"` : ""}`);
    if (!steps.length) continue;
    const text = await call(`/jobs/${job.id}/logs`).then((log) => log.text()).catch((error) => error.message);
    parts.push(text.trimEnd().split("\n").slice(-LOG_LINES).join("\n"));
  }
  return parts.join("\n");
}

/** Marks the commit at once. Without it, a pull request would look finished
 * until the first report. */
async function markStarted({ label }, url, env) {
  const { GITHUB_API_URL: api = "https://api.github.com", GITHUB_TOKEN: token, GITHUB_REPOSITORY: repository, HELPER_STATUS_SHA: commit } = env;
  const { status } = readLabel(label);
  if (!status || !token || !commit) throw new Error("This run has no status to set");
  await setStatus(connect({ api, token }), repository, commit, { status, state: "pending", description: "Starting", url });
}

async function main() {
  const stop = new AbortController();
  for (const name of ["SIGINT", "SIGTERM"]) process.on(name, () => stop.abort());
  try {
    const settings = readSettings(process.env);
    const { conclusion, url, failure, jobs } = await runOnHelper(settings, { signal: stop.signal });
    if (!settings.wait) {
      // The checks run either way, and the report sets the same status later.
      await markStarted(settings, url, process.env).catch((error) => console.log(`::warning::${error.message}`));
      if (process.env.GITHUB_STEP_SUMMARY) {
        appendFileSync(process.env.GITHUB_STEP_SUMMARY, `[The checks run in the helper repository](${url}). Their result is a status on the commit.\n`);
      }
      return;
    }
    if (process.env.GITHUB_STEP_SUMMARY) {
      const rows = jobs.map((job) => `| [${job.name}](${job.html_url}) | ${job.conclusion}${minutes(job)} |\n`).join("");
      appendFileSync(
        process.env.GITHUB_STEP_SUMMARY,
        `${settings.label}: **${conclusion}** ([all logs](${url}))\n\n| Check | Result |\n|---|---|\n${rows}`,
      );
    }
    if (failure) {
      // The log is another job's output. Its lines must not act as workflow
      // commands in this one.
      const token = randomUUID();
      console.log(`::stop-commands::${token}\n${failure}\n::${token}::`);
    }
    if (conclusion !== "success") throw new HelperError(`${settings.label} ended as "${conclusion}": ${url}`);
    console.log(`${settings.label} passed.`);
  } catch (error) {
    console.log(`::error::${stop.signal.aborted ? "Cancelled, and the helper run with it." : error.message}`);
    process.exitCode = 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
