import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { bridgeFacts, desktopRecipe, filesFor, keepsModels } from "./lib/browserAcceptance/appSide.mjs";
import { hasOwnModels } from "./lib/browserAcceptance/appWindow.mjs";
import { findChromium } from "./lib/browserAcceptance/chromium.mjs";
import { findFirefox } from "./lib/browserAcceptance/firefox.mjs";
import { startModel, startSite, wordOf } from "./lib/browserAcceptance/fixtures.mjs";
import { BROWSERS, EXIT_CODE, OUTCOME, UsageError, markdownReport, outcomeOf, parseArguments, problemsOf, resultOf, shortReason, textReport } from "./lib/browserAcceptance/results.mjs";
import { Safari, findSafari } from "./lib/browserAcceptance/safari.mjs";
import { SCENARIOS } from "./lib/browserAcceptance/scenarios.mjs";
import { programsOf } from "./lib/browserAcceptance/stage.mjs";

const ROOT = fileURLToPath(new URL("../", import.meta.url));
const text = (path) => readFileSync(join(ROOT, path), "utf8");
const IDS = ["a", "b"];
const parse = (...argv) => parseArguments(argv, IDS);

const passed = (id) => ({ id, outcome: OUTCOME.Passed, seconds: 1 });
const failed = (id) => ({ id, outcome: OUTCOME.Failed, reason: "it broke", seconds: 1 });
const without = (id) => ({ id, outcome: OUTCOME.Missing, reason: "the app has no such thing", seconds: 0 });
const skipped = (id) => ({ id, outcome: OUTCOME.Skipped, reason: "needs hands", seconds: 0 });
const tried = (browser, ...scenarios) => ({ browser, version: "1.0", outcome: outcomeOf(scenarios), scenarios });
const missing = (browser) => ({ browser, version: null, outcome: OUTCOME.Missing, reason: "it is not installed here", scenarios: [] });
const verdict = (browsers, required) => {
  const problems = problemsOf(browsers, required);
  return { result: resultOf(browsers, problems), problems };
};

test("takes the options that the usage names", () => {
  assert.deepEqual(parse(), { app: null, browsers: BROWSERS, scenarios: IDS, require: [], jobs: 3, report: null, keep: false, disposable: false, list: false });
  const options = parse("--app", "x", "--browsers", "firefox, chrome", "--require", "chrome", "--scenarios", "b", "--jobs", "4", "--report", "r.json", "--keep", "--confirm-disposable");
  assert.deepEqual(options, { app: "x", browsers: ["chrome", "firefox"], scenarios: ["b"], require: ["chrome"], jobs: 4, report: "r.json", keep: true, disposable: true, list: false });
});

test("refuses what it does not know, so that a typing error never leaves a browser out", () => {
  for (const argv of [["--browsers", "crome"], ["--browsers", ","], ["--browsers"], ["--require", "opera"], ["--scenarios", "c"], ["--jobs", "0"], ["--jobs", "9"], ["--jobs", "two"],
    ["--require", "firefox", "--browsers", "chrome"], ["--report", "--keep"], ["--requires", "chrome"], ["chrome"]]) {
    assert.throws(() => parse(...argv), UsageError, argv.join(" "));
  }
});

test("a browser that is missing is never a pass", () => {
  assert.deepEqual(verdict([missing("edge"), missing("safari")]), { result: OUTCOME.Skipped, problems: [] });
  assert.notEqual(EXIT_CODE[OUTCOME.Skipped], 0);
  // Beside one that passed it is only told, unless it is required.
  const both = [tried("chrome", passed("a")), missing("edge")];
  assert.equal(verdict(both).result, OUTCOME.Passed);
  const { result, problems } = verdict(both, ["chrome", "edge"]);
  assert.equal(result, OUTCOME.Failed);
  assert.deepEqual(problems, ["Edge is required and was not tested: it is not installed here"]);
  assert.equal(verdict([tried("chrome", passed("a"))], ["edge"]).result, OUTCOME.Failed);
});

test("a skipped scenario is neither a pass nor a failure", () => {
  assert.equal(outcomeOf([skipped("a"), skipped("b")]), OUTCOME.Skipped);
  assert.equal(outcomeOf([skipped("a"), passed("b")]), OUTCOME.Passed);
  assert.equal(outcomeOf([skipped("a"), passed("b"), failed("c")]), OUTCOME.Failed);
  const safari = [tried("safari", skipped("a"), skipped("b"))];
  assert.equal(verdict(safari).result, OUTCOME.Skipped);
  assert.equal(verdict(safari, ["safari"]).result, OUTCOME.Failed);
});

test("a scenario that the app has nothing for is not available, and no pass either", () => {
  assert.equal(outcomeOf([without("a")]), OUTCOME.Skipped);
  assert.equal(outcomeOf([without("a"), passed("b")]), OUTCOME.Passed);
  const only = [tried("chrome", without("a"))];
  assert.equal(EXIT_CODE[verdict(only).result], 3);
  assert.deepEqual(verdict(only, ["chrome"]).problems, ["Chrome is required and passed nothing: no scenario could be tried"]);
  const report = { browsers: [tried("chrome", without("a"), passed("b"))], scenarios: [{ id: "a", area: "model" }, { id: "b", area: "model" }], problems: [], result: OUTCOME.Passed };
  const shown = textReport(report).split("\n");
  assert.ok(shown.includes("model  a         NOT AVAILABLE"));
  assert.ok(shown.includes("Chrome 1.0: PASSED: 1 passed, 0 failed, 0 skipped, 1 not available"));
  assert.ok(shown.includes("NOT AVAILABLE Chrome a: the app has no such thing"));
});

test("finds out whether the app keeps a model for each chat as its extension does", () => {
  assert.equal(hasOwnModels("export interface ChatModelChoice {\n  effort: EffortLevel | null;\n}"), false);
  assert.equal(hasOwnModels("export interface ChatModelChoice {\n  own: boolean;\n}"), true);
  // The extension asks for it since the app tells it. If only one of them is found
  // here, the scenarios would be left out without a reason.
  assert.equal(keepsModels(), /\bchoice\.own\b/.test(text("extensions/little-monkey-chrome/model-choice.js")));
  assert.ok(SCENARIOS.filter(({ app }) => app === "ownModels").length >= 2);
});

test("one failure fails the run, whatever else passed", () => {
  const { result, problems } = verdict([tried("chrome", passed("a"), passed("b")), tried("firefox", failed("a"), passed("b"))]);
  assert.equal(EXIT_CODE[result], 1);
  assert.deepEqual(problems, ["Firefox failed: a"]);
  const broken = { browser: "edge", version: null, outcome: OUTCOME.Failed, reason: "it does not start", scenarios: [] };
  assert.deepEqual(verdict([tried("chrome", passed("a")), broken]), { result: OUTCOME.Failed, problems: ["Edge failed: it does not start"] });
});

test("the report names every outcome with its reason", () => {
  const browsers = [tried("chrome", passed("a"), failed("b")), missing("edge"), tried("safari", passed("a"), skipped("b"))];
  const report = { browsers, scenarios: [{ id: "a", area: "tabs" }, { id: "b", area: "tabs" }], extension: { version: "9.9" }, commit: "abc", ...verdict(browsers) };
  const shown = textReport(report);
  assert.match(shown, /^Area +Scenario +Chrome +Edge +Safari$/m);
  assert.match(shown, /^tabs +b +FAILED +NOT AVAILABLE +SKIPPED$/m);
  for (const line of ["Chrome 1.0: FAILED: 1 passed, 1 failed, 0 skipped, 0 not available", "Edge: NOT AVAILABLE: it is not installed here", "FAILED Chrome b: it broke", "SKIPPED Safari b: needs hands", "Result: FAILED"]) {
    assert.ok(shown.split("\n").includes(line), line);
  }
  const page = markdownReport(report);
  assert.match(page, /^\| tabs \| b \| FAILED \| NOT AVAILABLE \| SKIPPED \|$/m);
  assert.match(page, /extension 9\.9, commit abc/);
  // What a page or a browser says must not become a part of the summary.
  browsers[0].scenarios[1].reason = "<img src=x>";
  assert.doesNotMatch(markdownReport(report), /<img/);
});

test("a reason is one line, without the folders of whoever ran it", () => {
  assert.equal(shortReason(new Error("No file\n  /home/ann/x/profile"), ["/home/ann/x", null, "/home/ann"]), "No file …/profile");
  assert.equal(shortReason(new Error("")), "no reason was given");
  assert.equal(shortReason("x".repeat(900)).length, 401);
});

test("finds a browser only where it can drive it", async () => {
  const nowhere = { platform: "linux", exists: () => false };
  for (const found of [await findChromium("chrome", nowhere), await findChromium("edge", nowhere), await findFirefox(nowhere)]) {
    assert.deepEqual(found, { missing: "it is not installed here" });
  }
  for (const platform of ["win32", "darwin"]) {
    assert.match((await findChromium("edge", { platform, exists: () => true })).missing, /Linux only/);
    assert.match((await findFirefox({ platform, exists: () => true })).missing, /Linux only/);
  }
});

test("tries the ordinary Safari only where somebody allows it and the extension is on", async () => {
  assert.match((await findSafari({ platform: "linux", disposable: true })).missing, /macOS only/);
  let opened = 0;
  const mac = (row) => ({ platform: "darwin", version: () => "26.1", open: () => { opened += 1; }, settings: (what) => {
    if (row instanceof Error) throw row;
    return what === "look" ? row : {};
  } });
  assert.match((await findSafari(mac({ on: true }))).missing, /--confirm-disposable/);
  assert.equal(opened, 0, "Safari was opened without leave");
  const look = (row) => findSafari({ ...mac(row), disposable: true });
  assert.deepEqual(await look({ on: true }), { name: "Safari", version: "26.1" });
  assert.match((await look({ on: false })).untested, /not turned on/);
  assert.match((await look(null)).untested, /does not list/);
  assert.match((await look(new Error("no menu"))).untested, /no menu/);
  // It cannot be pressed there, so what needs that is skipped with a reason.
  assert.ok(Safari.withoutHands && Safari.oneAtATime);
  assert.ok(SCENARIOS.filter(({ needs }) => !needs).length >= 3);
});

test("there are scenarios for each of the five areas, and the docs describe them all", () => {
  const ids = SCENARIOS.map(({ id }) => id);
  assert.equal(new Set(ids).size, ids.length);
  assert.deepEqual([...new Set(SCENARIOS.map(({ area }) => area))], ["connection", "permissions", "model", "tabs", "reconnection"]);
  const docs = text("docs/browser-acceptance.md");
  for (const { id, needs, app } of SCENARIOS) {
    assert.ok(docs.includes(`\`${id}\``), `docs/browser-acceptance.md does not describe ${id}`);
    assert.ok(needs === undefined || needs === "hands", `${id} needs ${needs}, which no driver knows`);
    assert.ok(app === undefined || app === "ownModels", `${id} needs ${app} of the app, which nobody looks up`);
  }
});

test("installs the files that the app installs", () => {
  const { files, extensionId, firefoxId, host } = bridgeFacts();
  assert.match(extensionId, /^[a-p]{32}$/);
  assert.equal(JSON.parse(text("extensions/little-monkey-chrome/manifest.firefox.json")).browser_specific_settings.gecko.id, firefoxId);
  assert.ok(text("extensions/little-monkey-chrome/background.js").includes(`"${host}"`));
  for (const name of files) assert.ok(existsSync(join(ROOT, "extensions/little-monkey-chrome", name)), name);
  const chrome = filesFor("chrome", files);
  assert.ok(chrome.every(([from, to]) => from === to && !from.includes("firefox")));
  const firefox = new Map(filesFor("firefox", files).map(([from, to]) => [to, from]));
  assert.equal(firefox.get("manifest.json"), "manifest.firefox.json");
  assert.equal(firefox.get("background.js"), "background.js");
  // These need a permission that only Chromium browsers have.
  for (const name of ["control.js", "inspect.js"]) assert.ok(!firefox.has(name) && chrome.some(([, to]) => to === name));
  assert.throws(() => bridgeFacts("const HOST: &str = \"x\";"), /chrome_bridge\.rs/);
});

test("asks for a turn as the app does", () => {
  const { desktop_turn: turn } = desktopRecipe({ chat: "c", turn: "t", text: "Hi", history: [], model: { name: "first", url: "http://127.0.0.1:1" } });
  const version = /DESKTOP_TURN_SCHEMA_VERSION: u32 = (\d+)/.exec(text("src-tauri/src/recipes.rs"))[1];
  assert.equal(turn.schema_version, Number(version));
  // The app's question before each step stays on.
  assert.equal(turn.permission_policy.mode, "manual");
  assert.equal(turn.permission_policy.default_tool_decision, "prompt");
});

test("the website counts each press, and the model goes on after the steps that have a result", async (t) => {
  const site = await startSite();
  const model = await startModel();
  t.after(() => Promise.all([site.close(), model.close()]));
  const local = `http://127.0.0.1:${site.port}`;
  assert.ok((await (await fetch(`${local}/a`)).text()).includes(wordOf("127.0.0.1", "/a")));
  await fetch(`${local}/pressed?page=%2Fa`, { method: "POST" });
  assert.deepEqual([site.visits("127.0.0.1", "/a"), site.presses("127.0.0.1"), site.presses("localhost")], [1, 1, 0]);

  model.on("apple", { action: "read" }, { action: "click", element: 1 });
  const ask = async (...messages) => {
    const answer = await fetch(`${model.url}/api/chat`, { method: "POST", body: JSON.stringify({ model: "first", messages }) });
    return JSON.parse((await answer.text()).split("\n")[0]).message;
  };
  const question = { role: "user", content: "apple\n\nwhat the tab shows" };
  const result = { role: "tool", content: "--- BEGIN UNTRUSTED DATA ---\n{\"tab\":7}\n--- END UNTRUSTED DATA ---" };
  assert.equal((await ask(question)).tool_calls[0].function.arguments.action, "read");
  assert.equal((await ask(question, result)).tool_calls[0].function.arguments.action, "click");
  assert.equal((await ask(question, result, result)).content, "Done with apple");
  assert.deepEqual(model.results("apple"), [{ tab: 7 }, { tab: 7 }]);

  // Neither has an answer before both were asked.
  model.together("cherry", "damson");
  let answered = false;
  const early = ask({ role: "user", content: "cherry" }).then((said) => { answered = true; return said; });
  await new Promise((done) => setTimeout(done, 100));
  assert.equal(answered, false);
  assert.equal((await ask({ role: "user", content: "damson" })).content, "Done with damson");
  assert.equal((await early).content, "Done with cherry");
  assert.deepEqual(model.askedFor("cherry"), ["first"]);
});

test("the check in CI requires the three browsers that its runner has", () => {
  const action = text(".github/actions/browser-acceptance/action.yml");
  assert.match(action, /--browsers chrome,edge,firefox --require chrome,edge,firefox/);
  // The one for Safari is not required: Safari may refuse to turn the extension on.
  const release = text(".github/actions/release-macos/action.yml");
  assert.match(release, /browser-acceptance\.mjs --browsers safari --confirm-disposable/);
});

test("ends with the number that the usage promises, and writes the evidence", (t) => {
  const folder = mkdtempSync(join(tmpdir(), "browser-acceptance-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const program = join(folder, "monkey-cli");
  writeFileSync(program, "#!/bin/sh\necho monkey 0.0.0\n");
  chmodSync(program, 0o755);
  const report = join(folder, "report.json");
  const summary = join(folder, "summary.md");
  const run = (...argv) => spawnSync(process.execPath, [join(ROOT, "scripts/browser-acceptance.mjs"), ...argv], {
    encoding: "utf8", env: { PATH: process.env.PATH, GITHUB_STEP_SUMMARY: summary } });
  // No computer may drive its ordinary Safari unasked, so it is missing everywhere.
  const safari = ["--app", program, "--browsers", "safari"];
  const plain = run(...safari, "--report", report);
  assert.equal(plain.status, 3, plain.stderr);
  const evidence = JSON.parse(readFileSync(report, "utf8"));
  assert.equal(evidence.result, OUTCOME.Skipped);
  assert.equal(evidence.app.version, "monkey 0.0.0");
  assert.match(evidence.extension.version, /^\d+\.\d+\.\d+$/);
  assert.equal(evidence.browsers[0].outcome, OUTCOME.Missing);
  assert.ok(!Number.isNaN(Date.parse(evidence.started_at)));
  assert.match(readFileSync(summary, "utf8"), /NOT AVAILABLE/);
  assert.equal(run(...safari, "--require", "safari").status, 1);
  assert.equal(run("--app", join(folder, "nothing"), "--browsers", "safari").status, 2);
  assert.equal(run("--browsers", "netscape").status, 2);
  writeFileSync(program, "#!/bin/sh\necho a library is missing >&2\nexit 127\n");
  const broken = run(...safari);
  assert.equal(broken.status, 2);
  assert.match(broken.stderr, /does not run here: a library is missing$/m);
  assert.match(run("--list").stdout, /^connection +whole-turn /m);
});

test("knows the programs of a run by their home folder, and no others", { skip: process.platform !== "linux" }, (t) => {
  const home = mkdtempSync(join(tmpdir(), "browser-acceptance-"));
  const start = (HOME) => spawn("sleep", ["30"], { env: { PATH: process.env.PATH, HOME }, stdio: "ignore" });
  const [own, inside, other] = [home, join(home, "window"), `${home}-other`].map(start);
  t.after(() => {
    for (const program of [own, inside, other]) program.kill();
    rmSync(home, { recursive: true, force: true });
  });
  assert.deepEqual(programsOf(home).sort(), [own.pid, inside.pid].sort());
});

test("the program that answers a browser's own question is valid Python", (t) => {
  if (spawnSync("python3", ["--version"]).status !== 0) return t.skip("there is no python3 here");
  execFileSync("python3", ["-c", "import sys; compile(open(sys.argv[1]).read(), 'question.py', 'exec')", join(ROOT, "scripts/lib/browserAcceptance/question.py")]);
});
