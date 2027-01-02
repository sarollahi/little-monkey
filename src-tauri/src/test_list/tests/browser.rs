//! Playwright and Cypress. Their programs are not here, so what they report is
//! written after their own source and documentation, and not recorded.

use serde_json::{json, Value};

use super::*;

const PLAYWRIGHT: (&str, &str) = (
    "playwright.config.ts",
    "export default defineConfig({ testDir: './e2e' });",
);

#[test]
fn playwright_has_its_own_files_beside_those_of_vitest() {
    let project = Project::new(&[
        (
            "package.json",
            r#"{"scripts":{"test":"vitest"},"devDependencies":{"@playwright/test":"1"}}"#,
        ),
        PLAYWRIGHT,
        ("src/sum.test.ts", "it('adds', () => {});"),
        // Its `test` is from the project, and it has no import of its own at all.
        (
            "e2e/login.spec.ts",
            "import { test, expect } from './fixtures';\ntest('logs in', async () => {});",
        ),
        ("e2e/plain.spec.ts", "test('plain', async () => {});"),
        (
            "e2e/unit.spec.ts",
            "import { test } from 'vitest';\ntest('a unit', () => {});",
        ),
        (
            "other/far.spec.ts",
            "import { test } from '@playwright/test';\ntest('far', async () => {});",
        ),
        (
            "other/own.spec.ts",
            "import { expect, test } from \"../e2e/fixtures\";\ntest('own', async () => {});",
        ),
        // Parts of pages need another program, which this does not know.
        (
            "ct/Button.spec.tsx",
            "import { test } from '@playwright/experimental-ct-react';\ntest('b', async () => {});",
        ),
    ]);
    let paths = |id: &str| -> Vec<String> {
        let files = project.group(id).files.into_iter();
        files.map(|file| file.path).collect()
    };
    assert_eq!(
        paths("playwright:"),
        [
            "e2e/login.spec.ts",
            "e2e/plain.spec.ts",
            "other/far.spec.ts",
            "other/own.spec.ts"
        ]
    );
    assert_eq!(paths("vitest:"), ["e2e/unit.spec.ts", "src/sum.test.ts"]);
    assert_eq!(project.find().groups.len(), 2);
}

/// What the settings of Playwright say about folders takes nothing from Jest when it
/// is the whole project, and nothing at all when it is made up by code.
#[test]
fn playwright_takes_only_what_is_plainly_its_own() {
    for settings in [
        "export default { testDir: '.' };",
        "export default { testDir: '../elsewhere' };",
        "export default { testDir: `${base}/e2e` };",
        "export default {};",
    ] {
        let project = Project::new(&[
            ("package.json", r#"{"scripts":{"test":"jest"}}"#),
            ("playwright.config.js", settings),
            ("e2e/a.test.js", "test('a', () => {});"),
        ]);
        let ids: Vec<_> = project
            .find()
            .groups
            .into_iter()
            .map(|group| group.id)
            .collect();
        assert_eq!(ids, ["jest:"], "{settings}");
    }
}

#[test]
fn playwright_groups_and_modifiers_are_read() {
    let text = r#"import { test } from '@playwright/test';
test.describe('shop', () => {
  test.describe.configure({ mode: 'serial' });
  test.beforeEach(async ({ page }) => { await page.goto('/'); });
  test('pays', { tag: '@slow' }, async ({ page }) => {
    test.skip(browserName === 'webkit', 'not there');
    await test.step('a step', async () => {});
  });
  test.fixme('later', async () => {});
  test.describe(() => {
    test.only('inside of a group without a name', async () => {});
  });
});
test.describe.parallel('fast', () => {
  for (const size of sizes) test(`size ${size}`, async () => {});
});
test.fail('known', async () => {});
"#;
    assert_eq!(
        names(&find::script_tests(text)),
        named(&[
            ("shop > pays", 5),
            ("shop > later", 9),
            ("shop > inside of a group without a name", 11),
            ("fast > size ${size}", 15),
            ("known", 17),
        ])
    );
}

fn playwright_project() -> Project {
    Project::new(&[
        ("package.json", r#"{"devDependencies":{"@playwright/test":"1"}}"#),
        ("node_modules/@playwright/test/cli.js", ""),
        PLAYWRIGHT,
        (
            "e2e/a+b.spec.ts",
            "test.describe('shop', () => {\n  test('pays', f);\n  test('waits', f);\n  test('later', f);\n});\ntest('after', f);\n",
        ),
        ("e2e/broken.spec.ts", "test('x', f);\n"),
    ])
}

#[test]
fn playwright_is_told_places_and_never_names() {
    if plan_needs("node") {
        return;
    }
    let project = playwright_project();
    let start = [
        "ROOT/node_modules/@playwright/test/cli.js",
        "test",
        "--reporter=json",
    ];
    assert_eq!(args(&project, "playwright:", None), start);
    let chosen = vec![
        choose("e2e/a+b.spec.ts", Some(&[&["shop", "waits"], &["after"]])),
        choose("e2e/broken.spec.ts", None),
    ];
    let args = args(&project, "playwright:", Some(chosen));
    assert_eq!(args[..3], start);
    let places = [
        r"/e2e/a/+b/.spec/.ts$:3",
        r"/e2e/a/+b/.spec/.ts$:6",
        r"/e2e/broken/.spec/.ts$",
    ];
    assert_eq!(args.len(), 3 + places.len());
    for (arg, place) in args[3..].iter().zip(places) {
        let arg = arg.replace("//", "/");
        // Every path starts at the top, so none can be an option.
        assert!(arg.starts_with('^') && arg.ends_with(place), "{arg}");
    }
}

fn playwright_report(project: &Project, suites: Value, errors: Value) -> String {
    json!({
        "config": { "rootDir": project.0.join("e2e") },
        "suites": suites,
        "errors": errors,
        "stats": {}
    })
    .to_string()
}

fn in_browser(name: &str, status: &str, expected: &str, results: Value) -> Value {
    json!({ "projectName": name, "expectedStatus": expected, "status": status, "results": results })
}

#[test]
fn a_playwright_report_counts_browsers_retries_and_what_did_not_run() {
    let project = playwright_project();
    let mut group = project.group("playwright:");
    let spec = project.0.join("e2e/a+b.spec.ts");
    let failed = json!([{
        "duration": 12.5,
        "errors": [{
            "message": "Error: \u{1b}[2mexpect(\u{1b}[22mlocator).toHaveText(expected)\n\nExpected string: \"2\"\nReceived string: \"1\"\n\n> 2 | test('pays', f);",
            "location": { "file": spec, "line": 2, "column": 3 }
        }]
    }]);
    let passed = json!([{ "duration": 5, "errors": [] }]);
    let written = playwright_report(
        &project,
        json!([{
            "title": "a+b.spec.ts",
            "file": "a+b.spec.ts",
            "specs": [
                { "title": "after", "file": "a+b.spec.ts", "line": 6, "tests": [
                    // It passed when it was tried again.
                    in_browser("chromium", "flaky", "passed", json!([
                        { "duration": 1, "errors": [{ "message": "once" }] },
                        { "duration": 2, "errors": [] }
                    ])),
                ] },
            ],
            "suites": [{
                "title": "shop", "file": "a+b.spec.ts",
                "specs": [
                    { "title": "pays", "file": "a+b.spec.ts", "line": 2, "tests": [
                        in_browser("chromium", "expected", "passed", passed),
                        in_browser("webkit", "unexpected", "passed", failed),
                    ] },
                    { "title": "later", "file": "a+b.spec.ts", "line": 4, "tests": [
                        in_browser("chromium", "skipped", "skipped", json!([{ "duration": 0 }])),
                    ] },
                    // Another one failed before it, in a group that goes in order.
                    { "title": "waits", "file": "a+b.spec.ts", "line": 3, "tests": [
                        in_browser("chromium", "skipped", "passed", json!([])),
                    ] },
                ]
            }]
        }]),
        json!([{ "message": "SyntaxError: Unexpected token", "location": {
            "file": project.0.join("e2e/broken.spec.ts"), "line": 1, "column": 1
        } }]),
    );
    let files = project.report(&mut group, Some(&written), "", "");
    let outcome = |name: &[&str]| result(&files, "e2e/a+b.spec.ts", name).outcome;
    assert_eq!(outcome(&["after"]), Outcome::Passed);
    assert_eq!(outcome(&["shop", "later"]), Outcome::Skipped);
    assert_eq!(outcome(&["shop", "waits"]), Outcome::NotRun);
    let pays = result(&files, "e2e/a+b.spec.ts", &["shop", "pays"]);
    assert_eq!(pays.outcome, Outcome::Failed);
    assert_eq!(pays.duration_ms, Some(17.5));
    let failure = pays.failure.as_ref().unwrap();
    assert!(
        failure
            .message
            .starts_with("webkit\nError: expect(locator)"),
        "{failure:?}"
    );
    assert_eq!(failure.place, place("e2e/a+b.spec.ts", 2));
    let compared = failure.compared.as_ref().unwrap();
    assert_eq!((&*compared.expected, &*compared.actual), ("\"2\"", "\"1\""));
    let broken = files
        .iter()
        .find(|file| file.path == "e2e/broken.spec.ts")
        .unwrap();
    assert!(broken
        .failure
        .as_ref()
        .unwrap()
        .message
        .contains("SyntaxError"));
    assert_eq!(broken.tests["x"].outcome, Outcome::NotRun);
}

/// Every test of a browser that is not there fails. That says nothing about the tests.
#[test]
fn a_browser_that_is_not_installed_is_no_failed_test() {
    let project = playwright_project();
    let message = "Error: browserType.launch: Executable doesn't exist at /x/chrome\n║ npx playwright install ║";
    let tests = [in_browser(
        "",
        "unexpected",
        "passed",
        json!([{ "duration": 3, "errors": [{ "message": message }] }]),
    )];
    let written = playwright_report(
        &project,
        json!([{ "title": "broken.spec.ts", "specs": [
            { "title": "x", "file": "broken.spec.ts", "line": 1, "tests": tests }
        ] }]),
        json!([]),
    );
    let mut group = project.group("playwright:");
    let all = Selection::new(&mut group, None).unwrap();
    let written = [one(&written)];
    let printed = Printed {
        code: Some(1),
        stdout: String::new(),
        stderr: String::new(),
    };
    let report = RunReport::read(&project.0, group, &all, &written, &printed, 1);
    assert_eq!(report.ended, Ended::NoBrowser);
    assert_eq!(report.detail.as_deref(), Some("npx playwright install"));
    let tests = report.files.iter().flat_map(|file| file.tests.values());
    assert!(tests.clone().count() > 0);
    assert!(tests
        .into_iter()
        .all(|test| test.outcome == Outcome::NotRun));
}

#[test]
fn a_report_of_playwright_or_cypress_can_be_cut_or_made_up() {
    let project = playwright_project();
    let group = project.group("playwright:");
    let far = json!([{ "title": "", "specs": [
        { "title": "x", "file": "../../../../etc/passwd", "line": 1, "tests": [
            in_browser("", "unexpected", "passed", json!([]))
        ] },
        { "title": "y", "file": "/etc/passwd", "line": 1, "tests": [
            in_browser("", "unexpected", "passed", json!([]))
        ] }
    ] }]);
    let far = playwright_report(&project, far, json!([]));
    for written in [
        "",
        "null",
        "[]",
        "{}",
        r#"{"suites":7}"#,
        &far[..far.len() / 2],
        &far,
    ] {
        let mut group = group.clone();
        let files = project.report(&mut group, Some(written), "", "");
        assert_eq!(files.len(), 2, "{written}");
        let tests = files.iter().flat_map(|file| file.tests.values());
        assert!(
            tests
                .into_iter()
                .all(|test| test.outcome == Outcome::NotRun),
            "{written}"
        );
    }
    // Without a file, the settings are wrong, and the run as a whole says so.
    let all = Selection::new(&mut group.clone(), None).unwrap();
    let written = playwright_report(
        &project,
        json!([]),
        json!([{ "message": "Error: No tests found" }]),
    );
    let written = [one(&written)];
    let printed = Printed {
        code: Some(1),
        stdout: String::new(),
        stderr: String::new(),
    };
    let report = RunReport::read(&project.0, group, &all, &written, &printed, 1);
    assert_eq!(report.ended, Ended::Failed);
    assert_eq!(report.detail.as_deref(), Some("Error: No tests found"));
}

/// Not the real one: it checks what the real one would be called with, and answers.
#[tokio::test]
async fn playwright_reports_to_the_file_that_it_is_told() {
    if plan_needs("node") {
        return;
    }
    let project = playwright_project();
    let stand_in = r#"
const { writeFileSync, appendFileSync } = require("node:fs");
const given = process.argv.slice(2);
if (given[0] !== "test" || given[1] !== "--reporter=json" || process.env.PLAYWRIGHT_JSON_OUTPUT_NAME !== process.env.PLAYWRIGHT_JSON_OUTPUT_FILE) process.exit(3);
writeFileSync(process.env.PLAYWRIGHT_JSON_OUTPUT_FILE, JSON.stringify({
  config: { rootDir: process.cwd() + "/e2e" },
  errors: [],
  suites: [{ title: "broken.spec.ts", specs: [{ title: "x", file: "broken.spec.ts", line: 1, tests: [
    { projectName: "", expectedStatus: "passed", status: given.length > 2 ? "expected" : "unexpected", results: [{ duration: 1, errors: [] }] },
  ] }] }],
}));
process.exit(given.length > 2 ? 0 : 1);
"#;
    project.write("node_modules/@playwright/test/cli.js", stand_in);
    let report = run_real(&project, "playwright:", None).await;
    assert_eq!(report.ended, Ended::Finished, "{report:?}");
    let x = result(&report.files, "e2e/broken.spec.ts", &["x"]);
    assert_eq!(x.outcome, Outcome::Failed);
    let one = vec![choose("e2e/broken.spec.ts", Some(&[&["x"]]))];
    let report = run_real(&project, "playwright:", Some(one)).await;
    assert_eq!(report.ended, Ended::Finished, "{report:?}");
    assert_eq!(report.files.len(), 1);
    let x = result(&report.files, "e2e/broken.spec.ts", &["x"]);
    assert_eq!(x.outcome, Outcome::Passed);
}

// ------------------------------------------------------------------------- Cypress

fn cypress_project(stand_in: &str) -> Project {
    Project::new(&[
        ("package.json", r#"{"scripts":{"test":"jest"},"devDependencies":{"cypress":"14"}}"#),
        ("node_modules/cypress/package.json", r#"{"main":"index.js"}"#),
        ("node_modules/cypress/index.js", stand_in),
        (
            "cypress.config.js",
            "module.exports = defineConfig({ e2e: {}, component: { devServer } });",
        ),
        (
            "cypress/e2e/shop.cy.js",
            "describe('shop', () => {\n  it('pays', () => { cy.visit('/'); });\n  it.skip('later', () => {});\n  it('waits', () => {});\n});\n",
        ),
        ("src/Button.cy.jsx", "it('clicks', () => { cy.mount(<Button />); });\n"),
        // From before its files had an ending of their own.
        (
            "cypress/integration/old.spec.js",
            "it('is old', () => { cy.visit('/'); });\n",
        ),
        ("src/sum.test.js", "it('adds', () => {});\n"),
    ])
}

#[test]
fn cypress_has_its_own_files_beside_those_of_jest() {
    let project = cypress_project("");
    let paths = |id: &str| -> Vec<String> {
        let files = project.group(id).files.into_iter();
        files.map(|file| file.path).collect()
    };
    assert_eq!(
        paths("cypress:"),
        [
            "cypress/e2e/shop.cy.js",
            "cypress/integration/old.spec.js",
            "src/Button.cy.jsx"
        ]
    );
    assert_eq!(paths("jest:"), ["src/sum.test.js"]);
    // Nothing can run them without settings, and Jest still does not get them.
    fs::remove_file(project.0.join("cypress.config.js")).unwrap();
    let ids: Vec<_> = project
        .find()
        .groups
        .into_iter()
        .map(|group| group.id)
        .collect();
    assert_eq!(ids, ["jest:"]);
}

/// The script that is given to Node, with a stand-in for what Cypress has for this.
#[tokio::test]
async fn cypress_is_called_once_for_each_kind_of_test() {
    if plan_needs("node") {
        return;
    }
    let project = cypress_project(
        r#"
const { appendFileSync } = require("node:fs");
exports.run = async (options) => {
  appendFileSync(__dirname + "/calls", JSON.stringify(options) + "\n");
  if (options.testingType === "component") throw new Error("Could not find a Cypress dev server");
  return { totalFailed: 1, runs: [{
    spec: { relative: "cypress/e2e/shop.cy.js", absolute: options.project + "/cypress/e2e/shop.cy.js" },
    error: null,
    tests: [
      { title: ["shop", "pays"], state: "failed", duration: 7, attempts: [{ state: "failed" }],
        displayError: "AssertionError: Timed out retrying after 4000ms: expected 'a' to equal 'b'\n    at Context.eval (webpack://app/./cypress/e2e/shop.cy.js:2:30)" },
      { title: ["shop", "later"], state: "pending", duration: 0, displayError: null, attempts: [] },
      { title: ["shop", "waits"], state: "skipped", duration: 0, displayError: null, attempts: [] },
    ],
  }] };
};
"#,
    );
    let report = run_real(&project, "cypress:", None).await;
    // Half of it did not work, and the other half still has its results.
    assert_eq!(report.ended, Ended::Failed, "{report:?}");
    assert!(report.detail.as_ref().unwrap().contains("dev server"));
    let shop = |name: &str| result(&report.files, "cypress/e2e/shop.cy.js", &["shop", name]);
    assert_eq!(shop("later").outcome, Outcome::Skipped);
    assert_eq!(shop("waits").outcome, Outcome::NotRun);
    let pays = shop("pays");
    assert_eq!(
        (pays.outcome, pays.duration_ms),
        (Outcome::Failed, Some(7.0))
    );
    let compared = pays.failure.as_ref().unwrap().compared.as_ref().unwrap();
    assert_eq!((&*compared.expected, &*compared.actual), ("'b'", "'a'"));

    let calls = || -> Vec<Value> {
        let text = fs::read_to_string(project.0.join("node_modules/cypress/calls")).unwrap();
        text.lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let kinds: Vec<Value> = calls()
        .iter()
        .map(|call| call["testingType"].clone())
        .collect();
    assert_eq!(kinds, ["e2e", "component"]);
    assert!(calls().iter().all(|call| call.get("spec").is_none()));

    let one = vec![choose("cypress/e2e/shop.cy.js", Some(&[&["shop", "pays"]]))];
    run_real(&project, "cypress:", Some(one)).await;
    let last = calls().pop().unwrap();
    let spec = PathBuf::from(last["spec"].as_str().unwrap());
    assert_eq!(spec, project.0.join("cypress/e2e/shop.cy.js"));
}

#[tokio::test]
async fn cypress_without_its_program_says_how_to_get_it() {
    if plan_needs("node") {
        return;
    }
    let project = cypress_project(
        "exports.run = async () => { throw new Error('The cypress npm package is installed, but the Cypress binary is missing.'); };",
    );
    let report = run_real(&project, "cypress:", None).await;
    assert_eq!(report.ended, Ended::NoBrowser, "{report:?}");
    assert_eq!(report.detail.as_deref(), Some("npx cypress install"));
    fs::remove_dir_all(project.0.join("node_modules")).unwrap();
    let report = run_real(&project, "cypress:", None).await;
    assert_eq!(report.ended, Ended::NotInstalled, "{report:?}");
}
