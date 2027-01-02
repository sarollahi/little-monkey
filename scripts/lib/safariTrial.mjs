/**
 * What `scripts/try-safari-extension.mjs` looks at, and what counts as a pass. It is
 * apart from Safari, so that it can be tested without one.
 */
import { setTimeout as sleep } from "node:timers/promises";

import { OUTCOME } from "./installSmoke.mjs";

/**
 * Safari's own rule for an extension from outside the App Store, as it is written in
 * SafariServices: the leaf and the authority of a Developer ID, and notarized.
 */
export const SAFARI_RULE =
  "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] and certificate leaf[field.1.2.840.113635.100.6.1.13] and notarized";

const pass = (reason) => ({ outcome: OUTCOME.Pass, reason });
const fail = (reason) => ({ outcome: OUTCOME.Fail, reason });
const skip = (reason) => ({ outcome: OUTCOME.Skip, reason });

/** What the settings show, once `holds` is true of it, or what they showed last. */
async function seen(system, { settleMs, stepMs }, holds) {
  const end = Date.now() + settleMs;
  for (;;) {
    const row = await system.look();
    if ((row && holds(row)) || Date.now() >= end) return row;
    await sleep(stepMs);
  }
}

/** Installs the app and turns its extension on, as a user does. */
export async function trySafari(system, { report, patience = {} }) {
  const times = { settleMs: 30_000, stepMs: 1_000, ...patience };
  const leg = async (name, check) => {
    let result;
    try {
      result = await check();
    } catch (error) {
      result = fail(String(error?.message ?? error).trim());
    }
    report(name, result);
    return result.outcome === OUTCOME.Pass;
  };

  const there = await leg("extension in the app", async () => {
    await system.install();
    const id = await system.extension();
    return id ? pass(id) : fail("the app has no extension for Safari");
  });
  if (!there) return;
  // Goes on after a failure: what Safari does then is worth knowing too.
  await leg("Safari's rule", async () => {
    const problem = await system.ruleProblem();
    return problem ? fail(problem) : pass("it is signed with a Developer ID and notarized");
  });
  const listed = await leg("Safari's list", async () => {
    await system.openApp();
    await system.openSettings();
    const row = await seen(system, times, () => true);
    if (!row) return fail("Safari does not show it in its settings");
    if (/unsigned/i.test(row.label)) return fail(`Safari shows it as unsigned: ${row.label}`);
    return row.on ? fail("it is on before anybody turned it on") : pass("Safari shows it, and it is off");
  });
  if (!listed) return;
  const on = await leg("turn on", async () => {
    const question = await system.turnOn();
    if (question?.password) return fail(`Safari asks for a password: ${question.text}`);
    // Safari protects this box from programs that click for the user, and notices it
    // on some Macs and not on others. That says nothing about the extension.
    if (/interfered with clicking/i.test(question?.text)) return skip("Safari took no click from a program, so turn it on by hand, and look whether it is still on after a restart");
    const row = await seen(system, times, ({ on }) => on);
    return row?.on ? pass("it is on, and Safari asked for no password") : fail(`it stays off${question ? `: ${question.text}` : ""}`);
  });
  if (!on) return;
  await leg("after a restart", async () => {
    await system.restartSafari();
    await system.openSettings();
    const row = await seen(system, times, ({ on }) => on);
    if (!row) return fail("Safari does not show it any more");
    return row.on ? pass("it is still on") : fail("it is off again");
  });
}
