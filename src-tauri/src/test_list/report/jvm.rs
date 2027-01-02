//! The reports of Gradle: one file of XML for each class, in a folder for each task.
//! The names that the tests have in the code are in files of their own.

use std::collections::{HashMap, VecDeque};
use std::sync::LazyLock;

use regex::Regex;

use super::{find_test, junit_cases, message, without_colors, Case, Parsed, Patterns};
use super::{Places, Reported};
use crate::test_list::{Failure, Outcome, Place, TestFile, TestGroup, Unit, Written};

/// `:app:testDebugUnitTest` or the folder `.app.testDebugUnitTest`, without the task.
fn module_of(task: &str) -> String {
    let task = task.replace(':', ".");
    task.rsplit_once('.')
        .map_or_else(String::new, |(module, _)| module.to_string())
}

/// What `plan` has Gradle write for each test, by what its report says: the task, the
/// class, the title and how it ended. Two tests can have the same title, as with
/// `[1] 1`, and are in the same order in both.
#[derive(Default)]
struct Names(HashMap<(String, String, String, Outcome), VecDeque<String>>);

impl Names {
    fn read(written: &[Written]) -> Self {
        let mut names = Self::default();
        for file in written {
            let Some(task) = file.name.strip_prefix("names/") else {
                continue;
            };
            for line in file.text.lines() {
                let Ok([class, name, title, ended]) = serde_json::from_str::<[String; 4]>(line)
                else {
                    continue;
                };
                let outcome = match ended.as_str() {
                    "SUCCESS" => Outcome::Passed,
                    "SKIPPED" => Outcome::Skipped,
                    _ => Outcome::Failed,
                };
                let key = (task.to_string(), class, title, outcome);
                names.0.entry(key).or_default().push_back(name);
            }
        }
        names
    }

    fn take(&mut self, task: &str, case: &Case) -> Option<String> {
        let text = |name: &str| case.attribute(name).to_string();
        let key = (
            task.to_string(),
            text("classname"),
            text("name"),
            case.outcome,
        );
        self.0.get_mut(&key)?.pop_front()
    }
}

/// Without what the name of a method can have at its end.
fn plain(name: &str) -> String {
    // `internal fun` has the name of its module there.
    static MODULE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\$\w+$").expect("valid pattern"));
    let name = name.strip_suffix("()").unwrap_or(name);
    MODULE.replace(name, "").into_owned()
}

/// The name of a test as it was found in the file, for one that Gradle gives.
fn name_in(
    file: &TestFile,
    classes: &[String],
    given: &str,
    patterns: &mut Patterns,
) -> Option<Vec<String>> {
    let mut find = |name: &str| {
        let name: Vec<String> = classes.iter().cloned().chain([name.to_string()]).collect();
        find_test(file, &name, patterns).map(|test| test.name.clone())
    };
    // `adds[jvm]`, with the platform that it ran on.
    find(given).or_else(|| find(given.split_once('[')?.0))
}

/// What is left of a stack without the part that only runs the tests.
fn own_stack(text: &str) -> String {
    const RUNNERS: [&str; 8] = [
        "org.junit.",
        "junit.framework.",
        "java.base/",
        "jdk.internal.",
        "java.lang.reflect.",
        "sun.reflect.",
        "org.gradle.",
        "jdk.proxy",
    ];
    text.lines()
        .filter(|line| {
            let called = line.trim_start().strip_prefix("at ");
            !called.is_some_and(|called| RUNNERS.iter().any(|name| called.starts_with(name)))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Places<'_> {
    pub(super) fn gradle(
        &self,
        written: &[Written],
        stdout: &str,
        stderr: &str,
        group: &TestGroup,
    ) -> Parsed {
        static PLACE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\(([\w$]+\.(?:java|kt)):(\d+)\)").expect("valid pattern")
        });
        let units = || {
            let files = group.files.iter();
            files.filter_map(|file| Some((file, file.unit()?)))
        };
        // The same class can be in two modules.
        let mut homes: HashMap<(String, String), &TestFile> = HashMap::new();
        for (
            file,
            Unit {
                name,
                package,
                classes,
                ..
            },
        ) in units()
        {
            for class in classes {
                let full = match package.as_str() {
                    "" => class.clone(),
                    package => format!("{package}.{class}"),
                };
                homes.insert((module_of(name), full), file);
            }
        }
        let mut parsed = Parsed::default();
        let mut names = Names::read(written);
        let mut patterns = Patterns::new();
        for report in written {
            let task = report.name.split('/').next().unwrap_or("");
            if task == "names" {
                continue;
            }
            let module = module_of(task);
            for case in junit_cases(&report.text) {
                let class = case.attribute("classname");
                let outer = class.split('$').next().unwrap_or(class);
                let Some(file) = homes.get(&(module.clone(), outer.to_string())) else {
                    continue;
                };
                let path = &file.path;
                let simple = class.rsplit_once('.').map_or(class, |(_, simple)| simple);
                let classes: Vec<String> = simple.split('$').map(str::to_string).collect();
                let title = plain(case.attribute("name"));
                let name = names
                    .take(task, &case)
                    .and_then(|name| name_in(file, &classes, &plain(&name), &mut patterns))
                    .or_else(|| name_in(file, &classes, &title, &mut patterns))
                    .unwrap_or_else(|| [&classes[..], &[title.clone()]].concat());
                let text =
                    (case.outcome == Outcome::Failed).then(|| message(&own_stack(&case.text)));
                // Which of several runs of the same test it was.
                let text = text.map(|text| match name.last() == Some(&title) {
                    true => text,
                    false => format!("{title}\n{text}"),
                });
                // A stack has the name of a file and not its folder.
                let file_name = path.rsplit('/').next().unwrap_or(path);
                let place = text.as_deref().and_then(|text| {
                    let mut lines = PLACE.captures_iter(text);
                    let line = lines.find(|found| &found[1] == file_name)?[2]
                        .parse()
                        .ok()?;
                    Some(Place {
                        path: path.clone(),
                        line,
                    })
                });
                parsed.tests.push(Reported {
                    file: Some(path.clone()),
                    target: None,
                    name,
                    outcome: case.outcome,
                    duration_ms: case.milliseconds(),
                    line: None,
                    message: text,
                    place,
                    compared: None,
                });
            }
        }
        self.gradle_build(stdout, stderr, &mut parsed);
        parsed
    }

    /// The tests of a module that does not build are in no report.
    fn gradle_build(&self, stdout: &str, stderr: &str, parsed: &mut Parsed) {
        static ERROR: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?m)^(?:e: )?((?:file://)?\S[^\n]*?\.(?:java|kts?)):(?: ?\(?(\d+)(?:, \d+\)|:\d+)?:?) (?:error: )?([^\n]*)$",
            )
            .expect("valid pattern")
        });
        let output = without_colors(&format!("{stderr}\n{stdout}"));
        for found in ERROR.captures_iter(&output).take(100) {
            let line = &found[0];
            if !(line.starts_with("e: ") || line.contains(": error: ")) {
                continue;
            }
            let (Some(path), Ok(at)) = (self.file(&found[1], self.dir), found[2].parse()) else {
                continue;
            };
            let place = Place {
                path: path.clone(),
                line: at,
            };
            let text = found[3].to_string();
            // In the tests it says why theirs did not run, and elsewhere why none did.
            if path.contains("/src/main/") || path.starts_with("src/main/") {
                parsed.problems.push(format!("{path}:{at}: {text}"));
            } else {
                parsed
                    .files
                    .push((path, Failure::of_file(text, Some(place))));
            }
        }
    }
}
