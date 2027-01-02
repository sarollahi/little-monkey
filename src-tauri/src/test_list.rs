//! The tests of the open project: which there are, and what came out when they ran.
//!
//! Finding them ([`find`]) only reads files. A cloned project runs nothing by being
//! opened; its code runs when the user presses a button in the Tests panel. The
//! panel sends the ids of what it was shown, and the command is put together here
//! ([`plan`]) from a fresh look at the folder, as a program with its arguments and
//! without a shell. A model cannot reach these commands, for the same reason as
//! those of [`crate::verify`]: their names do not start with `tool_`.
//!
//! What a model can reach is [`for_agents`]: the same list, and runs in the
//! confinement of the agent's own commands. The runner's tools for it ask for
//! permission first.
//!
//! What a tool reports ([`report`]) is matched with what was found. The tool is
//! right where the two differ: a test that only it knows, such as one made in a
//! loop, is added, and one that it says nothing about counts as not run.

mod find;
pub mod for_agents;
mod plan;
mod report;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::process_table::ProcessProjector;
use crate::verify::{run_prepared, PreparedCommand};
use crate::{agent_worktrees::strip_verbatim, workspace, AppState};

/// A first run may have to compile everything. The user can stop it at any time.
const TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// Cargo and Go report on their output, so all of it has to fit.
const OUTPUT_CAP: usize = 16 * 1024 * 1024;
/// How much of its output is shown when a tool ended without a report.
const SHOWN_OUTPUT: usize = 8_000;
/// No colors, which would only be in the way.
const ENVIRONMENT: [(&str, &str); 2] = [("NO_COLOR", "1"), ("CARGO_TERM_COLOR", "never")];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Vitest,
    Jest,
    Node,
    Cargo,
    Pytest,
    Go,
    Playwright,
    Cypress,
    Gradle,
    /// A Swift package, on any system that has Swift.
    Swift,
    Xcode,
}

impl Tool {
    fn key(self) -> &'static str {
        match self {
            Tool::Vitest => "vitest",
            Tool::Jest => "jest",
            Tool::Node => "node",
            Tool::Cargo => "cargo",
            Tool::Pytest => "pytest",
            Tool::Go => "go",
            Tool::Playwright => "playwright",
            Tool::Cypress => "cypress",
            Tool::Gradle => "gradle",
            Tool::Swift => "swift",
            Tool::Xcode => "xcode",
        }
    }

    /// What it calls itself.
    pub fn name(self) -> &'static str {
        match self {
            Tool::Vitest => "Vitest",
            Tool::Jest => "Jest",
            Tool::Node => "Node.js",
            Tool::Cargo => "Cargo",
            Tool::Pytest => "pytest",
            Tool::Go => "Go",
            Tool::Playwright => "Playwright",
            Tool::Cypress => "Cypress",
            Tool::Gradle => "Gradle",
            Tool::Swift => "Swift",
            Tool::Xcode => "Xcode",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestList {
    /// The folder that was looked through.
    pub folder: String,
    pub groups: Vec<TestGroup>,
    /// There are more files than this list holds.
    pub cut: bool,
}

/// The tests that one tool runs from one folder.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestGroup {
    pub id: String,
    pub tool: Tool,
    /// Below the project's folder, with `/` between the parts. Empty for that
    /// folder itself.
    pub folder: String,
    pub files: Vec<TestFile>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestFile {
    /// Below the project's folder, as for [`TestGroup::folder`].
    pub path: String,
    pub tests: Vec<TestCase>,
    /// What this file is built into, where the tool has to be told.
    #[serde(skip)]
    target: Option<Target>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestCase {
    /// Tells it from the others in its file.
    pub id: String,
    /// From the outermost group to the test itself.
    pub name: Vec<String>,
    pub line: Option<u32>,
    /// No file says it. The tool made it known when it ran.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
    /// For each part of the name, what it can look like in a report where that is
    /// not simply the same text.
    #[serde(skip)]
    patterns: Vec<Option<String>>,
}

impl TestCase {
    fn new(name: Vec<String>, line: Option<u32>) -> Self {
        Self {
            id: id_of(&name),
            patterns: vec![None; name.len()],
            name,
            line,
            added: false,
        }
    }

    fn added(name: Vec<String>, line: Option<u32>) -> Self {
        Self {
            added: true,
            ..Self::new(name, line)
        }
    }
}

fn id_of(name: &[String]) -> String {
    name.join("\n")
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Cargo(CargoTarget),
    Unit(Unit),
}

impl TestFile {
    fn cargo(&self) -> Option<&CargoTarget> {
        match &self.target {
            Some(Target::Cargo(target)) => Some(target),
            _ => None,
        }
    }

    fn unit(&self) -> Option<&Unit> {
        match &self.target {
            Some(Target::Unit(unit)) => Some(unit),
            _ => None,
        }
    }
}

/// Where Gradle and Apple's tools have the tests of a file. Their reports name
/// classes and no files.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Unit {
    /// Gradle's task, or the test target of a package or an app. Empty if the
    /// folders do not tell it.
    name: String,
    /// What Java and Kotlin put in front of the names of classes.
    package: String,
    /// The classes, or other types with tests, that are in no other.
    classes: Vec<String>,
    /// A single test can be asked for, and not only its class or everything.
    by_name: bool,
}

/// One of the programs that Cargo makes of a package, with the module that a file
/// is in it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CargoTarget {
    kind: TargetKind,
    /// The file it starts from, below the package's folder.
    root: String,
    module: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum TargetKind {
    Lib,
    Bin(String),
    Test(String),
}

/// What the panel asks for: a file, or some of its tests.
#[derive(Clone, Debug, Deserialize)]
pub struct Chosen {
    pub path: String,
    /// Their ids. All of the file's without it.
    pub tests: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Passed,
    Failed,
    Skipped,
    NotRun,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Place {
    pub path: String,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Failure {
    pub message: String,
    pub place: Option<Place>,
    /// The panel shows the message, which says it too.
    #[serde(skip)]
    pub compared: Option<Compared>,
}

/// Two values that should have been the same, where the tool says which is which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compared {
    pub expected: String,
    pub actual: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestReport {
    pub outcome: Outcome,
    pub duration_ms: Option<f64>,
    pub failure: Option<Failure>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FileReport {
    pub path: String,
    /// The file itself does not work, so its tests could not run.
    pub failure: Option<Failure>,
    /// By the ids of the tests.
    pub tests: BTreeMap<String, TestReport>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Ended {
    Finished,
    Stopped,
    TimedOut,
    /// The tool is not among the project's packages.
    NotInstalled,
    /// There is no such program on this computer.
    NoProgram,
    /// The tool is there, but not the browser or app that it runs tests in. The
    /// detail is the command that installs it.
    NoBrowser,
    /// These tests need a Mac, and this is none.
    OnlyOnMac,
    /// It ended without saying how the tests went, or with a complaint of its own.
    Failed,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReport {
    /// As the files are now, with the tests that only the tool knew.
    pub group: TestGroup,
    pub files: Vec<FileReport>,
    pub ended: Ended,
    /// What the tool said, when `ended` needs an explanation. The name of the
    /// program for [`Ended::NoProgram`], and a command for [`Ended::NoBrowser`].
    pub detail: Option<String>,
    pub duration_ms: u64,
}

/// The tests of the open folder.
#[tauri::command]
pub async fn test_list_find(state: tauri::State<'_, AppState>) -> Result<TestList, String> {
    let root = strip_verbatim(workspace::primary_root_canon(state.inner())?);
    tauri::async_runtime::spawn_blocking(move || find::find(&root))
        .await
        .map_err(|error| error.to_string())
}

/// Runs the tests of one group: all of them, or those in `chosen`. `run_id` is what
/// `tools_cancel_running` stops it by.
#[tauri::command]
pub async fn test_list_run(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    run_id: String,
    group: String,
    chosen: Option<Vec<Chosen>>,
) -> Result<RunReport, String> {
    let root = strip_verbatim(workspace::primary_root_canon(state.inner())?);
    run(
        state.inner(),
        &root,
        &run_id,
        &group,
        chosen,
        crate::bounded_execution::AppProcessProjector::shared(app),
    )
    .await
}

async fn run(
    state: &AppState,
    root: &Path,
    run_id: &str,
    group: &str,
    chosen: Option<Vec<Chosen>>,
    projector: std::sync::Arc<dyn ProcessProjector>,
) -> Result<RunReport, String> {
    if run_id.is_empty() {
        return Err("A test run needs an id".to_string());
    }
    let running = state.running_commands.begin().await;
    let folder = root.to_path_buf();
    let found = tokio::task::spawn_blocking(move || find::find(&folder))
        .await
        .map_err(|error| error.to_string())?;
    let mut group = found
        .groups
        .into_iter()
        .find(|candidate| candidate.id == group)
        .ok_or_else(|| "These tests are no longer in the project".to_string())?;
    let selection = Selection::new(&mut group, chosen)?;

    let report_dir = ReportDir::new()?;
    let host = plan::Host {
        report_dir: report_dir.path(),
        search_path: std::env::var_os("PATH").unwrap_or_default(),
        room: plan::MAX_ARGUMENT_CHARS,
        cannot_end_others: false,
    };
    let plan = match plan::plan(root, &group, &selection, &host) {
        Ok(plan) => plan,
        Err(problem) => return Ok(RunReport::of_problem(group, problem)),
    };
    let env: Vec<(&str, &str)> = ENVIRONMENT
        .into_iter()
        .chain(plan.env.iter().map(|(key, value)| (*key, value.as_str())))
        .collect();
    let command = |program, args| PreparedCommand {
        program,
        args,
        dir: &plan.dir,
        env: &env,
        timeout: TIMEOUT,
        output_cap: OUTPUT_CAP,
        cancel_key: run_id,
        turn_id: None,
        // The user runs these tests, and their browsers have a sandbox of their own.
        inner_sandbox: matches!(group.tool, Tool::Playwright | Tool::Cypress),
    };
    let first = command(plan.program, plan.args);
    let note = |name: &str, text: &str| {
        let _ = std::fs::write(report_dir.path().join(name), text);
    };
    let words = std::iter::once(&first.program).chain(&first.args);
    let words: Vec<_> = words.map(|word| word.to_string_lossy()).collect();
    note("_command.txt", &format!("in {}\n{}\n", first.dir.display(), words.join("\n")));
    let result = run_prepared(state, first, &running, projector.clone()).await;
    let duration_ms = result.duration_ms;
    let output = match result.outcome {
        Ok(output) => output,
        Err(message) => {
            let ended = match (result.cancelled, result.timed_out) {
                (true, _) => Ended::Stopped,
                (_, true) => Ended::TimedOut,
                _ => Ended::Failed,
            };
            let detail = (ended == Ended::Failed).then_some(message);
            return Ok(RunReport::without_results(
                group,
                ended,
                detail,
                duration_ms,
            ));
        }
    };

    note("_code.txt", &format!("{:?}", output.code));
    note("_stdout.txt", &output.stdout);
    note("_stderr.txt", &output.stderr);

    let mut written = Vec::new();
    // Xcode's report is a folder that only its own program can read.
    if let Some((program, args)) = plan.reader {
        match run_prepared(state, command(program, args), &running, projector)
            .await
            .outcome
        {
            Ok(read) if read.code == Some(0) => {
                note("_read.json", &read.stdout);
                written.push(Written {
                    name: String::new(),
                    text: read.stdout,
                })
            }
            // Nothing was built, or this Xcode is older than its `test-results`.
            Ok(read) => {
                let printed = format!("{}\n{}", output.stdout, output.stderr);
                let text = [report::errors_in(&printed), read.stderr].join("\n\n");
                let detail = Some(shown_output("", &text));
                return Ok(RunReport::without_results(
                    group,
                    Ended::Failed,
                    detail,
                    duration_ms,
                ));
            }
            Err(message) => {
                return Ok(RunReport::without_results(
                    group,
                    Ended::Failed,
                    Some(message),
                    duration_ms,
                ))
            }
        }
    }
    let root = root.to_path_buf();
    tokio::task::spawn_blocking(move || {
        if let Some(path) = &plan.report {
            written = Written::read(path);
        }
        let printed = Printed {
            code: output.code,
            stdout: output.stdout,
            stderr: output.stderr,
        };
        RunReport::read(&root, group, &selection, &written, &printed, duration_ms)
    })
    .await
    .map_err(|error| error.to_string())
}

/// A file that a tool reported in.
#[derive(Debug)]
struct Written {
    /// Below the folder of the reports, if there are several.
    name: String,
    text: String,
}

impl Written {
    /// A file, or all of a folder.
    fn read(path: &Path) -> Vec<Self> {
        walkdir::WalkDir::new(path)
            .sort_by_file_name()
            .into_iter()
            .flatten()
            .filter(|entry| entry.file_type().is_file())
            .filter_map(|entry| {
                let bytes = std::fs::read(entry.path()).ok()?;
                Some(Self {
                    name: below(path, entry.path())?,
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                })
            })
            .collect()
    }
}

/// What a tool left behind besides its report.
struct Printed {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl RunReport {
    fn without_results(
        group: TestGroup,
        ended: Ended,
        detail: Option<String>,
        duration_ms: u64,
    ) -> Self {
        Self {
            group,
            files: Vec::new(),
            ended,
            detail,
            duration_ms,
        }
    }

    fn of_problem(group: TestGroup, problem: plan::Problem) -> Self {
        let (ended, detail) = match problem {
            plan::Problem::NotInstalled => (Ended::NotInstalled, None),
            plan::Problem::NoProgram(name) => (Ended::NoProgram, Some(name)),
            plan::Problem::OnlyOnMac => (Ended::OnlyOnMac, None),
            plan::Problem::Other(message) => (Ended::Failed, Some(message)),
        };
        Self::without_results(group, ended, detail, 0)
    }

    /// Matches what the tool said with the tests that were to run.
    fn read(
        root: &Path,
        mut group: TestGroup,
        selection: &Selection,
        written: &[Written],
        printed: &Printed,
        duration_ms: u64,
    ) -> Self {
        let (stdout, stderr) = (&printed.stdout, &printed.stderr);
        let parsed = report::parse(root, &group, selection, written, stdout, stderr);
        let (problems, install) = (parsed.problems.join("\n\n"), parsed.install);
        let files = report::merge(&mut group, selection, parsed);
        let explained = files.iter().any(|file| {
            file.failure.is_some()
                || file
                    .tests
                    .values()
                    .any(|test| test.outcome == Outcome::Failed)
        });
        let (ended, detail) = if let Some(command) = install {
            (Ended::NoBrowser, Some(command.to_string()))
        } else if !problems.is_empty() {
            (Ended::Failed, Some(shown_output("", &problems)))
        } else if printed.code != Some(0) && !explained {
            let output = shown_output(&printed.stdout, &printed.stderr);
            (Ended::Failed, Some(output))
        } else {
            (Ended::Finished, None)
        };
        Self {
            group,
            files,
            ended,
            detail,
            duration_ms,
        }
    }
}

/// The end of what a tool printed, its errors last.
fn shown_output(stdout: &str, stderr: &str) -> String {
    let parts: Vec<String> = [stdout, stderr]
        .into_iter()
        .map(|text| {
            let text = report::without_colors(text).trim().to_string();
            crate::output_cap::cap_tail(text, SHOWN_OUTPUT / 2).0
        })
        .filter(|text| !text.is_empty())
        .collect();
    parts.join("\n\n")
}

/// Which files and tests of a group to run.
struct Selection {
    /// Nothing was left out.
    everything: bool,
    /// By path. `None` stands for all tests of the file.
    files: BTreeMap<String, Option<BTreeSet<String>>>,
}

impl Selection {
    /// Checks `chosen` against what was found. A test that only the tool knows is
    /// in no file's text; it is taken by its name and added to `group`.
    fn new(group: &mut TestGroup, chosen: Option<Vec<Chosen>>) -> Result<Self, String> {
        let Some(chosen) = chosen else {
            return Ok(Self {
                everything: true,
                files: group
                    .files
                    .iter()
                    .map(|file| (file.path.clone(), None))
                    .collect(),
            });
        };
        let mut files = BTreeMap::new();
        for Chosen { path, tests } in chosen {
            let file = group
                .files
                .iter_mut()
                .find(|file| file.path == path)
                .ok_or_else(|| format!("There are no tests in {path} any more"))?;
            for id in tests.iter().flatten() {
                if !file.tests.iter().any(|test| test.id == *id) {
                    let name: Vec<String> = id.split('\n').map(str::to_string).collect();
                    file.tests.push(TestCase::added(name, None));
                }
            }
            files.insert(path, tests.map(|ids| ids.into_iter().collect()));
        }
        if files.is_empty() {
            return Err("No tests were chosen".to_string());
        }
        Ok(Self {
            everything: false,
            files,
        })
    }

    fn has(&self, path: &str, id: &str) -> bool {
        self.files
            .get(path)
            .is_some_and(|tests| tests.as_ref().is_none_or(|tests| tests.contains(id)))
    }
}

/// A folder of its own for what a tool writes, gone when the run is over.
struct ReportDir(std::path::PathBuf);

impl ReportDir {
    fn new() -> Result<Self, String> {
        let path =
            std::env::temp_dir().join(format!("little-monkey-tests-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path)
            .map_err(|error| format!("Could not create {}: {error}", path.display()))?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ReportDir {
    fn drop(&mut self) {
        #[cfg(test)]
        tests::trial::keep(&self.0);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `path` below `root` with `/` between its parts, if it is in there.
fn below(root: &Path, path: &Path) -> Option<String> {
    let inner = path.strip_prefix(root).ok()?;
    let parts: Vec<_> = inner
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    Some(parts.join("/"))
}
