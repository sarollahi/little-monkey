//! The command that runs some tests of a group: a program and its arguments, never
//! a line for a shell.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::find::swift::XcodeProject;
use super::find::{escaped, folders_above, read};
use super::{Selection, TargetKind, TestCase, TestFile, TestGroup, Tool, Unit};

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
    pub env: Vec<(&'static str, String)>,
    /// The file, or the folder, that the tool writes its report to.
    pub report: Option<PathBuf>,
    /// The program and its arguments that print the report, if only it can read it.
    pub reader: Option<(OsString, Vec<OsString>)>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Problem {
    /// The tool is not among the packages of the project.
    NotInstalled,
    NoProgram(String),
    OnlyOnMac,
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
    let write = |name: &str, text: &str| {
        let path = report_dir.join(name);
        std::fs::write(&path, text)
            .map(|()| path.clone())
            .map_err(|error| Problem::Other(format!("Could not write {}: {error}", path.display())))
    };
    let mut args: Vec<OsString> = Vec::new();
    let mut env = Vec::new();
    let mut report = None;
    let mut reader = None;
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
            let reporter = write("reporter.mjs", NODE_REPORTER)?;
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
        Tool::Playwright => {
            let start =
                installed(root, &dir, "@playwright/test", "cli.js").ok_or(Problem::NotInstalled)?;
            let out = report_dir.join("report.json");
            args.push(start.into());
            args.extend(["test", "--reporter=json"].map(OsString::from));
            if !selection.everything {
                args.extend(chosen.playwright_places(root));
            }
            // The first is for versions before there was the second.
            let path = out.to_string_lossy().into_owned();
            env.push(("PLAYWRIGHT_JSON_OUTPUT_NAME", path.clone()));
            env.push(("PLAYWRIGHT_JSON_OUTPUT_FILE", path));
            report = Some(out);
            program(&["node"])?
        }
        Tool::Cypress => {
            let start =
                installed(root, &dir, "cypress", "package.json").ok_or(Problem::NotInstalled)?;
            let out = report_dir.join("report.json");
            let runs = chosen.cypress_runs(root, &dir, selection.everything);
            args.push(write("run.cjs", CYPRESS_RUNNER)?.into());
            args.push(start.parent().unwrap_or(&start).into());
            args.push(write("runs.json", &runs.to_string())?.into());
            args.push(out.clone().into());
            report = Some(out);
            program(&["node"])?
        }
        Tool::Gradle => {
            let out = report_dir.join("results");
            let settings = write("results.gradle", GRADLE_SETTINGS)?;
            // What the `gradlew` scripts do, without a shell on any system.
            let wrapper = dir.join("gradle/wrapper/gradle-wrapper.jar");
            let program = if wrapper.is_file() {
                args.push("-classpath".into());
                args.push(wrapper.into());
                args.push("org.gradle.wrapper.GradleWrapperMain".into());
                java(&host.search_path)?
            } else {
                program(&["gradle"]).or_else(|problem| {
                    std::env::split_paths(&host.search_path)
                        .map(|folder| folder.join("gradle.bat"))
                        .find(|path| cfg!(windows) && path.is_file())
                        .map(PathBuf::into_os_string)
                        .ok_or(problem)
                })?
            };
            args.extend(
                [
                    "--console=plain",
                    // One broken module must not keep the others from running.
                    "--continue",
                    // Nothing stays behind when the run is over or was stopped.
                    "--no-daemon",
                    "--init-script",
                ]
                .map(OsString::from),
            );
            args.push(settings.into());
            args.push(with_path("-PlittleMonkeyResults=", &out));
            args.extend(chosen.gradle_tasks(selection.everything));
            report = Some(out);
            program
        }
        Tool::Swift => {
            // Only the results of Swift Testing get there. It adds to the name.
            let out = report_dir.join("results");
            std::fs::create_dir(&out).map_err(|error| Problem::Other(error.to_string()))?;
            args.push("test".into());
            args.push("--xunit-output".into());
            args.push(out.join("report.xml").into());
            if !selection.everything {
                if let Some(names) = chosen.swift_names() {
                    args.extend(["--filter".into(), names.into()]);
                }
            }
            report = Some(out);
            program(&["swift"])?
        }
        Tool::Xcode => {
            if !cfg!(target_os = "macos") {
                return Err(Problem::OnlyOnMac);
            }
            let tools = crate::ios_simulator::tools()
                .ok_or_else(|| Problem::NoProgram("Xcode".to_string()))?;
            let project = XcodeProject::read(&dir)
                .ok_or_else(|| Problem::Other("There is no Xcode project any more".to_string()))?;
            let place = if project.for_phone {
                let devices = tools.devices().map_err(Problem::Other)?;
                // One that runs already, or else the newest.
                let phone = devices
                    .iter()
                    .filter(|device| device.name.starts_with("iPhone"))
                    .max_by_key(|device| device.running)
                    .ok_or_else(|| Problem::Other("Xcode has no iPhone simulator".to_string()))?;
                format!("platform=iOS Simulator,id={}", phone.udid)
            } else {
                "platform=macOS".to_string()
            };
            let bundle = report_dir.join("result.xcresult");
            args.extend(xcode_args(&project, &place, &bundle));
            if !selection.everything {
                args.extend(chosen.xcode_names());
            }
            let read = ["xcresulttool", "get", "test-results", "tests", "--path"];
            let read = read.map(OsString::from).into_iter();
            reader = Some((
                "/usr/bin/xcrun".into(),
                read.chain([bundle.into(), "--compact".into()]).collect(),
            ));
            "/usr/bin/xcodebuild".into()
        }
    };
    Ok(Plan {
        program,
        args,
        dir,
        env,
        report,
        reader,
    })
}

/// What opens the project, apart from the names of tests.
pub(super) fn xcode_args(project: &XcodeProject, place: &str, bundle: &Path) -> Vec<OsString> {
    vec![
        "test".into(),
        project.option.into(),
        project.path.clone().into(),
        "-scheme".into(),
        project.scheme.clone().into(),
        "-destination".into(),
        place.into(),
        "-resultBundlePath".into(),
        bundle.into(),
    ]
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

fn is_word(name: &str) -> bool {
    let mut characters = name.chars();
    characters.all(|character| character.is_alphanumeric() || character == '_')
}

/// Names of classes and tests as Java, Kotlin and Swift have them, without what has a
/// meaning in a pattern of Gradle or for a program that is a script on Windows.
fn is_plain(name: &str) -> bool {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[\w$][\w$ ,'-]*$").expect("valid pattern"));
    NAME.is_match(name)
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

    /// Patterns for whole paths, each with the line of a test. Playwright runs what is
    /// there, for every browser that the project names.
    fn playwright_places(&self, root: &Path) -> Vec<OsString> {
        let whole = |file: &TestFile| {
            // With the separators that the system uses, as they are compared as text.
            let path: PathBuf = root.join(&file.path).components().collect();
            format!("^{}$", escaped(&path.to_string_lossy()))
        };
        let mut places = BTreeSet::new();
        for (file, tests) in &self.files {
            let lines: Option<Vec<u32>> = tests
                .as_ref()
                .and_then(|tests| tests.iter().map(|test| test.line).collect());
            match lines {
                Some(lines) => {
                    places.extend(lines.iter().map(|line| format!("{}:{line}", whole(file))));
                }
                None => {
                    places.insert(whole(file));
                }
            }
        }
        let fits = |places: &BTreeSet<String>| {
            places.iter().map(|place| place.len() + 3).sum::<usize>() <= self.room
        };
        if !fits(&places) {
            places = self.files.iter().map(|(file, _)| whole(file)).collect();
        }
        if !fits(&places) {
            places.clear();
        }
        places.into_iter().map(OsString::from).collect()
    }

    /// What `cypress.run` is called with, once for each kind of test. It cannot be
    /// asked for a single test, so a file is the least.
    fn cypress_runs(&self, root: &Path, dir: &Path, everything: bool) -> serde_json::Value {
        let settings = ["js", "ts", "mjs", "cjs", "mts", "cts"]
            .iter()
            .find_map(|end| read(&dir.join(format!("cypress.config.{end}"))))
            .unwrap_or_default();
        static COMPONENT: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\bcomponent\s*[:(]").expect("valid pattern"));
        let has_components = COMPONENT.is_match(&settings);
        let is_component = |file: &TestFile| {
            has_components
                && !file
                    .path
                    .split('/')
                    .any(|part| matches!(part, "e2e" | "integration"))
        };
        let mut runs = Vec::new();
        for (kind, wanted) in [("e2e", false), ("component", true)] {
            let specs: Vec<String> = self
                .files
                .iter()
                .filter(|(file, _)| is_component(file) == wanted)
                .map(|(file, _)| root.join(&file.path).to_string_lossy().into_owned())
                .collect();
            if specs.is_empty() {
                continue;
            }
            let mut run = serde_json::json!({
                "project": dir.to_string_lossy(),
                "testingType": kind,
                "quiet": true,
            });
            // They are given as one pattern, in which these would be something else.
            let is_path =
                |spec: &String| !spec.contains(['*', '?', '[', ']', '{', '}', '(', ')', '!', ',']);
            if !everything && specs.iter().all(is_path) {
                run["spec"] = specs.join(",").into();
            }
            runs.push(run);
        }
        runs.into()
    }

    /// Each task, and after it what it is to run.
    fn gradle_tasks(&self, everything: bool) -> Vec<OsString> {
        let mut tasks: BTreeMap<&str, Option<BTreeSet<String>>> = BTreeMap::new();
        for (file, tests) in &self.files {
            let Some(unit) = file.unit() else { continue };
            let names = tasks
                .entry(&unit.name)
                .or_insert_with(|| (unit.by_name && !everything).then(BTreeSet::new));
            let Some(names) = names else { continue };
            let full = |class: &str| match unit.package.as_str() {
                "" => class.to_string(),
                package => format!("{package}.{class}"),
            };
            let chosen = tests.as_ref().and_then(|tests| {
                let names = tests.iter().map(|test| {
                    let (method, classes) = test.name.split_last()?;
                    (!test.added && !classes.is_empty() && is_plain(method)).then(|| {
                        let name = format!("{}.{method}", full(&classes.join("$")));
                        // What can be at its end for Gradle: see `jvm_source`.
                        let more = test.patterns.last().is_some_and(Option::is_some);
                        let more = ["$*", "[*"].into_iter().filter(move |_| more);
                        let more: Vec<_> = more.map(|end| format!("{name}{end}")).collect();
                        std::iter::once(name).chain(more)
                    })
                });
                let names = names.collect::<Option<Vec<_>>>()?;
                Some(names.into_iter().flatten().collect::<Vec<String>>())
            });
            match chosen {
                Some(chosen) => names.extend(chosen),
                None => names.extend(unit.classes.iter().flat_map(|class| {
                    // With the classes inside of it.
                    [full(class), format!("{}$*", full(class))]
                })),
            }
        }
        let mut length = 0;
        let mut args: Vec<OsString> = Vec::new();
        for (task, names) in &tasks {
            args.push(task.into());
            for name in names.iter().flatten() {
                length += name.len() + 9;
                args.push(format!("--tests={name}").into());
            }
        }
        if length > self.room {
            return tasks.keys().map(OsString::from).collect();
        }
        args
    }

    /// A pattern for `Target.Type/test`, and for what Swift Testing adds to it.
    fn swift_names(&self) -> Option<String> {
        let mut names = BTreeSet::new();
        for (file, tests) in &self.files {
            let target = match file.unit() {
                Some(Unit { name, .. }) if !name.is_empty() => escaped(name),
                _ => r"\w+".to_string(),
            };
            let tests = tests.clone().unwrap_or_else(|| file.tests.iter().collect());
            for test in tests {
                let inner = test.name.iter().map(|part| match is_word(part) {
                    true => escaped(part),
                    // A name of any words, which is in backticks there.
                    false => format!("`?{}`?", escaped(part)),
                });
                let inner: Vec<String> = inner.collect();
                names.insert(format!("{target}\\.{}", inner.join("/")));
            }
        }
        let length: usize = names.iter().map(|name| name.len() + 1).sum();
        if names.is_empty() || length > self.room {
            return None;
        }
        let names: Vec<String> = names.into_iter().collect();
        Some(format!("^(?:{})(?:\\(|$)", names.join("|")))
    }

    /// Nothing if one of them cannot be named, which runs them all.
    fn xcode_names(&self) -> Vec<OsString> {
        let mut names = BTreeSet::new();
        for (file, tests) in &self.files {
            let Some(unit) = file.unit().filter(|unit| is_plain(&unit.name)) else {
                return Vec::new();
            };
            let tests = tests.clone().unwrap_or_else(|| file.tests.iter().collect());
            for test in tests {
                // Xcode wants the parameters of a function too, so its type has to do,
                // or the target for a type with a name of any words.
                let parts = match test.name.as_slice() {
                    [_] => &[],
                    [outer, ..] if !is_word(outer) => &[],
                    [outer, ..] if !unit.by_name => std::slice::from_ref(outer),
                    all => all,
                };
                names.insert(
                    std::iter::once(&unit.name)
                        .chain(parts)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("/"),
                );
            }
        }
        let length: usize = names.iter().map(|name| name.len() + 16).sum();
        if length > self.room {
            return Vec::new();
        }
        names
            .into_iter()
            .map(|name| format!("-only-testing:{name}").into())
            .collect()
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
        let Some(target) = file.cargo() else { continue };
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

/// The Java that `gradlew` would take.
fn java(search_path: &OsStr) -> Result<OsString, Problem> {
    std::env::var_os("JAVA_HOME")
        .map(|home| {
            Path::new(&home)
                .join("bin")
                .join(format!("java{}", std::env::consts::EXE_SUFFIX))
        })
        .filter(|path| path.is_file())
        .map_or_else(
            || program(&["java"], search_path),
            |path| Ok(path.into_os_string()),
        )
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

/// Calls what Cypress has for this, and passes on what it says of each test.
const CYPRESS_RUNNER: &str = r#"
const { readFileSync, writeFileSync } = require("node:fs");
const [, , place, runs, out] = process.argv;

(async () => {
  const report = { runs: [], problems: [] };
  try {
    const cypress = require(place);
    for (const options of JSON.parse(readFileSync(runs, "utf8"))) {
      const result = await cypress.run(options);
      if (result.status === "failed") report.problems.push(String(result.message));
      for (const { spec, error, tests } of result.runs ?? []) {
        report.runs.push({
          file: spec.absolute ?? spec.relative,
          error,
          tests: (tests ?? []).map((test) => ({
            name: test.title,
            state: test.state,
            message: test.displayError,
            ms: test.duration,
          })),
        });
      }
    }
  } catch (error) {
    report.problems.push(String(error?.message ?? error));
  }
  writeFileSync(out, JSON.stringify(report));
  process.exit(0);
})();
"#;

/// Has each task report to a folder of its own, which is new for each run. In the
/// usual place there could be results of an earlier one. This is done last, after
/// every plugin has had its say.
///
/// A report has the title of a test, or only the values that it ran with, so the name
/// that it has in the code is written down beside it.
const GRADLE_SETTINGS: &str = r#"
import org.gradle.api.tasks.testing.TestDescriptor
import org.gradle.api.tasks.testing.TestListener
import org.gradle.api.tasks.testing.TestResult

class LittleMonkeyNames implements TestListener {
    File file

    void beforeSuite(TestDescriptor suite) {}
    void afterSuite(TestDescriptor suite, TestResult result) {}
    void beforeTest(TestDescriptor test) {}
    synchronized void afterTest(TestDescriptor test, TestResult result) {
        try {
            def line = [test.className, test.name, test.displayName, result.resultType.name()]
            file.parentFile.mkdirs()
            file.append(groovy.json.JsonOutput.toJson(line) + "\n", "UTF-8")
        } catch (Exception ignored) {
            // The report alone has to do.
        }
    }
}

def results = gradle.startParameter.projectProperties["littleMonkeyResults"]
gradle.taskGraph.whenReady { graph ->
    graph.allTasks.each { task ->
        if (!(task instanceof org.gradle.api.tasks.testing.AbstractTestTask)) return
        def folder = new File(results, task.path.replace(":", "."))
        def report = task.reports.junitXml
        if (report.hasProperty("outputLocation")) {
            report.required.set(true)
            report.outputLocation.set(folder)
        } else {
            report.enabled = true
            report.destination = folder
        }
        def names = new File(new File(results, "names"), folder.name)
        task.addTestListener(new LittleMonkeyNames(file: names))
    }
}
"#;

/// The plan itself needs Xcode.
#[cfg(test)]
pub(super) fn xcode_names_of(group: &TestGroup, selection: &Selection) -> Vec<OsString> {
    Chosen::new(group, selection, MAX_ARGUMENT_CHARS).xcode_names()
}

/// The plan itself needs Swift.
#[cfg(test)]
pub(super) fn swift_names_of(group: &TestGroup, selection: &Selection) -> Option<String> {
    Chosen::new(group, selection, MAX_ARGUMENT_CHARS).swift_names()
}

#[cfg(test)]
pub(super) fn node_flags_of(dir: &Path) -> Vec<String> {
    node_flags(dir)
}
