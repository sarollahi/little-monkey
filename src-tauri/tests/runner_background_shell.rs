//! A chat turn in the resident runner starts a command, answers and exits, and
//! the command goes on until it is stopped. With the real `monkey-cli` as its
//! supervisor and the real confined shell, because what is tested is that no
//! process of the turn is needed any more.
//!
//! One test in a file of its own: it points this whole process at an isolated
//! home, which other tests in the same process would share.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use little_monkey_lib::background_shell::BackgroundShellStatus;
use little_monkey_lib::run_ledger::RunLedger;
use little_monkey_lib::runner_shell::{self, RunnerShell};
use little_monkey_lib::{app_paths, orphan_reclaim, process_table::ProcessKind};

/// Set in the process that plays the turn, to the workspace it works in.
const TURN: &str = "LM_TEST_RUNNER_SHELL_TURN";
const NAME: &str = "a_background_command_outlives_its_turn_until_it_is_stopped";
/// Why a command that is tied to its turn ends.
const TIED_END: &str = "what started this command has ended";
/// Prints once a second, like a server, from a child of the shell.
const SERVER: &str = "echo ready; sh -c 'while :; do echo tick; sleep 1; done'";

fn start(workspace: &Path, command: &str) -> Result<RunnerShell, String> {
    run(workspace, command, false, false)
}

fn run(
    workspace: &Path,
    command: &str,
    listens: bool,
    ends_with_caller: bool,
) -> Result<RunnerShell, String> {
    let program = Path::new(env!("CARGO_BIN_EXE_monkey-cli"));
    runner_shell::start(
        &data_dir(),
        program,
        command,
        workspace,
        workspace,
        listens,
        ends_with_caller,
    )
}

fn data_dir() -> PathBuf {
    app_paths::data_dir().expect("an isolated data directory")
}

/// Commands outlive whoever started them, so a test that fails has to stop its own.
struct StopsAll(PathBuf);

impl Drop for StopsAll {
    fn drop(&mut self) {
        for task in runner_shell::list(&self.0).unwrap_or_default() {
            if task.is_running() {
                let _ = runner_shell::stop(&self.0, &task.id);
            }
        }
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_background_command_outlives_its_turn_until_it_is_stopped() {
    if let Some(workspace) = std::env::var_os(TURN) {
        match start(Path::new(&workspace), SERVER) {
            Ok(task) => println!("STARTED {}", task.id),
            Err(error) => println!("REFUSED {error}"),
        }
        // What a subagent of the turn starts.
        if let Ok(task) = run(Path::new(&workspace), SERVER, false, true) {
            println!("TIED {}", task.id);
        }
        return;
    }

    let home = std::env::temp_dir().join(format!("lm-runner-shell-e2e-{}", uuid::Uuid::new_v4()));
    let workspace = home.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let workspace = workspace.canonicalize().unwrap();
    std::env::set_var("HOME", &home);
    std::env::set_var("XDG_DATA_HOME", home.join("data"));
    std::env::set_var(app_paths::AGENT_HOME_ENV, home.join("agent-home"));
    let data = data_dir();
    assert!(data.starts_with(&home));
    let _stops_all = StopsAll(data.clone());

    let turn = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", NAME, "--nocapture"])
        .env(TURN, &workspace)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&turn.stdout).into_owned();
    if said.contains("REFUSED") && said.contains("confinement is unavailable") {
        eprintln!("skipped: this machine cannot confine a shell");
        return;
    }
    let id_after = |word: &str| {
        said.split_whitespace()
            .skip_while(|said| !said.ends_with(word))
            .nth(1)
            .unwrap_or_else(|| {
                panic!(
                    "the turn started nothing: {said}\n{}",
                    String::from_utf8_lossy(&turn.stderr)
                )
            })
            .to_string()
    };
    let id = id_after("STARTED");

    // What is tied to the turn ends after it, and nobody has to stop it.
    let tied = id_after("TIED");
    wait_for("the tied command to end", || {
        !runner_shell::get(&data, &tied).unwrap().is_running()
    });
    let tied = runner_shell::get(&data, &tied).unwrap();
    assert_eq!(tied.status, BackgroundShellStatus::Killed);
    assert_eq!(tied.reason.as_deref(), Some(TIED_END));

    // The turn is over, and the command prints on.
    let task = runner_shell::get(&data, &id).unwrap();
    assert!(task.is_running());
    let mut read = String::new();
    wait_for("three ticks", || {
        read += &runner_shell::unread_output(&data, &task).unwrap().text;
        read.matches("tick").count() >= 3
    });
    assert!(read.starts_with("ready\n"), "{read}");

    // The desktop app starts, and ends what an earlier session of it left. This
    // command is not that.
    let ledger = RunLedger::open(data.join("profile-v1.sqlite3")).unwrap();
    let table = ledger.process_table();
    let row = || {
        table
            .find_by_external_id(ProcessKind::BackgroundShell, &id)
            .unwrap()
            .unwrap()
    };
    assert!(row().is_live());
    let uncertain = orphan_reclaim::reclaim_orphaned_native_trees(&table, "restart", 1).unwrap();
    assert!(uncertain.is_empty() && row().is_live());
    assert!(runner_shell::get(&data, &id).unwrap().is_running());

    let stopped = runner_shell::stop(&data, &id).unwrap();
    assert_eq!(stopped.status, BackgroundShellStatus::Killed);
    wait_for("the process table's row to close", || !row().is_live());
    let end = runner_shell::output(&data, &stopped, 0).unwrap().end;
    std::thread::sleep(Duration::from_millis(1_500));
    assert_eq!(
        runner_shell::output(&data, &stopped, 0).unwrap().end,
        end,
        "it still prints"
    );

    // One that ends by itself says how, and keeps its last words.
    let failed = start(&workspace, "echo bye; exit 3").unwrap();
    wait_for("the second command to end", || {
        !runner_shell::get(&data, &failed.id).unwrap().is_running()
    });
    let failed = runner_shell::get(&data, &failed.id).unwrap();
    assert_eq!(
        (failed.status, failed.exit_code),
        (BackgroundShellStatus::Error, Some(3))
    );
    assert_eq!(
        runner_shell::output(&data, &failed, 0).unwrap().text,
        "bye\n"
    );

    // A dev server can be reached, if it was started as one.
    std::fs::write(workspace.join("index.html"), "from the server").unwrap();
    const PAGE: &str = "exec python3 -u -m http.server --bind 127.0.0.1 0 2>&1";
    let server = run(&workspace, PAGE, true, false).unwrap();
    let mut said = String::new();
    wait_for("the server's address", || {
        said += &runner_shell::unread_output(&data, &server).unwrap().text;
        said.contains(" port ")
    });
    let port: u16 = said
        .split(" port ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    std::io::Write::write_all(&mut client, b"GET / HTTP/1.0\r\n\r\n").unwrap();
    let page = std::io::read_to_string(client).unwrap();
    assert!(page.ends_with("from the server"), "{page}");
    runner_shell::stop(&data, &server.id).unwrap();
    let refused = start(&workspace, PAGE).unwrap();
    wait_for("the other server to fail", || {
        !runner_shell::get(&data, &refused.id).unwrap().is_running()
    });

    // One whose supervisor is killed does not stay behind, in the list or alive.
    let orphan = start(&workspace, SERVER).unwrap();
    let record = table
        .find_by_external_id(ProcessKind::BackgroundShell, &orphan.id)
        .unwrap()
        .unwrap();
    let shell = u32::try_from(record.native_pid.expect("a recorded process")).unwrap();
    let pattern = format!("background-shell {}", orphan.id);
    assert!(Command::new("pkill")
        .args(["-KILL", "-f", &pattern])
        .status()
        .unwrap()
        .success());
    wait_for("the orphan to be noticed", || {
        !runner_shell::get(&data, &orphan.id).unwrap().is_running()
    });
    wait_for("the orphan's shell to be gone", || {
        little_monkey_lib::process_tree::process_group_members(shell).is_empty()
    });

    runner_shell::clear_finished(&data).unwrap();
    assert!(runner_shell::list(&data).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&home);
}
