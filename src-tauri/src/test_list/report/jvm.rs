//! The reports of Gradle: one file of XML for each class, in a folder for each task.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use super::{junit_cases, message, without_colors, Parsed, Places, Reported};
use crate::test_list::{Failure, Outcome, Place, TestGroup, Unit, Written};

/// `:app:testDebugUnitTest` or the folder `.app.testDebugUnitTest`, without the task.
fn module_of(task: &str) -> String {
    let task = task.replace(':', ".");
    task.rsplit_once('.')
        .map_or_else(String::new, |(module, _)| module.to_string())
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
        // `internal fun` has the name of its module at the end.
        static MANGLED: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\$\w+$").expect("valid pattern"));
        let units = || {
            let files = group.files.iter();
            files.filter_map(|file| Some((file, file.unit()?)))
        };
        // The same class can be in two modules.
        let mut homes: HashMap<(String, String), &str> = HashMap::new();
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
                homes.insert((module_of(name), full), &file.path);
            }
        }
        let mut parsed = Parsed::default();
        for report in written {
            let task = report.name.split('/').next().unwrap_or("");
            let module = module_of(task);
            for case in junit_cases(&report.text) {
                let class = case.attribute("classname");
                let outer = class.split('$').next().unwrap_or(class);
                let Some(path) = homes.get(&(module.clone(), outer.to_string())) else {
                    continue;
                };
                let simple = class.rsplit_once('.').map_or(class, |(_, simple)| simple);
                let mut name: Vec<String> = simple.split('$').map(str::to_string).collect();
                let test = case.attribute("name");
                let test = test.strip_suffix("()").unwrap_or(test);
                name.push(MANGLED.replace(test, "").into_owned());
                let text =
                    (case.outcome == Outcome::Failed).then(|| message(&own_stack(&case.text)));
                // A stack has the name of a file and not its folder.
                let file_name = path.rsplit('/').next().unwrap_or(path);
                let place = text.as_deref().and_then(|text| {
                    let mut lines = PLACE.captures_iter(text);
                    let line = lines.find(|found| &found[1] == file_name)?[2]
                        .parse()
                        .ok()?;
                    Some(Place {
                        path: (*path).to_string(),
                        line,
                    })
                });
                parsed.tests.push(Reported {
                    file: Some((*path).to_string()),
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
