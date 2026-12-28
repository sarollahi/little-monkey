import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { CHECKS } from "./ci-checks.mjs";
import { HELPER_REPOSITORY } from "./report-heavy-checks.mjs";
import { readSettings, runOnHelper } from "./run-checks-on-helper.mjs";

const SHA = "a".repeat(40);
const LIST = JSON.stringify([
  { check: "rust-tests", runner: "windows-latest", minutes: 180 },
  { check: "cargo-lock", runner: "macos-latest", minutes: 20 },
]);
const ROOT = `/repos/${HELPER_REPOSITORY}/actions`;
const quick = { pollMs: 1, retryMs: 1, log: () => {} };

/** A real HTTP server that answers like GitHub. `answers` maps "METHOD path" to
 * a function returning [status, body]. */
async function github(t, answers) {
  const requests = [];
  const server = createServer(async (request, response) => {
    let body = "";
    for await (const chunk of request) body += chunk;
    const key = `${request.method} ${request.url.replace(ROOT, "")}`;
    requests.push({ key, body: body && JSON.parse(body), token: request.headers.authorization });
    // GitHub's default version starts the workflow but answers without a body.
    if (key.endsWith("/dispatches") && request.headers["x-github-api-version"] !== "2026-03-10") {
      return response.writeHead(204).end();
    }
    const [status, reply] = answers[key]?.(requests.filter((entry) => entry.key === key).length) ?? [404, {}];
    response.writeHead(status, { "Content-Type": "application/json" });
    response.end(typeof reply === "string" ? reply : JSON.stringify(reply));
  }).listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => server.close());
  return { api: `http://127.0.0.1:${server.address().port}`, requests };
}

const environment = (api, extra = {}) => ({
  MACOS_HELPER_API: api,
  MACOS_HELPER_TOKEN: "test-token",
  HELPER_CHECKS: LIST,
  HELPER_LABEL: "Heavy checks",
  HELPER_SHA: SHA,
  HELPER_GROUP: "run-7",
  HELPER_WAIT: "true",
  ...extra,
});

const started = () => [200, { workflow_run_id: 42 }];

test("starts all checks in one run and waits until they pass", async (t) => {
  const { api, requests } = await github(t, {
    "POST /workflows/checks.yml/dispatches": started,
    "GET /runs/42": (n) => [200, n < 3 ? { status: "queued" } : { status: "completed", conclusion: "success" }],
  });
  const result = await runOnHelper(readSettings(environment(api)), quick);
  assert.equal(result.conclusion, "success");
  assert.equal(result.url, `https://github.com/${HELPER_REPOSITORY}/actions/runs/42`);
  assert.deepEqual(requests[0].body, {
    ref: "main",
    inputs: {
      label: "Heavy checks",
      checks: LIST,
      sha: SHA,
      group: "run-7",
      save_cache: "false",
    },
  });
  assert.equal(requests[0].token, "Bearer test-token");
  assert.equal(requests.filter(({ key }) => key === "GET /runs/42").length, 3);
});

// A name missing from one of these places would fail its check, or worse, run
// nothing and pass.
test("the table and the action agree on the checks", () => {
  const action = readFileSync(new URL("../.github/actions/run-check/action.yml", import.meta.url), "utf8");
  const names = [...new Set(Object.values(CHECKS).flat().map(({ check }) => check))].sort();
  const accepted = JSON.parse(/fromJSON\('(\[[^\]]+\])'\)/.exec(action)[1]);
  assert.deepEqual(accepted, names);
  const run = [...action.matchAll(/if: inputs\.check == '([\w-]+)'\n +uses: \.\/\.github\/actions\/([\w-]+)\n/g)];
  assert.deepEqual(run.map((match) => match[1]), names);
  assert.deepEqual(run.map((match) => match[2]), names);
});

test("two sets of checks for one pull request do not replace each other", () => {
  const workflow = readFileSync(new URL("../.github/workflows/helper-checks.yml", import.meta.url), "utf8");
  const [, group] = /HELPER_GROUP: \$\{\{ (.+) \}\}/.exec(workflow);
  assert.equal(group, "format('{0}-{1}', inputs.set, github.event.pull_request.number || github.run_id)");
});

test("says which check failed while the others still run", async (t) => {
  const failed = { id: 9, name: "rust-tests (windows-latest)", status: "completed", conclusion: "failure",
    started_at: "2026-12-25T10:00:00Z", completed_at: "2026-12-25T10:12:30Z", html_url: "https://example.test/9" };
  const { api } = await github(t, {
    "POST /workflows/checks.yml/dispatches": started,
    "GET /runs/42": (n) => [200, n < 4 ? { status: "in_progress" } : { status: "completed", conclusion: "failure" }],
    "GET /runs/42/jobs?per_page=100": (n) => (n === 1 ? [502, {}] : [200, { jobs: [failed, { id: 10, name: "cargo-lock", status: "in_progress" }] }]),
    "GET /jobs/9/logs": () => [200, "log"],
  });
  const lines = [];
  await runOnHelper(readSettings(environment(api)), { ...quick, log: (line) => lines.push(line) });
  assert.deepEqual(lines.filter((line) => line.startsWith("failure")), ["failure: rust-tests (windows-latest) (13 min) https://example.test/9"]);
  assert.ok(lines.findIndex((line) => line.startsWith("failure")) < lines.findIndex((line) => line.endsWith(" completed")));
});

test("does not report the job the helper had no use for", async (t) => {
  const { api } = await github(t, {
    "POST /workflows/checks.yml/dispatches": started,
    "GET /runs/42": () => [200, { status: "completed", conclusion: "success" }],
    "GET /runs/42/jobs?per_page=100": () => [200, { jobs: [
      { id: 9, name: "cargo-lock (ubuntu-22.04)", status: "completed", conclusion: "success" },
      { id: 10, name: "${{ matrix.check }}", status: "completed", conclusion: "skipped" },
    ] }],
  });
  const lines = [];
  const result = await runOnHelper(readSettings(environment(api)), { ...quick, log: (line) => lines.push(line) });
  assert.deepEqual(result.jobs.map((job) => job.id), [9]);
  assert.doesNotMatch(lines.join("\n"), /matrix\.check|skipped/);
});

test("a run keeps its result when its jobs cannot be read", async (t) => {
  for (const conclusion of ["success", "failure"]) {
    const { api } = await github(t, {
      "POST /workflows/checks.yml/dispatches": started,
      "GET /runs/42": () => [200, { status: "completed", conclusion }],
      "GET /runs/42/jobs?per_page=100": () => [500, {}],
    });
    assert.equal((await runOnHelper(readSettings(environment(api)), quick)).conclusion, conclusion);
  }
});

test("reports the failed step and its log", async (t) => {
  const { api } = await github(t, {
    "POST /workflows/checks.yml/dispatches": started,
    "GET /runs/42": () => [200, { status: "completed", conclusion: "failure" }],
    "GET /runs/42/jobs?per_page=100": () => [200, {
      jobs: [{ id: 9, name: "rust-tests", conclusion: "failure", steps: [{ name: "Rust tests", conclusion: "failure" }] }],
    }],
    "GET /jobs/9/logs": () => [200, "first\ntest agent::works ... FAILED\n"],
  });
  const result = await runOnHelper(readSettings(environment(api)), quick);
  assert.equal(result.conclusion, "failure");
  assert.match(result.failure, /rust-tests: failure in "Rust tests"/);
  assert.match(result.failure, /agent::works \.\.\. FAILED/);
});

test("still names the failed step when its log cannot be read", async (t) => {
  const { api } = await github(t, {
    "POST /workflows/checks.yml/dispatches": started,
    "GET /runs/42": () => [200, { status: "completed", conclusion: "failure" }],
    "GET /runs/42/jobs?per_page=100": () => [200, {
      jobs: [{ id: 9, name: "rust-tests", conclusion: "failure", steps: [{ name: "Rust tests", conclusion: "failure" }] }],
    }],
    "GET /jobs/9/logs": () => [500, {}],
  });
  const { failure } = await runOnHelper(readSettings(environment(api)), quick);
  assert.match(failure, /rust-tests: failure in "Rust tests"\nGitHub answered 500/);
});

test("rides out short API trouble", async (t) => {
  const { api } = await github(t, {
    "POST /workflows/checks.yml/dispatches": (n) => (n < 2 ? [502, {}] : started()),
    "GET /runs/42": (n) => (n < 4 ? [503, {}] : [200, { status: "completed", conclusion: "success" }]),
  });
  assert.equal((await runOnHelper(readSettings(environment(api)), quick)).conclusion, "success");
});

test("waits for a run that GitHub does not show yet, but not forever", async (t) => {
  const { api } = await github(t, {
    "POST /workflows/checks.yml/dispatches": started,
    "GET /runs/42": (n) => (n < 4 ? [404, {}] : [200, { status: "completed", conclusion: "success" }]),
  });
  assert.equal((await runOnHelper(readSettings(environment(api)), quick)).conclusion, "success");

  const never = await github(t, { "POST /workflows/checks.yml/dispatches": started });
  await assert.rejects(runOnHelper(readSettings(environment(never.api)), quick), /answered 404 to GET \/runs\/42/);
});

test("stops at once when the token is refused while waiting", async (t) => {
  const { api, requests } = await github(t, {
    "POST /workflows/checks.yml/dispatches": started,
    "GET /runs/42": () => [401, {}],
  });
  await assert.rejects(runOnHelper(readSettings(environment(api)), quick), /answered 401 to GET/);
  assert.equal(requests.filter(({ key }) => key === "GET /runs/42").length, 1);
});

test("says what to do when GitHub refuses the token, without retrying", async (t) => {
  const { api, requests } = await github(t, { "POST /workflows/checks.yml/dispatches": () => [401, {}] });
  await assert.rejects(runOnHelper(readSettings(environment(api)), quick), /may have expired/);
  assert.equal(requests.length, 1);
});

test("refuses settings it cannot use before sending anything", () => {
  const settings = (extra) => () => readSettings(environment("http://127.0.0.1:1", extra));
  assert.throws(settings({ MACOS_HELPER_TOKEN: "" }), /is not set/);
  assert.throws(settings({ HELPER_SHA: "develop" }), /Not a full commit id/);
  assert.throws(settings({ HELPER_GROUP: "a b" }), /Unusable group/);
  for (const list of ["", "[]", "{}", "nope"]) assert.throws(settings({ HELPER_CHECKS: list }), /Not a list of checks/);
});

const script = fileURLToPath(new URL("./run-checks-on-helper.mjs", import.meta.url));
function runScript(api, extra) {
  const child = spawn(process.execPath, [script], { env: { PATH: process.env.PATH, ...environment(api, extra) } });
  let output = "";
  child.stdout.on("data", (chunk) => (output += chunk));
  return { child, closed: once(child, "close"), output: () => output };
}

test("fails unless the check passed, and never runs commands from its log", async (t) => {
  for (const conclusion of ["failure", "cancelled", "timed_out", "skipped"]) {
    const { api } = await github(t, {
      "POST /workflows/checks.yml/dispatches": started,
      "GET /runs/42": () => [200, { status: "completed", conclusion }],
      "GET /runs/42/jobs?per_page=100": () => [200, { jobs: [{ id: 9, name: "rust-tests", conclusion: "failure", steps: [{ name: "x", conclusion: "failure" }] }] }],
      "GET /jobs/9/logs": () => [200, "::add-mask::everything"],
    });
    const { closed, output } = runScript(api);
    assert.equal((await closed)[0], 1, conclusion);
    assert.match(output(), new RegExp(`ended as "${conclusion}"`));
    assert.match(output(), /::stop-commands::(\S+)\n[^]*::add-mask::everything\n::\1::/);
    assert.doesNotMatch(output(), /test-token/);
  }
});

test("only starts the checks when nothing depends on them, and marks the commit", async (t) => {
  const HEAD = "b".repeat(40);
  const status = `POST /repos/sarollahi/little-monkey/statuses/${HEAD}`;
  const extra = (api) => ({
    HELPER_WAIT: "false", HELPER_LABEL: "CI for pull request 7", HELPER_STATUS_SHA: HEAD,
    GITHUB_API_URL: api, GITHUB_TOKEN: "own-token", GITHUB_REPOSITORY: "sarollahi/little-monkey",
  });
  // The checks run even if the status cannot be set, so that must not fail the job.
  for (const answer of [201, 403]) {
    const { api, requests } = await github(t, { "POST /workflows/checks.yml/dispatches": started, [status]: () => [answer, {}] });
    const { closed, output } = runScript(api, extra(api));
    assert.equal((await closed)[0], 0, output());
    assert.deepEqual(requests.map(({ key }) => key), ["POST /workflows/checks.yml/dispatches", status]);
    assert.deepEqual(requests[1].body, {
      context: "heavy checks", state: "pending", description: "Starting",
      target_url: `https://github.com/${HELPER_REPOSITORY}/actions/runs/42`,
    });
    // Each token goes only to the repository it is for.
    assert.deepEqual(requests.map(({ token }) => token), ["Bearer test-token", "Bearer own-token"]);
    assert.equal(/::warning::/.test(output()), answer === 403);
  }
});

test("fails when the checks cannot be started", async (t) => {
  const { api } = await github(t, { "POST /workflows/checks.yml/dispatches": () => [401, {}] });
  const { closed, output } = runScript(api, { HELPER_WAIT: "false" });
  assert.equal((await closed)[0], 1);
  assert.match(output(), /may have expired/);
});

test("cancels the helper run when this job is cancelled", { skip: process.platform === "win32" }, async (t) => {
  let polled;
  const waiting = new Promise((resolve) => (polled = resolve));
  const { api, requests } = await github(t, {
    "POST /workflows/checks.yml/dispatches": started,
    "GET /runs/42": () => (polled(), [200, { status: "in_progress" }]),
    "POST /runs/42/cancel": () => [202, {}],
  });
  const { child, closed, output } = runScript(api);
  await Promise.race([waiting, closed.then(() => assert.fail(`ended before it waited: ${output()}`))]);
  child.kill("SIGINT");
  assert.equal((await closed)[0], 1);
  assert.equal(requests.at(-1).key, "POST /runs/42/cancel");
  assert.match(output(), /Cancelled, and the helper run with it/);
});
