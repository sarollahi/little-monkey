//! The tests of a project for a coding agent.
//!
//! The agent sees each group, file and test with a short id and can only name those
//! ids. What runs is put together here, from a fresh look at the folder, and runs in
//! the confinement of the agent's own commands ([`crate::workspace_shell`]): without
//! network, and writing to the project only. The panel's runs have no such limits,
//! because there the user is the one who starts them.
//!
//! Nothing in here asks for permission. Who offers it to a model has to.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::{
    find, plan, Chosen, Ended, Printed, RunReport, Selection, TestCase, TestFile, TestGroup,
    TestList, Tool, Written, ENVIRONMENT, OUTPUT_CAP,
};
use crate::agent_worktrees::strip_verbatim;
use crate::process_table::ProcessLimits;
use crate::workspace_shell::{with_advice, ConfinedProgram, ShellOutput};
use crate::{workspace, AppState};

/// Stands for every test there is.
pub const ALL: &str = "all";
/// A report is written by the project's own code, which can make it any size.
const MAX_REPORT_BYTES: u64 = 64 * 1024 * 1024;
/// `cmd.exe`, which starts confined programs on Windows, takes 8,191 characters, and
/// some of the names need two for one.
const ROOM: usize = if cfg!(windows) {
    2_500
} else {
    plan::MAX_ARGUMENT_CHARS
};

/// Whether a tool works within the limits of an agent's commands. The others need what
/// those keep away: browsers and devices, a build service to talk to, or a sandbox of
/// their own.
pub fn can_run(tool: Tool) -> bool {
    match tool {
        Tool::Node | Tool::Vitest | Tool::Jest | Tool::Cargo | Tool::Pytest | Tool::Go => true,
        Tool::Playwright | Tool::Cypress | Tool::Gradle | Tool::Swift | Tool::Xcode => false,
    }
}

/// The same for the same names, whatever else the project has by then.
fn short_id(kind: &str, names: &[&str]) -> String {
    let mut hash = Sha256::new();
    for name in names {
        hash.update(name.as_bytes());
        hash.update([0]);
    }
    let digits: String = hash.finalize()[..6]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{kind}-{digits}")
}

pub fn group_id(group: &TestGroup) -> String {
    short_id("g", &[&group.id])
}

pub fn file_id(group: &TestGroup, file: &TestFile) -> String {
    short_id("f", &[&group.id, &file.path])
}

pub fn test_id(group: &TestGroup, file: &TestFile, test: &TestCase) -> String {
    short_id("t", &[&group.id, &file.path, &test.id])
}

/// The folder whose tests an agent sees, which is the one of the panel.
pub fn root(state: &AppState) -> Result<PathBuf, String> {
    Ok(strip_verbatim(workspace::primary_root_canon(state)?))
}

/// Where an id leads: to a group, one of its files, or one test of that.
#[derive(Clone, Copy)]
struct Spot {
    group: usize,
    file: Option<usize>,
    test: Option<usize>,
}

/// What is in the folder now.
pub struct Known {
    pub list: TestList,
    spots: HashMap<String, Spot>,
}

/// Looks through the folder. Only reads files.
pub fn look(root: &Path) -> Known {
    let list = find::find(root);
    let mut spots = HashMap::new();
    for (group, found) in list.groups.iter().enumerate() {
        let spot = Spot {
            group,
            file: None,
            test: None,
        };
        spots.insert(group_id(found), spot);
        for (index, file) in found.files.iter().enumerate() {
            let spot = Spot {
                file: Some(index),
                ..spot
            };
            spots.insert(file_id(found, file), spot);
            for (index, test) in file.tests.iter().enumerate() {
                let test_spot = Spot {
                    test: Some(index),
                    ..spot
                };
                spots.insert(test_id(found, file, test), test_spot);
            }
        }
    }
    Known { list, spots }
}

/// Tests of one group that are to run.
pub struct Order {
    pub group: TestGroup,
    /// Nothing for all of the group.
    chosen: Option<BTreeMap<String, Option<Vec<String>>>>,
}

impl Order {
    pub fn is_whole_group(&self) -> bool {
        self.chosen.is_none()
    }

    /// The file, if everything is from one.
    pub fn only_file(&self) -> Option<&str> {
        match &self.chosen {
            Some(chosen) if chosen.len() == 1 => chosen.keys().next().map(String::as_str),
            _ => None,
        }
    }

    /// How many files, and how many tests as far as their files say it.
    pub fn size(&self) -> (usize, usize) {
        let all = |file: &TestFile| file.tests.len();
        match &self.chosen {
            None => (
                self.group.files.len(),
                self.group.files.iter().map(all).sum(),
            ),
            Some(chosen) => {
                let tests = chosen.iter().map(|(path, tests)| match tests {
                    Some(tests) => tests.len(),
                    None => {
                        let mut files = self.group.files.iter();
                        files.find(|file| file.path == *path).map_or(0, all)
                    }
                });
                (chosen.len(), tests.sum())
            }
        }
    }
}

impl Known {
    /// Makes the tests known that only a run of `earlier` showed, as far as their
    /// files are still there.
    pub fn add_from(&mut self, earlier: &TestGroup) {
        for (index, group) in self.list.groups.iter_mut().enumerate() {
            if group.id != earlier.id {
                continue;
            }
            for file in &earlier.files {
                let at = group.files.iter().position(|now| now.path == file.path);
                let Some(at) = at else { continue };
                for test in file.tests.iter().filter(|test| test.added) {
                    if group.files[at].tests.iter().any(|now| now.id == test.id) {
                        continue;
                    }
                    let id = test_id(group, file, test);
                    group.files[at].tests.push(test.clone());
                    let spot = Spot {
                        group: index,
                        file: Some(at),
                        test: Some(group.files[at].tests.len() - 1),
                    };
                    self.spots.insert(id, spot);
                }
            }
        }
    }

    /// What to run for these ids, or the ones of them that lead nowhere.
    pub fn orders(&self, ids: &[String]) -> Result<Vec<Order>, Vec<String>> {
        let mut chosen: BTreeMap<usize, Option<BTreeMap<String, Option<Vec<String>>>>> =
            BTreeMap::new();
        let mut unknown = Vec::new();
        for id in ids {
            if id == ALL {
                chosen.extend((0..self.list.groups.len()).map(|group| (group, None)));
                continue;
            }
            let Some(spot) = self.spots.get(id) else {
                unknown.push(id.clone());
                continue;
            };
            let Some(index) = spot.file else {
                chosen.insert(spot.group, None);
                continue;
            };
            // All of the group are wanted already.
            let Some(files) = chosen
                .entry(spot.group)
                .or_insert_with(|| Some(BTreeMap::new()))
            else {
                continue;
            };
            let file = &self.list.groups[spot.group].files[index];
            match spot.test {
                None => {
                    files.insert(file.path.clone(), None);
                }
                Some(test) => {
                    let id = &file.tests[test].id;
                    let tests = files
                        .entry(file.path.clone())
                        .or_insert_with(|| Some(Vec::new()));
                    if let Some(tests) = tests.as_mut().filter(|tests| !tests.contains(id)) {
                        tests.push(id.clone());
                    }
                }
            }
        }
        if !unknown.is_empty() {
            return Err(unknown);
        }
        let orders = chosen.into_iter().map(|(group, chosen)| Order {
            group: self.list.groups[group].clone(),
            chosen,
        });
        Ok(orders.collect())
    }
}

/// How a run went, and the process there was for it.
pub struct Ran {
    pub report: RunReport,
    pub process: Option<ShellOutput>,
}

/// Runs what was ordered, confined, for `timeout` at most.
pub async fn run(root: &Path, order: Order, timeout: Duration) -> Result<Ran, String> {
    let mut group = order.group;
    let chosen = order.chosen.map(|files| {
        let files = files.into_iter();
        files.map(|(path, tests)| Chosen { path, tests }).collect()
    });
    let selection = Selection::new(&mut group, chosen)?;
    let dir = match group.folder.as_str() {
        "" => root.to_path_buf(),
        folder => root.join(folder),
    };
    let started = Instant::now();
    let refused = match group.tool {
        tool if !can_run(tool) => Some(Ended::NoProgram),
        _ if timeout.is_zero() => Some(Ended::TimedOut),
        _ => None,
    };
    if let Some(ended) = refused {
        return Ok(Ran {
            report: RunReport::without_results(group, ended, None, 0),
            process: None,
        });
    }
    let duration = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut program = ConfinedProgram::new(root, &dir)
        .map_err(|error| format!("The tests could not be confined: {error}"))?;
    let host = plan::Host {
        report_dir: &program.folder(),
        search_path: program.search_path(),
        room: ROOM,
        // See `workspace_shell`: to signal is denied altogether, or but for itself.
        cannot_end_others: cfg!(unix),
    };
    let plan = match plan::plan(root, &group, &selection, &host) {
        Ok(plan) => plan,
        Err(problem) => {
            return Ok(Ran {
                report: RunReport::of_problem(group, problem),
                process: None,
            })
        }
    };
    let env = ENVIRONMENT.map(|(key, value)| (key, OsString::from(value)));
    let limits = ProcessLimits::default();
    let result = program
        .run(
            &plan.program,
            &plan.args,
            &env,
            timeout,
            Some(OUTPUT_CAP),
            limits,
        )
        .await;
    let mut process = match result {
        Ok(process) => process,
        Err(error) => {
            let (ended, detail) = match error.kind() {
                ErrorKind::TimedOut => (Ended::TimedOut, None),
                _ => (Ended::Failed, Some(error.to_string())),
            };
            return Ok(Ran {
                report: RunReport::without_results(group, ended, detail, duration()),
                process: None,
            });
        }
    };
    if let Some(breach) = &process.breach {
        let detail = Some(breach.describe());
        let report = RunReport::without_results(group, Ended::Failed, detail, duration());
        return Ok(Ran {
            report,
            process: Some(process),
        });
    }
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    let printed = Printed {
        code: process.exit_code,
        stdout: text(std::mem::take(&mut process.stdout)),
        stderr: with_advice(text(std::mem::take(&mut process.stderr))),
    };
    let duration_ms = duration();
    let root = root.to_path_buf();
    let report = tokio::task::spawn_blocking(move || {
        let written: Vec<Written> = plan
            .report
            .and_then(|path| read_plain_file(&path, MAX_REPORT_BYTES))
            .map(|text| Written {
                name: String::new(),
                text,
            })
            .into_iter()
            .collect();
        let report = RunReport::read(&root, group, &selection, &written, &printed, duration_ms);
        // The report is in its folder, which goes with it.
        drop(program);
        report
    })
    .await
    .map_err(|error| error.to_string())?;
    Ok(Ran {
        report,
        process: Some(process),
    })
}

/// A file that confined code wrote, under a path without links in it. The code could
/// have put a link there to one of the user's files, which we can read and it cannot.
fn read_plain_file(path: &Path, limit: u64) -> Option<String> {
    if crate::sandbox::plain_canonical(path).ok()? != path {
        return None;
    }
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(limit).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}
