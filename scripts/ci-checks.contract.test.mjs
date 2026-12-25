import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { CHECKS, matches, reachesRust, select } from "./ci-checks.mjs";

const names = (checks) => checks.map(({ check, runner }) => `${check} ${runner}`);
const choose = (set, changed, options = {}) => names(select(set, changed, { isNamedInRust: () => false, ...options }));
const ALWAYS = [
  "rust-tests ubuntu-22.04",
  "computer-use-e2e ubuntu-22.04",
  "computer-use-full-product windows-latest",
  "computer-use-mixed-browser ubuntu-22.04",
  "computer-use-remote-windows windows-latest",
  "cargo-lock ubuntu-22.04",
  "cargo-lock windows-latest",
  "cargo-lock macos-latest",
];

test("a frontend-only pull request skips every check that only sees Rust", () => {
  assert.deepEqual(choose("pull-request", ["src/App.tsx", "docs/cli.md"]), ALWAYS);
});

test("a Rust change runs every platform and the checks of its own area", () => {
  const chosen = choose("pull-request", ["src-tauri/src/channels/mod.rs"]);
  for (const check of ["rust-tests windows-latest", "rust-tests macos-latest", "execution-target-ssh ubuntu-22.04",
    "extension-host-runtime windows-11-arm", "channel-secure-store macos-latest"]) assert.ok(chosen.includes(check), check);
  for (const check of ["local-whisper windows-latest", "sd-runtime macos-latest", "mlx-hardware macos-15"]) assert.ok(!chosen.includes(check), check);
});

test("a change to one messaging service runs that service, one to the shared daemon runs all", () => {
  const messaging = (changed) => choose("pull-request", [changed]).filter((name) => /^(service|messaging)-/.test(name));
  assert.deepEqual(messaging("src-tauri/examples/matrix_encrypted_installed_service_e2e.rs"),
    ["service-matrix ubuntu-22.04", "messaging-harnesses ubuntu-22.04"]);
  assert.equal(messaging("src-tauri/src/bin/monkey-cli/daemon/adapters/slack.rs").length, 6);
  assert.deepEqual(messaging("src-tauri/src/agent.rs"), []);
});

// In the helper repository every run is a workflow_dispatch of another
// repository, so an action that asks would get an answer about the wrong run.
test("no check depends on the event or the commit GitHub reports", () => {
  for (const { check } of Object.values(CHECKS).flat()) {
    const action = readFileSync(new URL(`../.github/actions/${check}/action.yml`, import.meta.url), "utf8");
    assert.doesNotMatch(action, /github\.(event|ref|sha|head|base|repository)|GITHUB_(EVENT|REF|SHA|HEAD|BASE|REPOSITORY)|\{\{ *secrets\./, check);
  }
});

test("a frontend file that Rust names counts as a Rust change", () => {
  const chosen = choose("pull-request", ["src/lib/ingressClient.ts"], { isNamedInRust: (file) => file.endsWith("ingressClient.ts") });
  assert.ok(chosen.includes("rust-tests macos-latest"));
  assert.match(reachesRust(["src/a.ts"], () => true), /names src\/a\.ts/);
});

test("everything runs when the changes are unknown or touch the machinery itself", () => {
  const all = names([...CHECKS.ci, ...CHECKS.other]);
  for (const changed of [null, [], ["src/App.tsx", "scripts/ci-checks.mjs"], [".github/actions/run-check/action.yml"]]) {
    assert.deepEqual(choose("pull-request", changed), all);
  }
});

test("a pull request runs what the two workflows for pushes run together", () => {
  assert.deepEqual(choose("pull-request", null), [...choose("ci", null), ...choose("other", null)]);
  // After a merge, only paths can leave a check out.
  const pushed = choose("other", ["docs/cli.md"], { everyRustChange: true });
  assert.ok(pushed.includes("execution-target-docker ubuntu-22.04"));
  assert.ok(!pushed.includes("wake-word-bundle macos-latest"));
  assert.throws(() => choose("nightly", null), /Unknown set/);
});

test("no check is listed twice, and none outlives the job that waits for it", () => {
  const all = [...CHECKS.ci, ...CHECKS.other];
  assert.equal(new Set(names(all)).size, all.length);
  assert.ok(all.length <= 100, "the helper repository accepts at most 100 checks");
  const workflow = readFileSync(new URL("../.github/workflows/helper-checks.yml", import.meta.url), "utf8");
  const limit = Number(/timeout-minutes: (\d+)/.exec(workflow)[1]);
  for (const { check, minutes } of Object.values(CHECKS).flat()) assert.ok(minutes + 60 <= limit, check);
});

test("paths match like they do in a workflow", () => {
  assert.ok(matches("src/components/Talk/**", "src/components/Talk/a/b.tsx"));
  assert.ok(matches("src/lib/talkAudio*", "src/lib/talkAudio.test.ts"));
  assert.ok(!matches("src/lib/talkAudio*", "src/lib/talkAudio/x.ts"));
  assert.ok(!matches("src-tauri/build.rs", "src-tauri/buildXrs"));
  assert.ok(!matches("src-tauri/build.rs", "vendor/src-tauri/build.rs"));
});

test("reads the changes of a real pull request merge and of a real push", (t) => {
  const root = mkdtempSync(join(tmpdir(), "ci-checks-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const origin = join(root, "origin");
  const clone = join(root, "clone");
  const git = (cwd, ...args) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.test", "-c", "commit.gpgsign=false", ...args], { cwd, encoding: "utf8", stdio: "pipe" }).trim();
  const commit = (file, text) => {
    mkdirSync(dirname(join(origin, file)), { recursive: true });
    writeFileSync(join(origin, file), text);
    git(origin, "add", ".");
    git(origin, "commit", "-qm", file);
    return git(origin, "rev-parse", "HEAD");
  };
  mkdirSync(origin);
  git(origin, "init", "-q", "-b", "develop");
  git(origin, "config", "uploadpack.allowAnySHA1InWant", "true");
  commit("src-tauri/tests/cli.rs", 'include_str!("../../src/lib/named.ts")');
  const before = commit("src/App.tsx", "1");
  const run = (environment) => {
    const output = join(root, "output");
    writeFileSync(output, "");
    execFileSync(process.execPath, [fileURLToPath(new URL("./ci-checks.mjs", import.meta.url))], {
      cwd: clone, env: { PATH: process.env.PATH, GITHUB_OUTPUT: output, ...environment }, stdio: "pipe" });
    return names(JSON.parse(readFileSync(output, "utf8").replace("checks=", "")));
  };
  const checkOut = (depth) => {
    rmSync(clone, { recursive: true, force: true });
    git(root, "clone", "-q", `--depth=${depth}`, `file://${origin}`, clone);
  };
  const pull = { CHECK_SET: "pull-request", GITHUB_EVENT_NAME: "pull_request" };

  for (const [file, isRust] of [["src/Other.tsx", false], ["src/lib/named.ts", true], ["src-tauri/src/lib.rs", true]]) {
    git(origin, "checkout", "-qB", "change", before);
    commit(file, "2");
    git(origin, "checkout", "-qB", "merge", before);
    git(origin, "merge", "-q", "--no-ff", "-m", "merge", "change");
    checkOut(2);
    assert.equal(run(pull).includes("rust-tests macos-latest"), isRust, file);
  }

  git(origin, "checkout", "-q", "develop");
  commit("src-tauri/src/managed_runtime.rs", "3");
  commit("docs/cli.md", "4");
  checkOut(2);
  const pushed = { GITHUB_EVENT_NAME: "push", BEFORE_SHA: before };
  assert.ok(run({ ...pushed, CHECK_SET: "other" }).includes("sd-runtime macos-latest"));
  assert.ok(!run({ ...pushed, CHECK_SET: "other" }).includes("mlx-hardware macos-15"));
  assert.deepEqual(run({ ...pushed, CHECK_SET: "ci" }), names(CHECKS.ci));
  assert.deepEqual(run({ ...pushed, CHECK_SET: "other", BEFORE_SHA: "0".repeat(40) }), names(CHECKS.other));
});
