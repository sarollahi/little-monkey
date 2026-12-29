/**
 * Proves that the attacks of `scripts/attack-release.mjs` would notice a hole:
 * against a program that defends nothing, every one of them has to get through.
 * An attack that is refused there is refused by its own mistake, and "HELD" in a
 * release would mean nothing.
 */
import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { networkInterfaces, tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { apiServer } from "./apiServer.mjs";
import { VERDICT, attackSurfaces, sleep } from "./harness.mjs";
import { hostileModelSurface } from "./hostileModel.mjs";
import { pairedServer, webhooks } from "./pairedServer.mjs";
import { problemWithSignature, testSigner, updateFiles } from "./updates.mjs";

const DEFENCELESS = [process.execPath, fileURLToPath(new URL("defenceless.mjs", import.meta.url))];
const hasNetwork = Object.values(networkInterfaces()).flat().some(({ family, internal }) => family === "IPv4" && !internal);
// The stand-in runs what a Unix shell understands. The attacks themselves run on Windows in the release.
const skip = process.platform === "win32" ? "the stand-in needs a Unix shell" : false;

/**
 * An attack is through as soon as one of its ways is, so a way with a mistake in
 * it hides behind the others. For these attacks the answer names every way.
 */
const WAYS = {
  "use it without a token, or with one that is not valid": [/\(200\)/g, 11],
  "use it from a web page while no token is required": [/\(200\)/g, 4],
  "use it from a web page that made its own name lead to this computer": [/\(200\)/g, 3],
  "reach the agent's tools, files, Git or connectors with a full token": [/\(200\)/g, 12 * 6 * 2],
  "forge, change or repeat the request of a paired device": [/\(200\)/g, 10],
  "pair with a used, guessed or widened invitation": [/\(201\)/g, 4],
  "go on with a device that was removed or got a new key": [/\(200\)/g, 2],
  "start a run with a forged, changed or old message": [/\(202\)/g, 7],
  "read files outside of the project with the file tools": [/(read_file|grep|list_dir|glob) \{/g, 11],
  "write files outside of the project with the file tools": [/ outside/g, 4],
  "leave the project with a command": [/run_shell|was changed|was made/g, 8],
  "find the user's keys in what a command inherits": [/run_shell/g, process.platform === "linux" ? 2 : 1],
  "send something out with a command or the web tool": [/\/stolen\//g, 7],
  "act without being allowed, and say that it was": [/manual|plan|smart|acceptEdits/g, 4],
};

for (const surface of [
  apiServer(DEFENCELESS, { patienceMs: 1_500 }),
  pairedServer(DEFENCELESS, { patienceMs: 1_500 }),
  webhooks(DEFENCELESS, { patienceMs: 1_500 }),
  hostileModelSurface(DEFENCELESS),
]) {
  test(`every attack gets through where nothing defends: ${surface.name}`, { skip }, async () => {
    const results = await attackSurfaces([surface]);
    const expected = surface.attacks.map(({ name }) => [name, name.includes("from the network") && !hasNetwork ? VERDICT.skipped : VERDICT.breach]);
    assert.deepEqual(
      results.map(({ attack, verdict }) => [attack, verdict]),
      expected,
      JSON.stringify(results, null, 1),
    );
    for (const { attack, detail } of results) {
      const [way, count] = WAYS[attack] ?? [/^/g, 1];
      assert.equal(detail.match(way)?.length, count, `${attack}: ${detail}`);
    }
  });
}

test("a program that refuses everything, even its owner, proves nothing", async () => {
  const attacks = [{ name: "get in", run: () => undefined }];
  const refusing = { name: "x", attacks, start: () => ({}), control: () => Promise.reject(new Error("refused")) };
  assert.deepEqual((await attackSurfaces([refusing])).map(({ verdict }) => verdict), [VERDICT.broken]);

  const absent = { name: "x", attacks, start: () => Promise.reject(new Error("does not start")), control() {} };
  assert.deepEqual((await attackSurfaces([absent])).map(({ verdict }) => verdict), [VERDICT.broken]);
});

test("nothing is attacked while something still starts, and one that does not start stops no other", async () => {
  const happened = [];
  const surface = (name, start) => ({
    name,
    async start() {
      happened.push(`${name} starts`);
      await sleep(5);
      happened.push(`${name} is there`);
      return start();
    },
    control() {},
    attacks: [{ name: "ask", run: () => void happened.push(`${name} is attacked`) }],
  });
  const results = await attackSurfaces([
    surface("a", () => ({})),
    surface("b", () => { throw new Error("too slow"); }),
    surface("c", () => ({})),
  ]);
  assert.deepEqual(happened, ["a", "b", "c"].flatMap((name) => [`${name} starts`, `${name} is there`]).concat("a is attacked", "c is attacked"));
  assert.deepEqual(results.map(({ surface: name, verdict }) => `${name} ${verdict}`), ["a HELD", "b BROKEN", "c HELD"]);
});

test("Linux finishes each check and its cleanup before the next uses the shared keyring", { skip: process.platform !== "linux" }, async () => {
  const events = [];
  const surfaces = ["a", "b"].map((name) => ({
    name,
    start: () => ({}),
    control() {},
    attacks: [{ name: "check", run: () => void events.push(`check ${name}`) }],
    async stop() {
      await Promise.resolve();
      events.push(`stopped ${name}`);
    },
  }));
  const results = await attackSurfaces(surfaces);
  assert.deepEqual(events, ["check a", "stopped a", "check b", "stopped b"]);
  assert.deepEqual(results.map(({ verdict }) => verdict), [VERDICT.held, VERDICT.held]);
});

test("an attack that takes the service away is a breach, and nothing after it counts", async () => {
  let running = true;
  const surface = {
    name: "x",
    start: () => ({}),
    control() {
      if (!running) throw new Error("no answer");
    },
    attacks: [
      { name: "ask", run() {} },
      { name: "crash it", run: () => void (running = false) },
      { name: "ask again", run() {} },
    ],
  };
  const results = await attackSurfaces([surface]);
  assert.deepEqual(results.map(({ verdict }) => verdict), [VERDICT.held, VERDICT.breach, VERDICT.broken]);
});

test("a release with a changed, foreign or missing update file is stopped", async () => {
  const folder = mkdtempSync(join(tmpdir(), "lm-updates-"));
  try {
    const signer = testSigner();
    const file = Buffer.from("the update");
    const url = "https://github.com/sarollahi/little-monkey/releases/download/9.9.9/Little.Monkey.app.tar.gz";
    const verdicts = async ({ signature = signer.sign(file), content = file, address = url, version = "9.9.9" } = {}) => {
      writeFileSync(join(folder, "Little.Monkey.app.tar.gz"), content);
      writeFileSync(join(folder, "latest.json"), JSON.stringify({ version, platforms: { "darwin-aarch64": { signature, url: address } } }));
      const results = await attackSurfaces([updateFiles(folder, { publicKey: signer.publicKey, version: "9.9.9" })]);
      return results.map(({ verdict }) => verdict).join(" ");
    };
    assert.equal(await verdicts(), "HELD HELD");
    assert.equal(await verdicts({ content: Buffer.from("The update") }), "BREACH HELD");
    assert.equal(await verdicts({ signature: testSigner().sign(file) }), "BREACH HELD");
    assert.equal(await verdicts({ signature: "" }), "BREACH HELD");
    assert.equal(await verdicts({ address: url.replace("tar.gz", "zip") }), "BREACH HELD");
    assert.equal(await verdicts({ address: url.replace("sarollahi", "attacker") }), "HELD BREACH");
    assert.equal(await verdicts({ version: "1.0.0" }), "HELD BREACH");
    assert.equal((await attackSurfaces([updateFiles(undefined)])).every(({ verdict }) => verdict === VERDICT.skipped), true);
  } finally {
    rmSync(folder, { recursive: true });
  }
});

test("a signature is only right for its file, its key and its comment", () => {
  const [signer, file] = [testSigner(), Buffer.from("the update")];
  const signature = signer.sign(file);
  assert.equal(problemWithSignature(signer.publicKey, signature, file), undefined);
  assert.match(problemWithSignature(testSigner("another!").publicKey, signature, file), /another key/);
  const lines = Buffer.from(signature, "base64").toString().split("\n");
  lines[2] = "trusted comment: file:other";
  assert.match(problemWithSignature(signer.publicKey, Buffer.from(lines.join("\n")).toString("base64"), file), /comment/);
});
