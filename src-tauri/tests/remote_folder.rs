//! A chat's folder on another computer, with the real command line program on both
//! ends. Only `ssh` is a stand-in: it takes the same arguments and starts what it
//! was told to start in another home, as a login over SSH would.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::time::{Duration, Instant};

use little_monkey_lib::remote_connection;
use serde_json::{json, Value};

const MONKEY: &str = env!("CARGO_BIN_EXE_monkey-cli");

/// Also used by `daemon/desktop_turn_e2e.rs`.
const SSH: &str = include_str!("stand-in-ssh.sh");

struct World {
    root: PathBuf,
}

impl World {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("lm-remote-folder-{}", uuid::Uuid::new_v4()));
        for folder in ["here/bin", "there/bin", "there/home/project"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let world = Self {
            root: root.canonicalize().unwrap(),
        };
        let ssh = world.root.join("here/bin/ssh");
        std::fs::write(&ssh, SSH).unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(MONKEY, world.root.join("there/bin/monkey")).unwrap();
        for host in ["box", "bare", "away"] {
            let added = world.monkey(&[
                "targets",
                "add",
                "ssh",
                host,
                host,
                "--known-hosts",
                "/dev/null",
                "--name",
                &format!("The {host}"),
            ]);
            assert!(added.status.success(), "{added:?}");
        }
        world
    }

    fn command(&self, args: &[&str]) -> Command {
        let here = self.root.join("here");
        let path = std::env::var("PATH").unwrap_or_default();
        let mut command = Command::new(MONKEY);
        command
            .args(args)
            .env("HOME", &here)
            .env("XDG_DATA_HOME", here.join("data"))
            .env(
                little_monkey_lib::app_paths::AGENT_HOME_ENV,
                here.join("agent-home"),
            )
            .env("PATH", format!("{}:{path}", here.join("bin").display()))
            .env("LM_TEST_SSH_LOG", self.root.join("ssh.log"))
            .env("LM_TEST_THERE", self.root.join("there"));
        command
    }

    fn monkey(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn check(&self, computer: &str, folder: &str) -> Result<Value, String> {
        let output = self.monkey(&["runner", "check-folder", computer, folder]);
        if output.status.success() {
            Ok(serde_json::from_slice(&output.stdout).unwrap())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    }

    fn project(&self) -> PathBuf {
        self.root.join("there/home/project")
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_folder_on_another_computer_is_found_or_the_reason_is_told() {
    let world = World::new();

    let listed = world.monkey(&["runner", "computers"]);
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert!(
        listed
            .as_array()
            .unwrap()
            .contains(&json!({ "id": "ssh:box", "label": "The box" })),
        "{listed}"
    );

    // The welcome text of the login does not get in the way.
    let project = world.project();
    for folder in [project.to_str().unwrap(), "~/project"] {
        let opened = world.check("ssh:box", folder).unwrap();
        assert_eq!(opened["folder"], project.to_str().unwrap());
        assert_eq!(opened["platform"], std::env::consts::OS);
    }
    let called = std::fs::read_to_string(world.root.join("ssh.log")).unwrap();
    assert!(
        called
            .lines()
            .all(|line| line.ends_with("box monkey runner tools")),
        "{called}"
    );

    for (computer, folder, reason) in [
        ("ssh:box", "~/nothing", "cannot be opened"),
        ("ssh:box", "project", "must be a full path"),
        ("ssh:bare", "~/project", "must be installed there"),
        ("ssh:away", "~/project", "Connection refused"),
        ("ssh:unknown", "~/project", "unknown target"),
    ] {
        let told = world.check(computer, folder).unwrap_err();
        assert!(told.contains(reason), "{computer} {folder}: {told}");
    }
}

/// The other side, as the connection starts it.
struct Served {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Served {
    fn start(world: &World) -> Self {
        let (served, opened) = Self::open(world, json!({ "folder": world.project() }));
        assert!(opened["folder"].is_string());
        assert!(opened.get("checkpoint").is_none());
        served
    }

    /// As for a turn that can be taken back; says where the files are kept.
    fn keeping(world: &World) -> (Self, String) {
        let open = json!({ "folder": world.project(), "keep": 5 });
        let (served, opened) = Self::open(world, open);
        let kept = opened["checkpoint"].as_str().unwrap().to_string();
        (served, kept)
    }

    fn open(world: &World, open: Value) -> (Self, Value) {
        let mut child = world
            .command(&["runner", "tools"])
            .env("HOME", world.root.join("there/home"))
            .env("XDG_DATA_HOME", world.root.join("there/data"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut served = Self {
            stdin: child.stdin.take(),
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
        };
        served.send(open);
        let opened = served.answer()["Ok"].take();
        (served, opened)
    }

    fn send(&mut self, line: Value) {
        writeln!(self.stdin.as_mut().unwrap(), "{line}").unwrap();
    }

    fn answer(&mut self) -> Value {
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("no answer: {line:?}"))
    }

    fn call(&mut self, tool: &str, args: Value) -> Value {
        self.send(json!({ "tool": tool, "args": args }));
        self.answer()
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Whether the process that wrote its number into `file` is still there.
fn alive(file: &Path) -> bool {
    let pid = std::fs::read_to_string(file).unwrap();
    Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[test]
fn a_command_ends_with_the_connection_that_asked_for_it() {
    let world = World::new();
    let mut served = Served::start(&world);

    let wrote = served.call("write_file", json!({ "path": "a.txt", "content": "one\n" }));
    assert!(wrote["Ok"].is_string(), "{wrote}");
    assert_eq!(
        std::fs::read_to_string(world.project().join("a.txt")).unwrap(),
        "one\n"
    );
    let outside = served.call("read_file", json!({ "path": "../../../here/bin/ssh" }));
    assert!(outside["Err"].is_string(), "{outside}");

    let ran = served.call("run_shell", json!({ "command": "cat a.txt; exit 3" }));
    if ran["Err"]
        .as_str()
        .is_some_and(|error| error.contains("confinement is unavailable"))
    {
        eprintln!("skipped: this machine cannot confine a shell");
        return;
    }
    assert!(ran["Ok"].to_string().contains("one"), "{ran}");

    // The connection breaks while a command runs.
    let pid = world.project().join("pid");
    served.send(json!({ "tool": "run_shell", "args": { "command": "echo $$ > pid; sleep 100" } }));
    wait_for("the command to start", || {
        std::fs::read_to_string(&pid).is_ok_and(|text| text.ends_with('\n'))
    });
    assert!(alive(&pid));
    drop(served.stdin.take());
    wait_for("the other side to exit", || {
        served.child.try_wait().unwrap().is_some()
    });
    wait_for("the command to end", || !alive(&pid));
}

#[test]
fn a_turn_on_another_computer_is_taken_back_there() {
    let world = World::new();
    let project = world.project();
    let read = |name: &str| std::fs::read_to_string(project.join(name)).ok();
    let texts = || (read("a.txt"), read("new/b.txt"));
    std::fs::write(project.join("a.txt"), "one\n").unwrap();
    // As the app asks for it.
    let ask = |action: &str, kept: &[&str]| -> Result<Value, String> {
        let mut args = vec!["runner", "turn", action, "--", "ssh:box", "~/project"];
        args.extend(kept);
        let output = world.monkey(&args);
        if output.status.success() {
            Ok(serde_json::from_slice(&output.stdout).unwrap())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    };
    let edit =
        |old: &str, new: &str| json!({ "path": "a.txt", "old_string": old, "new_string": new });

    // The other side is ended in the middle of the turn, so it closes nothing.
    let (mut served, first) = Served::keeping(&world);
    let place = json!({ "path": "a.txt" });
    let full = project.join("a.txt");
    assert_eq!(
        served.call("locate", place.clone())["Ok"],
        json!({ "file": full, "changed": false })
    );
    assert!(served.call("edit_file", edit("no such text", "x"))["Err"].is_string());
    assert_eq!(served.call("locate", place.clone())["Ok"]["changed"], false);
    assert!(served.call("edit_file", edit("one", "two"))["Ok"].is_string());
    assert_eq!(served.call("locate", place)["Ok"]["changed"], true);
    drop(served);

    // The turn goes on over a second connection, which ends in an orderly way.
    let (mut served, second) = Served::keeping(&world);
    assert!(served.call("edit_file", edit("two", "three"))["Ok"].is_string());
    let new = json!({ "path": "new/b.txt", "content": "new\n" });
    assert!(served.call("write_file", new)["Ok"].is_string());
    drop(served.stdin.take());
    wait_for("the other side to exit", || {
        served.child.try_wait().unwrap().is_some()
    });

    let (first, second) = (first.as_str(), second.as_str());
    let turn = [first, second];
    let changed = (Some("three\n".to_string()), Some("new\n".to_string()));
    let before = (Some("one\n".to_string()), None);
    assert_eq!(texts(), changed);

    let shown = ask("preview", &turn).unwrap();
    assert_eq!(shown.as_array().unwrap().len(), 3, "{shown}");
    assert_eq!(shown[0]["path"], full.to_str().unwrap());
    let planned = ask("simulate", &turn).unwrap();
    assert_eq!(planned[2]["action"], "delete", "{planned}");
    let compared = ask("compare", &turn).unwrap();
    assert_eq!(compared["files"].as_array().unwrap().len(), 2, "{compared}");
    assert_eq!(texts(), changed);

    assert_eq!(ask("revert", &turn).unwrap(), 3);
    assert_eq!(texts(), before);
    assert_eq!(ask("reapply", &turn).unwrap(), 3);
    assert_eq!(texts(), changed);

    for (action, kept) in [
        ("revert", "00000000-0000-4000-8000-000000000000"),
        ("revert", "../elsewhere"),
        ("delete", first),
    ] {
        assert!(ask(action, &[kept]).is_err(), "{action} {kept}");
    }
    // A connection that changed nothing leaves nothing behind.
    let (mut served, third) = Served::keeping(&world);
    drop(served.stdin.take());
    wait_for("the other side to exit", || {
        served.child.try_wait().unwrap().is_some()
    });
    // Where the data of the app is differs between systems.
    let kept = world.root.join("there");
    let folders = |name: &str| {
        let output = Command::new("find")
            .arg(&kept)
            .args(["-name", name])
            .output();
        !output.unwrap().stdout.is_empty()
    };
    assert!(folders(first) && !folders(&third));
}

#[test]
fn files_and_changes_on_another_computer_can_be_looked_at() {
    let world = World::new();
    let project = world.project();
    let look = |view: &str, of: &str| -> Result<Value, String> {
        let args = ["runner", "look", "--", view, "ssh:box", "~/project", of];
        let output = world.monkey(&args);
        if output.status.success() {
            Ok(serde_json::from_slice(&output.stdout).unwrap())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    };
    let git = |args: &[&str]| {
        let done = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(&project)
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    std::fs::create_dir(project.join("src")).unwrap();
    std::fs::write(project.join("src/a.txt"), "one\n").unwrap();

    // Without Git there are files, and no changes.
    assert_eq!(look("review", "working").unwrap()["is_repo"], false);
    assert_eq!(look("folder", ".").unwrap()[0]["name"], "src");
    assert_eq!(look("folder", "src").unwrap()[0]["is_dir"], false);
    assert_eq!(look("file", "src/a.txt").unwrap(), "one\n");

    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    std::fs::write(project.join("src/a.txt"), "two\n").unwrap();
    // More text than one answer may carry: listed, and said to be too large.
    let long = "0123456789abcde\n".repeat(60_000);
    for name in ["l1.txt", "l2.txt", "l3.txt"] {
        std::fs::write(project.join(name), &long).unwrap();
    }

    let changed = look("changed", "").unwrap();
    assert_eq!(changed.as_array().unwrap().len(), 4, "{changed}");
    let diff = look("diff", "src/a.txt").unwrap();
    assert_eq!(
        (&diff["original"], &diff["current"]),
        (&json!("one\n"), &json!("two\n"))
    );
    let review = look("review", "working").unwrap();
    let file = |name: &str| {
        let files = review["files"].as_array().unwrap();
        files
            .iter()
            .find(|file| file["path"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(file("src/a.txt")["new_content"], "two\n");
    assert!(file("src/a.txt").get("omitted").is_none());
    let left_out = ["l1.txt", "l2.txt", "l3.txt"].map(|name| file(name)["omitted"] == true);
    assert_eq!(
        left_out.iter().filter(|out| **out).count(),
        1,
        "{left_out:?}"
    );
    // What the panel shows of a file ends one character after its limit.
    let shown = look("file", "l1.txt").unwrap();
    assert_eq!(shown.as_str().unwrap().len(), 200_001);

    // Nothing outside the folder, no unknown view, and nothing was changed.
    std::os::unix::fs::symlink("/etc", project.join("out")).unwrap();
    for (view, of) in [
        ("file", "../../../here/bin/ssh"),
        ("file", "/etc/passwd"),
        ("file", "out/passwd"),
        ("folder", ".."),
        ("folder", "out"),
        ("diff", "../a.txt"),
        ("file", "src"),
        ("write", "src/a.txt"),
    ] {
        assert!(look(view, of).is_err(), "{view} {of}");
    }
    let text = std::fs::read_to_string(project.join("src/a.txt")).unwrap();
    assert_eq!(text, "two\n");
}

#[test]
fn a_terminal_opens_the_persons_shell_in_the_folder_there() {
    let world = World::new();
    let odd = world.root.join("there/home/it's $(touch bad); a");
    std::fs::create_dir(&odd).unwrap();
    // Says where it is and how it was started, instead of waiting for somebody.
    let shell = world.root.join("there/shell");
    std::fs::write(&shell, "#!/bin/sh\npwd\necho \"started with $*\"\nexit 7\n").unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    let open = |folder: &str| {
        let words = remote_connection::shell_connection("wsl:any", folder).unwrap();
        let there = words
            .arguments
            .iter()
            .skip_while(|word| *word != "--")
            .skip(1);
        let mut ssh = Command::new(world.root.join("here/bin/ssh"));
        ssh.args(["-t", "box"])
            .args(there)
            .env("SHELL", &shell)
            .env("LM_TEST_SSH_LOG", world.root.join("ssh.log"))
            .env("LM_TEST_THERE", world.root.join("there"));
        ssh.output().unwrap()
    };
    for (folder, full) in [
        ("~/project", world.project()),
        (odd.to_str().unwrap(), odd.clone()),
    ] {
        let opened = open(folder);
        let said = String::from_utf8_lossy(&opened.stdout).into_owned();
        assert!(
            said.ends_with(&format!("{}\nstarted with -l\n", full.display())),
            "{opened:?}"
        );
        // The terminal ends as the shell does.
        assert_eq!(opened.status.code(), Some(7));
    }
    let missing = open("~/nowhere");
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("~/nowhere"));
    assert!(!world.root.join("there/home/bad").exists());
}
