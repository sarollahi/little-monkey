//! The reports of Playwright and Cypress.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;

use super::{line_in, script_message, without_colors, Parsed, Places, Reported, SCRIPT_PLACE};
use crate::test_list::{Failure, Outcome, Place};

impl Places<'_> {
    // ------------------------------------------------------------------ Playwright

    pub(super) fn playwright(&self, written: &str) -> Parsed {
        #[derive(Deserialize)]
        struct Report {
            config: Config,
            #[serde(default)]
            suites: Vec<Suite>,
            /// Of files that could not be loaded, and of the settings.
            #[serde(default)]
            errors: Vec<Problem>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Config {
            root_dir: String,
        }
        #[derive(Deserialize)]
        struct Suite {
            #[serde(default)]
            title: String,
            #[serde(default)]
            specs: Vec<Spec>,
            #[serde(default)]
            suites: Vec<Suite>,
        }
        #[derive(Deserialize)]
        struct Spec {
            title: String,
            file: String,
            line: Option<u32>,
            /// One for each browser, or whatever else the projects are.
            #[serde(default)]
            tests: Vec<Test>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Test {
            #[serde(default)]
            project_name: String,
            #[serde(default)]
            expected_status: String,
            #[serde(default)]
            status: String,
            #[serde(default)]
            results: Vec<Run>,
        }
        #[derive(Deserialize)]
        struct Run {
            #[serde(default)]
            duration: f64,
            #[serde(default)]
            errors: Vec<Problem>,
        }
        #[derive(Deserialize)]
        struct Problem {
            #[serde(default)]
            message: Option<String>,
            #[serde(default)]
            stack: Option<String>,
            #[serde(default)]
            value: Option<String>,
            #[serde(default)]
            location: Option<Location>,
        }
        #[derive(Deserialize)]
        struct Location {
            file: String,
            line: u32,
        }
        impl Problem {
            fn text(self) -> String {
                self.message
                    .or(self.stack)
                    .or(self.value)
                    .unwrap_or_default()
            }
        }
        static NO_BROWSER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"Executable doesn't exist at|npx playwright install\b")
                .expect("valid pattern")
        });

        let mut parsed = Parsed::default();
        let report = match serde_json::from_str::<Report>(written) {
            Ok(report) => report,
            Err(_) => return parsed,
        };
        let from = PathBuf::from(&report.config.root_dir);
        let from: &Path = if from.is_absolute() { &from } else { self.dir };
        let place_of = |location: Option<&Location>| {
            let location = location?;
            Some(Place {
                path: self.file(&location.file, from)?,
                line: location.line,
            })
        };
        for problem in report.errors {
            let place = place_of(problem.location.as_ref());
            let text = script_message(&problem.text());
            let place = place.or_else(|| self.place(&text, &SCRIPT_PLACE, from, None));
            match place {
                Some(place) => parsed
                    .files
                    .push((place.path.clone(), Failure::of_file(text, Some(place)))),
                None => parsed.problems.push(text),
            }
        }
        // It says this as well when the files that were to run could not be loaded.
        if !parsed.files.is_empty() {
            let is_other = |text: &String| !text.starts_with("Error: No tests found");
            parsed.problems.retain(is_other);
        }
        // The outermost ones are files.
        let mut waiting: Vec<(Vec<String>, Suite)> = report
            .suites
            .into_iter()
            .map(|suite| (Vec::new(), suite))
            .collect();
        while let Some((groups, suite)) = waiting.pop() {
            for spec in suite.specs {
                let Some(path) = self.file(&spec.file, from) else {
                    continue;
                };
                let several = spec.tests.len() > 1;
                for test in spec.tests {
                    let mut outcome = match test.status.as_str() {
                        // One that failed first and then passed counts as passed there.
                        "expected" | "flaky" => Outcome::Passed,
                        "unexpected" => Outcome::Failed,
                        // It was not the test that said so: another one failed first,
                        // or the run was over.
                        _ if test.results.is_empty() || test.expected_status != "skipped" => {
                            Outcome::NotRun
                        }
                        _ => Outcome::Skipped,
                    };
                    let duration = test.results.iter().map(|run| run.duration).sum();
                    let last = test.results.into_iter().last();
                    let errors = last.map(|run| run.errors).unwrap_or_default();
                    let place = errors
                        .iter()
                        .find_map(|error| place_of(error.location.as_ref()));
                    let texts: Vec<String> = errors.into_iter().map(Problem::text).collect();
                    let mut text = script_message(&texts.join("\n\n"));
                    // Playwright itself cannot read a stack with odd names in it.
                    let place = place.or_else(|| {
                        Some(Place {
                            line: line_in(&text, &path)?,
                            path: path.clone(),
                        })
                    });
                    if outcome == Outcome::Failed && NO_BROWSER.is_match(&text) {
                        outcome = Outcome::NotRun;
                        parsed.install = Some("npx playwright install");
                    }
                    let failed = outcome == Outcome::Failed;
                    if several && !test.project_name.is_empty() {
                        text = format!("{}\n{text}", test.project_name);
                    }
                    let name = groups.iter().chain([&spec.title]).cloned().collect();
                    parsed.tests.push(Reported {
                        target: None,
                        name,
                        outcome,
                        duration_ms: (outcome != Outcome::NotRun).then_some(duration),
                        line: spec.line,
                        place: place.filter(|_| failed),
                        message: failed.then_some(text),
                        file: Some(path.clone()),
                        compared: None,
                    });
                }
            }
            for inner in suite.suites {
                let mut groups = groups.clone();
                if !inner.title.is_empty() {
                    groups.push(inner.title.clone());
                }
                waiting.push((groups, inner));
            }
        }
        parsed
    }

    // --------------------------------------------------------------------- Cypress

    /// What the script of `plan` wrote.
    pub(super) fn cypress(&self, written: &str) -> Parsed {
        #[derive(Deserialize)]
        struct Report {
            runs: Vec<Spec>,
            problems: Vec<String>,
        }
        #[derive(Deserialize)]
        struct Spec {
            file: String,
            /// The file could not be built.
            error: Option<String>,
            tests: Vec<Test>,
        }
        #[derive(Deserialize)]
        struct Test {
            name: Vec<String>,
            state: String,
            message: Option<String>,
            ms: Option<f64>,
        }
        static NO_BROWSER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)cypress binary is missing|No version of Cypress is installed|Cypress executable not found")
                .expect("valid pattern")
        });
        let mut parsed = Parsed::default();
        let Ok(report) = serde_json::from_str::<Report>(written) else {
            return parsed;
        };
        for problem in report.problems {
            let problem = without_colors(&problem);
            if NO_BROWSER.is_match(&problem) {
                parsed.install = Some("npx cypress install");
            } else {
                parsed.problems.push(problem);
            }
        }
        for spec in report.runs {
            let Some(path) = self.file(&spec.file, self.dir) else {
                continue;
            };
            if let Some(error) = spec.error.filter(|error| !error.trim().is_empty()) {
                let text = script_message(&error);
                let place = self.place(&text, &SCRIPT_PLACE, self.dir, Some(&path));
                parsed
                    .files
                    .push((path.clone(), Failure::of_file(text, place)));
            }
            for test in spec.tests {
                let outcome = match test.state.as_str() {
                    "passed" => Outcome::Passed,
                    "failed" => Outcome::Failed,
                    "pending" => Outcome::Skipped,
                    // Something before it failed, and Cypress calls that skipped.
                    _ => Outcome::NotRun,
                };
                let text = (outcome == Outcome::Failed)
                    .then(|| script_message(&test.message.unwrap_or_default()));
                let place = text
                    .as_deref()
                    .and_then(|text| self.place(text, &SCRIPT_PLACE, self.dir, Some(&path)))
                    .filter(|place| place.path == path);
                parsed.tests.push(Reported {
                    file: Some(path.clone()),
                    target: None,
                    name: test.name,
                    outcome,
                    duration_ms: test.ms.filter(|_| outcome != Outcome::NotRun),
                    line: None,
                    message: text,
                    place,
                    compared: None,
                });
            }
        }
        parsed
    }
}
