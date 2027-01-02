//! The command that runs some tests of a group: a program and its arguments, never
//! a line for a shell.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::find::{escaped, folders_above, read};
use super::{Selection, TargetKind, TestCase, TestFile, TestGroup, Tool};

/// Windows takes about 32,000 characters for a whole command. What does not fit is
/// left out, which runs more than was asked for, and never less.
pub(super) const MAX_ARGUMENT_CHARS: usize = 20_000;

/// Where the command is going to run.
pub(super) struct Host<'a> {
    /// For what the tool writes.
    pub report_dir: &'a Path,
    /// Where programs are looked for, as in `PATH`.
    pub search_path: OsString,
    /// How many characters the names of files and tests may take.
    pub room: usize,
    /// No program can end another one there, not even one that it started.
    pub cannot_end_others: bool,
}

#[derive(Debug)]
pub(super) struct Plan {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub dir: PathBuf,
    /// The file that the tool writes its report to.
    pub report: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Problem {
    /// The tool is not among the packages of the project.
    NotInstalled,
    NoProgram(String),
    Other(String),
}

pub(super) fn plan(
    root: &Path,
    group: &TestGroup,
    selection: &Selection,
    host: &Host,
) -> Result<Plan, Problem> {
    let report_dir = host.report_dir;
    let program = |names: &[&str]| program(names, &host.search_path);
    let dir = match group.folder.as_str() {
        "" => root.to_path_buf(),
        folder => root.join(folder),
    };
    let chosen = Chosen::new(group, selection, host.room);
    let absolute = |file: &TestFile| root.join(&file.path).into_os_string();
    let mut args: Vec<OsString> = Vec::new();
    let mut report = None;
    let program = match group.tool {
        Tool::Vitest | Tool::Jest => {
            let (package, start) = match group.tool {
                Tool::Jest => ("jest", "bin/jest.js"),
                _ => ("vitest", "vitest.mjs"),
            };
            let start = installed(root, &dir, package, start).ok_or(Problem::NotInstalled)?;
            let out = report_dir.join("report.json");
            args.push(start.into());
            if group.tool == Tool::Vitest {
                args.extend(["run", "--reporter=json"].map(OsString::from));
                if host.cannot_end_others {
                    // Or it waits ten seconds for each of its processes to end.
                    args.push("--pool=threads".into());
                }
            } else {
                args.push("--json".into());
                if host.cannot_end_others {
                    // Or it crashes when it ends its workers.
                    args.push("--runInBand".into());
                }
            }
            args.push(with_path("--outputFile=", &out));
            if let Some(names) = chosen.pattern() {
                args.push(format!("--testNamePattern={names}").into());
            }
            if !selection.everything && chosen.files_fit() {
                if group.tool == Tool::Jest {
                    args.push("--runTestsByPath".into());
                }
                args.extend(chosen.files.iter().map(|(file, _)| absolute(file)));
            }
            report = Some(out);
            program(&["node"])?
        }
        Tool::Node => {
            let reporter = report_dir.join("reporter.mjs");
            std::fs::write(&reporter, NODE_REPORTER).map_err(|error| {
                Problem::Other(format!("Could not write {}: {error}", reporter.display()))
            })?;
            let address = url::Url::from_file_path(&reporter)
                .map_err(|()| Problem::Other("The report has no address".to_string()))?;
            let out = report_dir.join("report.jsonl");
            args.extend(node_flags(&dir).into_iter().map(OsString::from));
            args.push("--test".into());
            args.push(format!("--test-reporter={address}").into());
            args.push(with_path("--test-reporter-destination=", &out));
            if let Some(names) = chosen.pattern() {
                args.push(format!("--test-name-pattern={names}").into());
            }
            // Always by name: what Node finds by itself is not what is shown.
            args.extend(chosen.files.iter().map(|(file, _)| {
                let below = file.path.strip_prefix(&group.folder).unwrap_or(&file.path);
                node_file(&dir, below.trim_start_matches('/')).into()
            }));
            report = Some(out);
            program(&["node"])?
        }
        Tool::Cargo => {
            args.extend(["test", "--no-fail-fast"].map(OsString::from));
            args.extend(cargo_args(&chosen, selection.everything));
            program(&["cargo"])?
        }
        Tool::Pytest => {
            let out = report_dir.join("report.xml");
            args.extend(
                [
                    "-m",
                    "pytest",
                    "-o",
                    // The only kind that says the file and line of each test.
                    "junit_family=xunit1",
                    // One broken file must not keep the others from running.
                    "--continue-on-collection-errors",
                    "--color=no",
                ]
                .map(OsString::from),
            );
            args.push(with_path("--junitxml=", &out));
            args.push(with_path("--rootdir=", &dir));
            args.extend(chosen.pytest_ids(root));
            report = Some(out);
            python(root, &dir, &host.search_path)?
        }
        Tool::Go => {
            args.extend(["test", "-json"].map(OsString::from));
            if selection.everything {
                args.push("./...".into());
            } else {
                if let Some(names) = chosen.pattern() {
                    args.push(format!("-run={names}").into());
                }
                let folders: BTreeSet<String> = chosen
                    .files
                    .iter()
                    .map(|(file, _)| {
                        let below = file.path.strip_prefix(&group.folder).unwrap_or(&file.path);
                        let below = below.trim_start_matches('/');
                        match below.rsplit_once('/') {
                            Some((folder, _)) => format!("./{folder}"),
                            None => ".".to_string(),
                        }
                    })
                    .collect();
                args.extend(folders.into_iter().map(OsString::from));
            }
            program(&["go"])?
        }
    };
    Ok(Plan {
        program,
        args,
        dir,
        report,
    })
}

fn with_path(option: &str, path: &Path) -> OsString {
    let mut argument = OsString::from(option);
    argument.push(path);
    argument
}

/// The files to run, each with its chosen tests where those are not all of them.
struct Chosen<'a> {
    tool: Tool,
    room: usize,
    files: Vec<(&'a TestFile, Option<Vec<&'a TestCase>>)>,
}

impl<'a> Chosen<'a> {
    fn new(group: &'a TestGroup, selection: &Selection, room: usize) -> Self {
        let files = group
            .files
            .iter()
            .filter_map(|file| {
                let tests = selection.files.get(&file.path)?;
                let tests = tests.as_ref().map(|ids| {
                    file.tests
                        .iter()
                        .filter(|test| ids.contains(&test.id))
                        .collect()
                });
                Some((file, tests))
            })
            .collect();
        Self {
            tool: group.tool,
            room,
            files,
        }
    }

    fn files_fit(&self) -> bool {
        // The folder in front of each is not counted, so this leaves room for it.
        let length: usize = self
            .files
            .iter()
            .map(|(file, _)| file.path.len() + 80)
            .sum();
        length <= self.room
    }

    /// One pattern for the names of the chosen tests, or nothing when whole files
    /// are to run.
    fn pattern(&self) -> Option<String> {
        let mut names = BTreeSet::new();
        for (file, tests) in &self.files {
            // Go runs whole folders, so a file there stands for its tests.
            let tests = match tests {
                Some(tests) => tests.clone(),
                None if self.tool == Tool::Go => file.tests.iter().collect(),
                None => return None,
            };
            for test in tests {
                let mut test = test;
                if self.tool == Tool::Node {
                    // A test inside another one runs only if that one does.
                    test = file
                        .tests
                        .iter()
                        .filter(|outer| test.name.starts_with(&outer.name))
                        .min_by_key(|outer| outer.name.len())
                        .unwrap_or(test);
                    // Up to version 20 Node compares a test's own title only.
                    names.insert(pattern_of(test, test.name.len() - 1));
                }
                names.insert(pattern_of(test, 0));
            }
        }
        let length: usize = names.iter().map(|name| name.len() + 1).sum();
        if names.is_empty() || length > self.room {
            return None;
        }
        let names: Vec<String> = names.into_iter().collect();
        Some(format!("^(?:{})$", names.join("|")))
    }

    fn pytest_ids(&self, root: &Path) -> Vec<OsString> {
        let mut ids = Vec::new();
        for (file, tests) in &self.files {
            let path = root.join(&file.path).into_os_string();
            match tests {
                None => ids.push(path),
                Some(tests) => ids.extend(tests.iter().map(|test| {
                    let mut id = path.clone();
                    for part in &test.name {
                        id.push("::");
                        id.push(part);
                    }
                    id
                })),
            }
        }
        let length: usize = ids.iter().map(|id| id.len() + 3).sum();
        if length <= self.room {
            return ids;
        }
        let paths: Vec<OsString> = self
            .files
            .iter()
            .map(|(file, _)| root.join(&file.path).into_os_string())
            .collect();
        if self.files_fit() {
            paths
        } else {
            Vec::new()
        }
    }
}

/// The pattern for a test's name from one of its parts on.
fn pattern_of(test: &TestCase, from: usize) -> String {
    let parts: Vec<String> = test.name[from..]
        .iter()
        .zip(&test.patterns[from..])
        .map(|(name, pattern)| pattern.clone().unwrap_or_else(|| escaped(name)))
        .collect();
    parts.join(" ")
}

/// The targets and names for Cargo. Tests in the documentation are left out: Cargo
/// runs those apart from all others.
fn cargo_args(chosen: &Chosen, everything: bool) -> Vec<OsString> {
    if everything {
        return vec!["--tests".into()];
    }
    let mut targets = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut whole_target = false;
    for (file, tests) in &chosen.files {
        let Some(target) = &file.target else { continue };
        targets.insert(target.kind.clone());
        // A file in `tests` is a program of its own, which can hold tests that only
        // it knows.
        whole_target |= tests.is_none()
            && target.module.is_empty()
            && matches!(target.kind, TargetKind::Test(_));
        let tests: Vec<&TestCase> = match tests {
            Some(tests) => tests.clone(),
            None => file.tests.iter().collect(),
        };
        for test in tests {
            let name = [target.module.as_slice(), test.name.as_slice()].concat();
            let name = name.join("::");
            static NAME: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r"^\w+(?:::\w+)*$").expect("valid pattern"));
            if NAME.is_match(&name) {
                names.insert(name);
            }
        }
    }
    let mut args: Vec<OsString> = Vec::new();
    for target in targets {
        match target {
            TargetKind::Lib => args.push("--lib".into()),
            TargetKind::Bin(name) if name.is_empty() => args.push("--bins".into()),
            // In one piece: a file can have a name like an option.
            TargetKind::Bin(name) => args.push(format!("--bin={name}").into()),
            TargetKind::Test(name) => args.push(format!("--test={name}").into()),
        }
    }
    let length: usize = names.iter().map(|name| name.len() + 1).sum();
    if !whole_target && !names.is_empty() && length <= chosen.room {
        args.extend(["--".into(), "--exact".into()]);
        args.extend(names.into_iter().map(OsString::from));
    }
    args
}

/// `start` in the package that the project has installed, looking up from `dir` the
/// way Node does.
fn installed(root: &Path, dir: &Path, package: &str, start: &str) -> Option<PathBuf> {
    folders_above(root, &dir.join("package.json"))
        .map(|folder| folder.join("node_modules").join(package).join(start))
        .find(|path| path.is_file())
}

/// A program by the first of its names that is on the path.
fn program(names: &[&str], search_path: &OsStr) -> Result<OsString, Problem> {
    names
        .iter()
        .find_map(|name| {
            std::env::split_paths(search_path)
                .map(|folder| folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
                .find(|path| path.is_file())
        })
        .map(PathBuf::into_os_string)
        .ok_or_else(|| Problem::NoProgram(names[0].to_string()))
}

/// The Python of the project's own environment, or the one of this computer.
fn python(root: &Path, dir: &Path, search_path: &OsStr) -> Result<OsString, Problem> {
    // On Windows `python3` can be a stand-in that only opens the store.
    let (inside, names) = if cfg!(windows) {
        ("Scripts/python.exe", ["python", "python3"])
    } else {
        ("bin/python", ["python3", "python"])
    };
    folders_above(root, &dir.join("pytest.ini"))
        .flat_map(|folder| [".venv", "venv"].map(|name| folder.join(name).join(inside)))
        .find(|path| path.is_file())
        .map_or_else(
            || program(&names, search_path),
            |path| Ok(path.into_os_string()),
        )
}

/// What the project's own scripts give Node besides `--test`, such as the loader that
/// its tests need.
fn node_flags(dir: &Path) -> Vec<String> {
    const WITH_VALUE: [&str; 9] = [
        "--import",
        "--require",
        "-r",
        "--loader",
        "--experimental-loader",
        "--conditions",
        "-C",
        "--env-file",
        "--env-file-if-exists",
    ];
    let Some(json) = read(&dir.join("package.json"))
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    else {
        return Vec::new();
    };
    let Some(scripts) = json["scripts"].as_object() else {
        return Vec::new();
    };
    let commands = scripts
        .values()
        .filter_map(|script| script.as_str())
        .flat_map(|script| script.split("&&"));
    for command in commands {
        let words: Vec<&str> = command
            .split_whitespace()
            .map(|word| word.trim_matches(['"', '\'']))
            .collect();
        let Some(node) = words.iter().position(|word| *word == "node") else {
            continue;
        };
        if !words[node..].contains(&"--test") {
            continue;
        }
        let mut flags = Vec::new();
        let mut rest = words[node + 1..].iter();
        while let Some(word) = rest.next() {
            let name = word.split('=').next().unwrap_or(word);
            if WITH_VALUE.contains(&name) {
                flags.push((*word).to_string());
                if name == *word {
                    flags.extend(rest.next().map(|value| (*value).to_string()));
                }
            } else if name.starts_with("--experimental-") && !name.contains("coverage") {
                flags.push((*word).to_string());
            }
        }
        if !flags.is_empty() {
            return flags;
        }
    }
    Vec::new()
}

/// Node takes the names of files for patterns, where `[id].test.js` is not itself. It
/// runs each file by its path from `dir`, and takes one that starts with `-` for an
/// option, whatever is put in front here, unless it gets the full path.
fn node_file(dir: &Path, path: &str) -> String {
    let (start, path) = match path.starts_with('-') {
        true => ("", dir.join(path).to_string_lossy().into_owned()),
        false => ("./", path.to_string()),
    };
    let mut name = start.to_string();
    for character in path.chars() {
        match character {
            '[' | '(' | '*' => name.extend(['[', character, ']']),
            // Node looks at these before the brackets around them.
            '{' => name.push('?'),
            _ => name.push(character),
        }
    }
    name
}

/// Node's own reports do not say where a test is. This one writes a line of JSON for
/// each test.
const NODE_REPORTER: &str = r#"
import { resolve } from "node:path";
import { inspect } from "node:util";

export default async function* report(source) {
  const names = [];
  const printed = new Map();
  // What a file printed comes with its path as it was given, a result with the full one.
  const fileOf = (data) => data.file && resolve(data.file);
  const compared = (cause, key) =>
    cause?.code === "ERR_ASSERTION" && ["==", "strictEqual", "deepEqual", "deepStrictEqual"].includes(cause.operator)
      ? inspect(cause[key]).slice(0, 2000)
      : undefined;
  for await (const { type, data } of source) {
    if (type === "test:start") {
      names.length = data.nesting;
      names[data.nesting] = data.name;
    } else if (type === "test:stderr" || type === "test:stdout") {
      printed.set(fileOf(data), ((printed.get(fileOf(data)) ?? "") + data.message).slice(-20000));
    } else if (type === "test:pass" || type === "test:fail") {
      if (data.details?.type === "suite" && type === "test:pass") continue;
      const error = data.details?.error;
      const cause = error?.cause ?? error;
      yield JSON.stringify({
        name: [...names.slice(0, data.nesting), data.name],
        suite: data.details?.type === "suite",
        inner: error?.failureType === "subtestsFailed",
        file: data.file,
        line: data.line,
        ms: data.details?.duration_ms,
        passed: type === "test:pass",
        skipped: data.skip !== undefined || data.todo !== undefined,
        message: error && String(cause?.stack ?? cause?.message ?? cause),
        expected: compared(cause, "expected"),
        actual: compared(cause, "actual"),
        printed: type === "test:fail" ? printed.get(fileOf(data)) : undefined,
      }) + "\n";
    }
  }
}
"#;

#[cfg(test)]
pub(super) fn node_flags_of(dir: &Path) -> Vec<String> {
    node_flags(dir)
}
