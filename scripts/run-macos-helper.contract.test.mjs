import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { readdirSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { CHECKS, HELPER_REPOSITORY, readSettings, runOnHelper } from "./run-macos-helper.mjs";

const SHA = "a".repeat(40);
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
  MACOS_HELPER_CHECK: "rust-tests",
  MACOS_HELPER_SHA: SHA,
  MACOS_HELPER_GROUP: "pr-7",
  ...extra,
});

const started = () => [200, { workflow_run_id: 42 }];

test("starts the requested check and waits until it passes", async (t) => {
  const { api, requests } = await github(t, {
    "POST /workflows/macos.yml/dispatches": started,
    "GET /runs/42": (n) => [200, n < 3 ? { status: "queued" } : { status: "completed", conclusion: "success" }],
  });
  const result = await runOnHelper(readSettings(environment(api)), quick);
  assert.equal(result.conclusion, "success");
  assert.equal(result.url, `https://github.com/${HELPER_REPOSITORY}/actions/runs/42`);
  assert.deepEqual(requests[0].body, {
    ref: "main",
    inputs: {
      check: "rust-tests",
      sha: SHA,
      group: "pr-7",
      save_cache: "false",
      runner: "macos-latest",
      timeout_minutes: "180",
    },
  });
  assert.equal(requests[0].token, "Bearer test-token");
  assert.equal(requests.filter(({ key }) => key === "GET /runs/42").length, 3);
});

test("asks for the runner and the time limit a check needs", async (t) => {
  const { api, requests } = await github(t, {
    "POST /workflows/macos.yml/dispatches": started,
    "GET /runs/42": () => [200, { status: "completed", conclusion: "success" }],
  });
  const needs = { MACOS_HELPER_CHECK: "mlx-hardware", MACOS_HELPER_RUNNER: "macos-15", MACOS_HELPER_MINUTES: "50" };
  await runOnHelper(readSettings(environment(api, needs)), quick);
  const { check, runner, timeout_minutes } = requests[0].body.inputs;
  assert.deepEqual({ check, runner, timeout_minutes }, { check: "mlx-hardware", runner: "macos-15", timeout_minutes: "50" });
});

// A name missing from one of these places would fail its check, or worse, run
// nothing and pass.
test("the script, the action and the workflows agree on the checks", () => {
  const github = new URL("../.github/", import.meta.url);
  const action = readFileSync(new URL("actions/macos-check/action.yml", github), "utf8");
  const viaAction = CHECKS.filter((check) => !["rust-tests", "computer-use-e2e"].includes(check));
  const accepted = JSON.parse(/fromJSON\('(\[[^\]]+\])'\)/.exec(action)[1]);
  assert.deepEqual(accepted, viaAction);
  const run = [...action.matchAll(/if: inputs\.check == '([\w-]+)'/g)].map((match) => match[1]);
  assert.deepEqual([...new Set(run)], viaAction);

  const workflows = new URL("workflows/", github);
  const called = readdirSync(workflows).flatMap((file) =>
    [...readFileSync(new URL(file, workflows), "utf8")
      .matchAll(/uses: \.\/\.github\/workflows\/macos-check\.yml\n +with:\n +check: ([\w-]+)/g)].map((match) => match[1]));
  assert.deepEqual([...new Set(called)].sort(), viaAction);
});

test("reports the failed step and its log", async (t) => {
  const { api } = await github(t, {
    "POST /workflows/macos.yml/dispatches": started,
    "GET /runs/42": () => [200, { status: "completed", conclusion: "failure" }],
    "GET /runs/42/jobs": () => [200, {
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
    "POST /workflows/macos.yml/dispatches": started,
    "GET /runs/42": () => [200, { status: "completed", conclusion: "failure" }],
    "GET /runs/42/jobs": () => [200, {
      jobs: [{ id: 9, name: "rust-tests", conclusion: "failure", steps: [{ name: "Rust tests", conclusion: "failure" }] }],
    }],
    "GET /jobs/9/logs": () => [500, {}],
  });
  const { failure } = await runOnHelper(readSettings(environment(api)), quick);
  assert.match(failure, /rust-tests: failure in "Rust tests"\nGitHub answered 500/);
});

test("rides out short API trouble", async (t) => {
  const { api } = await github(t, {
    "POST /workflows/macos.yml/dispatches": (n) => (n < 2 ? [502, {}] : started()),
    "GET /runs/42": (n) => (n < 4 ? [503, {}] : [200, { status: "completed", conclusion: "success" }]),
  });
  assert.equal((await runOnHelper(readSettings(environment(api)), quick)).conclusion, "success");
});

test("waits for a run that GitHub does not show yet, but not forever", async (t) => {
  const { api } = await github(t, {
    "POST /workflows/macos.yml/dispatches": started,
    "GET /runs/42": (n) => (n < 4 ? [404, {}] : [200, { status: "completed", conclusion: "success" }]),
  });
  assert.equal((await runOnHelper(readSettings(environment(api)), quick)).conclusion, "success");

  const never = await github(t, { "POST /workflows/macos.yml/dispatches": started });
  await assert.rejects(runOnHelper(readSettings(environment(never.api)), quick), /answered 404 to GET \/runs\/42/);
});

test("stops at once when the token is refused while waiting", async (t) => {
  const { api, requests } = await github(t, {
    "POST /workflows/macos.yml/dispatches": started,
    "GET /runs/42": () => [401, {}],
  });
  await assert.rejects(runOnHelper(readSettings(environment(api)), quick), /answered 401 to GET/);
  assert.equal(requests.filter(({ key }) => key === "GET /runs/42").length, 1);
});

test("says what to do when GitHub refuses the token, without retrying", async (t) => {
  const { api, requests } = await github(t, { "POST /workflows/macos.yml/dispatches": () => [401, {}] });
  await assert.rejects(runOnHelper(readSettings(environment(api)), quick), /may have expired/);
  assert.equal(requests.length, 1);
});

test("refuses settings it cannot use before sending anything", () => {
  const settings = (extra) => () => readSettings(environment("http://127.0.0.1:1", extra));
  assert.throws(settings({ MACOS_HELPER_TOKEN: "" }), /is not set/);
  assert.throws(settings({ MACOS_HELPER_CHECK: "release" }), /Unknown check/);
  assert.throws(settings({ MACOS_HELPER_SHA: "develop" }), /Not a full commit id/);
  assert.throws(settings({ MACOS_HELPER_GROUP: "a b" }), /Unusable group/);
  assert.throws(settings({ MACOS_HELPER_RUNNER: "ubuntu-24.04" }), /Not a macOS runner/);
  assert.throws(settings({ MACOS_HELPER_MINUTES: "0" }), /Unusable time limit/);
});

const script = fileURLToPath(new URL("./run-macos-helper.mjs", import.meta.url));
function runScript(api) {
  const child = spawn(process.execPath, [script], { env: { PATH: process.env.PATH, ...environment(api) } });
  let output = "";
  child.stdout.on("data", (chunk) => (output += chunk));
  return { child, closed: once(child, "close"), output: () => output };
}

test("fails unless the check passed, and never runs commands from its log", async (t) => {
  for (const conclusion of ["failure", "cancelled", "timed_out", "skipped"]) {
    const { api } = await github(t, {
      "POST /workflows/macos.yml/dispatches": started,
      "GET /runs/42": () => [200, { status: "completed", conclusion }],
      "GET /runs/42/jobs": () => [200, { jobs: [{ id: 9, name: "rust-tests", conclusion: "failure", steps: [{ name: "x", conclusion: "failure" }] }] }],
      "GET /jobs/9/logs": () => [200, "::add-mask::everything"],
    });
    const { closed, output } = runScript(api);
    assert.equal((await closed)[0], 1, conclusion);
    assert.match(output(), new RegExp(`ended as "${conclusion}"`));
    assert.match(output(), /::stop-commands::(\S+)\n[^]*::add-mask::everything\n::\1::/);
    assert.doesNotMatch(output(), /test-token/);
  }
});

test("cancels the helper run when this job is cancelled", { skip: process.platform === "win32" }, async (t) => {
  let polled;
  const waiting = new Promise((resolve) => (polled = resolve));
  const { api, requests } = await github(t, {
    "POST /workflows/macos.yml/dispatches": started,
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
