//! `list_tests`, `run_tests` and `read_test_run`: the project's own tests for a
//! coding agent. See `little_monkey_lib::test_list::for_agents`.
//!
//! Listing only reads files. Running is a command of the agent like any other: the
//! same permission in every mode, never remembered, the same confinement, and a place
//! in the process table. But the model does not word it. It sends ids, each has to
//! lead to a test that is in the folder now, and the command is put together here.
//!
//! What came out is kept for as long as this process, which is the turn in the
//! background service, so that the model can read on without running again. All of it,
//! from a test's name to its message, is the word of the project's code: see
//! `protect_tool_result`.

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use little_monkey_lib::test_list::for_agents::{self, Known, Order, ALL};
use little_monkey_lib::test_list::{
    Ended, Failure, FileReport, Outcome, RunReport, TestCase, TestFile, TestGroup, TestReport,
};
use little_monkey_lib::{checkpoints, AppState};
use serde_json::{json, Map, Value};

use crate::permission::TerminalPermissions;
use crate::tools_cli;

pub const NAMES: [&str; 3] = ["list_tests", "run_tests", "read_test_run"];

/// For one call, over all tools that it starts.
const RUN_LIMIT: Duration = Duration::from_secs(15 * 60);
/// After waiting this long for a yes, the folder is looked through again.
const STALE_AFTER: Duration = Duration::from_secs(10);
const MAX_IDS: usize = 200;
const DEFAULT_LISTED: usize = 60;
const MAX_LISTED: usize = 200;
const GROUPS_IN_ANSWER: usize = 40;
/// Characters of what one answer describes. The rest is a call away.
const ANSWER_ROOM: usize = 16_000;
const MAX_NAME: usize = 200;
const MAX_HEADLINE: usize = 300;
/// Of a failure among others, and of the one that was asked for.
const SHORT_EXCERPT: usize = 1_200;
const LONG_EXCERPT: usize = 6_000;
const FAILURES_IN_ANSWER: usize = 10;
const ENTRIES_PER_READ: usize = 50;
const MAX_RUNS_KEPT: usize = 8;

/// The tools for a run with these permissions. Who may not run commands, as in a
/// schedule or a step that was not given any, may not run tests either.
pub fn definitions(perms: &TerminalPermissions) -> Vec<Value> {
    let tool = |name: &str, description: &str, properties: Value, required: Value| {
        json!({
            "type": "function",
            "function": {
                "name": name,
                "description": description,
                "parameters": {
                    "type": "object",
                    "properties": properties,
                    "required": required,
                    "additionalProperties": false
                }
            }
        })
    };
    vec![
        tool(
            NAMES[0],
            "List the automated tests of the project by tool, file and name, with their lines and the ids that run_tests takes. Reads files only and runs nothing. A project can have thousands, so narrow the list.",
            json!({
                "query": { "type": "string", "description": "Only tests with this text in their path or name." },
                "path": { "type": "string", "description": "Only tests in this file or folder." },
                "from": { "type": "integer", "description": "Go on from next_from of an earlier answer." },
                "max_results": { "type": "integer", "description": "1-200 (default 60)." }
            }),
            json!([]),
        ),
        tool(
            NAMES[1],
            "Run tests of the project and get the result of each: counts, and for every failure its message, place, and expected and actual values where the tool says them. Use this instead of run_shell for tests. It runs the project's code under the same permission and limits as run_shell, without network, for at most 15 minutes. Run what your change touches first, and everything once at the end.",
            json!({
                "ids": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Ids of groups, files or tests from list_tests, or [\"all\"]."
                }
            }),
            json!(["ids"]),
        ),
        tool(
            NAMES[2],
            "Read more of a test run of this answer, without running anything again.",
            json!({
                "run_id": { "type": "string", "description": "From run_tests." },
                "id": { "type": "string", "description": "One test or file, for its whole message." },
                "outcome": { "type": "string", "enum": ["failed", "not_run", "skipped", "passed"], "description": "Which tests to list (default failed)." },
                "from": { "type": "integer", "description": "Go on from next_from of an earlier answer." }
            }),
            json!(["run_id"]),
        ),
    ]
    .into_iter()
    .filter(|tool| may_use(perms, tool["function"]["name"].as_str().unwrap_or("")))
    .collect()
}

fn may_use(perms: &TerminalPermissions, name: &str) -> bool {
    name != NAMES[1] || perms.tool_allowed("run_shell")
}

/// On the heap, as the turn keeps room on its small stack for each tool, whichever runs.
pub fn run<'a>(
    state: &'a AppState,
    perms: &'a mut TerminalPermissions,
    name: &'a str,
    args: &'a Value,
    checkpoint_id: Option<&'a str>,
) -> Pin<Box<impl Future<Output = Result<Value, String>> + 'a>> {
    Box::pin(answer(state, perms, name, args, checkpoint_id))
}

async fn answer(
    state: &AppState,
    perms: &mut TerminalPermissions,
    name: &str,
    args: &Value,
    checkpoint_id: Option<&str>,
) -> Result<Value, String> {
    if !may_use(perms, name) {
        return Err("Running tests needs the permission to run commands, which this run was not given. Nothing was run.".to_string());
    }
    let root = for_agents::root(state)?;
    if name == NAMES[0] {
        let known = look(&root).await?;
        Ok(listed(&known, args))
    } else if name == NAMES[1] {
        run_tests(state, perms, &root, args, checkpoint_id).await
    } else {
        read_run(&root, args)
    }
}

// ------------------------------------------------------------------- what there is

/// The folder as it is now, with the tests that only an earlier run made known.
async fn look(root: &Path) -> Result<Known, String> {
    let folder = root.to_path_buf();
    let mut known = tokio::task::spawn_blocking(move || for_agents::look(&folder))
        .await
        .map_err(|error| error.to_string())?;
    let runs = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
    for run in runs.iter().filter(|run| run.root == root) {
        for part in &run.parts {
            known.add_from(&part.report.group);
        }
    }
    Ok(known)
}

fn listed(known: &Known, args: &Value) -> Value {
    let query = args["query"].as_str().unwrap_or("").trim().to_lowercase();
    let path = args["path"].as_str().unwrap_or("").trim();
    let path = path.trim_start_matches("./").trim_end_matches('/');
    let from = usize::try_from(args["from"].as_u64().unwrap_or(0)).unwrap_or(usize::MAX);
    let most = args["max_results"]
        .as_u64()
        .and_then(|most| usize::try_from(most).ok())
        .map_or(DEFAULT_LISTED, |most| most.clamp(1, MAX_LISTED));

    // A file whose tests cannot be read from it counts as one.
    let mut matching: Vec<(&TestGroup, &TestFile, Option<&TestCase>)> = Vec::new();
    for group in &known.list.groups {
        for file in &group.files {
            let below = file.path.strip_prefix(path);
            let is_there = below
                .is_some_and(|rest| path.is_empty() || rest.is_empty() || rest.starts_with('/'));
            if !is_there {
                continue;
            }
            let in_path = file.path.to_lowercase().contains(&query);
            if in_path && file.tests.is_empty() {
                matching.push((group, file, None));
            }
            let tests = file.tests.iter();
            let wanted =
                tests.filter(|test| in_path || name_of(test).to_lowercase().contains(&query));
            matching.extend(wanted.map(|test| (group, file, Some(test))));
        }
    }

    let mut files: Vec<Value> = Vec::new();
    let mut room = ANSWER_ROOM;
    let mut shown = 0;
    for (group, file, test) in matching.iter().skip(from).take(most) {
        let id = for_agents::file_id(group, file);
        let entry = test.map(|test| {
            json!({
                "id": for_agents::test_id(group, file, test),
                "name": cut(&name_of(test), MAX_NAME),
                "line": test.line,
            })
        });
        let is_new = files.last().is_none_or(|last| last["id"] != json!(id));
        let length = entry.as_ref().map_or(0, |entry| entry.to_string().len())
            + if is_new { file.path.len() + 80 } else { 0 };
        if length > room && shown > 0 {
            break;
        }
        room = room.saturating_sub(length);
        shown += 1;
        if is_new {
            files.push(json!({
                "id": id,
                "group": for_agents::group_id(group),
                "path": file.path,
                "tests": [],
            }));
        }
        let tests = files
            .last_mut()
            .and_then(|file| file["tests"].as_array_mut());
        if let (Some(tests), Some(entry)) = (tests, entry) {
            tests.push(entry);
        }
    }

    let groups = known.list.groups.iter().map(|group| {
        let mut entry = json!({
            "id": for_agents::group_id(group),
            "tool": group.tool.name(),
            "folder": group.folder,
            "files": group.files.len(),
            "tests": group.files.iter().map(|file| file.tests.len()).sum::<usize>(),
        });
        if !for_agents::can_run(group.tool) {
            entry["cannot_run"] = json!(only_for_the_user(group));
        }
        entry
    });
    let mut answer = json!({ "found": matching.len(), "files": files });
    if from == 0 {
        answer["groups"] = groups.take(GROUPS_IN_ANSWER).collect();
        let more = known.list.groups.len().saturating_sub(GROUPS_IN_ANSWER);
        if more > 0 {
            answer["more_groups"] = json!(more);
        }
    }
    let next = from.saturating_add(shown);
    if next < matching.len() {
        answer["next_from"] = json!(next);
    }
    if known.list.cut {
        answer["note"] = json!("The project has more test files than are looked at.");
    }
    answer
}

fn only_for_the_user(group: &TestGroup) -> String {
    format!(
        "{} does not work within the limits of your commands. Ask the user to run these in the Tests panel.",
        group.tool.name()
    )
}

fn name_of(test: &TestCase) -> String {
    test.name.join(" > ")
}

/// The start of `text` on one line.
fn cut(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

// -------------------------------------------------------------------- running them

/// One group of a run.
struct Part {
    report: RunReport,
    /// How many tests were to run.
    asked: usize,
}

struct Run {
    id: String,
    root: PathBuf,
    parts: Vec<Part>,
}

/// The last runs of this process.
static RUNS: Mutex<VecDeque<Run>> = Mutex::new(VecDeque::new());

async fn run_tests(
    state: &AppState,
    perms: &mut TerminalPermissions,
    root: &Path,
    args: &Value,
    checkpoint_id: Option<&str>,
) -> Result<Value, String> {
    let ids = ids_of(args)?;
    let mut orders = orders(&look(root).await?, &ids)?;
    let question = question(&orders);
    let asked = Instant::now();
    perms
        .request_openly(NAMES[1], NAMES[1], &question, &question)
        .await?;
    if asked.elapsed() > STALE_AFTER {
        orders = self::orders(&look(root).await?, &ids)?;
    }
    // Like a command: what the tests change is in no checkpoint.
    checkpoints::record_shell(state, checkpoint_id)?;

    let until = Instant::now() + RUN_LIMIT;
    let mut parts = Vec::new();
    for order in orders {
        let (_, asked) = order.size();
        let cwd = root.join(&order.group.folder);
        let left = until.saturating_duration_since(Instant::now());
        let ran = Box::pin(for_agents::run(root, order, left));
        let ran = tools_cli::until_we_end(state, ran).await?;
        if let Some(process) = &ran.process {
            tools_cli::record_foreground_shell(&cwd, process);
        }
        let report = ran.report;
        parts.push(Part { report, asked });
    }
    let run = Run {
        id: format!("run-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
        root: root.to_path_buf(),
        parts,
    };
    let answer = summary(&run);
    let mut runs = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
    runs.push_back(run);
    while runs.len() > MAX_RUNS_KEPT {
        runs.pop_front();
    }
    Ok(answer)
}

fn ids_of(args: &Value) -> Result<Vec<String>, String> {
    let wrong = || {
        format!("\"ids\" has to be a list of 1 to {MAX_IDS} ids from list_tests, or [\"{ALL}\"]. Nothing was run.")
    };
    let ids = args["ids"].as_array().ok_or_else(wrong)?;
    if ids.is_empty() || ids.len() > MAX_IDS {
        return Err(wrong());
    }
    ids.iter()
        .map(|id| id.as_str().map(str::to_string).ok_or_else(wrong))
        .collect()
}

fn orders(known: &Known, ids: &[String]) -> Result<Vec<Order>, String> {
    let orders = known.orders(ids).map_err(|unknown| {
        let shown: Vec<String> = unknown.iter().take(5).map(|id| cut(id, 40)).collect();
        format!(
            "No test has the id {shown:?} now. Nothing was run. Call list_tests for the ids that there are; they change when a file or test gets another name."
        )
    })?;
    if orders.is_empty() {
        return Err("This project has no tests that can be run here.".to_string());
    }
    let cannot = orders
        .iter()
        .find(|order| !for_agents::can_run(order.group.tool));
    if let Some(order) = cannot {
        // Among all tests, they are reported as not run.
        let others = orders
            .iter()
            .any(|order| for_agents::can_run(order.group.tool));
        if !others || !ids.iter().any(|id| id == ALL) {
            return Err(format!(
                "{} Nothing was run.",
                only_for_the_user(&order.group)
            ));
        }
    }
    Ok(orders)
}

/// What the user says yes to. Names come from the project, so they are in quotes that
/// nothing in them can end.
fn question(orders: &[Order]) -> String {
    let orders: Vec<&Order> = orders
        .iter()
        .filter(|order| for_agents::can_run(order.group.tool))
        .collect();
    let mut parts: Vec<String> = orders
        .iter()
        .take(6)
        .map(|order| {
            let (files, tests) = order.size();
            let place = match order.group.folder.as_str() {
                "" => String::new(),
                folder => format!(" in {:?}", cut(folder, 60)),
            };
            let what = match order.only_file() {
                Some(path) => format!("{tests} from {:?}", cut(path, 100)),
                None if order.is_whole_group() => format!("all {tests}, in {files} files"),
                None => format!("{tests} from {files} files"),
            };
            format!("{}{place}: {what}", order.group.tool.name())
        })
        .collect();
    if orders.len() > parts.len() {
        parts.push(format!("and {} more groups", orders.len() - parts.len()));
    }
    format!(
        "Run tests of this project, which runs its code. {}",
        parts.join("; ")
    )
}

// ------------------------------------------------------------------- what came out

/// A test, or a file that does not work as a whole.
struct Entry<'a> {
    group: &'a TestGroup,
    file: &'a TestFile,
    test: Option<(&'a TestCase, &'a TestReport)>,
    outcome: Outcome,
    failure: Option<&'a Failure>,
}

impl Run {
    /// Files that do not work come first, since they explain what did not run.
    fn entries(&self) -> Vec<Entry<'_>> {
        let (mut broken, mut tests) = (Vec::new(), Vec::new());
        for Part { report, .. } in &self.parts {
            let group = &report.group;
            for file_report in &report.files {
                let Some(file) = file_of(group, file_report) else {
                    continue;
                };
                if let Some(failure) = &file_report.failure {
                    broken.push(Entry {
                        group,
                        file,
                        test: None,
                        outcome: Outcome::Failed,
                        failure: Some(failure),
                    });
                }
                for test in &file.tests {
                    let Some(result) = file_report.tests.get(&test.id) else {
                        continue;
                    };
                    tests.push(Entry {
                        group,
                        file,
                        test: Some((test, result)),
                        outcome: result.outcome,
                        failure: result.failure.as_ref(),
                    });
                }
            }
        }
        broken.append(&mut tests);
        broken
    }
}

fn file_of<'a>(group: &'a TestGroup, report: &FileReport) -> Option<&'a TestFile> {
    group.files.iter().find(|file| file.path == report.path)
}

#[derive(Default, Clone, Copy)]
struct Counts {
    passed: usize,
    failed: usize,
    skipped: usize,
    not_run: usize,
    broken_files: usize,
}

impl Counts {
    fn of(part: &Part) -> Self {
        let mut counts = Self::default();
        for file in &part.report.files {
            counts.broken_files += usize::from(file.failure.is_some());
            for test in file.tests.values() {
                match test.outcome {
                    Outcome::Passed => counts.passed += 1,
                    Outcome::Failed => counts.failed += 1,
                    Outcome::Skipped => counts.skipped += 1,
                    Outcome::NotRun => counts.not_run += 1,
                }
            }
        }
        // Without a report, nothing is known about any of them.
        if part.report.files.is_empty() {
            counts.not_run = part.asked;
        }
        counts
    }

    fn add(&mut self, other: Self) {
        self.passed += other.passed;
        self.failed += other.failed;
        self.skipped += other.skipped;
        self.not_run += other.not_run;
        self.broken_files += other.broken_files;
    }

    fn write(self, to: &mut Value) {
        to["passed"] = json!(self.passed);
        to["failed"] = json!(self.failed);
        to["skipped"] = json!(self.skipped);
        to["did_not_run"] = json!(self.not_run);
        if self.broken_files > 0 {
            to["files_that_do_not_load"] = json!(self.broken_files);
        }
    }
}

fn summary(run: &Run) -> Value {
    let mut all = Counts::default();
    let mut groups = Vec::new();
    for part in &run.parts {
        let counts = Counts::of(part);
        all.add(counts);
        let report = &part.report;
        let mut group = json!({
            "id": for_agents::group_id(&report.group),
            "tool": report.group.tool.name(),
            "folder": report.group.folder,
            "seconds": report.duration_ms as f64 / 1000.0,
        });
        counts.write(&mut group);
        if let Some(why) = why_incomplete(report) {
            group["ended"] = json!(why);
        }
        if let (Ended::Failed, Some(detail)) = (report.ended, &report.detail) {
            group["output"] = json!(excerpt(detail, 2 * SHORT_EXCERPT));
        }
        groups.push(group);
    }
    let finished = run
        .parts
        .iter()
        .all(|part| part.report.ended == Ended::Finished);
    let result = if all.failed + all.broken_files > 0 {
        "failed"
    } else if finished && all.not_run == 0 && all.passed > 0 {
        "passed"
    } else {
        // Nothing failed, and that says nothing about what did not run.
        "incomplete"
    };
    let mut answer = json!({ "run_id": run.id, "result": result });
    all.write(&mut answer);
    answer["groups"] = json!(groups);
    let entries = run.entries();
    let of = |wanted: Outcome| entries.iter().filter(move |entry| entry.outcome == wanted);
    let (failures, left) = described(of(Outcome::Failed), FAILURES_IN_ANSWER);
    if !failures.is_empty() {
        answer["failures"] = json!(failures);
    }
    if left > 0 {
        answer["more_failures"] = json!(left);
    }
    let (missing, left) = described(of(Outcome::NotRun), FAILURES_IN_ANSWER);
    if !missing.is_empty() {
        answer["tests_that_did_not_run"] = json!(missing);
    }
    if left > 0 {
        answer["more_that_did_not_run"] = json!(left);
    }
    answer
}

/// As many of `entries` as an answer has room for, and how many are left.
fn described<'a>(entries: impl Iterator<Item = &'a Entry<'a>>, most: usize) -> (Vec<Value>, usize) {
    let mut described = Vec::new();
    let mut room = ANSWER_ROOM;
    let mut left = 0;
    for entry in entries {
        if described.len() == most || left > 0 {
            left += 1;
            continue;
        }
        let value = entry.describe(SHORT_EXCERPT);
        let length = value.to_string().len();
        if length > room && !described.is_empty() {
            left += 1;
            continue;
        }
        room = room.saturating_sub(length);
        described.push(value);
    }
    (described, left)
}

fn why_incomplete(report: &RunReport) -> Option<String> {
    let tool = report.group.tool.name();
    if !for_agents::can_run(report.group.tool) {
        return Some(format!("not run: {}", only_for_the_user(&report.group)));
    }
    Some(match report.ended {
        Ended::Finished => return None,
        Ended::Stopped => "stopped".to_string(),
        Ended::TimedOut => format!(
            "timed out: a call may take {} minutes. Run fewer tests at once.",
            RUN_LIMIT.as_secs() / 60
        ),
        Ended::NotInstalled => format!(
            "{tool} is not among the installed packages of this project. Ask the user to install them: your commands have no network."
        ),
        Ended::NoProgram | Ended::NoBrowser | Ended::OnlyOnMac => format!(
            "{} was not found among the programs that your commands can use. If the user has it elsewhere, ask them to run these in the Tests panel.",
            report.detail.as_deref().unwrap_or(tool)
        ),
        Ended::Failed => format!(
            "{tool} ended with an error that no test explains; see output. Like your commands, tests have no network and an empty home folder, so packages that are only in a cache of the user are missing. If that is the reason, ask the user to run them in the Tests panel."
        ),
    })
}

impl Entry<'_> {
    fn id(&self) -> String {
        match self.test {
            Some((test, _)) => for_agents::test_id(self.group, self.file, test),
            None => for_agents::file_id(self.group, self.file),
        }
    }

    fn describe(&self, room: usize) -> Value {
        let mut entry = Map::new();
        entry.insert("id".into(), json!(self.id()));
        entry.insert("file".into(), json!(self.file.path));
        if let Some((test, report)) = self.test {
            entry.insert("test".into(), json!(cut(&name_of(test), MAX_NAME)));
            entry.insert("line".into(), json!(test.line));
            if let Some(duration) = report.duration_ms {
                entry.insert("ms".into(), json!((duration * 10.0).round() / 10.0));
            }
        } else {
            entry.insert(
                "problem".into(),
                json!("the file does not load, so its tests did not run"),
            );
        }
        let Some(failure) = self.failure else {
            return Value::Object(entry);
        };
        let first = failure.message.lines().find(|line| !line.trim().is_empty());
        let headline = cut(first.unwrap_or("The tool gave no message."), MAX_HEADLINE);
        if let Some(place) = &failure.place {
            let at = format!("{}:{}", place.path, place.line);
            entry.insert("failed_at".into(), json!(at));
        }
        if let Some(compared) = &failure.compared {
            entry.insert("expected".into(), json!(compared.expected));
            entry.insert("actual".into(), json!(compared.actual));
        }
        if failure.message.trim() != headline {
            entry.insert("output".into(), json!(excerpt(&failure.message, room)));
        }
        entry.insert("message".into(), json!(headline));
        Value::Object(entry)
    }
}

/// The start and the end of a longer text.
fn excerpt(text: &str, most: usize) -> String {
    let characters = text.chars().count();
    if characters <= most {
        return text.to_string();
    }
    let end = most / 3;
    let start: String = text.chars().take(most - end).collect();
    let end: String = text.chars().skip(characters - end).collect();
    format!(
        "{start}\n… ({} characters left out)\n{end}",
        characters - most
    )
}

fn read_run(root: &Path, args: &Value) -> Result<Value, String> {
    let wanted = args["run_id"].as_str().unwrap_or_default();
    let runs = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
    let run = runs
        .iter()
        .find(|run| run.id == wanted && run.root == root)
        .ok_or_else(|| {
            format!("There is no test run {:?} in this answer. Only the last {MAX_RUNS_KEPT} are kept; run the tests again.", cut(wanted, 40))
        })?;
    let entries = run.entries();
    if let Some(id) = args["id"].as_str() {
        let entry = entries.iter().find(|entry| entry.id() == id);
        let entry = entry
            .ok_or_else(|| format!("{:?} was not part of the run {}.", cut(id, 40), run.id))?;
        let mut answer = entry.describe(LONG_EXCERPT);
        answer["run_id"] = json!(run.id);
        answer["outcome"] = json!(word(entry.outcome));
        return Ok(answer);
    }
    let outcome = match args["outcome"].as_str().unwrap_or("failed") {
        "failed" => Outcome::Failed,
        "not_run" => Outcome::NotRun,
        "skipped" => Outcome::Skipped,
        "passed" => Outcome::Passed,
        _ => return Err("\"outcome\" is failed, not_run, skipped or passed.".to_string()),
    };
    let from = usize::try_from(args["from"].as_u64().unwrap_or(0)).unwrap_or(usize::MAX);
    let of: Vec<&Entry> = entries
        .iter()
        .filter(|entry| entry.outcome == outcome)
        .collect();
    let (tests, left) = described(of.iter().copied().skip(from), ENTRIES_PER_READ);
    let mut answer = json!({
        "run_id": run.id,
        "outcome": word(outcome),
        "found": of.len(),
        "tests": tests,
    });
    if left > 0 {
        answer["next_from"] = json!(of.len() - left);
    }
    Ok(answer)
}

fn word(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Passed => "passed",
        Outcome::Failed => "failed",
        Outcome::Skipped => "skipped",
        Outcome::NotRun => "not_run",
    }
}

#[cfg(test)]
#[path = "test_tool_tests.rs"]
pub(crate) mod tests;
