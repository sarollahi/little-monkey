import assert from "node:assert/strict";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { test } from "node:test";

import { connect, HELPER_REPOSITORY, readLabel, report, reportOnce, summarize } from "./report-heavy-checks.mjs";

const REPOSITORY = "sarollahi/little-monkey";
const sha = (digit) => String(digit).repeat(40);
const address = (id) => `https://github.com/${HELPER_REPOSITORY}/actions/runs/${id}`;
const job = (name, conclusion = null) => ({ name, conclusion, status: conclusion ? "completed" : "in_progress" });

/** A small GitHub: helper runs, commits with parents, and the statuses that were set. */
async function github(t, { runs, parents = {}, fail = () => false }) {
  const statuses = new Map();
  const requests = [];
  const server = createServer(async (request, response) => {
    let body = "";
    for await (const chunk of request) body += chunk;
    requests.push(`${request.method} ${request.url}`);
    const answer = (value, code = 200) => response.writeHead(code).end(JSON.stringify(value));
    if (fail(requests.length)) return answer({}, 502);
    const { pathname, searchParams } = new URL(request.url, "http://x");
    if (pathname === `/repos/${HELPER_REPOSITORY}/actions/workflows/checks.yml/runs`) {
      const page = Number(searchParams.get("page"));
      return answer({ workflow_runs: runs.slice((page - 1) * 100, page * 100) });
    }
    if (pathname === "/graphql") {
      const node = (oid, name) => {
        const set = statuses.get(`${oid} ${name}`)?.at(-1);
        return { oid, status: set ? { context: { state: set.state.toUpperCase(), description: set.description, targetUrl: set.target_url } } : null };
      };
      const repository = {};
      for (const [, id, oid, name] of JSON.parse(body).query.matchAll(/r(\d+): object\(oid: "(\w+)"\) \{ \.\.\. on Commit \{ oid status \{ context\(name: "([^"]+)"/g)) {
        repository[`r${id}`] = oid in parents && !parents[oid] ? null
          : { ...node(oid, name), parents: { nodes: (parents[oid] ?? []).map((parent) => node(parent, name)) } };
      }
      return answer({ data: { repository } });
    }
    const jobs = /\/actions\/runs\/(\d+)\/jobs$/.exec(pathname);
    if (jobs) return answer({ jobs: runs.find(({ id }) => id === Number(jobs[1])).jobs });
    const status = new RegExp(`^/repos/${REPOSITORY}/statuses/(\\w+)$`).exec(pathname);
    if (status && request.method === "POST") {
      const set = JSON.parse(body);
      const key = `${status[1]} ${set.context}`;
      statuses.set(key, [...(statuses.get(key) ?? []), set]);
      return answer(set, 201);
    }
    return answer({}, 404);
  }).listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => server.close());
  const call = connect({ api: `http://127.0.0.1:${server.address().port}`, token: "test" });
  const shown = (commit, name = "heavy checks") => statuses.get(`${commit} ${name}`)?.at(-1);
  return { call, shown, statuses, requests };
}

const run = (id, title, extra = {}) => ({
  id, display_title: title, status: "in_progress", conclusion: null, run_attempt: 1,
  created_at: new Date().toISOString(), html_url: address(id), jobs: [], ...extra,
});
const quiet = { log: () => {} };

test("marks the commit people see in the pull request, not the merge commit", async (t) => {
  const { call, shown, statuses } = await github(t, {
    runs: [run(1, `CI for pull request 7 at ${sha(1)}`, { jobs: [job("accept the request", "success"), job("a", "success"), job("b"), job("x", "skipped")] })],
    parents: { [sha(1)]: [sha(2), sha(3)] },
  });
  assert.equal(await reportOnce(call, REPOSITORY, quiet), true);
  assert.deepEqual(shown(sha(3)), { context: "heavy checks", state: "pending", description: "1 of 2 passed", target_url: address(1) });
  assert.equal(statuses.size, 1);
});

test("marks the commit itself after a merge, once for each workflow", async (t) => {
  const { call, shown } = await github(t, {
    runs: [
      run(1, `CI at ${sha(1)}`, { status: "completed", conclusion: "success", jobs: [job("a", "success")] }),
      run(2, `Heavy checks at ${sha(1)}`, { status: "completed", conclusion: "failure", jobs: [job("a", "success"), job("b", "timed_out")] }),
    ],
  });
  assert.equal(await reportOnce(call, REPOSITORY, quiet), false);
  assert.equal(shown(sha(1)).description, "All 1 passed");
  assert.deepEqual([shown(sha(1), "heavy checks after a merge").state, shown(sha(1), "heavy checks after a merge").description], ["failure", "Failed: b (1 of 2 passed)"]);
});

test("shows a failure while other checks still run, and the final result later", async (t) => {
  const current = run(1, `CI at ${sha(1)}`, { jobs: [job("a", "failure"), job("b")] });
  const { call, shown } = await github(t, { runs: [current] });
  await reportOnce(call, REPOSITORY, quiet);
  assert.deepEqual([shown(sha(1)).state, shown(sha(1)).description], ["failure", "Still running, 0 of 2 passed. Failed: a"]);
  Object.assign(current, { status: "completed", conclusion: "failure", jobs: [job("a", "failure"), job("b", "success")] });
  assert.equal(await reportOnce(call, REPOSITORY, quiet), false);
  assert.equal(shown(sha(1)).description, "Failed: a (1 of 2 passed)");
});

test("the newest run of a commit counts, and finished ones cost no more requests", async (t) => {
  const { call, shown, requests, statuses } = await github(t, {
    runs: [
      run(2, `CI at ${sha(1)}`, { status: "completed", conclusion: "success", jobs: [job("a", "success")] }),
      run(1, `CI at ${sha(1)}`, { status: "completed", conclusion: "cancelled", jobs: [job("a", "cancelled")] }),
    ],
  });
  await reportOnce(call, REPOSITORY, quiet);
  assert.deepEqual([shown(sha(1)).state, shown(sha(1)).target_url], ["success", address(2)]);
  const before = requests.length;
  await reportOnce(call, REPOSITORY, quiet);
  assert.equal(requests.length - before, 2);
  assert.equal(statuses.get(`${sha(1)} heavy checks`).length, 1);
});

test("a second attempt replaces the result of the first", async (t) => {
  const current = run(1, `CI at ${sha(1)}`, { status: "completed", conclusion: "failure", jobs: [job("a", "failure")] });
  const { call, shown } = await github(t, { runs: [current] });
  await reportOnce(call, REPOSITORY, quiet);
  assert.equal(shown(sha(1)).state, "failure");
  Object.assign(current, { status: "in_progress", conclusion: null, run_attempt: 2, jobs: [job("a")] });
  await reportOnce(call, REPOSITORY, quiet);
  assert.equal(shown(sha(1)).state, "pending");
  Object.assign(current, { status: "completed", conclusion: "success", jobs: [job("a", "success")] });
  await reportOnce(call, REPOSITORY, quiet);
  assert.deepEqual([shown(sha(1)).state, shown(sha(1)).target_url], ["success", `${address(1)}/attempts/2`]);
});

test("ignores runs that someone waits for, old ones and commits that are gone", async (t) => {
  const { call, statuses } = await github(t, {
    runs: [
      run(1, `SD runtime auto-update qualification at ${sha(1)}`),
      run(2, `CI at ${sha(2)}`, { created_at: "2026-01-01T00:00:00Z" }),
      run(3, `CI for pull request 7 at ${sha(3)}`),
      run(4, "CI at nowhere"),
    ],
    parents: { [sha(3)]: null },
  });
  assert.equal(await reportOnce(call, REPOSITORY, quiet), false);
  assert.equal(statuses.size, 0);
});

test("reads more than one page of runs", async (t) => {
  const others = Array.from({ length: 100 }, (_, index) => run(index + 10, `Trial at ${sha(1)}`));
  const { call, shown } = await github(t, { runs: [...others, run(1, `CI at ${sha(2)}`)] });
  await reportOnce(call, REPOSITORY, quiet);
  assert.equal(shown(sha(2)).state, "pending");
});

test("keeps reporting through brief trouble, and stops when nothing runs", async (t) => {
  const current = run(1, `CI at ${sha(1)}`, { jobs: [job("a")] });
  const { call, shown } = await github(t, {
    runs: [current],
    fail: (count) => {
      if (count === 12) Object.assign(current, { status: "completed", conclusion: "success", jobs: [job("a", "success")] });
      return count > 5 && count < 9;
    },
  });
  await report(call, REPOSITORY, { pollMs: 1, detailsMs: 0, ...quiet });
  assert.equal(shown(sha(1)).state, "success");

  const broken = await github(t, { runs: [], fail: () => true });
  await assert.rejects(report(broken.call, REPOSITORY, { pollMs: 1, ...quiet }), /answered 502/);
});

test("a long list of failures fits into a status", async (t) => {
  const jobs = Array.from({ length: 30 }, (_, index) => job(`some-long-check-name-${index} (windows-latest)`, "failure"));
  const { call, shown } = await github(t, { runs: [run(1, `CI at ${sha(1)}`, { status: "completed", conclusion: "failure", jobs })] });
  await reportOnce(call, REPOSITORY, quiet);
  assert.equal(shown(sha(1)).description.length, 140);
});

test("says so when a run ended without a result", () => {
  assert.deepEqual(summarize({ status: "completed", conclusion: "cancelled" }, [job("a", "success"), job("b", "cancelled")]),
    { state: "error", description: 'Ended as "cancelled", 1 of 2 passed' });
  assert.deepEqual(summarize({ status: "queued" }, []), { state: "pending", description: "Starting" });
});

test("the workflows agree with the script", () => {
  const read = (name) => readFileSync(new URL(`../.github/workflows/${name}.yml`, import.meta.url), "utf8");
  const started = /workflows: \[(.+)\]/.exec(read("report-heavy-checks"))[1].split(", ");
  assert.deepEqual(started, ["CI", "Heavy checks"]);
  for (const [file, name] of [["ci", "CI"], ["heavy-checks", "Heavy checks"]]) {
    assert.match(read(file), new RegExp(`^name: ${name}$`, "m"));
    assert.ok(readLabel(name).status);
  }
  // A release starts when CI has passed on main, so there CI has to wait.
  assert.match(read("release"), /workflows: \[CI\]\n\s+types: \[completed\]\n\s+branches: \[main\]/);
  assert.match(read("ci"), /wait: \$\{\{ github\.ref == 'refs\/heads\/main' \}\}/);
  // The qualification says that an update is ready to merge, so it has to wait.
  assert.doesNotMatch(read("sd-runtime-qualification"), /wait:/);
  assert.match(read("helper-checks"), /type: boolean\n\s+default: true/);
});
