use std::fs;
use std::path::{Path, PathBuf};

use super::report::{merge, parse};
use super::*;

mod browser;
mod jvm;
mod swift;
pub(in crate::test_list) mod trial;

/// A project in a folder of its own, gone at the end of the test.
struct Project(PathBuf);

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        let path = std::env::temp_dir().join(format!("lm-test-list-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        let project = Self(strip_verbatim(path.canonicalize().unwrap()));
        for (name, text) in files {
            project.write(name, text);
        }
        project
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn find(&self) -> TestList {
        find::find(&self.0)
    }

    fn group(&self, id: &str) -> TestGroup {
        let list = self.find();
        let ids: Vec<_> = list.groups.iter().map(|group| group.id.clone()).collect();
        list.groups
            .into_iter()
            .find(|group| group.id == id)
            .unwrap_or_else(|| panic!("no {id} in {ids:?}"))
    }

    /// What comes of a report, when everything was to run.
    fn report(
        &self,
        group: &mut TestGroup,
        written: Option<&str>,
        out: &str,
        err: &str,
    ) -> Vec<FileReport> {
        let all = Selection::new(group, None).unwrap();
        let written: Vec<Written> = written.map(one).into_iter().collect();
        let parsed = parse(&self.0, group, &all, &written, out, err);
        merge(group, &all, parsed)
    }
}

/// All of its tests are to run.
fn all(group: &TestGroup) -> Selection {
    Selection::new(&mut group.clone(), None).unwrap()
}

/// The only file of a report.
fn one(text: &str) -> Written {
    Written {
        name: String::new(),
        text: text.to_string(),
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn names(tests: &[TestCase]) -> Vec<(String, u32)> {
    tests
        .iter()
        .map(|test| (test.name.join(" > "), test.line.unwrap_or(0)))
        .collect()
}

fn named(expected: &[(&str, u32)]) -> Vec<(String, u32)> {
    expected
        .iter()
        .map(|(name, line)| ((*name).to_string(), *line))
        .collect()
}

fn result<'a>(files: &'a [FileReport], path: &str, name: &[&str]) -> &'a TestReport {
    let file = files
        .iter()
        .find(|file| file.path == path)
        .unwrap_or_else(|| panic!("no {path} in {files:?}"));
    file.tests
        .get(&name.join("\n"))
        .unwrap_or_else(|| panic!("no {name:?} in {file:?}"))
}

fn place(path: &str, line: u32) -> Option<Place> {
    Some(Place {
        path: path.to_string(),
        line,
    })
}

// ------------------------------------------------------------------- finding them

#[test]
fn script_tests_are_found_with_their_groups_and_lines() {
    let text = r#"import { describe, it, test } from "vitest";
const quote = /["'`(]/.test("x"); // it("not this one")
describe("outer (a)", () => {
  /* it("nor this") */
  it("adds", () => { expect("it('no')").toBe(1); });
  describe.skip('inner', () => {
    it.only("it's \"quoted\"", async () => {});
  });
  it.each([[1, ")"], [2, "("]])("each %i", (n) => {});
  it.each`
    a | b
    ${1} | ${")"}
  `("table $a", () => {});
});
test.skipIf(process.platform === "win32")(`template ${1 + 1} end`, () => {});
describe(MyClass, () => { test("inside", () => {}); });
it(nameFromElsewhere, () => {});
render(<p>Don't</p>);
it("after an apostrophe", () => {});
pattern.test("no test");
"#;
    assert_eq!(
        names(&find::script_tests(text)),
        named(&[
            ("outer (a) > adds", 5),
            ("outer (a) > inner > it's \"quoted\"", 7),
            ("outer (a) > each %i", 9),
            ("outer (a) > table $a", 10),
            ("template ${1 + 1} end", 15),
            ("MyClass > inside", 16),
            ("after an apostrophe", 19),
        ])
    );
}

#[test]
fn python_tests_are_found_in_functions_and_test_classes() {
    let text = "
import unittest
'''
def test_in_text(): pass
'''
def test_plain():
    def test_inside(): pass
async def test_waits(): pass
class TestGroup:
    def helper(self): pass
    def test_in(self): pass
    class TestDeeper:
        def test_deep(self): pass
class Old(unittest.TestCase):
    def test_old(self): pass
class Data:
    def test_no(self): pass
";
    assert_eq!(
        names(&find::python_tests(text)),
        named(&[
            ("test_plain", 6),
            ("test_waits", 8),
            ("TestGroup > test_in", 11),
            ("TestGroup > TestDeeper > test_deep", 13),
            ("Old > test_old", 15),
        ])
    );
}

/// Each of these would take minutes or all memory if it were read without limits.
#[test]
fn a_strange_file_is_read_only_as_far_as_it_makes_sense() {
    const MANY: usize = 50_000;
    let size = |tests: &[TestCase]| tests.iter().map(|test| test.id.len()).sum::<usize>();
    let scripts = [
        r#"describe("a","#.repeat(MANY) + &r#"it("b","#.repeat(MANY),
        r#"describe("a","#.repeat(90) + &r#"it("b","#.repeat(MANY),
        "it(`${".repeat(MANY),
        "x = '".repeat(MANY),
        "(/a".repeat(MANY),
        format!(r#"describe("{}", () => {{"#, "a".repeat(MANY)) + &r#"it("b");"#.repeat(MANY),
    ];
    for text in &scripts {
        assert!(size(&find::script_tests(text)) < 5_000_000);
    }
    let rust = [
        "mod a { ".repeat(MANY) + &"#[test] fn x() {} ".repeat(MANY),
        "#[".repeat(MANY),
        format!("mod {} {{", "a".repeat(MANY)) + &"#[test] fn x() {} ".repeat(MANY),
    ];
    for text in &rust {
        assert!(size(&find::rust_tests(text)) < 5_000_000);
    }
    let python = format!("class Test{}:\n", "a".repeat(MANY)) + &" def test_a(): 'x\n".repeat(MANY);
    assert!(size(&find::python_tests(&python)) < 5_000_000);
    assert!(find::go_tests(&"func TestA(t *testing.T) { '".repeat(MANY)).len() == 1);

    // What comes before the limit is there.
    let tests = find::script_tests(r#"it("first", () => {}); describe("a", () => it("b"));"#);
    assert_eq!(tests.len(), 2);
}

#[test]
fn go_tests_are_found_without_the_ones_go_does_not_run() {
    let text = "package a\n/*\nfunc TestNo(t *testing.T) {}\n*/\nfunc TestMain(m *testing.M) {}\nfunc TestAdds(t *testing.T) {}\nfunc Testing(t int) {}\nfunc (s S) TestIn() {}\nfunc FuzzIt(f *testing.F) {}\nfunc Test_x(t *testing.T) {}\n";
    assert_eq!(
        names(&find::go_tests(text)),
        named(&[("TestAdds", 6), ("FuzzIt", 9), ("Test_x", 10)])
    );
}

#[test]
fn rust_tests_are_found_in_their_modules() {
    let text = r##"
fn life<'a>(x: &'a str) -> char { '}' }
const TEXT: &str = r#"#[test] fn no() {}"#;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adds() { let open = "{"; }
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    pub(crate) async fn waits() {}
    fn helper() {}
    mod deeper {
        #[test] fn deep() {}
    }
    #[test]
    fn last() {}
}
"##;
    assert_eq!(
        names(&find::rust_tests(text)),
        named(&[
            ("tests > adds", 8),
            ("tests > waits", 11),
            ("tests > deeper > deep", 14),
            ("tests > last", 17),
        ])
    );
}

#[test]
fn a_rust_file_is_found_where_its_mod_line_puts_it() {
    let test = "#[test] fn works() {}";
    let project = Project::new(&[
        ("core/Cargo.toml", "[package]\nname = \"core\"\n"),
        (
            "core/src/lib.rs",
            "mod a; pub mod b; #[cfg(test)] #[path = \"odd_tests.rs\"] mod tests;",
        ),
        ("core/src/a.rs", "mod inner;"),
        ("core/src/a/inner.rs", test),
        ("core/src/b/mod.rs", test),
        ("core/src/odd_tests.rs", test),
        ("core/src/forgotten.rs", test),
        ("core/src/bin/tool/main.rs", "mod part;"),
        ("core/src/bin/tool/part.rs", test),
        ("core/tests/whole.rs", test),
        ("core/target/debug/x/Cargo.toml", "[package]"),
    ]);
    let group = project.group("cargo:core");
    let found: Vec<_> = group
        .files
        .iter()
        .map(|file| {
            let target = file.cargo().unwrap();
            (
                file.path.as_str(),
                target.kind.clone(),
                target.module.join("::"),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("core/src/a/inner.rs", TargetKind::Lib, "a::inner".into()),
            ("core/src/b/mod.rs", TargetKind::Lib, "b".into()),
            (
                "core/src/bin/tool/part.rs",
                TargetKind::Bin("tool".into()),
                "part".into()
            ),
            ("core/src/odd_tests.rs", TargetKind::Lib, "tests".into()),
            (
                "core/tests/whole.rs",
                TargetKind::Test("whole".into()),
                String::new()
            ),
        ]
    );
}

#[test]
fn each_file_goes_to_the_tool_that_runs_it() {
    let vitest = "import { test } from 'vitest'; test('a', () => {});";
    let node = "import { test } from 'node:test'; test('a', () => {});";
    let project = Project::new(&[
        ("package.json", r#"{"devDependencies":{"vitest":"4"}}"#),
        ("src/a.test.ts", vitest),
        ("scripts/b.test.mjs", node),
        ("test/c.js", node),
        ("test/helper.js", "export const test = 1;"),
        (
            "e2e/page.spec.ts",
            "import { test } from '@playwright/test'; test('a', () => {});",
        ),
        ("app/package.json", r#"{"scripts":{"test":"jest --ci"}}"#),
        ("app/__tests__/d.js", "test('a', () => {});"),
        ("node_modules/x/x.test.js", vitest),
        (".hidden/x.test.js", vitest),
        ("service/go.mod", "module example.com/s\n"),
        (
            "service/in/a_test.go",
            "package in\nfunc TestA(t *testing.T) {}\n",
        ),
        ("loose_test.go", "package x\nfunc TestA(t *testing.T) {}\n"),
        ("py/pyproject.toml", ""),
        ("py/tests/test_a.py", "def test_a(): pass\n"),
        ("py/tests/test_empty.py", "x = 1\n"),
    ]);
    let found: Vec<_> = project
        .find()
        .groups
        .into_iter()
        .map(|group| {
            let files: Vec<_> = group.files.into_iter().map(|file| file.path).collect();
            (group.id, files.join(" "))
        })
        .collect();
    let expected = [
        ("vitest:", "src/a.test.ts"),
        ("node:", "scripts/b.test.mjs test/c.js"),
        ("playwright:", "e2e/page.spec.ts"),
        ("jest:app", "app/__tests__/d.js"),
        ("pytest:py", "py/tests/test_a.py"),
        ("go:service", "service/in/a_test.go"),
    ];
    assert_eq!(
        found,
        expected.map(|(id, files)| (id.to_string(), files.to_string()))
    );
}

// --------------------------------------------------------------------- the command

fn choose(path: &str, tests: Option<&[&[&str]]>) -> Chosen {
    Chosen {
        path: path.to_string(),
        tests: tests.map(|tests| tests.iter().map(|name| name.join("\n")).collect()),
    }
}

fn args(project: &Project, group: &str, chosen: Option<Vec<Chosen>>) -> Vec<String> {
    args_where(project, group, chosen, false)
}

fn args_where(
    project: &Project,
    group: &str,
    chosen: Option<Vec<Chosen>>,
    cannot_end_others: bool,
) -> Vec<String> {
    let mut group = project.group(group);
    let selection = Selection::new(&mut group, chosen).unwrap();
    let reports = ReportDir::new().unwrap();
    let host = plan::Host {
        report_dir: reports.path(),
        search_path: std::env::var_os("PATH").unwrap_or_default(),
        room: plan::MAX_ARGUMENT_CHARS,
        cannot_end_others,
    };
    let plan = plan::plan(&project.0, &group, &selection, &host).unwrap();
    let place = |text: String| {
        text.replace(&*reports.path().to_string_lossy(), "REPORT")
            .replace(&*project.0.to_string_lossy(), "ROOT")
            .replace('\\', "/")
    };
    plan.args
        .into_iter()
        .map(|arg| place(arg.to_string_lossy().into_owned()))
        .collect()
}

#[test]
fn a_chosen_test_is_run_by_its_full_name() {
    let project = Project::new(&[
        ("package.json", r#"{"devDependencies":{"vitest":"4"}}"#),
        ("node_modules/vitest/vitest.mjs", ""),
        (
            "a.test.js",
            "describe('sum', () => { it('is 2 (really)', f); it.each(x)('each %i', f); });",
        ),
    ]);
    if plan_needs("node") {
        return;
    }
    let args = args(
        &project,
        "vitest:",
        Some(vec![choose(
            "a.test.js",
            Some(&[&["sum", "is 2 (really)"], &["sum", "each %i"]]),
        )]),
    );
    // Windows' own `\` is a `/` in here, as is the one in front of a bracket.
    assert_eq!(
        args,
        [
            "ROOT/node_modules/vitest/vitest.mjs",
            "run",
            "--reporter=json",
            "--outputFile=REPORT/report.json",
            "--testNamePattern=^(?:sum each .*|sum is 2 /(really/))$",
            "ROOT/a.test.js",
        ]
    );
}

#[test]
fn node_gets_the_title_alone_too_and_the_test_around_a_subtest() {
    let project = Project::new(&[
        ("package.json", "{}"),
        (
            "a.test.mjs",
            "import { describe, it, test } from 'node:test'; describe('sum', () => { it('adds', f); }); test('outer', f);",
        ),
    ]);
    if plan_needs("node") {
        return;
    }
    let pattern = |name: &[&str]| {
        let chosen = Some(vec![choose("a.test.mjs", Some(&[name]))]);
        args(&project, "node:", chosen)
            .into_iter()
            .find_map(|arg| arg.strip_prefix("--test-name-pattern=").map(str::to_string))
            .unwrap()
    };
    assert_eq!(pattern(&["sum", "adds"]), "^(?:adds|sum adds)$");
    assert_eq!(pattern(&["outer", "inner"]), "^(?:outer)$");
}

#[test]
fn cargo_gets_the_targets_and_names_of_what_was_chosen() {
    let project = Project::new(&[
        ("Cargo.toml", "[package]\nname = \"x\"\n"),
        ("src/lib.rs", "mod a; #[test] fn top() {}"),
        (
            "src/a.rs",
            "mod tests { #[test] fn one() {} #[test] fn two() {} }",
        ),
        ("tests/it.rs", "#[test] fn outside() {}"),
    ]);
    if plan_needs("cargo") {
        return;
    }
    assert_eq!(
        args(&project, "cargo:", None),
        ["test", "--no-fail-fast", "--tests"]
    );
    assert_eq!(
        args(
            &project,
            "cargo:",
            Some(vec![choose("src/a.rs", Some(&[&["tests", "two"]]))])
        ),
        [
            "test",
            "--no-fail-fast",
            "--lib",
            "--",
            "--exact",
            "a::tests::two"
        ]
    );
    assert_eq!(
        args(&project, "cargo:", Some(vec![choose("tests/it.rs", None)])),
        ["test", "--no-fail-fast", "--test=it"]
    );
    // A name from elsewhere is no option for Cargo or the test program.
    assert_eq!(
        args(
            &project,
            "cargo:",
            Some(vec![choose("src/a.rs", Some(&[&["--nocapture"]]))])
        ),
        ["test", "--no-fail-fast", "--lib"]
    );
}

/// A cloned project can name its files as it likes.
#[test]
fn a_file_that_is_named_like_an_option_is_none() {
    let project = Project::new(&[
        ("vi/package.json", r#"{"scripts":{"test":"vitest"}}"#),
        ("vi/node_modules/vitest/vitest.mjs", ""),
        ("vi/--config=x.test.js", "it('a', f);"),
        ("je/package.json", r#"{"scripts":{"test":"jest"}}"#),
        ("je/node_modules/jest/bin/jest.js", ""),
        ("je/--config=x.test.js", "it('a', f);"),
        ("no/package.json", "{}"),
        (
            "no/--config=x.test.js",
            "import { it } from 'node:test';\nit('a', f);",
        ),
        ("ca/Cargo.toml", "[package]\n"),
        ("ca/tests/--config=x.rs", "#[test]\nfn a() {}"),
        ("py/pytest.ini", ""),
        ("py/--config=x_test.py", "def test_a(): pass"),
        ("go/go.mod", "module m\n"),
        ("go/--config=x/a_test.go", "func TestA(t *testing.T) {}"),
    ]);
    for (group, file, needs, expected) in [
        (
            "vitest:vi",
            ".test.js",
            "node",
            "ROOT/vi/--config=x.test.js",
        ),
        ("jest:je", ".test.js", "node", "ROOT/je/--config=x.test.js"),
        ("node:no", ".test.js", "node", "ROOT/no/--config=x.test.js"),
        ("cargo:ca", ".rs", "cargo", "--test=--config=x"),
        (
            "pytest:py",
            "_test.py",
            "python3",
            "ROOT/py/--config=x_test.py",
        ),
        ("go:go", "/a_test.go", "go", "./--config=x"),
    ] {
        if plan_needs(needs) {
            continue;
        }
        let folder = group.split_once(':').unwrap().1;
        let inside = if folder == "ca" { "tests/" } else { "" };
        let path = format!("{folder}/{inside}--config=x{file}");
        let given = args(&project, group, Some(vec![choose(&path, None)]));
        let given: Vec<_> = given
            .iter()
            .filter(|arg| arg.contains("--config=x"))
            .collect();
        assert_eq!(given, [expected], "{group}");
    }
}

/// An agent's run on macOS and Linux.
#[test]
fn where_processes_cannot_be_ended_none_are_started() {
    if plan_needs("node") {
        return;
    }
    let project = Project::new(&[
        ("vi/package.json", r#"{"scripts":{"test":"vitest"}}"#),
        ("vi/node_modules/vitest/vitest.mjs", ""),
        ("vi/a.test.js", "it('a', () => {});"),
        ("je/package.json", r#"{"scripts":{"test":"jest"}}"#),
        ("je/node_modules/jest/bin/jest.js", ""),
        ("je/a.test.js", "it('a', () => {});"),
    ]);
    for (group, option) in [("vitest:vi", "--pool=threads"), ("jest:je", "--runInBand")] {
        let has = |cannot: bool| {
            let args = args_where(&project, group, None, cannot);
            args.iter().any(|arg| arg == option)
        };
        assert!(has(true) && !has(false), "{group}");
    }
}

/// True, with a note, where this computer lacks the program.
fn plan_needs(program: &str) -> bool {
    let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    let has = std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(&name).is_file()));
    if !has {
        eprintln!("left out: there is no {program} here");
    }
    !has
}

#[test]
fn only_what_was_found_can_be_chosen() {
    let project = Project::new(&[
        ("Cargo.toml", "[package]\n"),
        ("src/lib.rs", "#[test] fn a() {}"),
    ]);
    let mut group = project.group("cargo:");
    let elsewhere = Some(vec![choose("../other.rs", None)]);
    assert!(Selection::new(&mut group, elsewhere).is_err());
    assert!(Selection::new(&mut group, Some(Vec::new())).is_err());
}

#[test]
fn node_gets_the_flags_of_the_projects_own_scripts() {
    let project = Project::new(&[(
        "package.json",
        r#"{"scripts":{"lint":"node lint.js","test":"tsc && node --import tsx --env-file=.env --test --test-concurrency=1 'test/*.ts'"}}"#,
    )]);
    assert_eq!(
        plan::node_flags_of(&project.0),
        ["--import", "tsx", "--env-file=.env"]
    );
}

// ----------------------------------------------------------------------- the reports

#[test]
fn a_vitest_report_gives_results_places_and_broken_files() {
    let project = Project::new(&[
        ("package.json", r#"{"devDependencies":{"vitest":"4"}}"#),
        (
            "sum.test.js",
            "describe('sum', () => {\n it('adds', f);\n it('fails (really)', f);\n it.skip('later', f);\n});\ntest.each([1, 2])('each %i', f);\n",
        ),
        ("broken.test.js", "import './missing.js';\ntest('x', f);\n"),
    ]);
    let root = project.0.to_string_lossy().replace('\\', "/");
    let report = serde_json::json!({ "testResults": [
        { "name": format!("{root}/broken.test.js"), "status": "failed", "assertionResults": [],
          "message": format!("Cannot find module './missing.js' imported from {root}/broken.test.js:1:1") },
        { "name": format!("{root}/sum.test.js"), "status": "failed", "message": "", "assertionResults": [
            { "ancestorTitles": ["sum"], "title": "adds", "status": "passed", "duration": 3.5, "failureMessages": [] },
            { "ancestorTitles": ["sum"], "title": "fails (really)", "status": "failed", "duration": 1,
              "failureMessages": [format!("AssertionError: \u{1b}[31mexpected 2 to be 3\u{1b}[39m\n    at helper ({root}/node_modules/x/x.js:1:2)\n    at {root}/sum.test.js:3:19\n    at file:///elsewhere/run.js:302:11")] },
            { "ancestorTitles": ["sum"], "title": "later", "status": "skipped", "failureMessages": [] },
            { "ancestorTitles": [], "title": "each 1", "status": "passed", "duration": 1, "failureMessages": [] },
            { "ancestorTitles": [], "title": "each 2", "status": "failed", "duration": 2, "failureMessages": ["no"] },
            { "ancestorTitles": ["made"], "title": "in a loop", "status": "passed", "failureMessages": [] },
        ] },
    ] })
    .to_string();
    let mut group = project.group("vitest:");
    let files = project.report(&mut group, Some(&report), "", "");

    let adds = result(&files, "sum.test.js", &["sum", "adds"]);
    assert_eq!(
        (adds.outcome, adds.duration_ms),
        (Outcome::Passed, Some(3.5))
    );
    let fails = result(&files, "sum.test.js", &["sum", "fails (really)"]);
    let failure = fails.failure.as_ref().unwrap();
    // Without the lines of the stack that are in packages.
    assert!(
        failure
            .message
            .starts_with("AssertionError: expected 2 to be 3\n    at "),
        "{failure:?}"
    );
    assert!(!failure.message.contains("node_modules"), "{failure:?}");
    assert_eq!(failure.place, place("sum.test.js", 3));
    assert_eq!(
        result(&files, "sum.test.js", &["sum", "later"]).outcome,
        Outcome::Skipped
    );
    let each = result(&files, "sum.test.js", &["each %i"]);
    assert_eq!(
        (each.outcome, each.duration_ms),
        (Outcome::Failed, Some(3.0))
    );
    assert_eq!(each.failure.as_ref().unwrap().message, "each 2\nno");
    // Only the tool knew this one.
    assert_eq!(
        result(&files, "sum.test.js", &["made", "in a loop"]).outcome,
        Outcome::Passed
    );
    assert!(group.files[1]
        .tests
        .iter()
        .any(|test| test.name == ["made", "in a loop"]));

    let broken = &files[0];
    assert_eq!(
        broken.failure.as_ref().unwrap().place,
        place("broken.test.js", 1)
    );
    assert_eq!(
        result(&files, "broken.test.js", &["x"]).outcome,
        Outcome::NotRun
    );
}

#[test]
fn what_a_name_pattern_leaves_out_is_no_result() {
    let project = Project::new(&[
        ("package.json", r#"{"devDependencies":{"jest":"30"}}"#),
        ("a.test.js", "test('a', f);\ntest('b', f);\n"),
    ]);
    let root = project.0.to_string_lossy().replace('\\', "/");
    let report = serde_json::json!({ "testResults": [
        { "name": format!("{root}/a.test.js"), "status": "passed", "message": "", "assertionResults": [
            { "ancestorTitles": [], "title": "a", "status": "passed", "failureMessages": [] },
            { "ancestorTitles": [], "title": "b", "status": "pending", "failureMessages": [] },
        ] },
    ] })
    .to_string();
    let mut group = project.group("jest:");
    let only_a = Some(vec![choose("a.test.js", Some(&[&["a"]]))]);
    let selection = Selection::new(&mut group, only_a).unwrap();
    let parsed = parse(&project.0, &group, &selection, &[one(&report)], "", "");
    let files = merge(&mut group, &selection, parsed);
    let ids: Vec<_> = files[0].tests.keys().cloned().collect();
    assert_eq!(ids, ["a"]);
}

#[test]
fn a_cargo_run_is_read_from_its_output() {
    let project = Project::new(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"core\"]\n"),
        ("core/Cargo.toml", "[package]\nname = \"core\"\n"),
        (
            "core/src/lib.rs",
            "mod tests {\n #[test] fn adds() {}\n #[test] fn wrong() {}\n #[test] fn err() {}\n #[test] fn must_panic() {}\n #[test] fn slow() {}\n #[test] fn cases() {}\n}\n",
        ),
        ("core/tests/it.rs", "#[test]\nfn adds() {}\n#[test]\nfn elsewhere() {}\n"),
    ]);
    let stderr = "   Compiling core v0.1.0\n    Finished `test` profile\n     Running unittests src/lib.rs (target/debug/deps/core-1a)\nerror: test failed, to rerun pass `--lib`\n     Running tests/it.rs (target/debug/deps/it-2b)\n";
    let stdout = "
running 7 tests
test tests::slow ... ignored, takes long
test tests::adds ... ok
test tests::err ... FAILED
test tests::must_panic - should panic ... FAILED
test tests::wrong ... FAILED
test tests::cases::case_1 ... ok
test tests::cases::case_2 ... ok

failures:

---- tests::err stdout ----
Error: \"nope\"

---- tests::must_panic stdout ----
note: test did not panic as expected at core/src/lib.rs:5:8
---- tests::wrong stdout ----
hello

thread 'tests::wrong' (818215) panicked at core/src/lib.rs:3:9:
assertion `left == right` failed: sum
  left: 2
 right: 3


failures:
    tests::err
    tests::must_panic
    tests::wrong

test result: FAILED. 1 passed; 3 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s


running 2 tests
test adds ... FAILED
test generated ... ok

failures:

---- adds stdout ----

thread 'adds' (818217) panicked at core/tests/it.rs:2:16:
out


failures:
    adds

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
";
    let mut group = project.group("cargo:core");
    let files = project.report(&mut group, None, stdout, stderr);
    let lib = |name: &str| result(&files, "core/src/lib.rs", &["tests", name]);
    assert_eq!(lib("adds").outcome, Outcome::Passed);
    assert_eq!(lib("slow").outcome, Outcome::Skipped);
    assert_eq!(lib("cases").outcome, Outcome::Passed);
    let wrong = lib("wrong").failure.as_ref().unwrap();
    assert!(wrong.message.starts_with("hello"), "{wrong:?}");
    assert_eq!(wrong.place, place("core/src/lib.rs", 3));
    let must_panic = lib("must_panic").failure.as_ref().unwrap();
    assert_eq!(must_panic.place, place("core/src/lib.rs", 5));
    let err = lib("err").failure.as_ref().unwrap();
    assert_eq!(
        (err.message.as_str(), &err.place),
        ("Error: \"nope\"", &None)
    );

    let outside = result(&files, "core/tests/it.rs", &["adds"]);
    assert_eq!(
        outside.failure.as_ref().unwrap().place,
        place("core/tests/it.rs", 2)
    );
    assert_eq!(
        result(&files, "core/tests/it.rs", &["elsewhere"]).outcome,
        Outcome::NotRun
    );
    assert_eq!(
        result(&files, "core/tests/it.rs", &["generated"]).outcome,
        Outcome::Passed
    );
}

#[test]
fn a_pytest_report_gives_classes_values_and_broken_files() {
    let project = Project::new(&[
        ("tests/helper.py", "def boom():\n    raise ValueError('deep')\n"),
        (
            "tests/test_a.py",
            "def test_deep():\n    boom()\n\ndef test_each(n):\n    assert n\n\nclass TestGroup:\n    def test_in(self):\n        pass\n",
        ),
        ("tests/test_broken.py", "import nothing\ndef test_x(): pass\n"),
    ]);
    let report = r#"<?xml version="1.0" encoding="utf-8"?><testsuites><testsuite name="pytest">
<testcase classname="" name="tests.test_broken" file="tests/test_broken.py" time="0.000"><error message="collection failure">ImportError while importing test module.
tests/test_broken.py:1: in &lt;module&gt;
    import nothing
E   ModuleNotFoundError: No module named 'nothing'</error></testcase>
<testcase classname="tests.test_a" name="test_deep" file="tests/test_a.py" line="0" time="0.5"><failure message="ValueError: deep">def test_deep():
&gt;       boom()

tests/test_a.py:2:
_ _ _ _
tests/helper.py:2: ValueError</failure></testcase>
<testcase classname="tests.test_a" name="test_each[1-a]" file="tests/test_a.py" line="3" time="0.001" />
<testcase classname="tests.test_a" name="test_each[0-b]" file="tests/test_a.py" line="3" time="0.001"><failure message="assert 0">assert 0</failure></testcase>
<testcase classname="tests.test_a.TestGroup" name="test_in" file="tests/test_a.py" line="7" time="0.001"><skipped type="pytest.skip" message="later">why</skipped></testcase>
</testsuite></testsuites>"#;
    let mut group = project.group("pytest:");
    let files = project.report(&mut group, Some(report), "", "");
    let deep = result(&files, "tests/test_a.py", &["test_deep"]);
    assert_eq!(deep.duration_ms, Some(500.0));
    let failure = deep.failure.as_ref().unwrap();
    assert!(failure.message.contains(">       boom()"), "{failure:?}");
    assert_eq!(failure.place, place("tests/test_a.py", 2));
    let each = result(&files, "tests/test_a.py", &["test_each"]);
    assert_eq!(each.outcome, Outcome::Failed);
    assert_eq!(each.failure.as_ref().unwrap().message, "0-b\nassert 0");
    assert_eq!(
        result(&files, "tests/test_a.py", &["TestGroup", "test_in"]).outcome,
        Outcome::Skipped
    );
    let broken = files
        .iter()
        .find(|file| file.path == "tests/test_broken.py")
        .unwrap();
    assert_eq!(
        broken.failure.as_ref().unwrap().place,
        place("tests/test_broken.py", 1)
    );
}

#[test]
fn a_go_report_gives_logs_panics_and_builds_that_failed() {
    let project = Project::new(&[
        ("go.mod", "module example.com/sample\n\ngo 1.26\n"),
        ("a_test.go", "package sample\nfunc TestAdds(t *testing.T) {}\nfunc TestWrong(t *testing.T) {}\nfunc TestTable(t *testing.T) {}\nfunc TestLater(t *testing.T) {}\n"),
        ("inner/p_test.go", "package inner\n\nfunc TestPanics(t *testing.T) {}\n"),
        ("broken/b_test.go", "package broken\n\nfunc TestX(t *testing.T) {}\n"),
    ]);
    let panics = project.0.join("inner").join("p_test.go");
    let event = |package: &str, test: Option<&str>, action: &str, output: Option<&str>| {
        let mut event = serde_json::json!({
            "Action": action, "Package": format!("example.com/sample{package}"), "Elapsed": 0.25
        });
        if let Some(test) = test {
            event["Test"] = test.into();
        }
        if let Some(output) = output {
            event["Output"] = output.into();
        }
        event.to_string()
    };
    let stdout = [
        r##"{"ImportPath":"example.com/sample/broken [example.com/sample/broken.test]","Action":"build-output","Output":"# example.com/sample/broken [example.com/sample/broken.test]\n"}"##.to_string(),
        r#"{"ImportPath":"example.com/sample/broken [example.com/sample/broken.test]","Action":"build-output","Output":"broken/b_test.go:3:28: undefined: undefined\n"}"#.to_string(),
        event("/broken", None, "output", Some("FAIL\texample.com/sample/broken [build failed]\n")),
        event("/broken", None, "fail", None),
        event("", Some("TestAdds"), "pass", None),
        event("", Some("TestWrong"), "output", Some("=== RUN   TestWrong\n")),
        event("", Some("TestWrong"), "output", Some("    a_test.go:1: hello\n")),
        event("", Some("TestWrong"), "output", Some("    a_test.go:3: got 3\n")),
        event("", Some("TestWrong"), "fail", None),
        event("", Some("TestTable/one"), "pass", None),
        event("", Some("TestTable/two"), "output", Some("    a_test.go:4: bad two\n")),
        event("", Some("TestTable/two"), "fail", None),
        event("", Some("TestTable"), "fail", None),
        event("", Some("TestLater"), "skip", None),
        event("", None, "fail", None),
        event("/inner", Some("TestPanics"), "output", Some("panic: assignment to entry in nil map\n")),
        event("/inner", Some("TestPanics"), "output", Some("\t/usr/lib/go/src/testing/testing.go:1974 +0x232\n")),
        event("/inner", Some("TestPanics"), "output", Some(&format!("\t{}:3 +0x28\n", panics.display()))),
        event("/inner", None, "fail", None),
    ]
    .join("\n");
    let mut group = project.group("go:");
    let files = project.report(&mut group, None, &stdout, "");
    let adds = result(&files, "a_test.go", &["TestAdds"]);
    assert_eq!(
        (adds.outcome, adds.duration_ms),
        (Outcome::Passed, Some(250.0))
    );
    let wrong = result(&files, "a_test.go", &["TestWrong"]);
    assert_eq!(wrong.failure.as_ref().unwrap().place, place("a_test.go", 3));
    let table = result(&files, "a_test.go", &["TestTable"]);
    assert_eq!(table.failure.as_ref().unwrap().place, place("a_test.go", 4));
    assert_eq!(
        result(&files, "a_test.go", &["TestLater"]).outcome,
        Outcome::Skipped
    );
    // The program ended in the middle of this one.
    let panics = result(&files, "inner/p_test.go", &["TestPanics"]);
    assert_eq!(panics.outcome, Outcome::Failed);
    if cfg!(unix) {
        assert_eq!(
            panics.failure.as_ref().unwrap().place,
            place("inner/p_test.go", 3)
        );
    }
    let broken = files
        .iter()
        .find(|file| file.path == "broken/b_test.go")
        .unwrap();
    let failure = broken.failure.as_ref().unwrap();
    assert_eq!(failure.place, place("broken/b_test.go", 3));
    assert_eq!(
        result(&files, "broken/b_test.go", &["TestX"]).outcome,
        Outcome::NotRun
    );
}

// --------------------------------------------------------------------- for real

async fn run_real(project: &Project, group: &str, chosen: Option<Vec<Chosen>>) -> RunReport {
    run(
        &AppState::default(),
        &project.0,
        "a-run",
        group,
        chosen,
        crate::test_support::RecordingProjector::shared(),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn node_runs_a_file_and_then_one_of_its_tests() {
    if plan_needs("node") {
        return;
    }
    let project = Project::new(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "test/a.test.js",
            "import { describe, it } from 'node:test';\nimport assert from 'node:assert';\ndescribe('group', () => {\n  it('ok', () => {});\n  it('bad', () => {\n    assert.equal(1, 2);\n  });\n  it.skip('later', () => {});\n});\n",
        ),
        (
            "test/broken.test.js",
            "import { it } from 'node:test';\nimport './missing.js';\nit('x', () => {});\n",
        ),
        (
            "test/nested.test.js",
            "import { test } from 'node:test';\ntest('outer', async (t) => {\n  await t.test('inner', () => {});\n});\n",
        ),
        (
            "test/[id].test.js",
            "import { it } from 'node:test';\nit('x', () => {});\n",
        ),
        (
            "test/i.test.js",
            "import { it } from 'node:test';\nit('x', () => {});\n",
        ),
    ]);
    let report = run_real(&project, "node:", None).await;
    assert_eq!(report.ended, Ended::Finished, "{report:?}");
    let files = &report.files;
    let ok = result(files, "test/a.test.js", &["group", "ok"]);
    assert_eq!(ok.outcome, Outcome::Passed);
    let bad = result(files, "test/a.test.js", &["group", "bad"]);
    let failure = bad.failure.as_ref().unwrap();
    assert_eq!(failure.place, place("test/a.test.js", 6), "{failure:?}");
    let compared = failure.compared.as_ref().unwrap();
    assert_eq!((&*compared.expected, &*compared.actual), ("2", "1"));
    let later = result(files, "test/a.test.js", &["group", "later"]);
    assert_eq!(later.outcome, Outcome::Skipped);
    let broken = files
        .iter()
        .find(|file| file.path == "test/broken.test.js")
        .unwrap();
    let failure = broken.failure.as_ref().unwrap();
    assert!(failure.message.contains("missing.js"), "{failure:?}");

    let one = vec![choose("test/a.test.js", Some(&[&["group", "ok"]]))];
    let report = run_real(&project, "node:", Some(one)).await;
    assert_eq!(report.ended, Ended::Finished, "{report:?}");
    assert_eq!(report.files.len(), 1);
    let ids: Vec<_> = report.files[0].tests.keys().cloned().collect();
    assert_eq!(ids, ["group\nok"]);

    // No file says it, as it is made by a method of the test around it.
    let inner = vec![choose("test/nested.test.js", Some(&[&["outer", "inner"]]))];
    let report = run_real(&project, "node:", Some(inner)).await;
    let inner = result(&report.files, "test/nested.test.js", &["outer", "inner"]);
    assert_eq!(inner.outcome, Outcome::Passed, "{report:?}");

    // Taken for a pattern, the name would stand for the other file.
    let brackets = vec![choose("test/[id].test.js", None)];
    let report = run_real(&project, "node:", Some(brackets)).await;
    let brackets = result(&report.files, "test/[id].test.js", &["x"]);
    assert_eq!(brackets.outcome, Outcome::Passed, "{report:?}");
}

#[tokio::test]
async fn cargo_runs_a_package_and_says_when_it_does_not_build() {
    if plan_needs("cargo") {
        return;
    }
    let project = Project::new(&[
        (
            "Cargo.toml",
            "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n",
        ),
        (
            "src/lib.rs",
            "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n    #[test]\n    fn wrong() {\n        assert_eq!(1 + 1, 3);\n    }\n}\n",
        ),
        ("tests/it.rs", "#[test]\nfn outside() {}\n"),
    ]);
    let report = run_real(&project, "cargo:", None).await;
    assert_eq!(report.ended, Ended::Finished, "{report:?}");
    let files = &report.files;
    let adds = result(files, "src/lib.rs", &["tests", "adds"]);
    assert_eq!(adds.outcome, Outcome::Passed);
    let wrong = result(files, "src/lib.rs", &["tests", "wrong"]);
    assert_eq!(
        wrong.failure.as_ref().unwrap().place,
        place("src/lib.rs", 7)
    );
    let outside = result(files, "tests/it.rs", &["outside"]);
    assert_eq!(outside.outcome, Outcome::Passed);

    let one = vec![choose("src/lib.rs", Some(&[&["tests", "adds"]]))];
    let report = run_real(&project, "cargo:", Some(one)).await;
    assert_eq!(report.ended, Ended::Finished, "{report:?}");
    let ids: Vec<_> = report.files[0].tests.keys().cloned().collect();
    assert_eq!(
        (report.files.len(), ids),
        (1, vec!["tests\nadds".to_string()])
    );

    project.write("tests/it.rs", "#[test]\nfn outside() { nowhere(); }\n");
    let report = run_real(&project, "cargo:", None).await;
    assert_eq!(report.ended, Ended::Failed, "{report:?}");
    let detail = report.detail.unwrap();
    assert!(detail.contains("nowhere"), "{detail}");
}

#[tokio::test]
async fn a_run_can_be_stopped_by_its_id() {
    if plan_needs("node") {
        return;
    }
    let project = Project::new(&[
        ("package.json", "{}"),
        (
            "a.test.mjs",
            "import { it } from 'node:test';\nit('waits', () => new Promise((done) => setTimeout(done, 60000)));\n",
        ),
    ]);
    let state = AppState::default();
    let running = run(
        &state,
        &project.0,
        "mine",
        "node:",
        None,
        crate::test_support::RecordingProjector::shared(),
    );
    let stop = async {
        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let notify = state.tool_cancel.lock().unwrap().get("mine").cloned();
            if let Some(notify) = notify {
                notify.notify_waiters();
            }
        }
    };
    let report = tokio::select! {
        report = running => report.unwrap(),
        () = stop => unreachable!(),
    };
    assert_eq!(report.ended, Ended::Stopped, "{report:?}");
}

/// Ends the run with the whole tree of processes, and not only the one it started.
#[tokio::test(flavor = "multi_thread")]
async fn no_run_goes_on_after_the_app_was_closed() {
    if plan_needs("node") {
        return;
    }
    let project = Project::new(&[
        ("package.json", "{}"),
        (
            "a.test.mjs",
            "import { it } from 'node:test';\nimport { appendFileSync } from 'node:fs';\nit('goes on', () => new Promise(() => setInterval(() => appendFileSync('alive', 'x'), 50)));\n",
        ),
    ]);
    let state = std::sync::Arc::new(AppState::default());
    let (theirs, root) = (state.clone(), project.0.clone());
    let running = tokio::spawn(async move {
        let projector = crate::test_support::RecordingProjector::shared();
        run(&theirs, &root, "mine", "node:", None, projector).await
    });
    let alive = || fs::metadata(project.0.join("alive")).map_or(0, |file| file.len());
    for _ in 0..200 {
        if alive() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(alive() > 0, "the test never started");

    state.running_commands.end_all_for_quit();
    state.running_commands.wait_for_all_to_end();
    let before = alive();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(alive(), before);
    let report = running.await.unwrap().unwrap();
    assert_eq!(report.ended, Ended::Stopped, "{report:?}");
}

#[tokio::test]
async fn a_run_that_is_still_looking_for_its_tests_ends_with_the_app_too() {
    if plan_needs("node") {
        return;
    }
    let project = Project::new(&[
        ("package.json", "{}"),
        (
            "a.test.mjs",
            "import { it } from 'node:test';\nit('waits', () => new Promise((done) => setTimeout(done, 60000)));\n",
        ),
    ]);
    let state = AppState::default();
    let projector = crate::test_support::RecordingProjector::shared();
    let running = run(&state, &project.0, "mine", "node:", None, projector);
    let report = tokio::join!(running, async { state.running_commands.end_all_for_quit() }).0;
    assert_eq!(report.unwrap().ended, Ended::Stopped);
}

// -------------------------------------------------------------------- for agents

fn ids_in(known: &for_agents::Known) -> Vec<String> {
    let mut ids = Vec::new();
    for group in &known.list.groups {
        ids.push(for_agents::group_id(group));
        for file in &group.files {
            ids.push(for_agents::file_id(group, file));
            ids.extend(
                file.tests
                    .iter()
                    .map(|test| for_agents::test_id(group, file, test)),
            );
        }
    }
    ids
}

#[test]
fn an_id_leads_to_the_same_test_as_long_as_its_name_stays() {
    let project = Project::new(&[
        ("package.json", r#"{"scripts":{"test":"vitest"}}"#),
        ("a.test.js", "it('one', () => {});\nit('two', () => {});"),
        ("b.test.js", "it('one', () => {});"),
    ]);
    let known = for_agents::look(&project.0);
    let before = ids_in(&known);
    assert_eq!(before.iter().collect::<BTreeSet<_>>().len(), 6);

    project.write(
        "a.test.js",
        "\n\nit('two', () => {});\nit('new', () => {});",
    );
    project.write("0.test.js", "it('one', () => {});");
    let known = for_agents::look(&project.0);
    let after = ids_in(&known);
    let gone: Vec<_> = before.iter().filter(|id| !after.contains(id)).collect();
    assert_eq!(gone, [&before[2]], "only the one that was renamed");
    assert_eq!(
        known.orders(&[before[3].clone(), before[2].clone()]).err(),
        Some(vec![before[2].clone()])
    );
}

/// Nothing that a model could make up is taken for a path, a name or an option.
#[test]
fn only_an_id_of_the_list_can_be_ordered() {
    let project = Project::new(&[
        ("package.json", r#"{"scripts":{"test":"vitest"}}"#),
        ("--config=x.test.js", "it('one', () => {});"),
        ("b.test.js", "it('one', () => {});"),
    ]);
    let known = for_agents::look(&project.0);
    for made_up in [
        "",
        "ALL",
        "vitest:",
        "b.test.js",
        "../b.test.js",
        "/etc/passwd",
        "--config=x.test.js",
        "--reporter=/tmp/evil.mjs",
        "one",
        "t-000000000000",
        "g-",
        "b.test.js\none",
    ] {
        let wanted = [for_agents::ALL.to_string(), made_up.to_string()];
        let refused = known.orders(&wanted).err();
        assert_eq!(refused, Some(vec![made_up.to_string()]));
    }

    let ids = ids_in(&known);
    let size = |ids: &[String]| {
        let orders = known.orders(ids).unwrap();
        assert_eq!(orders.len(), 1);
        (orders[0].is_whole_group(), orders[0].size())
    };
    assert_eq!(size(&["all".to_string()]), (true, (2, 2)));
    assert_eq!(size(&ids[..1]), (true, (2, 2)));
    assert_eq!(size(&ids[1..2]), (false, (1, 1)));
    // A file goes before one of its tests, whichever comes first.
    assert_eq!(size(&ids[1..3]), (false, (1, 1)));
    assert_eq!(
        size(&[ids[2].clone(), ids[1].clone(), ids[0].clone()]),
        (true, (2, 2))
    );
}

fn confined(needs: &str) -> bool {
    // On Windows, Node needs the folders above the project, which only an
    // administrator can open. `tests/windows_commands.rs` has such a place.
    let can = crate::sandbox::sandbox_enforcement()
        == crate::sandbox::SandboxEnforcement::OsEnforced
        && !cfg!(windows);
    // Not each folder of `PATH` is open there.
    let place = std::env::temp_dir().canonicalize().unwrap();
    let paths = crate::workspace_shell::ConfinedProgram::new(&place, &place)
        .map_or_else(|_| Default::default(), |program| program.search_path());
    let name = format!("{needs}{}", std::env::consts::EXE_SUFFIX);
    can && std::env::split_paths(&paths).any(|dir| dir.join(&name).is_file())
}

const A_MINUTE: Duration = Duration::from_secs(60);

async fn run_for_agent(project: &Project, ids: &[String], limit: Duration) -> RunReport {
    let known = for_agents::look(&project.0);
    let mut orders = known.orders(ids).unwrap();
    assert_eq!(orders.len(), 1);
    let ran = for_agents::run(&project.0, orders.remove(0), limit).await;
    ran.unwrap().report
}

#[tokio::test]
async fn an_agents_run_has_results_but_reaches_nothing_outside_of_the_project() {
    if !confined("node") {
        return;
    }
    let outside = Project::new(&[("secret.txt", "the secret")]);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let test = r#"import { it } from "node:test";
import assert from "node:assert";
import { readFileSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
it("works", () => writeFileSync("made.txt", "x"));
it("reads", () => readFileSync("OUTSIDE/secret.txt"));
it("writes", () => writeFileSync("OUTSIDE/made.txt", "x"));
it("connects", (t, done) => { connect(PORT, "127.0.0.1", () => done()).on("error", done); });
it("has no key", () => assert.equal(process.env.LM_TEST_KEY, undefined));
"#;
    let test = test
        .replace("OUTSIDE", &outside.0.to_string_lossy())
        .replace("PORT", &listener.local_addr().unwrap().port().to_string());
    let project = Project::new(&[
        ("package.json", r#"{"type":"module"}"#),
        ("--test-reporter=x.test.js", &test),
    ]);
    std::env::set_var("LM_TEST_KEY", "a key");
    let report = run_for_agent(&project, &["all".to_string()], A_MINUTE).await;
    assert_eq!(report.ended, Ended::Finished, "{report:?}");
    let of = |name: &str| result(&report.files, "--test-reporter=x.test.js", &[name]);
    assert_eq!(of("works").outcome, Outcome::Passed, "{report:?}");
    assert_eq!(of("has no key").outcome, Outcome::Passed, "{report:?}");
    for closed in ["reads", "writes", "connects"] {
        let test = of(closed);
        assert_eq!(test.outcome, Outcome::Failed, "{closed}");
        let message = &test.failure.as_ref().unwrap().message;
        assert!(
            message.contains("EACCES") || message.contains("EPERM"),
            "{closed}: {message}"
        );
    }
    assert!(project.0.join("made.txt").exists());
    assert!(!outside.0.join("made.txt").exists());
}

/// The project's code can write its own report, but not have us read for it what it
/// cannot read itself.
#[cfg(unix)]
#[tokio::test]
async fn a_report_that_leads_elsewhere_is_not_read() {
    if !confined("node") {
        return;
    }
    let line = r#"{"name":["stolen"],"suite":false,"inner":false,"file":"a.test.js","line":1,"ms":1,"passed":false,"skipped":false,"message":"the secret"}"#;
    let outside = Project::new(&[("report.jsonl", line)]);
    for swap in [
        // The report itself, or the folder that it is in.
        "fs.rmSync(report, { force: true }); fs.symlinkSync(OUTSIDE + '/report.jsonl', report);",
        "const folder = path.dirname(report); fs.renameSync(folder, folder + '-old'); fs.symlinkSync(OUTSIDE, folder);",
    ] {
        let test = format!(
            "const {{ it }} = require('node:test');\nconst fs = require('node:fs');\nconst path = require('node:path');\nconst OUTSIDE = {:?};\nconst report = path.join(process.env.TMPDIR, 'report.jsonl');\nprocess.on('exit', () => {{ {swap} }});\nit('a', () => {{}});\n",
            outside.0.to_string_lossy()
        );
        let project = Project::new(&[("package.json", "{}"), ("a.test.js", &test)]);
        let report = run_for_agent(&project, &["all".to_string()], A_MINUTE).await;
        assert!(!format!("{report:?}").contains("the secret"), "{report:?}");
    }
}

#[tokio::test]
async fn an_agents_run_ends_at_its_limit_with_everything_it_started() {
    if !confined("node") {
        return;
    }
    let project = Project::new(&[
        ("package.json", "{}"),
        (
            "a.test.js",
            "const { it } = require('node:test');\nconst { appendFileSync } = require('node:fs');\nit('goes on', () => new Promise(() => setInterval(() => appendFileSync('alive', 'x'), 50)));\n",
        ),
    ]);
    let limit = Duration::from_secs(3);
    let report = run_for_agent(&project, &["all".to_string()], limit).await;
    assert_eq!(report.ended, Ended::TimedOut, "{report:?}");
    let alive = || fs::metadata(project.0.join("alive")).map_or(0, |file| file.len());
    let before = alive();
    assert!(before > 0, "the test never started");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(alive(), before);

    // A turn that is given up does not wait for the limit.
    let known = for_agents::look(&project.0);
    let order = known.orders(&["all".to_string()]).unwrap().remove(0);
    let running = for_agents::run(&project.0, order, TIMEOUT);
    let given_up = tokio::time::timeout(Duration::from_secs(3), running).await;
    assert!(given_up.is_err());
    tokio::time::sleep(Duration::from_millis(200)).await;
    let before = alive();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(alive(), before);
}

#[test]
fn values_are_told_apart_only_where_the_tool_does() {
    let compared = |message: &str| {
        let project = Project::new(&[
            ("package.json", r#"{"scripts":{"test":"jest"}}"#),
            ("a.test.js", "it('a', () => {});"),
        ]);
        let mut group = project.group("jest:");
        let written = serde_json::json!({ "testResults": [{
            "name": project.0.join("a.test.js"),
            "status": "failed",
            "assertionResults": [{ "title": "a", "status": "failed", "failureMessages": [message] }],
        }] });
        let files = project.report(&mut group, Some(&written.to_string()), "", "");
        let failure = result(&files, "a.test.js", &["a"]).failure.clone().unwrap();
        failure
            .compared
            .map(|values| (values.expected, values.actual))
    };
    let both = |expected: &str, actual: &str| Some((expected.to_string(), actual.to_string()));
    let jest = "Error: \u{1b}[2mexpect(\u{1b}[22mreceived).toBe(expected)\n\nExpected: \u{1b}[32m3\u{1b}[39m\nReceived: \u{1b}[31m2\u{1b}[39m\n    at x";
    assert_eq!(compared(jest), both("3", "2"));
    assert_eq!(
        compared("AssertionError: expected 2 to be 3 // Object.is equality\n at a"),
        both("3", "2")
    );
    assert_eq!(
        compared("AssertionError: expected { a: 1 } to deeply equal { a: 2 }"),
        both("{ a: 2 }", "{ a: 1 }")
    );
    for neither in [
        "AssertionError: expected 2 not to be 2 // Object.is equality",
        "Expected: not 3\nReceived: 3",
        "AssertionError: expected 5 to be less than 3",
        "Error: assertion `left == right` failed\n  left: 2\n right: 3",
    ] {
        assert_eq!(compared(neither), None, "{neither}");
    }
    let long = compared(&format!("Expected: {}\nReceived: 1", "ä".repeat(600))).unwrap();
    assert_eq!(long.0.chars().count(), 501);
}

#[test]
fn a_path_out_of_the_project_is_no_place() {
    assert_eq!(below(Path::new("/a/b"), Path::new("/a/c.rs")), None);
    assert_eq!(
        below(Path::new("/a/b"), Path::new("/a/b/c/d.rs")).as_deref(),
        Some("c/d.rs")
    );
}
