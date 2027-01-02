/** What a run was asked for, what came of it, and when that counts as a pass. It is
 * apart from the browsers, so that it can be tested without one. */

export const BROWSERS = ["chrome", "edge", "firefox", "safari"];
export const NAMES = { chrome: "Chrome", edge: "Edge", firefox: "Firefox", safari: "Safari" };

/** Only the first one is good news. */
export const OUTCOME = { Passed: "PASSED", Failed: "FAILED", Skipped: "SKIPPED", Missing: "NOT AVAILABLE" };

export const USAGE = `Usage: node scripts/browser-acceptance.mjs [options]

  --app <program>        the monkey-cli to test (default: the debug build of this folder)
  --browsers <names>     ${BROWSERS.join(", ")} (default: all)
  --scenarios <names>    only these (default: all; --list shows them)
  --require <names>      browsers that have to be here, and of which something has to pass
  --jobs <number>        scenarios at the same time, 1 to 8 (default: 3)
  --report <file>        writes the evidence there, as JSON
  --keep                 leaves the folders of failed scenarios behind, to look into
  --confirm-disposable   for Safari: this computer is thrown away afterwards
  --list                 shows the scenarios and ends

Ends with 0 if something passed and nothing failed, 1 if something failed or a
required browser was not tested, 2 if it was called wrongly, 3 if nothing was tested.`;

/** Somebody asked for something that does not exist. */
export class UsageError extends Error {}

function names(option, value, known) {
  const chosen = [...new Set((value ?? "").split(",").map((name) => name.trim()).filter(Boolean))];
  if (!chosen.length) throw new UsageError(`${option} needs at least one name`);
  const wrong = chosen.filter((name) => !known.includes(name));
  if (wrong.length) throw new UsageError(`${option} does not know ${wrong.join(", ")}. It knows ${known.join(", ")}.`);
  return known.filter((name) => chosen.includes(name));
}

function number(option, value, most) {
  if (!/^\d+$/.test(value) || Number(value) < 1 || Number(value) > most) throw new UsageError(`${option} needs a number from 1 to ${most}`);
  return Number(value);
}

/** `scenarios`: the ids of all there are. */
export function parseArguments(argv, scenarios) {
  const options = { app: null, browsers: BROWSERS, scenarios, require: [], jobs: 3, report: null, keep: false, disposable: false, list: false };
  for (let at = 0; at < argv.length; at += 1) {
    const option = argv[at];
    const value = () => {
      at += 1;
      if (argv[at] === undefined || argv[at].startsWith("--")) throw new UsageError(`${option} needs a value`);
      return argv[at];
    };
    if (option === "--app") options.app = value();
    else if (option === "--report") options.report = value();
    else if (option === "--jobs") options.jobs = number(option, value(), 8);
    else if (option === "--browsers") options.browsers = names(option, value(), BROWSERS);
    else if (option === "--require") options.require = names(option, value(), BROWSERS);
    else if (option === "--scenarios") options.scenarios = names(option, value(), scenarios);
    else if (option === "--keep") options.keep = true;
    else if (option === "--confirm-disposable") options.disposable = true;
    else if (option === "--list") options.list = true;
    else throw new UsageError(`${option} is no option`);
  }
  const unused = options.require.filter((name) => !options.browsers.includes(name));
  if (unused.length) throw new UsageError(`--require names ${unused.join(", ")}, which --browsers leaves out`);
  return options;
}

/** What to say of a browser with these scenarios. */
export function outcomeOf(scenarios) {
  if (scenarios.some(({ outcome }) => outcome === OUTCOME.Failed)) return OUTCOME.Failed;
  return scenarios.some(({ outcome }) => outcome === OUTCOME.Passed) ? OUTCOME.Passed : OUTCOME.Skipped;
}

/** Why the run failed. Empty when nothing did. */
export function problemsOf(browsers, required = []) {
  const problems = browsers.filter(({ outcome }) => outcome === OUTCOME.Failed)
    .map(({ browser, reason, scenarios }) => `${NAMES[browser]} failed: ${reason ?? scenarios.filter(({ outcome }) => outcome === OUTCOME.Failed).map(({ id }) => id).join(", ")}`);
  for (const name of required) {
    const found = browsers.find(({ browser }) => browser === name);
    if (!found || found.outcome === OUTCOME.Missing) problems.push(`${NAMES[name]} is required and was not tested: ${found?.reason ?? "it did not run"}`);
    else if (found.outcome === OUTCOME.Skipped) problems.push(`${NAMES[name]} is required and passed nothing: no scenario could be tried`);
  }
  return problems;
}

/** A run in which nothing was tried is no pass, and has a number of its own. */
export function resultOf(browsers, problems) {
  if (problems.length) return OUTCOME.Failed;
  return browsers.some(({ outcome }) => outcome === OUTCOME.Passed) ? OUTCOME.Passed : OUTCOME.Skipped;
}

export const EXIT_CODE = { [OUTCOME.Passed]: 0, [OUTCOME.Failed]: 1, [OUTCOME.Skipped]: 3 };

/** In one line, without the folders of the person who ran it. */
export function shortReason(error, folders = []) {
  let text = String(error?.message ?? error).replace(/\s+/g, " ").trim() || "no reason was given";
  for (const folder of folders.filter(Boolean)) text = text.replaceAll(folder, "…");
  return text.length > 400 ? `${text.slice(0, 400)}…` : text;
}

const count = (scenarios, outcome) => scenarios.filter((one) => one.outcome === outcome).length;

function summary({ outcome, reason, scenarios }) {
  if (outcome === OUTCOME.Missing || reason) return `${outcome}: ${reason}`;
  return `${outcome}: ${[
    `${count(scenarios, OUTCOME.Passed)} passed`, `${count(scenarios, OUTCOME.Failed)} failed`, `${count(scenarios, OUTCOME.Skipped)} skipped`, `${count(scenarios, OUTCOME.Missing)} not available`,
  ].join(", ")}`;
}

/** Every scenario in a row, and every browser in a column. */
function grid({ scenarios, browsers }) {
  const cell = ({ outcome, scenarios: results }, id) => results.find((result) => result.id === id)?.outcome ?? outcome;
  return [
    ["Area", "Scenario", ...browsers.map(({ browser }) => NAMES[browser])],
    ...scenarios.map(({ id, area }) => [area, id, ...browsers.map((browser) => cell(browser, id))]),
  ];
}

const headings = ({ browsers }) => browsers.map((one) => `${NAMES[one.browser]}${one.version ? ` ${one.version}` : ""}: ${summary(one)}`);

/** The scenarios that did not pass, each with its reason. */
const remarks = ({ browsers }) => browsers.flatMap(({ browser, scenarios }) => scenarios
  .filter(({ outcome }) => outcome !== OUTCOME.Passed)
  .map(({ id, outcome, reason }) => `${outcome} ${NAMES[browser]} ${id}: ${reason}`));

export function textReport(report) {
  const rows = grid(report);
  const widths = rows[0].map((_, column) => Math.max(...rows.map((row) => row[column].length)));
  const lines = rows.map((row) => row.map((text, column) => text.padEnd(widths[column])).join("  ").trimEnd());
  lines.splice(1, 0, widths.map((width) => "-".repeat(width)).join("  "));
  return [...lines, "", ...headings(report), ...remarks(report), "", `Result: ${report.result}`, ...report.problems].join("\n");
}

export function markdownReport(report) {
  const cells = (row) => `| ${row.map((text) => text.replaceAll("|", "\\|")).join(" | ")} |`;
  const [head, ...rows] = grid(report);
  const list = [...headings(report), ...remarks(report)].map((line) => `- ${line.replaceAll("<", "&lt;")}`);
  return [
    "### Browser acceptance", "",
    `Result: **${report.result}**, extension ${report.extension.version}, commit ${report.commit ?? "unknown"}`, "",
    cells(head), cells(head.map(() => "---")), ...rows.map(cells), "", ...list, "",
  ].join("\n");
}
