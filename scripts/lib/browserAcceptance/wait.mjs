import { setTimeout as sleep } from "node:timers/promises";

export { sleep };

/** What `look` finds, once it finds something. `what` is for the message. The time
 * is for a computer that has a lot else to do; nothing here tests how fast it goes. */
export async function until(what, look, { within = 30_000, every = 100 } = {}) {
  const end = Date.now() + within;
  let last;
  for (;;) {
    try {
      const found = await look();
      if (found) return found;
      last = undefined;
    } catch (error) {
      last = error;
    }
    if (Date.now() >= end) throw new Error(`${what} did not happen within ${Math.round(within / 1000)} s${last ? `: ${last.message}` : ""}`);
    await sleep(every);
  }
}

/** For what must not happen: looks for a while, and throws once it does. */
export async function never(what, look, { during = 1_500, every = 100 } = {}) {
  const end = Date.now() + during;
  while (Date.now() < end) {
    if (await look()) throw new Error(`${what} happened`);
    await sleep(every);
  }
}
