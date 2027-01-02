//! One started Studio tool: the program, everything it starts and the folder it
//! unpacks into.
//!
//! A published tool is usually a one-file program. Its starter unpacks the real
//! tool, several gigabytes, into a temporary folder, runs it as its child and
//! removes the folder when that has ended. Ending only the starter leaves the
//! real tool running with its models in memory, and the folder on the disk.
//!
//! So a tool is asked to end first, and after a limit everything it started is
//! ended by force:
//!
//! - **Linux and macOS**: each tool leads a process group. SIGTERM goes to the
//!   whole group, SIGKILL after the limit.
//! - **Windows**: each tool runs in a job. A program without a console cannot be
//!   asked to end there, so the job is ended at once. Windows also ends it when
//!   the app itself ends, however that happens.
//!
//! # Why the app removes the folder as well
//!
//! The starter cannot when it was ended by force, on Windows, or while it was
//! still unpacking. Every start therefore gets a temporary folder of its own, and
//! a file in the app's data says which start it belongs to. If the app is killed,
//! [`clean_up_left_behind`] finds that file at the next start, ends the tool if it
//! still runs and removes the folder. The file holds the whole path, so that also
//! works for a folder in a place that an older version of the app has chosen.

use crate::process_tree::ProcessIdentity;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// How long a tool may take to end by itself. A starter needs it to remove the
/// folder; the tool is normally gone at once.
pub(super) const END_LIMIT: Duration = Duration::from_secs(5);
/// The same when the app quits, where the user waits for it.
pub(super) const QUIT_LIMIT: Duration = Duration::from_secs(2);
/// How long a tool may take to disappear after it was ended by force.
pub(super) const FORCE_LIMIT: Duration = Duration::from_secs(2);
/// Windows refuses to delete a file that a virus scanner is still reading.
const FOLDER_LIMIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(20);

const RECORDS_DIR_NAME: &str = "studio-tool-runs";
/// Short, because a tool puts long paths below it and Windows allows 260
/// characters.
const TEMP_DIR_PREFIX: &str = "lm-tool-";
#[cfg(not(windows))]
const TEMP_DIR_ENV: &[&str] = &["TMPDIR"];
#[cfg(windows)]
const TEMP_DIR_ENV: &[&str] = &["TMP", "TEMP"];

/// The folder in which every start of a tool gets a temporary folder of its own.
///
/// - **Linux**: the app's cache folder. `/tmp` is often a memory disk there, half
///   as large as the memory, and a tool can unpack more than that. The app's data
///   folder would not do: its path is so long that the sockets a Python program
///   creates below it exceed the 107 characters Linux allows.
/// - **macOS and Windows**: the system's temporary folder. It is on a disk, its
///   path is short, and no backup or roaming profile takes it along.
pub(super) fn unpack_root() -> io::Result<PathBuf> {
    let root = if cfg!(target_os = "linux") {
        crate::app_paths::cache_dir()
    } else {
        None
    }
    .unwrap_or_else(std::env::temp_dir);
    fs::create_dir_all(&root).map_err(|error| at(&root, error))?;
    Ok(root)
}

/// Whether a folder in [`unpack_root`] belongs to a tool.
pub(crate) fn is_tool_folder(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name.starts_with(TEMP_DIR_PREFIX))
}

/// Says where it failed: on a full disk, that is what the person needs to know.
fn at(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// What the next start of the app needs to clean up after this one.
#[derive(Serialize, Deserialize)]
struct RunRecord {
    app: Option<ProcessIdentity>,
    tool: Option<ProcessIdentity>,
    boot: Option<String>,
    temp_dir: PathBuf,
}

/// The temporary folder of one start and the file that remembers it.
struct TempDir {
    path: PathBuf,
    record: PathBuf,
}

impl TempDir {
    fn create(app_data_dir: &Path, unpack_root: &Path) -> io::Result<Self> {
        let records = app_data_dir.join(RECORDS_DIR_NAME);
        fs::create_dir_all(&records).map_err(|error| at(&records, error))?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let name = format!("{TEMP_DIR_PREFIX}{}", &id[..12]);
        let folder = Self {
            path: unpack_root.join(&name),
            record: records.join(format!("{name}.json")),
        };
        // The record first: a folder nobody remembers would stay forever.
        if let Err(error) = folder.remember(None) {
            let _ = fs::remove_file(folder.partial_record());
            return Err(at(&records, error));
        }
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        if let Err(error) = builder.create(&folder.path) {
            let _ = fs::remove_file(&folder.record);
            return Err(at(unpack_root, error));
        }
        Ok(folder)
    }

    fn remember(&self, tool: Option<ProcessIdentity>) -> io::Result<()> {
        let record = RunRecord {
            app: ProcessIdentity::of(std::process::id()),
            tool,
            boot: crate::process_tree::boot_marker(),
            temp_dir: self.path.clone(),
        };
        let partial = self.partial_record();
        fs::write(&partial, serde_json::to_vec(&record)?)?;
        fs::rename(&partial, &self.record)
    }

    fn partial_record(&self) -> PathBuf {
        self.record.with_extension("partial")
    }

    /// Keeps the record if the folder cannot be removed, so that the next start
    /// of the app tries again.
    fn remove(&self) -> io::Result<()> {
        let deadline = Instant::now() + FOLDER_LIMIT;
        while let Err(error) = fs::remove_dir_all(&self.path) {
            if !self.path.exists() {
                break;
            }
            if Instant::now() >= deadline {
                return Err(error);
            }
            std::thread::sleep(POLL);
        }
        // Without its folder a record does no harm.
        let _ = fs::remove_file(&self.record);
        Ok(())
    }
}

pub(super) struct ToolTree {
    pub(super) child: Child,
    #[cfg(windows)]
    job: crate::sandbox_windows::JobConfinement,
    temp_dir: TempDir,
}

impl ToolTree {
    /// Starts `command` so that everything it starts can be ended with it. Its
    /// temporary folder is made in `unpack_root`, which is [`unpack_root()`].
    pub(super) fn spawn(
        mut command: Command,
        app_data_dir: &Path,
        unpack_root: &Path,
    ) -> io::Result<Self> {
        let temp_dir = TempDir::create(app_data_dir, unpack_root)?;
        for name in TEMP_DIR_ENV {
            command.env(name, &temp_dir.path);
        }
        let tree = match Self::start(&mut command) {
            #[cfg(unix)]
            Ok(child) => Self { child, temp_dir },
            #[cfg(windows)]
            Ok((child, job)) => Self {
                child,
                job,
                temp_dir,
            },
            Err(error) => {
                let _ = temp_dir.remove();
                return Err(error);
            }
        };
        // Only needed if the app is killed, so a tool that runs is not stopped
        // for it.
        if let Some(identity) = ProcessIdentity::of(tree.child.id()) {
            let _ = tree.temp_dir.remember(Some(identity));
        }
        Ok(tree)
    }

    #[cfg(unix)]
    fn start(command: &mut Command) -> io::Result<Child> {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0).spawn()
    }

    #[cfg(windows)]
    fn start(command: &mut Command) -> io::Result<(Child, crate::sandbox_windows::JobConfinement)> {
        let job = crate::sandbox_windows::create_tree_job()?;
        let child = crate::managed_spawn_windows::spawn_suspended_std(&job, command, 0)?;
        Ok((child, job))
    }

    /// Ends the tool and everything it started, then removes its folder.
    ///
    /// Blocks for at most `limit` while the tool ends by itself, and after that
    /// for as long as force and the folder need. Only a tool that still runs is an
    /// error: a folder that cannot be removed now is removed when the app starts
    /// again.
    pub(super) fn end(mut self, limit: Duration) -> Result<(), String> {
        self.end_processes(limit)?;
        let _ = self.temp_dir.remove();
        Ok(())
    }

    #[cfg(unix)]
    fn end_processes(&mut self, limit: Duration) -> Result<(), String> {
        let child = &mut self.child;
        end_group(child.id(), limit, || !matches!(child.try_wait(), Ok(None)))
    }

    #[cfg(windows)]
    fn end_processes(&mut self, _limit: Duration) -> Result<(), String> {
        let asked = self.job.terminate_result();
        let (child, job) = (&mut self.child, &self.job);
        // Their files stay locked until the processes are really gone.
        let ended = wait_until(FORCE_LIMIT, || {
            !matches!(child.try_wait(), Ok(None))
                && job
                    .accounting()
                    .is_ok_and(|accounting| accounting.active_processes == 0)
        });
        match (ended, asked) {
            (true, _) => Ok(()),
            (false, Ok(())) => Err("The tool could not be ended".to_string()),
            (false, Err(error)) => Err(format!("The tool could not be ended: {error}")),
        }
    }
}

/// Ends the process group of `leader`, and what left the group since.
///
/// The signals' own results are not used: macOS reports a group in which nothing
/// runs any more as a missing permission. What counts is what still runs.
#[cfg(unix)]
fn end_group(
    leader: u32,
    limit: Duration,
    mut leader_ended: impl FnMut() -> bool,
) -> Result<(), String> {
    use crate::process_tree::{owned_identities, process_group_members, snapshot};

    // Listed before anything ends: a process that left the group is only known by
    // its parent. Not for a leader that is gone, whose number may be someone
    // else's by now.
    let started = if leader_ended() {
        Vec::new()
    } else {
        snapshot()
            .map(|nodes| owned_identities(&nodes, leader))
            .unwrap_or_default()
    };
    let mut group_ended = || {
        leader_ended()
            && !process_group_members(leader)
                .into_iter()
                .filter_map(ProcessIdentity::of)
                .any(|member| member.is_running())
    };

    if group_ended() {
        return Ok(());
    }
    let _ = crate::os_signal::ask_process_group_to_end(leader);
    if !wait_until(limit, &mut group_ended) {
        let _ = crate::os_signal::kill_process_group(leader);
    }
    for process in &started {
        crate::os_signal::kill_by_identity(*process);
    }
    if wait_until(FORCE_LIMIT, || {
        group_ended() && !started.iter().any(ProcessIdentity::is_running)
    }) {
        Ok(())
    } else {
        Err("The tool could not be ended".to_string())
    }
}

fn wait_until(limit: Duration, mut reached: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if reached() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

/// Ends the tools and removes the folders of an app that was killed.
///
/// Blocks, and may have gigabytes to remove: not for the main thread.
pub fn clean_up_left_behind(app_data_dir: &Path) {
    let Ok(entries) = fs::read_dir(app_data_dir.join(RECORDS_DIR_NAME)) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        let Some(record) = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<RunRecord>(&bytes).ok())
        else {
            continue;
        };
        let ours = record.temp_dir.file_name().is_some_and(is_tool_folder);
        // Another running app, or this one: a tool may have started meanwhile. Not
        // `is_still_alive`: Windows can still know an app that was killed.
        let in_use = record.app.is_some_and(|app| app.is_running());
        if !ours || in_use {
            continue;
        }
        // After a restart of the computer, the same number and start time can be
        // those of another program.
        let same_boot = record.boot == crate::process_tree::boot_marker();
        if let Some(tool) = record.tool.filter(|tool| same_boot && tool.is_running()) {
            if end_left_behind(tool).is_err() {
                continue;
            }
        }
        let _ = TempDir {
            path: record.temp_dir,
            record: path,
        }
        .remove();
    }
}

#[cfg(unix)]
fn end_left_behind(tool: ProcessIdentity) -> Result<(), String> {
    end_group(tool.pid, END_LIMIT, || !tool.is_running())
}

/// Windows has ended the job together with the app. This is for a tool that is
/// still there all the same.
#[cfg(windows)]
fn end_left_behind(tool: ProcessIdentity) -> Result<(), String> {
    // Its own result also counts a child that was gone before its turn came.
    let _ = crate::os_signal::kill_process_group(tool.pid);
    if wait_until(FORCE_LIMIT, || !tool.is_running()) {
        Ok(())
    } else {
        Err("The tool could not be ended".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{StudioToolState, ToolProcess};
    use super::*;
    use crate::process_tree::{owned_identities, snapshot};
    use std::process::Stdio;
    use std::sync::{Arc, Mutex};

    /// Tells [`an_app_with_a_tool`] where the data of the app is.
    const APP_DATA_ENV: &str = "LITTLE_MONKEY_TEST_TOOL_APP_DATA";

    struct AppData(PathBuf);

    impl AppData {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("lm-tool-tree-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for AppData {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A program that unpacks a file into its temporary folder and then runs
    /// another program, as the starter of a one-file program does.
    #[cfg(unix)]
    fn starter() -> Command {
        shell("echo data > \"$TMPDIR/unpacked\"; sleep 300 & wait")
    }

    #[cfg(windows)]
    fn starter() -> Command {
        let child = crate::verify::tests::long_running_command();
        let mut command = Command::new("cmd");
        command.args(["/C", &format!("echo data>%TEMP%\\unpacked& {child}")]);
        command
    }

    #[cfg(unix)]
    fn shell(script: &str) -> Command {
        let mut command = Command::new("bash");
        command.args(["-c", script]);
        command
    }

    /// Starts `command` and waits until it has started its own child. Returns
    /// both processes.
    fn start(command: Command, app_data: &AppData) -> (ToolTree, Vec<ProcessIdentity>) {
        start_in(command, app_data, &app_data.0)
    }

    fn start_in(
        mut command: Command,
        app_data: &AppData,
        unpack_root: &Path,
    ) -> (ToolTree, Vec<ProcessIdentity>) {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut tree = ToolTree::spawn(command, &app_data.0, unpack_root).expect("the tool starts");
        let root = tree.child.id();
        let mut both = Vec::new();
        assert!(
            wait_until(Duration::from_secs(20), || {
                both = owned_identities(&snapshot().unwrap(), root);
                // Windows lists the window of a console program as its child.
                both.retain(|process| {
                    !cfg!(windows)
                        || process.pid == root
                        || crate::process_tree::process_image_path(process.pid)
                            .is_some_and(|path| path.to_lowercase().ends_with("ping.exe"))
                });
                both.len() == 2
            }),
            "the tool did not start its child: {both:?}, {:?}{}",
            tree.child.try_wait(),
            crate::verify::tests::lookup_context()
        );
        (tree, both)
    }

    fn insert(state: &StudioToolState, id: &str, tree: ToolTree) {
        state.running.lock().unwrap().insert(
            id.to_string(),
            ToolProcess {
                tree,
                port: 0,
                manifest: None,
                stderr_tail: Arc::new(Mutex::new(String::new())),
                last_used: Instant::now(),
            },
        );
    }

    fn running(processes: &[ProcessIdentity]) -> Vec<ProcessIdentity> {
        processes
            .iter()
            .copied()
            .filter(ProcessIdentity::is_running)
            .collect()
    }

    fn records(app_data: &AppData) -> usize {
        fs::read_dir(app_data.0.join(RECORDS_DIR_NAME))
            .unwrap()
            .count()
    }

    #[tokio::test]
    async fn stopping_a_tool_ends_what_it_started_and_removes_its_folder() {
        let app_data = AppData::new();
        let (tree, processes) = start(starter(), &app_data);
        let folder = tree.temp_dir.path.clone();
        assert!(folder.join("unpacked").is_file());
        assert_eq!(running(&processes).len(), 2);
        let state = StudioToolState::default();
        insert(&state, "tool", tree);

        state.stop("tool").await.unwrap();

        assert_eq!(running(&processes), []);
        assert!(!folder.exists());
        assert_eq!(records(&app_data), 0);
    }

    #[test]
    fn quitting_ends_every_tool_and_what_it_started() {
        let app_data = AppData::new();
        let state = StudioToolState::default();
        let mut processes = Vec::new();
        for id in ["a", "b"] {
            let (tree, both) = start(starter(), &app_data);
            insert(&state, id, tree);
            processes.extend(both);
        }

        state.end_all_for_quit().wait();

        assert_eq!(running(&processes), []);
        assert_eq!(records(&app_data), 0);
    }

    /// The app of the test below. It starts a tool, says which processes that are
    /// and runs until it is killed.
    #[test]
    #[ignore = "started by the_next_start_cleans_up_after_an_app_that_was_killed"]
    fn an_app_with_a_tool() {
        let Some(app_data) = std::env::var_os(APP_DATA_ENV) else {
            return;
        };
        let app_data = AppData(app_data.into());
        let (tree, processes) = start_in(starter(), &app_data, &unpack_root().unwrap());
        fs::write(
            app_data.0.join("started"),
            serde_json::to_vec(&processes).unwrap(),
        )
        .unwrap();
        // Only if the test ended without killing it.
        std::thread::sleep(Duration::from_secs(60));
        let _ = tree.end(END_LIMIT);
    }

    #[test]
    fn the_next_start_cleans_up_after_an_app_that_was_killed() {
        let app_data = AppData::new();
        let (_, module) = module_path!().split_once("::").unwrap();
        // A full or small temporary folder must not matter on Linux.
        let (cache, system_temp) = (app_data.0.join("cache"), app_data.0.join("temp"));
        fs::create_dir(&system_temp).unwrap();
        let mut app = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                &format!("{module}::an_app_with_a_tool"),
            ])
            .env(APP_DATA_ENV, &app_data.0)
            .env("XDG_CACHE_HOME", &cache)
            .envs(TEMP_DIR_ENV.iter().map(|name| (name, &system_temp)))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let app_identity = ProcessIdentity::of(app.id()).unwrap();
        let mut processes: Vec<ProcessIdentity> = Vec::new();
        assert!(
            wait_until(Duration::from_secs(30), || {
                fs::read(app_data.0.join("started"))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .map(|started| processes = started)
                    .is_some()
            }),
            "the app did not start its tool: {:?}",
            app.try_wait()
        );
        let record = fs::read_dir(app_data.0.join(RECORDS_DIR_NAME))
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        let record: RunRecord = serde_json::from_slice(&fs::read(record.path()).unwrap()).unwrap();
        assert_eq!(record.app, Some(app_identity));
        assert!(record.tool.is_some_and(|tool| processes.contains(&tool)));
        let unpack_root = if cfg!(target_os = "linux") {
            cache.join("com.littlemonkey.app")
        } else {
            system_temp
        };
        assert_eq!(record.temp_dir.parent(), Some(&*unpack_root));

        // The app still runs, so its tool is not touched.
        clean_up_left_behind(&app_data.0);
        assert_eq!(running(&processes).len(), 2);
        assert!(record.temp_dir.join("unpacked").is_file());

        app.kill().unwrap();
        assert!(wait_until(FORCE_LIMIT, || !app_identity.is_running()));
        // Nobody has waited for the app, so the system still knows it. Windows did
        // the same for an app that was killed with no handle to it left open.
        // macOS gives no start time for such a process.
        assert!(cfg!(target_os = "macos") || app_identity.is_still_alive());
        clean_up_left_behind(&app_data.0);

        assert!(wait_until(FORCE_LIMIT, || running(&processes).is_empty()));
        assert!(!record.temp_dir.exists());
        assert_eq!(records(&app_data), 0);
        let _ = app.wait();
    }

    /// Until tools got a place of their own on Linux, all of them unpacked there.
    #[test]
    fn a_folder_left_in_the_systems_temporary_folder_is_removed_too() {
        let app_data = AppData::new();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let name = format!("lm-tool-{}", &id[..12]);
        let folder = std::env::temp_dir().join(&name);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("unpacked"), "data").unwrap();
        let records = app_data.0.join(RECORDS_DIR_NAME);
        fs::create_dir(&records).unwrap();
        let record = serde_json::json!({
            "app": null, "tool": null, "boot": null, "temp_dir": folder,
        });
        fs::write(records.join(format!("{name}.json")), record.to_string()).unwrap();

        clean_up_left_behind(&app_data.0);

        assert!(!folder.exists());
        assert_eq!(self::records(&app_data), 0);
    }

    #[test]
    fn a_start_that_fails_for_its_folder_says_which_folder() {
        let app_data = AppData::new();
        let in_the_way = app_data.0.join("file");
        fs::write(&in_the_way, "").unwrap();

        let error = ToolTree::spawn(starter(), &app_data.0, &in_the_way)
            .err()
            .unwrap();

        assert!(
            error.to_string().contains(in_the_way.to_str().unwrap()),
            "{error}"
        );
        assert_eq!(records(&app_data), 0);
    }

    /// The system closes the handles of an app that ends, however it ends.
    #[cfg(windows)]
    #[test]
    fn closing_the_job_ends_the_tool_and_what_it_started() {
        let app_data = AppData::new();
        let (tree, processes) = start(starter(), &app_data);
        let folder = tree.temp_dir.path.clone();
        drop(tree);
        assert!(wait_until(FORCE_LIMIT, || running(&processes).is_empty()));
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_gets_time_to_end_by_itself() {
        let app_data = AppData::new();
        let finished = app_data.0.join("finished");
        let mut command =
            shell("trap 'sleep 0.3; echo > \"$FINISHED\"; exit' TERM; sleep 300 & wait");
        command.env("FINISHED", &finished);
        let (tree, processes) = start(command, &app_data);

        tree.end(Duration::from_secs(20)).unwrap();

        assert!(finished.exists());
        assert_eq!(running(&processes), []);
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_that_does_not_end_is_ended_by_force() {
        let app_data = AppData::new();
        // An ignored signal stays ignored in the child.
        let (tree, processes) = start(shell("trap '' TERM; sleep 300 & wait"), &app_data);
        let folder = tree.temp_dir.path.clone();

        tree.end(Duration::from_millis(200)).unwrap();

        assert_eq!(running(&processes), []);
        assert!(!folder.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_child_that_left_the_group_is_ended_too() {
        let app_data = AppData::new();
        // Job control gives every background program a group of its own.
        let (tree, processes) = start(shell("set -m; sleep 300 & wait"), &app_data);
        let root = tree.child.id();
        assert_eq!(
            crate::process_tree::process_group_members(root),
            [root],
            "the child is still in the group of the tool"
        );

        tree.end(Duration::from_secs(20)).unwrap();

        assert_eq!(running(&processes), []);
    }
}
