//! Reads what a tool reported, and matches it with the tests that were found.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;

mod browser;
mod jvm;
mod swift;

pub(super) use swift::errors_in;

use super::{
    below, Compared, Failure, FileReport, Outcome, Place, Selection, TestCase, TestFile, TestGroup,
    TestReport, Tool, Written,
};

/// How much of one message is kept: its start, which says what was expected, and its
/// end, where some tools put the reason.
const MESSAGE_START: usize = 4_000;
const MESSAGE_END: usize = 2_000;
/// After this many failures the messages get short. Nobody reads that many, and they
/// all go to the window at once.
const FULL_MESSAGES: usize = 300;
const SHORT_MESSAGE: usize = 400;
/// Characters of a value that was compared.
const MAX_VALUE: usize = 500;

/// What a tool said about one test.
#[derive(Debug)]
pub(super) struct Reported {
    /// Below the project's folder. Without it, the name has to do.
    file: Option<String>,
    /// For Cargo: the file that the program with this test starts from.
    target: Option<String>,
    name: Vec<String>,
    outcome: Outcome,
    duration_ms: Option<f64>,
    line: Option<u32>,
    message: Option<String>,
    place: Option<Place>,
    /// Where the tool gives the two values apart from its message.
    compared: Option<Compared>,
}

#[derive(Debug, Default)]
pub(super) struct Parsed {
    tests: Vec<Reported>,
    /// Files that do not work as a whole.
    files: Vec<(String, Failure)>,
    /// What went wrong in no file and no test.
    pub problems: Vec<String>,
    /// The command that gets a browser which tests needed and did not find.
    pub install: Option<&'static str>,
}

pub(super) fn parse(
    root: &Path,
    group: &TestGroup,
    selection: &Selection,
    written: &[Written],
    stdout: &str,
    stderr: &str,
) -> Parsed {
    let dir = match group.folder.as_str() {
        "" => root.to_path_buf(),
        folder => root.join(folder),
    };
    let places = Places { root, dir: &dir };
    let text = written.first().map_or("", |written| &written.text);
    match group.tool {
        Tool::Vitest | Tool::Jest => places.scripts(text),
        Tool::Node => places.node(text),
        Tool::Pytest => places.pytest(text),
        Tool::Cargo => places.cargo(stdout, stderr),
        Tool::Go => places.go(stdout, group),
        Tool::Playwright => places.playwright(text),
        Tool::Cypress => places.cypress(text),
        Tool::Gradle => places.gradle(written, stdout, stderr, group),
        Tool::Swift => places.swift(written, stdout, stderr, group, selection),
        Tool::Xcode => places.xcode(text, group),
    }
}

pub(super) fn without_colors(text: &str) -> String {
    static COLORS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("\x1b\\[[0-9;?]*[ -/]*[@-~]").expect("valid pattern"));
    COLORS.replace_all(text, "").into_owned()
}

fn message(text: &str) -> String {
    let text = without_colors(text);
    let text = text.trim_matches(['\n', '\r', ' ']);
    if text.len() <= MESSAGE_START + MESSAGE_END {
        return text.to_string();
    }
    let mut start = MESSAGE_START;
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = text.len() - MESSAGE_END;
    while !text.is_char_boundary(end) {
        end += 1;
    }
    format!("{}\n…\n{}", &text[..start], &text[end..])
}

impl Failure {
    /// Of a file that does not work, where nothing was compared yet.
    fn of_file(message: String, place: Option<Place>) -> Self {
        Self {
            message,
            place,
            compared: None,
        }
    }
}

/// The two values that a message names, if it says which one was expected. Many only
/// put them side by side, as `assert_eq!` and pytest do.
fn compared_in(text: &str) -> Option<Compared> {
    // Jest, and Vitest's `toBe`, `toEqual` and `toStrictEqual`.
    static PATTERNS: LazyLock<[Regex; 6]> = LazyLock::new(|| {
        [
            r"(?m)^\s*Expected(?: [a-z]+)?: +(?<expected>.+)\n\s*Received(?: [a-z]+)?: +(?<actual>.+)$",
            r"(?m)^(?:AssertionError: )?expected (?<actual>.+) to be (?<expected>.+) // Object\.is equality$",
            // Cypress has it without the word.
            r"(?m)^(?:AssertionError: )?(?:Timed out retrying after \d+ms: )?expected (?<actual>.+) to (?:(?:deeply|strictly) )?equal (?<expected>.+)$",
            // JUnit 4 and 5, `kotlin.test`, and Truth and AssertJ.
            r"expected: ?<(?<expected>[^\n]*)> but was: ?<(?<actual>[^\n]*)>",
            r"(?m)Expected <(?<expected>.*)>, actual <(?<actual>.*)>\.?",
            r"(?m)^\s*expected\s*: (?<expected>.+)\n\s*but was\s*: (?<actual>.+)$",
        ]
        .map(|pattern| Regex::new(pattern).expect("valid pattern"))
    });
    let found = PATTERNS.iter().find_map(|pattern| pattern.captures(text))?;
    // Then the two should have been different.
    if found["actual"].ends_with(" not") || found["expected"].starts_with("not ") {
        return None;
    }
    Some(Compared {
        expected: value(&found["expected"]),
        actual: value(&found["actual"]),
    })
}

fn value(text: &str) -> String {
    let text = text.trim();
    match text.char_indices().nth(MAX_VALUE) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// [`message`] without the part of a stack that is not the project's own code.
fn script_message(text: &str) -> String {
    let text = without_colors(text);
    let own = |line: &&str| {
        let line = line.trim_start();
        !line.starts_with("at ")
            || ![
                "node_modules",
                "node:",
                "<anonymous>)",
                "/__cypress/runner/",
            ]
            .iter()
            .any(|elsewhere| line.contains(elsewhere))
    };
    message(&text.lines().filter(own).collect::<Vec<_>>().join("\n"))
}

/// One `testcase` of the XML that JUnit started and many others write.
struct Case {
    attributes: BTreeMap<String, String>,
    outcome: Outcome,
    /// Of its failures.
    text: String,
}

impl Case {
    fn attribute(&self, name: &str) -> &str {
        self.attributes.get(name).map_or("", String::as_str)
    }

    fn milliseconds(&self) -> Option<f64> {
        let seconds = self.attribute("time").parse::<f64>().ok()?;
        Some(seconds * 1000.0)
    }
}

/// As many as can be read: the end can be missing.
fn junit_cases(written: &str) -> Vec<Case> {
    use quick_xml::events::Event;
    let mut cases = Vec::new();
    let mut reader = quick_xml::Reader::from_str(written);
    let mut case: Option<Case> = None;
    let mut in_reason = false;
    loop {
        let event = match reader.read_event() {
            Ok(Event::Eof) | Err(_) => break,
            Ok(event) => event,
        };
        let attributes = |element: &quick_xml::events::BytesStart| {
            element
                .attributes()
                .flatten()
                .map(|attribute| {
                    let value = String::from_utf8_lossy(&attribute.value).into_owned();
                    (
                        String::from_utf8_lossy(attribute.key.as_ref()).into_owned(),
                        quick_xml::escape::unescape(&value)
                            .map(|value| value.into_owned())
                            .unwrap_or(value),
                    )
                })
                .collect::<BTreeMap<_, _>>()
        };
        let is_empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(element) | Event::Empty(element) => match element.name().as_ref() {
                b"testcase" => {
                    case = Some(Case {
                        attributes: attributes(&element),
                        outcome: Outcome::Passed,
                        text: String::new(),
                    });
                    if is_empty {
                        cases.extend(case.take());
                    }
                }
                name @ (b"failure" | b"error" | b"skipped") => {
                    if let Some(case) = &mut case {
                        if name == b"skipped" {
                            case.outcome = Outcome::Skipped;
                        } else {
                            case.outcome = Outcome::Failed;
                            in_reason = !is_empty;
                            if is_empty {
                                let attributes = attributes(&element);
                                if !case.text.is_empty() {
                                    case.text.push('\n');
                                }
                                case.text
                                    .push_str(attributes.get("message").map_or("", |text| text));
                            }
                        }
                    }
                }
                _ => {}
            },
            Event::Text(text) if in_reason => {
                if let Some(case) = &mut case {
                    case.text.push_str(&String::from_utf8_lossy(&text));
                }
            }
            Event::CData(text) if in_reason => {
                if let Some(case) = &mut case {
                    case.text.push_str(&String::from_utf8_lossy(&text));
                }
            }
            Event::GeneralRef(reference) if in_reason => {
                if let Some(case) = &mut case {
                    let raw = format!("&{};", String::from_utf8_lossy(&reference));
                    case.text
                        .push_str(&quick_xml::escape::unescape(&raw).unwrap_or_default());
                }
            }
            Event::End(element) => match element.name().as_ref() {
                b"failure" | b"error" => {
                    in_reason = false;
                    if let Some(case) = &mut case {
                        case.text.push('\n');
                    }
                }
                b"testcase" => cases.extend(case.take()),
                _ => {}
            },
            _ => {}
        }
    }
    cases
}

struct Places<'a> {
    root: &'a Path,
    /// Where the tool ran.
    dir: &'a Path,
}

impl Places<'_> {
    /// A path from a report, if it is a file of the project itself.
    fn file(&self, given: &str, from: &Path) -> Option<String> {
        let given = given.trim();
        // Cypress builds its files first: `webpack://name/./cypress/e2e/shop.cy.ts`.
        let given = match given.strip_prefix("webpack://") {
            Some(built) => built.split_once("/./")?.1,
            None => given,
        };
        let path = match given.strip_prefix("file://") {
            Some(_) => url::Url::parse(given).ok()?.to_file_path().ok()?,
            None => PathBuf::from(given),
        };
        let find = |path: PathBuf| {
            let path: PathBuf = path.components().collect();
            // Tools give a path as they found it, which can be over a link.
            let inner = below(self.root, &path).or_else(|| {
                let path = crate::agent_worktrees::strip_verbatim(path.canonicalize().ok()?);
                below(self.root, &path)
            })?;
            let theirs = inner.split('/').any(|part| {
                matches!(
                    part,
                    "node_modules" | ".." | ".venv" | "venv" | "site-packages"
                )
            });
            (!theirs && self.root.join(&inner).is_file()).then_some(inner)
        };
        if path.is_absolute() {
            return find(path);
        }
        // A path can be from a folder above, as Cargo's are in a workspace.
        from.ancestors()
            .take_while(|folder| folder.starts_with(self.root))
            .find_map(|folder| find(folder.join(&path)))
    }

    /// The first place in `text` that is in `own`, or else the first in the project.
    fn place(&self, text: &str, pattern: &Regex, from: &Path, own: Option<&str>) -> Option<Place> {
        let mut other = None;
        // A stack that goes round in circles has many lines that are all the same.
        for found in pattern.captures_iter(text).take(200) {
            let (Some(path), Ok(line)) = (self.file(&found[1], from), found[2].parse()) else {
                continue;
            };
            let place = Place { path, line };
            if own.is_none_or(|own| own == place.path) {
                return Some(place);
            }
            other.get_or_insert(place);
        }
        other
    }

    // ------------------------------------------------------------- Vitest and Jest

    fn scripts(&self, written: &str) -> Parsed {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Report {
            #[serde(default)]
            test_results: Vec<File>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct File {
            name: String,
            #[serde(default)]
            status: String,
            #[serde(default)]
            message: Option<String>,
            #[serde(default)]
            assertion_results: Vec<Test>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Test {
            #[serde(default)]
            ancestor_titles: Vec<String>,
            title: String,
            status: String,
            #[serde(default)]
            duration: Option<f64>,
            #[serde(default)]
            failure_messages: Option<Vec<String>>,
        }
        let mut parsed = Parsed::default();
        let Ok(report) = serde_json::from_str::<Report>(written) else {
            return parsed;
        };
        for file in report.test_results {
            let Some(path) = self.file(&file.name, self.dir) else {
                continue;
            };
            let failed = |text: &str| {
                let text = script_message(text);
                let place = self.place(&text, &SCRIPT_PLACE, self.dir, Some(&path));
                (text, place)
            };
            let has_failed_test = file
                .assertion_results
                .iter()
                .any(|test| test.status == "failed");
            if file.status == "failed" && !has_failed_test {
                let (message, place) = failed(file.message.as_deref().unwrap_or(""));
                parsed
                    .files
                    .push((path.clone(), Failure::of_file(message, place)));
            }
            for test in file.assertion_results {
                let outcome = match test.status.as_str() {
                    "passed" => Outcome::Passed,
                    "failed" => Outcome::Failed,
                    _ => Outcome::Skipped,
                };
                let (message, place) = (outcome == Outcome::Failed)
                    .then(|| failed(&test.failure_messages.unwrap_or_default().join("\n\n")))
                    .map_or((None, None), |(message, place)| (Some(message), place));
                let mut name = test.ancestor_titles;
                // Jest and Vitest can put the name of the file's own group first.
                name.retain(|part| !part.is_empty());
                name.push(test.title);
                parsed.tests.push(Reported {
                    file: Some(path.clone()),
                    target: None,
                    name,
                    outcome,
                    duration_ms: test.duration,
                    line: None,
                    message,
                    place,
                    compared: None,
                });
            }
        }
        parsed
    }

    // ------------------------------------------------------------------------ Node

    fn node(&self, written: &str) -> Parsed {
        #[derive(Deserialize)]
        struct Line {
            name: Vec<String>,
            suite: bool,
            inner: bool,
            file: Option<String>,
            line: Option<u32>,
            ms: Option<f64>,
            passed: bool,
            skipped: bool,
            message: Option<String>,
            expected: Option<String>,
            actual: Option<String>,
            printed: Option<String>,
        }
        let mut parsed = Parsed::default();
        for line in written.lines() {
            let Ok(test) = serde_json::from_str::<Line>(line) else {
                continue;
            };
            // A test that only says that one inside of it failed.
            if test.suite && test.inner {
                continue;
            }
            let Some(path) = test
                .file
                .as_deref()
                .and_then(|file| self.file(file, self.dir))
            else {
                continue;
            };
            let text = test.message.unwrap_or_default();
            // A file that cannot be loaded counts as a test with the name of the file.
            let is_file = !test.passed
                && test.name.len() == 1
                && self.file(&test.name[0], self.dir).as_ref() == Some(&path);
            if is_file || (test.suite && !test.passed) {
                let printed = test.printed.unwrap_or_default();
                let text = script_message(&format!("{text}\n{printed}"));
                let place = self.place(&text, &SCRIPT_PLACE, self.dir, Some(&path));
                parsed.files.push((path, Failure::of_file(text, place)));
                continue;
            }
            let outcome = match (test.skipped, test.passed) {
                (true, _) => Outcome::Skipped,
                (_, true) => Outcome::Passed,
                _ => Outcome::Failed,
            };
            let failed = outcome == Outcome::Failed;
            let text = script_message(&text);
            parsed.tests.push(Reported {
                place: failed
                    .then(|| self.place(&text, &SCRIPT_PLACE, self.dir, Some(&path)))
                    .flatten(),
                file: Some(path),
                target: None,
                name: test.name,
                outcome,
                duration_ms: test.ms,
                line: test.line,
                message: failed.then_some(text),
                compared: test.expected.zip(test.actual).filter(|_| failed).map(
                    |(expected, actual)| Compared {
                        expected: value(&without_colors(&expected)),
                        actual: value(&without_colors(&actual)),
                    },
                ),
            });
        }
        parsed
    }

    // ---------------------------------------------------------------------- pytest

    fn pytest(&self, written: &str) -> Parsed {
        let mut parsed = Parsed::default();
        for case in junit_cases(written) {
            self.pytest_test(case, &mut parsed);
        }
        parsed
    }

    fn pytest_test(&self, case: Case, parsed: &mut Parsed) {
        static PLACE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?m)^(?:E\s+)?(?:File \x22)?([^\s:\x22][^:\n\x22]*\.py)(?::|\x22, line )(\d+)",
            )
            .expect("valid pattern")
        });
        let attribute = |name: &str| case.attribute(name);
        let (outcome, text) = (case.outcome, &case.text);
        let Some(path) = self.file(attribute("file"), self.dir) else {
            return;
        };
        let text = message(text);
        let failed = outcome == Outcome::Failed;
        let place = failed
            .then(|| self.place(&text, &PLACE, self.dir, Some(&path)))
            .flatten();
        let module = attribute("file")
            .trim_end_matches(".py")
            .replace(['/', '\\'], ".");
        let class = attribute("classname");
        if class.is_empty() {
            // The file could not be read as Python, or what it imports is missing.
            parsed.files.push((path, Failure::of_file(text, place)));
            return;
        }
        let classes = class.strip_prefix(&module).unwrap_or("");
        let mut name: Vec<String> = classes
            .split('.')
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect();
        name.push(attribute("name").to_string());
        parsed.tests.push(Reported {
            file: Some(path),
            target: None,
            name,
            outcome,
            duration_ms: case.milliseconds(),
            // pytest counts from 0.
            line: attribute("line").parse::<u32>().ok().map(|line| line + 1),
            message: failed.then_some(text),
            place,
            compared: None,
        });
    }

    // ----------------------------------------------------------------------- Cargo

    fn cargo(&self, stdout: &str, stderr: &str) -> Parsed {
        static PROGRAM: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)^\s*Running (?:unittests )?(\S.*?) \([^()\n]*\)\s*$")
                .expect("valid pattern")
        });
        static START: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^running \d+ tests?$").expect("valid pattern"));
        static RESULT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^test (.+?)(?: - should panic)? \.\.\. (?:.*\b)?(ok|FAILED|ignored)(?:, .*)?(?: <[^>]*>)?$")
                .expect("valid pattern")
        });
        static PLACE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)(?:panicked at |\bat |^Error: .*?|, )(?:'.*', )?([^\s:,']+\.rs):(\d+)")
                .expect("valid pattern")
        });
        let stdout = without_colors(stdout);
        let stderr = without_colors(stderr);
        let programs: Vec<String> = PROGRAM
            .captures_iter(&stderr)
            .map(|found| found[1].replace('\\', "/"))
            .collect();
        let mut sections: Vec<Vec<&str>> = Vec::new();
        for line in stdout.lines() {
            let line = line.trim_end_matches('\r');
            if START.is_match(line) {
                sections.push(Vec::new());
            }
            if let Some(section) = sections.last_mut() {
                section.push(line);
            }
        }
        // They come on two ways, each in the same order. A program with a way of its
        // own to report does not start like the others, and then the order is lost.
        let in_order = programs.len() == sections.len();
        let mut parsed = Parsed::default();
        for (index, section) in sections.iter().enumerate() {
            let target = in_order.then(|| programs[index].clone());
            let messages = cargo_messages(section);
            let mut results: BTreeMap<String, Outcome> = BTreeMap::new();
            for line in section {
                if let Some(found) = RESULT.captures(line) {
                    let outcome = match &found[2] {
                        "ok" => Outcome::Passed,
                        "FAILED" => Outcome::Failed,
                        _ => Outcome::Skipped,
                    };
                    results.insert(found[1].to_string(), outcome);
                }
            }
            // What a test prints past the capture can break its line in two.
            for name in messages.keys() {
                results.insert(name.clone(), Outcome::Failed);
            }
            for (name, outcome) in results {
                let text = (outcome == Outcome::Failed)
                    .then(|| message(messages.get(&name).map_or("", |text| text)));
                parsed.tests.push(Reported {
                    file: None,
                    target: target.clone(),
                    name: name.split("::").map(str::to_string).collect(),
                    outcome,
                    duration_ms: None,
                    line: None,
                    place: text
                        .as_deref()
                        .and_then(|text| self.place(text, &PLACE, self.dir, None)),
                    message: text,
                    compared: None,
                });
            }
        }
        parsed
    }

    // -------------------------------------------------------------------------- Go

    fn go(&self, stdout: &str, group: &TestGroup) -> Parsed {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Event {
            action: String,
            package: Option<String>,
            import_path: Option<String>,
            test: Option<String>,
            output: Option<String>,
            elapsed: Option<f64>,
        }
        #[derive(Default)]
        struct Test {
            outcome: Option<Outcome>,
            output: String,
            seconds: Option<f64>,
        }
        static MODULE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"(?m)^module\s+"?([^\s"]+)"?"#).expect("valid pattern"));
        static LINE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)^\s*(?:vet: )?([^\s:][^:\n]*\.go):(\d+)").expect("valid pattern")
        });
        static STEP: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^(?:=== (?:RUN|PAUSE|CONT|NAME)\b|\s*--- (?:PASS|SKIP): )")
                .expect("valid pattern")
        });
        let module = super::find::read(&self.dir.join("go.mod"))
            .and_then(|text| Some(MODULE.captures(&text)?[1].to_string()))
            .unwrap_or_default();
        let folder_of = |package: &str| {
            let package = package.split(' ').next().unwrap_or(package);
            let package = package.strip_suffix("_test").unwrap_or(package);
            let inner = package.strip_prefix(&module)?;
            (inner.is_empty() || inner.starts_with('/'))
                .then(|| self.dir.join(inner.trim_start_matches('/')))
        };
        let mut tests: BTreeMap<(String, String), Test> = BTreeMap::new();
        let mut builds: BTreeMap<String, String> = BTreeMap::new();
        let mut packages: BTreeMap<String, String> = BTreeMap::new();
        let mut failed_packages = Vec::new();
        for line in stdout.lines() {
            let Ok(event) = serde_json::from_str::<Event>(line) else {
                continue;
            };
            if event.action == "build-output" {
                let path = event.import_path.unwrap_or_default();
                let path = path.split(' ').next().unwrap_or("").to_string();
                let text = event.output.unwrap_or_default();
                if !text.starts_with('#') {
                    builds.entry(path).or_default().push_str(&text);
                }
                continue;
            }
            let Some(package) = event.package else {
                continue;
            };
            let Some(name) = event.test else {
                match event.action.as_str() {
                    "output" => packages
                        .entry(package)
                        .or_default()
                        .push_str(&event.output.unwrap_or_default()),
                    "fail" => failed_packages.push(package),
                    _ => {}
                }
                continue;
            };
            // What is inside of a test is part of it.
            let (top, is_inner) = match name.split_once('/') {
                Some((top, _)) => (top.to_string(), true),
                None => (name, false),
            };
            let test = tests.entry((package, top)).or_default();
            match event.action.as_str() {
                "output" => {
                    let text = event.output.unwrap_or_default();
                    if !STEP.is_match(&text) {
                        test.output.push_str(&text);
                    }
                }
                "pass" | "fail" | "skip" if !is_inner => {
                    test.seconds = event.elapsed;
                    test.outcome = Some(match event.action.as_str() {
                        "pass" => Outcome::Passed,
                        "fail" => Outcome::Failed,
                        _ => Outcome::Skipped,
                    });
                }
                _ => {}
            }
        }
        let mut parsed = Parsed::default();
        let mut explained = std::collections::BTreeSet::new();
        for ((package, name), test) in tests {
            let Some(folder) = folder_of(&package) else {
                continue;
            };
            // Without an end, the whole program ended in the middle of it.
            let outcome = test.outcome.unwrap_or(Outcome::Failed);
            if outcome == Outcome::Failed {
                explained.insert(package.clone());
            }
            let file = group
                .files
                .iter()
                .find(|file| {
                    self.root.join(&file.path).parent() == Some(&folder)
                        && file.tests.iter().any(|test| test.name[0] == name)
                })
                .map(|file| file.path.clone());
            let text = (outcome == Outcome::Failed).then(|| message(&test.output));
            let place = text.as_deref().and_then(|text| {
                if text.contains("panic: ") {
                    return self.place(text, &LINE, &folder, file.as_deref());
                }
                // What a test only logs looks the same and comes before.
                let last = LINE.captures_iter(text).last()?;
                Some(Place {
                    path: self.file(&last[1], &folder)?,
                    line: last[2].parse().ok()?,
                })
            });
            parsed.tests.push(Reported {
                file,
                target: None,
                name: vec![name],
                outcome,
                duration_ms: test.seconds.map(|seconds| seconds * 1000.0),
                line: None,
                message: text,
                place,
                compared: None,
            });
        }
        for package in failed_packages {
            let build = builds.get(&package);
            if explained.contains(&package) && build.is_none() {
                continue;
            }
            let Some(folder) = folder_of(&package) else {
                continue;
            };
            let text = message(build.or(packages.get(&package)).map_or("", |text| text));
            // Paths of a build are from the module's folder, those of a test from its own.
            let place = self
                .place(&text, &LINE, self.dir, None)
                .or_else(|| self.place(&text, &LINE, &folder, None));
            for file in &group.files {
                if self.root.join(&file.path).parent() == Some(&folder) {
                    parsed.files.push((
                        file.path.clone(),
                        Failure::of_file(text.clone(), place.clone()),
                    ));
                }
            }
        }
        parsed
    }
}

/// The line of a file, by its name, in a stack that no pattern for paths can read, as
/// its folders and its name can have any characters.
fn line_in(text: &str, path: &str) -> Option<u32> {
    let name = path.rsplit('/').next().unwrap_or(path);
    text.match_indices(name).find_map(|(at, _)| {
        let digits = text[at + name.len()..].strip_prefix(':')?;
        let end = digits.find(|character: char| !character.is_ascii_digit());
        let is_whole = text[..at].ends_with(['/', '\\']);
        is_whole.then(|| digits[..end.unwrap_or(digits.len())].parse().ok())?
    })
}

/// Node and Vitest write `at name (path:1:2)` or `at path:1:2`, and Jest the same.
static SCRIPT_PLACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)((?:file://|webpack://|[A-Za-z]:[\\/]|/|\.{0,2}/)?[^\s():'\x22`]*\.[cm]?[jt]sx?):(\d+)(?::\d+)?",
    )
    .expect("valid pattern")
});

/// The output of each failed test, which Cargo lists after the results.
fn cargo_messages(section: &[&str]) -> BTreeMap<String, String> {
    static HEADING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^---- (.+?)(?: - should panic)? stdout ----$").expect("valid pattern")
    });
    let mut messages = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut started = false;
    let last_list = section.iter().rposition(|line| *line == "failures:");
    for (index, line) in section.iter().enumerate() {
        if *line == "failures:" && (!started || Some(index) == last_list) {
            current = None;
            started = true;
            continue;
        }
        if !started {
            continue;
        }
        if let Some(found) = HEADING.captures(line) {
            current = Some(found[1].to_string());
            messages.insert(found[1].to_string(), String::new());
        } else if let Some(text) = current.as_ref().and_then(|name| messages.get_mut(name)) {
            text.push_str(line);
            text.push('\n');
        } else if let (Some(name), true) = (line.strip_prefix("    "), Some(index) > last_list) {
            // A failed test that printed nothing is only in the second list.
            if !name.contains(' ') {
                messages.entry(name.to_string()).or_default();
            }
        }
    }
    messages
}

/// Gives each found test what was reported for it, and adds the tests to `group`
/// that only the tool knew.
pub(super) fn merge(
    group: &mut TestGroup,
    selection: &Selection,
    parsed: Parsed,
) -> Vec<FileReport> {
    let mut reports: BTreeMap<String, FileReport> = BTreeMap::new();
    let report_of = |reports: &mut BTreeMap<String, FileReport>, path: &str| {
        reports
            .entry(path.to_string())
            .or_insert_with(|| FileReport {
                path: path.to_string(),
                failure: None,
                tests: BTreeMap::new(),
            });
    };
    for (path, failure) in parsed.files {
        report_of(&mut reports, &path);
        if let Some(report) = reports.get_mut(&path) {
            report.failure.get_or_insert(failure);
        }
    }
    let tool = group.tool;
    let places: BTreeMap<String, usize> = group
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| (file.path.clone(), index))
        .collect();
    let mut patterns = Patterns::new();
    for reported in parsed.tests {
        let Some((index, name, case)) = home_of(group, &places, &reported, &mut patterns) else {
            continue;
        };
        let file = &mut group.files[index];
        let known = find_test(file, &name, &mut patterns);
        // A tool counts the tests that a pattern leaves out as skipped.
        let id = known.map(|test| test.id.clone());
        let was_chosen = id
            .as_deref()
            .is_some_and(|id| selection.has(&file.path, id))
            || selection.files.get(&file.path).is_some_and(Option::is_none);
        if reported.outcome == Outcome::Skipped && !was_chosen {
            continue;
        }
        let id = id.unwrap_or_else(|| {
            let line = reported.line.or(reported
                .place
                .as_ref()
                .filter(|place| place.path == file.path)
                .map(|place| place.line));
            let test = TestCase::added(name, line);
            let id = test.id.clone();
            file.tests.push(test);
            id
        });
        let path = file.path.clone();
        report_of(&mut reports, &path);
        if let Some(report) = reports.get_mut(&path) {
            add_result(report, &id, reported, case);
        }
    }
    // What was asked for and is not in the report.
    for file in &group.files {
        let Some(chosen) = selection.files.get(&file.path) else {
            continue;
        };
        report_of(&mut reports, &file.path);
        let Some(report) = reports.get_mut(&file.path) else {
            continue;
        };
        for test in &file.tests {
            if chosen.as_ref().is_none_or(|ids| ids.contains(&test.id)) {
                report.tests.entry(test.id.clone()).or_insert(TestReport {
                    outcome: Outcome::NotRun,
                    duration_ms: None,
                    failure: None,
                });
            }
        }
    }
    // Added ones go where they are in the file, if that is known.
    if tool != Tool::Cargo {
        for file in &mut group.files {
            file.tests.sort_by_key(|test| test.line.unwrap_or(u32::MAX));
        }
    }
    let mut files: Vec<FileReport> = reports.into_values().collect();
    shorten(&mut files);
    files
}

/// The file of a reported test, its name there, and which of several runs of the
/// same test this was.
fn home_of(
    group: &TestGroup,
    places: &BTreeMap<String, usize>,
    reported: &Reported,
    patterns: &mut Patterns,
) -> Option<(usize, Vec<String>, Option<String>)> {
    let mut name = reported.name.clone();
    if group.tool == Tool::Cargo {
        return cargo_home(group, reported);
    }
    let index = *places.get(reported.file.as_ref()?)?;
    let mut case = None;
    if group.tool == Tool::Pytest {
        // `test_each[1-a]` is `test_each` with the values in the brackets.
        if let Some((test, values)) = name.last().and_then(|last| last.split_once('[')) {
            case = Some(values.trim_end_matches(']').to_string());
            let test = test.to_string();
            name.pop();
            name.push(test);
        }
    } else if find_test(&group.files[index], &name, patterns).is_some_and(|test| test.name != name)
    {
        case = name.last().cloned();
    }
    Some((index, name, case))
}

fn cargo_home(
    group: &TestGroup,
    reported: &Reported,
) -> Option<(usize, Vec<String>, Option<String>)> {
    let full = &reported.name;
    let mut nearest: Option<(usize, usize)> = None;
    for (index, file) in group.files.iter().enumerate() {
        let Some(target) = file.cargo() else { continue };
        if reported
            .target
            .as_ref()
            .is_some_and(|root| *root != target.root)
            || !full.starts_with(&target.module)
        {
            continue;
        }
        let inner = &full[target.module.len()..];
        for test in &file.tests {
            if inner == test.name {
                return Some((index, inner.to_vec(), None));
            }
            // Made by a macro: `name::case_1`.
            if inner.len() == test.name.len() + 1 && inner.starts_with(&test.name) {
                return Some((index, test.name.clone(), inner.last().cloned()));
            }
        }
        if nearest.is_none_or(|(_, length)| target.module.len() > length) {
            nearest = Some((index, target.module.len()));
        }
    }
    // Only Cargo knows this one. It belongs to the file that its name comes nearest to.
    let (index, length) = nearest?;
    Some((index, full[length..].to_vec(), None))
}

/// The patterns of names as they are needed, since a report asks for each many times.
type Patterns = HashMap<String, Option<Regex>>;

fn find_test<'a>(
    file: &'a TestFile,
    name: &[String],
    patterns: &mut Patterns,
) -> Option<&'a TestCase> {
    file.tests
        .iter()
        .find(|test| test.name == name)
        .or_else(|| {
            file.tests.iter().find(|test| {
                test.name.len() == name.len()
                    && test.patterns.iter().any(Option::is_some)
                    && test.name.iter().zip(&test.patterns).zip(name).all(
                        |((known, pattern), name)| match pattern {
                            None => known == name,
                            Some(pattern) => patterns
                                .entry(pattern.clone())
                                .or_insert_with(|| Regex::new(&format!("(?s)^(?:{pattern})$")).ok())
                                .as_ref()
                                .is_some_and(|pattern| pattern.is_match(name)),
                        },
                    )
            })
        })
}

/// A test that ran several times, as with a table of values, failed if one did.
fn add_result(report: &mut FileReport, id: &str, reported: Reported, case: Option<String>) {
    let weight = |outcome: Outcome| match outcome {
        Outcome::NotRun => 0,
        Outcome::Skipped => 1,
        Outcome::Passed => 2,
        Outcome::Failed => 3,
    };
    let entry = report.tests.entry(id.to_string()).or_insert(TestReport {
        outcome: Outcome::NotRun,
        duration_ms: None,
        failure: None,
    });
    if weight(reported.outcome) > weight(entry.outcome) {
        entry.outcome = reported.outcome;
    }
    if let Some(duration) = reported.duration_ms {
        entry.duration_ms = Some(entry.duration_ms.unwrap_or(0.0) + duration);
    }
    if reported.outcome != Outcome::Failed {
        return;
    }
    let text = reported.message.unwrap_or_default();
    let compared = reported.compared.or_else(|| compared_in(&text));
    let text = match case {
        Some(case) => format!("{case}\n{text}"),
        None => text,
    };
    match &mut entry.failure {
        None => {
            entry.failure = Some(Failure {
                message: text,
                place: reported.place,
                compared,
            });
        }
        Some(failure) if failure.message.len() < MESSAGE_START + MESSAGE_END => {
            failure.message.push_str("\n\n");
            failure.message.push_str(&text);
        }
        Some(_) => {}
    }
}

fn shorten(files: &mut [FileReport]) {
    let failures = files.iter_mut().flat_map(|file| {
        file.failure.as_mut().into_iter().chain(
            file.tests
                .values_mut()
                .filter_map(|test| test.failure.as_mut()),
        )
    });
    for failure in failures.skip(FULL_MESSAGES) {
        if let Some((end, _)) = failure.message.char_indices().nth(SHORT_MESSAGE) {
            failure.message.truncate(end);
            failure.message.push('…');
        }
    }
}
