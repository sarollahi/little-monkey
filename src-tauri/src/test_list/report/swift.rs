//! What Swift packages and Xcode say about their tests.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;

use super::{junit_cases, message, without_colors, Parsed, Places, Reported};
use crate::test_list::{Failure, Outcome, Place, Selection, TestCase, TestGroup, Written};

/// Of the compiler. A failed test of XCTest has the same form, without a column.
static ERROR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(/[^\n:]+|[A-Za-z]:[\\/][^\n:]+):(\d+):\d+: (?:fatal )?error: ([^\n]*)$")
        .expect("valid pattern")
});

/// The lines that say why something was not built. They are lost in the output of
/// Xcode otherwise.
pub(in crate::test_list) fn errors_in(output: &str) -> String {
    let output = without_colors(output);
    let mut lines: Vec<&str> = output
        .lines()
        .filter(|line| line.contains("error: "))
        .collect();
    lines.dedup();
    lines.truncate(30);
    lines.join("\n")
}

/// `foo(x:)` or `foo()` without its parameters, and a name of any words without the
/// backticks around it.
fn plain(name: &str) -> String {
    let raw = name.strip_prefix('`').and_then(|name| name.split_once('`'));
    let plain = raw.map(|(name, _)| name).or_else(|| name.split('(').next());
    plain.unwrap_or(name).to_string()
}

/// The names between the `separator`s that are in no backticks.
fn names(text: &str, separator: char) -> Vec<String> {
    let mut raw = false;
    let parts = text.split(|character| {
        raw ^= character == '`';
        character == separator && !raw
    });
    parts.map(plain).collect()
}

/// The output of each program with tests of XCTest. A package has one for each target.
fn programs(output: &str) -> Vec<&str> {
    static START: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^Test Suite '(?:All|Selected) tests' started").expect("valid pattern")
    });
    let mut programs = Vec::new();
    let mut from = 0;
    for start in START.find_iter(output).map(|found| found.start()) {
        programs.push(&output[from..start]);
        from = start;
    }
    programs.push(&output[from..]);
    programs
}

/// The target that has the most of these tests, where nothing says which one it is. Of
/// those that are the same in this, one that was not `used` yet.
fn target_of(
    group: &TestGroup,
    selection: &Selection,
    names: &[Vec<String>],
    used: &BTreeSet<String>,
) -> Option<String> {
    let mut known: BTreeMap<&str, usize> = BTreeMap::new();
    for file in &group.files {
        let Some(unit) = file.unit() else { continue };
        let ran = |id: &str| selection.has(&file.path, id);
        let tests = file.tests.iter().filter(|test| ran(&test.id));
        *known.entry(&unit.name).or_default() +=
            tests.filter(|test| names.contains(&test.name)).count();
    }
    let most = known.into_iter().filter(|(_, count)| *count > 0);
    most.max_by_key(|(name, count)| (*count, !used.contains(*name)))
        .map(|(name, _)| name.to_string())
}

impl Places<'_> {
    /// The file with these types and this test, in a target if that is known.
    fn swift_home(&self, group: &TestGroup, target: &str, name: &[String]) -> Option<String> {
        let inside = || {
            group.files.iter().filter(|file| {
                file.unit()
                    .is_some_and(|unit| unit.name.is_empty() || unit.name == target)
            })
        };
        inside()
            .find(|file| file.tests.iter().any(|test| test.name == name))
            .or_else(|| {
                let (_, types) = name.split_last()?;
                let outer = types.first()?;
                inside().find(|file| {
                    file.unit()
                        .is_some_and(|unit| unit.classes.iter().any(|known| known == outer))
                })
            })
            .map(|file| file.path.clone())
    }

    /// XCTest prints its results. Swift Testing prints them too, without the types
    /// that a test is in, and writes them to a file, without the lines.
    pub(super) fn swift(
        &self,
        written: &[Written],
        stdout: &str,
        stderr: &str,
        group: &TestGroup,
        selection: &Selection,
    ) -> Parsed {
        static END: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)^Test Case '(?:-\[)?([\w.]+)[. ](\w+)\]?' (passed|failed|skipped) \(([0-9.]+) seconds\)")
                .expect("valid pattern")
        });
        static REASON: LazyLock<Regex> = LazyLock::new(|| {
            // Without a file for an error that a test threw: `<EXPR>:0`.
            Regex::new(r"(?m)^(.+?):(\d+): error: (?:-\[)?([\w.]+)[. ](\w+)\]? : ([^\n]*)")
                .expect("valid pattern")
        });
        static ISSUE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)\bTest (.+?) recorded an issue(?: with .*?)? at ([^\s:]+\.swift):(\d+):\d+: ([^\n]*)")
                .expect("valid pattern")
        });
        static DONE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?m)\bTest "(.+)" (?:with \d+ test cases? )?(passed|failed) after ([0-9.]+) seconds"#)
                .expect("valid pattern")
        });
        let output = without_colors(&format!("{stdout}\n{stderr}"));
        let mut parsed = Parsed::default();
        // `Target.Class` on a Mac, and only the class elsewhere.
        let method = |class: &str, test: &str| {
            let (target, class) = class.rsplit_once('.').unwrap_or(("", class));
            (
                target.to_string(),
                vec![class.to_string(), test.to_string()],
            )
        };
        let anywhere = |name: &[String]| {
            let mut files = group.files.iter();
            let found = files.find(|file| file.tests.iter().any(|test| test.name == name));
            found.map(|file| file.path.clone())
        };
        let mut used = BTreeSet::new();
        for output in programs(&output) {
            let mut reasons: BTreeMap<(String, Vec<String>), (String, Option<Place>)> =
                BTreeMap::new();
            for found in REASON.captures_iter(output) {
                let place = self.file(&found[1], self.dir).and_then(|path| {
                    Some(Place {
                        path,
                        line: found[2].parse().ok()?,
                    })
                });
                let entry = reasons.entry(method(&found[3], &found[4])).or_default();
                if !entry.0.is_empty() {
                    entry.0.push('\n');
                }
                entry.0.push_str(&found[5]);
                entry.1 = entry.1.take().or(place);
            }
            let without_target: Vec<Vec<String>> = END
                .captures_iter(output)
                .map(|found| method(&found[1], &found[2]))
                .filter_map(|(target, name)| target.is_empty().then_some(name))
                .collect();
            let program = target_of(group, selection, &without_target, &used).unwrap_or_default();
            used.insert(program.clone());
            for found in END.captures_iter(output) {
                let (target, name) = method(&found[1], &found[2]);
                let outcome = match &found[3] {
                    "passed" => Outcome::Passed,
                    "failed" => Outcome::Failed,
                    _ => Outcome::Skipped,
                };
                let path = match target.as_str() {
                    "" => self
                        .swift_home(group, &program, &name)
                        .or_else(|| anywhere(&name)),
                    target => self.swift_home(group, target, &name),
                };
                let Some(path) = path else { continue };
                let (text, place) = reasons
                    .remove(&(target, name.clone()))
                    .filter(|_| outcome == Outcome::Failed)
                    .unwrap_or_default();
                parsed.tests.push(Reported {
                    file: Some(path),
                    target: None,
                    name,
                    outcome,
                    duration_ms: found[4].parse::<f64>().ok().map(|seconds| seconds * 1000.0),
                    line: None,
                    message: (outcome == Outcome::Failed).then(|| message(&text)),
                    place,
                    compared: None,
                });
            }
        }
        // By what is the same in both: the name and what went wrong.
        let issues: Vec<(String, String, u32, String)> = ISSUE
            .captures_iter(&output)
            .filter_map(|found| {
                Some((
                    found[1].to_string(),
                    found[2].to_string(),
                    found[3].parse().ok()?,
                    found[4].to_string(),
                ))
            })
            .collect();
        for case in written.iter().flat_map(|file| junit_cases(&file.text)) {
            // The name of a method of XCTest has no brackets, and its result is above.
            if !case.attribute("name").contains('(') {
                continue;
            }
            let mut name = names(case.attribute("classname"), '.');
            let target = name.remove(0);
            let test = plain(case.attribute("name"));
            name.push(test.clone());
            let Some(path) = self.swift_home(group, &target, &name) else {
                continue;
            };
            let text = (case.outcome == Outcome::Failed).then(|| message(&case.text));
            let own = path.rsplit('/').next().unwrap_or(&path);
            let place = text.as_ref().and_then(|text| {
                let (_, _, line, _) = issues.iter().find(|(name, file, _, said)| {
                    file == own && (plain(name) == test || text.contains(said.as_str()))
                })?;
                Some(Place {
                    path: path.clone(),
                    line: *line,
                })
            });
            parsed.tests.push(Reported {
                file: Some(path),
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
        // A name with quotes in it breaks that file, so what was printed has to do.
        for found in DONE
            .captures_iter(&output)
            .filter(|found| found[1].contains('"'))
        {
            let files = group.files.iter();
            let mut tests = files.flat_map(|file| file.tests.iter().map(move |test| (file, test)));
            let of_it = |test: &TestCase| test.name.last().is_some_and(|name| name == &found[1]);
            let Some((file, test)) = tests.find(|(_, test)| of_it(test)) else {
                continue;
            };
            let title = format!("\"{}\"", &found[1]);
            let said: Vec<_> = issues.iter().filter(|(name, ..)| *name == title).collect();
            let failed = &found[2] == "failed";
            let text = said.iter().map(|(.., said)| said.as_str());
            parsed.tests.push(Reported {
                target: None,
                name: test.name.clone(),
                outcome: match failed {
                    true => Outcome::Failed,
                    false => Outcome::Passed,
                },
                duration_ms: found[3].parse::<f64>().ok().map(|seconds| seconds * 1000.0),
                line: None,
                message: failed.then(|| message(&text.collect::<Vec<_>>().join("\n"))),
                place: said
                    .first()
                    .filter(|_| failed)
                    .map(|(_, _, line, _)| Place {
                        path: file.path.clone(),
                        line: *line,
                    }),
                file: Some(file.path.clone()),
                compared: None,
            });
        }
        self.swift_build(&output, &mut parsed);
        parsed
    }

    fn swift_build(&self, output: &str, parsed: &mut Parsed) {
        for found in ERROR.captures_iter(output).take(100) {
            let (Some(path), Ok(line)) = (self.file(&found[1], self.dir), found[2].parse()) else {
                continue;
            };
            let text = found[3].to_string();
            if path.starts_with("Tests/") || path.contains("/Tests/") || path.contains("Tests/") {
                let place = Some(Place {
                    path: path.clone(),
                    line,
                });
                parsed.files.push((path, Failure::of_file(text, place)));
            } else {
                parsed.problems.push(format!("{path}:{line}: {text}"));
            }
        }
    }

    /// The tree that `xcresulttool get test-results tests` prints.
    pub(super) fn xcode(&self, written: &str, group: &TestGroup) -> Parsed {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Report {
            test_nodes: Vec<Node>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Node {
            #[serde(default)]
            name: String,
            #[serde(default)]
            node_type: String,
            #[serde(default)]
            node_identifier: String,
            #[serde(default)]
            result: String,
            #[serde(default)]
            duration_in_seconds: Option<f64>,
            #[serde(default)]
            children: Vec<Node>,
        }
        static PLACE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^([^\s:/]+\.swift):(\d+): ").expect("valid pattern"));
        /// Also of the devices, values and repetitions inside of a test.
        fn messages(node: &Node, found: &mut Vec<String>) {
            for child in &node.children {
                if child.node_type == "Failure Message" {
                    if !found.contains(&child.name) {
                        found.push(child.name.clone());
                    }
                } else {
                    messages(child, found);
                }
            }
        }
        let mut parsed = Parsed::default();
        let Ok(report) = serde_json::from_str::<Report>(written) else {
            parsed
                .problems
                .push("The result of Xcode could not be read.".to_string());
            return parsed;
        };
        let mut waiting: Vec<(String, Node)> = report
            .test_nodes
            .into_iter()
            .map(|node| (String::new(), node))
            .collect();
        while let Some((target, node)) = waiting.pop() {
            if node.node_type != "Test Case" {
                let target = if node.node_type.ends_with("test bundle") {
                    node.name.clone()
                } else {
                    target
                };
                let inner = node.children.into_iter();
                waiting.extend(inner.map(|child| (target.clone(), child)));
                continue;
            }
            // `Type/test()`, whatever title a test has.
            let given = if node.node_identifier.is_empty() {
                &node.name
            } else {
                &node.node_identifier
            };
            let name = names(given, '/');
            let Some(path) = self.swift_home(group, &target, &name) else {
                continue;
            };
            let outcome = match node.result.as_str() {
                "Passed" | "Expected Failure" => Outcome::Passed,
                "Failed" => Outcome::Failed,
                "Skipped" => Outcome::Skipped,
                _ => Outcome::NotRun,
            };
            let mut said = Vec::new();
            if outcome == Outcome::Failed {
                messages(&node, &mut said);
            }
            let own = path.rsplit('/').next().unwrap_or(&path);
            let place = said.iter().find_map(|text| {
                let found = PLACE.captures(text)?;
                (&found[1] == own).then_some(Place {
                    path: path.clone(),
                    line: found[2].parse().ok()?,
                })
            });
            parsed.tests.push(Reported {
                file: Some(path),
                target: None,
                name,
                outcome,
                duration_ms: node.duration_in_seconds.map(|seconds| seconds * 1000.0),
                line: None,
                message: (outcome == Outcome::Failed).then(|| message(&said.join("\n"))),
                place,
                compared: None,
            });
        }
        parsed
    }
}
