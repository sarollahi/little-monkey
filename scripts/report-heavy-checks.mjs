#!/usr/bin/env node
/**
 * Shows the results of the heavy checks on the commits they belong to, as a
 * commit status. The checks run in the helper repository, and nobody here waits
 * for them: a waiting job would hold one of this account's 20 job slots for each
 * pull request. One run of this script serves all of them and ends when no check
 * is left. `report-heavy-checks.yml` starts it; see docs/ci-helper.md.
 */
import { setTimeout as sleep } from "node:timers/promises";
import { pathToFileURL } from "node:url";

export const HELPER_REPOSITORY = "AA-Box/little-monkey-ci";
/** The status each workflow gets. Runs of other workflows have someone waiting. */
const STATUS = { CI: "heavy checks", "Heavy checks": "heavy checks after a merge" };
const DAY_MS = 24 * 60 * 60_000;

/** Reads "CI for pull request 7", the label a run was started with. */
export function readLabel(label) {
  const [, workflow, pullRequest] = /^(.+?)(?: for pull request (\d+))?$/.exec(label) ?? [];
  return { status: Object.hasOwn(STATUS, workflow) ? STATUS[workflow] : null, pullRequest: Boolean(pullRequest) };
}

/** What a run and its jobs mean for the commit. */
export function summarize(run, jobs) {
  const checks = jobs.filter((job) => job.conclusion !== "skipped" && job.name !== "accept the request");
  const passed = checks.filter((job) => job.conclusion === "success").length;
  const failed = checks.filter((job) => job.conclusion && !["success", "cancelled"].includes(job.conclusion));
  const names = failed.map((job) => job.name).join(", ");
  const count = `${passed} of ${checks.length} passed`;
  if (run.status !== "completed") {
    if (failed.length) return { state: "failure", description: `Still running, ${count}. Failed: ${names}` };
    return { state: "pending", description: checks.length ? count : "Starting" };
  }
  if (run.conclusion === "success") return { state: "success", description: `All ${checks.length} passed` };
  if (failed.length) return { state: "failure", description: `Failed: ${names} (${count})` };
  return { state: "error", description: `Ended as "${run.conclusion}", ${count}` };
}

/** Sends requests to GitHub. An answer other than success is an error. */
export function connect({ api, token }) {
  return async (path, body) => {
    const response = await fetch(api + path, {
      method: body ? "POST" : "GET",
      body: body && JSON.stringify(body),
      headers: {
        Accept: "application/vnd.github+json",
        Authorization: `Bearer ${token}`,
        "User-Agent": "little-monkey-ci",
      },
      signal: AbortSignal.timeout(60_000),
    });
    if (!response.ok) throw new Error(`GitHub answered ${response.status} to ${path}`);
    return response.json();
  };
}

export function setStatus(call, repository, commit, { status, state, description, url }) {
  return call(`/repos/${repository}/statuses/${commit}`, {
    context: status,
    state,
    // GitHub refuses a longer one.
    description: description.length > 140 ? `${description.slice(0, 137)}...` : description,
    target_url: url,
  });
}

/** The runs of the last day that need a status, the newest first. */
async function readRuns(call) {
  const runs = [];
  for (let page = 1; page <= 3; page += 1) {
    const { workflow_runs: found } = await call(
      `/repos/${HELPER_REPOSITORY}/actions/workflows/checks.yml/runs?branch=main&event=workflow_dispatch&per_page=100&page=${page}`,
    );
    for (const run of found) {
      const [, label, sha] = /^(.+) at ([0-9a-f]{40})$/.exec(run.display_title) ?? [];
      if (!label || Date.now() - Date.parse(run.created_at) > DAY_MS) continue;
      const { status, pullRequest } = readLabel(label);
      if (!status) continue;
      // A second attempt has the same address, but its result is a new one.
      const url = run.run_attempt > 1 ? `${run.html_url}/attempts/${run.run_attempt}` : run.html_url;
      runs.push({ id: run.id, status: run.status, conclusion: run.conclusion, name: status, pullRequest, sha, url });
    }
    if (found.length < 100) break;
  }
  return runs;
}

/** Adds to each run the commit to mark and the status it has. One request for
 * all of them, because a workflow may only send 1,000 an hour. */
async function readCommits(call, repository, runs) {
  if (!runs.length) return [];
  const [owner, name] = repository.split("/");
  const status = (run) => `status { context(name: ${JSON.stringify(run.name)}) { state description targetUrl } }`;
  const commits = runs.map((run) =>
    `r${run.id}: object(oid: "${run.sha}") { ... on Commit { oid ${status(run)} parents(first: 2) { nodes { oid ${status(run)} } } } }`);
  const { data } = await call("/graphql", {
    query: `query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { ${commits.join("\n")} } }`,
    variables: { owner, name },
  });
  return runs.flatMap((run) => {
    const tested = data?.repository?.[`r${run.id}`];
    // A pull request is tested as merged into its base branch. The second parent
    // of that merge is the commit people see in the pull request.
    const commit = run.pullRequest ? tested?.parents.nodes[1] : tested;
    return commit ? [{ ...run, commit: commit.oid, shown: commit.status?.context ?? null }] : [];
  });
}

/** Updates every status once and says whether checks are still running. */
export async function reportOnce(call, repository, { looked = new Map(), detailsMs = 0, log = console.log } = {}) {
  const seen = new Set();
  let running = false;
  for (const run of await readCommits(call, repository, await readRuns(call))) {
    // Only the newest run of a commit counts.
    const key = `${run.commit} ${run.name}`;
    if (seen.has(key)) continue;
    seen.add(key);

    const state = run.shown?.state.toLowerCase();
    const same = run.shown?.targetUrl === run.url;
    if (run.status === "completed") {
      const final = state === "success" || state === "error" || (state === "failure" && !run.shown.description?.startsWith("Still running"));
      if (same && final) continue;
    } else {
      running = true;
      if (same && Date.now() - (looked.get(run.url) ?? 0) < detailsMs) continue;
      looked.set(run.url, Date.now());
    }
    const { jobs } = await call(`/repos/${HELPER_REPOSITORY}/actions/runs/${run.id}/jobs?per_page=100`);
    const result = summarize(run, jobs);
    if (same && state === result.state && run.shown.description === result.description) continue;
    await setStatus(call, repository, run.commit, { status: run.name, url: run.url, ...result });
    log(`${run.commit.slice(0, 8)} ${run.name}: ${result.state}. ${result.description}`);
  }
  return running;
}

/** Reports until nothing runs any more. Brief API trouble does not end it. */
export async function report(call, repository, { pollMs = 120_000, detailsMs = 600_000, limitMs = 5 * 60 * 60_000, log = console.log } = {}) {
  const end = Date.now() + limitMs;
  const looked = new Map();
  for (let failures = 0; ; ) {
    let running = true;
    try {
      running = await reportOnce(call, repository, { looked, detailsMs, log });
      failures = 0;
    } catch (error) {
      failures += 1;
      log(error.message);
      if (failures >= 15) throw error;
    }
    // After the limit, the schedule of the workflow starts the next one.
    if (!running || Date.now() + pollMs > end) return;
    await sleep(pollMs);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { GITHUB_API_URL: api = "https://api.github.com", GITHUB_TOKEN: token, GITHUB_REPOSITORY: repository } = process.env;
  if (!token || !repository) throw new Error("GITHUB_TOKEN and GITHUB_REPOSITORY have to be set.");
  await report(connect({ api, token }), repository);
}
