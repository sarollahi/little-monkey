/**
 * Run with: pnpm test:install-smoke
 *
 * A made-up Safari stands in for the real one. With nothing broken every check
 * passes, and each thing that can go wrong is noticed by the check that is there for it.
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import { OUTCOME, exitCodeFor } from "./installSmoke.mjs";
import { trySafari } from "./safariTrial.mjs";

async function run(broken = {}) {
  const safari = { open: false, on: false };
  const system = {
    install: () => {},
    extension: () => "com.example.app.safari",
    ruleProblem: () => null,
    openApp: () => {},
    openSettings: () => { safari.open = true; },
    look: () => (safari.open ? { label: "(TEAM)", on: safari.on } : null),
    turnOn: () => { safari.on = true; return null; },
    restartSafari: () => { safari.open = false; },
    ...broken,
  };
  const legs = {};
  await trySafari(system, { report: (name, result) => { legs[name] = result; }, patience: { settleMs: 20, stepMs: 5 } });
  return legs;
}
const failed = (legs) => Object.keys(legs).filter((name) => legs[name].outcome !== OUTCOME.Pass);

test("an extension that Safari takes passes every check", async () => {
  const legs = await run();
  assert.deepEqual(Object.keys(legs), ["extension in the app", "Safari's rule", "Safari's list", "turn on", "after a restart"]);
  assert.deepEqual(failed(legs), []);
});

test("every way it can go wrong is noticed, and nothing is reported after it", async () => {
  let looks = 0;
  for (const [broken, last, words] of [
    [{ install: () => { throw new Error("no image"); } }, "extension in the app", /no image/],
    [{ extension: () => null }, "extension in the app", /no extension/],
    [{ look: () => null }, "Safari's list", /does not show it/],
    [{ look: () => ({ label: "(UNSIGNED)", on: false }) }, "Safari's list", /unsigned/],
    [{ look: () => ({ label: "(TEAM)", on: true }) }, "Safari's list", /before anybody/],
    [{ turnOn: () => ({ password: true, text: "Enter your password" }) }, "turn on", /asks for a password/],
    [{ turnOn: () => ({ password: false, text: "Not now" }) }, "turn on", /stays off: Not now/],
    [{ look: () => (looks++ < 2 ? { label: "(TEAM)", on: looks > 1 } : null) }, "after a restart", /any more/],
  ]) {
    const legs = await run(broken);
    assert.deepEqual(failed(legs), [last]);
    assert.equal(Object.keys(legs).at(-1), last);
    assert.match(legs[last].reason, words);
  }
});

test("a signature that Safari would refuse is a failure, and Safari is asked all the same", async () => {
  const legs = await run({ ruleProblem: () => "code failed to satisfy specified code requirement(s)", look: () => null });
  assert.deepEqual(failed(legs), ["Safari's rule", "Safari's list"]);
});

test("a click that Safari does not take from a program is left to a person, and is no failure", async () => {
  const text = "Safari detected an app or service that interfered with clicking. To protect your privacy and security, this extension was not turned on.";
  const legs = await run({ turnOn: () => ({ password: false, text }) });
  assert.deepEqual(failed(legs), ["turn on"]);
  assert.equal(legs["turn on"].outcome, OUTCOME.Skip);
  assert.match(legs["turn on"].reason, /by hand/);
  assert.equal(Object.keys(legs).at(-1), "turn on");
  assert.equal(exitCodeFor(Object.values(legs)), 0);
});

test("a question that is no password question is no failure", async () => {
  const safari = { on: false };
  const legs = await run({ look: () => ({ label: "(TEAM)", on: safari.on }), turnOn: () => { safari.on = true; return { password: false, text: "It can read passwords" }; } });
  assert.deepEqual(failed(legs), []);
});
