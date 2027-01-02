//! A saved dev server on Windows from its start to its end: the real `monkey-cli`
//! looks after it, Node serves a page, and stopping it closes the port. What it
//! must not be able to do is in `windows_server_limit.rs`.
//!
//! Only on a CI machine: Windows gives a program no other folder for its data
//! than the user's, and this must not write into that of a person.
#![cfg(windows)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use little_monkey_lib::app_paths;
use little_monkey_lib::background_shell::BackgroundShellStatus;
use little_monkey_lib::runner_shell::{self, RunnerShell};

const SERVER: &str = r#"
console.log("starting");
require("http").createServer((request, response) => response.end("a page")).listen(+process.argv[2], "127.0.0.1");
"#;
/// What Next.js and older versions of Vite do.
const TALKS_TO_A_CHILD: &str = r#"
require("child_process").execFileSync(process.execPath, ["-v"]);
"#;

/// Set in the process that plays a turn, to the project it works in.
const TURN: &str = "LM_TEST_DEV_SERVER_TURN";
const NAME: &str = "a_saved_server_starts_answers_and_stops";

struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let data = app_paths::data_dir().unwrap();
        for task in runner_shell::list(&data).unwrap_or_default() {
            if task.is_running() && task.workspace_root == self.0 {
                let _ = runner_shell::stop(&data, &task.id);
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn start(project: &Path, command: &str, ends_with_caller: bool) -> RunnerShell {
    let program = Path::new(env!("CARGO_BIN_EXE_monkey-cli"));
    let data = app_paths::data_dir().unwrap();
    runner_shell::start(
        &data,
        program,
        command,
        project,
        project,
        true,
        ends_with_caller,
    )
    .unwrap()
}

fn page(port: u16) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
        .write_all(b"GET / HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .ok()?;
    let mut text = String::new();
    stream.read_to_string(&mut text).ok()?;
    Some(text)
}

fn wait_for<T>(what: &str, mut done: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(result) = done() {
            return result;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_saved_server_starts_answers_and_stops() {
    if std::env::var_os("CI").is_none() {
        eprintln!("skipped: this is not a CI machine");
        return;
    }
    if let Some(project) = std::env::var_os(TURN) {
        let task = start(Path::new(&project), "node server.js 0", true);
        println!("TIED {}", task.id);
        return;
    }
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
    let project = home.join(format!("lm-dev-server-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&project).unwrap();
    let project = Project(project.canonicalize().unwrap());
    std::fs::write(project.0.join("server.js"), SERVER).unwrap();
    std::fs::write(project.0.join("child.js"), TALKS_TO_A_CHILD).unwrap();
    let data = app_paths::data_dir().unwrap();
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };

    let before = Instant::now();
    let task = start(&project.0, &format!("node server.js {port}"), false);
    println!("started after {:?}", before.elapsed());
    let output = || runner_shell::output(&data, &task, 0).unwrap().text;
    let answer = wait_for("the page", || {
        let now = runner_shell::get(&data, &task.id).unwrap();
        assert!(now.is_running(), "it ended: {}", output());
        page(port)
    });
    assert!(answer.ends_with("a page"), "{answer}");
    assert!(output().contains("starting"), "{}", output());

    let stopped = runner_shell::stop(&data, &task.id).unwrap();
    assert_eq!(stopped.status, BackgroundShellStatus::Killed);
    wait_for("the port to close", || page(port).is_none().then_some(()));

    // The words by which `start_dev_server` knows a server that needs a terminal.
    let refused = start(&project.0, "node child.js", false);
    let refused = wait_for("the end of the second", || {
        let now = runner_shell::get(&data, &refused.id).unwrap();
        (!now.is_running()).then_some(now)
    });
    let said = runner_shell::output(&data, &refused, 0).unwrap().text;
    assert!(said.contains("spawn") && said.contains(" EPERM"), "{said}");

    // What a turn's subagent starts ends after the turn, and nobody has to stop it.
    let turn = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", NAME, "--nocapture"])
        .env(TURN, &project.0)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&turn.stdout).into_owned();
    let tied = said
        .split_whitespace()
        .skip_while(|word| !word.ends_with("TIED"))
        .nth(1)
        .unwrap_or_else(|| {
            panic!(
                "the turn started nothing: {said}\n{}",
                String::from_utf8_lossy(&turn.stderr)
            )
        });
    let tied = wait_for("the end of the tied server", || {
        let now = runner_shell::get(&data, tied).unwrap();
        (!now.is_running()).then_some(now)
    });
    assert_eq!(tied.status, BackgroundShellStatus::Killed);
    assert_eq!(
        tied.reason.as_deref(),
        Some("what started this command has ended")
    );
}
