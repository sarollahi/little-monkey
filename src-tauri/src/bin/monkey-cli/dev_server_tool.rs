//! `start_dev_server`: a chat turn starts a dev server that the user saved for
//! this project. See `little_monkey_lib::dev_servers`.
//!
//! It is a background command like any other, with the same question, the same
//! confinement, and its place in the Background Tasks panel. Only the command and
//! the port come from the user instead of the model.
//!
//! On Windows a server cannot work in that confinement. There it runs in another
//! one, `little_monkey_lib::windows_server_limit`, and the question says what that
//! opens and is asked every time, in every mode.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use little_monkey_lib::dev_servers::{self, DevServer, ServerAccount};
use little_monkey_lib::runner_shell::{self, RunnerShell};
use little_monkey_lib::{output_cap, workspace, AppState};
use serde_json::{json, Value};

use crate::background_shell_tool;
use crate::permission::TerminalPermissions;

pub const NAME: &str = "start_dev_server";

/// Until a server answers. The first start of a large project takes a while.
const START_TIMEOUT: Duration = Duration::from_secs(60);
const LOOK_AGAIN: Duration = Duration::from_millis(300);
/// How long a server that answers may still say that it cannot work in the
/// confinement of Windows.
const FIRST_WORDS: Duration = Duration::from_secs(3);
/// How much of the output comes with the answer.
const OUTPUT_BYTES: usize = 4_000;

/// The tool, if the user saved a dev server for this project.
pub fn definition(state: &AppState, perms: &TerminalPermissions) -> Option<Value> {
    if !perms.tool_allowed("run_shell") {
        return None;
    }
    let root = workspace::primary_root_canon(state).ok()?;
    let servers = match dev_servers::saved(&crate::app_data_dir()?, &root) {
        Ok(servers) => servers,
        Err(error) => {
            eprintln!("Saved dev servers are not available: {error}");
            return None;
        }
    };
    if servers.is_empty() {
        return None;
    }
    let list: Vec<String> = servers
        .iter()
        .map(|server| format!("{} ({}, {})", server.name, place(server), server.address()))
        .collect();
    let names: Vec<&str> = servers.iter().map(|server| server.name.as_str()).collect();
    Some(json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": format!("Start a dev server that the user set up for this project, and wait until it answers. Use this, not run_shell, for these: {}. One that already runs is not started again. It goes on after your answer; read its output with shell_output and stop it with shell_kill.", list.join("; ")),
            "parameters": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "enum": names }
                },
                "required": ["name"],
                "additionalProperties": false
            }
        }
    }))
}

fn place(server: &DevServer) -> String {
    if server.folder.is_empty() {
        format!("`{}`", server.command)
    } else {
        format!("`{}` in {}", server.command, server.folder)
    }
}

pub async fn start(
    state: &AppState,
    perms: &mut TerminalPermissions,
    args: &Value,
    checkpoint_id: Option<&str>,
) -> Result<Value, String> {
    let data_dir = crate::app_data_dir()
        .ok_or_else(|| "Could not resolve the app data directory".to_string())?;
    let root = workspace::primary_root_canon(state)?;
    let server = named(
        dev_servers::saved(&data_dir, &root)?,
        args["name"].as_str().unwrap_or_default(),
    )?;
    let folder = folder_of(&root, &server)?;

    if let Some(task) = runner_shell::list(&data_dir)?
        .into_iter()
        .find(|task| is_same(task, &server, &folder))
    {
        return wait(data_dir, task, server, true).await;
    }
    if answers(server.port) {
        return Ok(json!({
            "address": server.address(),
            "status": "not started",
            "note": format!("Something already answers on port {}, which this chat did not start. It may be the user's own dev server, or that of another chat. Look at the page before you rely on it.", server.port),
        }));
    }
    let question = question(&server, dev_servers::server_account()?);
    let task = background_shell_tool::launch(
        state,
        perms,
        background_shell_tool::Launch {
            command: &server.command,
            cwd: Some(&folder.to_string_lossy()),
            listens: true,
            open_question: Some(&question),
            every_time: cfg!(windows),
            ends_with_turn: false,
        },
        checkpoint_id,
    )
    .await?;
    wait(data_dir, task, server, false).await
}

fn question(server: &DevServer, account: ServerAccount) -> String {
    let start = format!(
        "Start the dev server \"{}\": {}",
        server.name,
        place(server)
    );
    let names = match account {
        ServerAccount::NotNeeded => return start,
        ServerAccount::Missing => "",
        ServerAccount::SetUp => " In the folders above the project it sees names only.",
    };
    format!("{start}. On Windows it can use the network, read what every user of this computer can, and add files where every user can. Your user folder stays closed to it, except this project and the tools it needs.{names}")
}

/// What Node says when a tool talks to a child process through a pipe, which the
/// confinement of Windows refuses as long as dev servers have no account of their
/// own. See `little_monkey_lib::windows_server_limit`.
fn needs_an_account(output: &str, account: ServerAccount) -> bool {
    // `spawn EPERM`, or `spawnSync C:\...\node.exe EPERM`.
    account == ServerAccount::Missing
        && output
            .lines()
            .any(|line| line.contains("spawn") && line.contains(" EPERM"))
}

fn without_an_account(server: &DevServer) -> String {
    format!(
        "\"{}\" needs helper processes, which Windows only allows once dev servers have a Windows account of their own, so it was stopped. Do not start it again yet. Ask the user to choose \"Set up\" in Settings → Automation → Dev servers, which Windows asks an administrator for, and start it again after that. Without that, they can run {} in the Terminal panel, and you use {}.",
        server.name,
        place(server),
        server.address()
    )
}

fn named(servers: Vec<DevServer>, name: &str) -> Result<DevServer, String> {
    let known: Vec<String> = servers.iter().map(|server| server.name.clone()).collect();
    servers
        .into_iter()
        .find(|server| server.name.eq_ignore_ascii_case(name.trim()))
        .ok_or_else(|| {
            format!(
                "There is no saved dev server \"{name}\". Saved: {}",
                known.join(", ")
            )
        })
}

/// The folder may be missing here, or be a link that leaves the project.
pub fn folder_of(root: &Path, server: &DevServer) -> Result<PathBuf, String> {
    let folder = root
        .join(&server.folder)
        .canonicalize()
        .map_err(|_| format!("The folder {} does not exist", server.folder))?;
    if folder.is_dir() && folder.starts_with(root) {
        Ok(folder)
    } else {
        Err(format!("{} is not a folder of this project", server.folder))
    }
}

pub fn is_same(task: &RunnerShell, server: &DevServer, folder: &Path) -> bool {
    task.is_running() && task.command == server.command && task.cwd == folder
}

/// Whether a program on this computer takes connections on `port`.
pub fn answers(port: u16) -> bool {
    [
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
    ]
    .iter()
    .any(|address| TcpStream::connect_timeout(address, Duration::from_millis(500)).is_ok())
}

async fn wait(
    data_dir: PathBuf,
    task: RunnerShell,
    server: DevServer,
    was_running: bool,
) -> Result<Value, String> {
    tokio::task::spawn_blocking(move || {
        let account = dev_servers::server_account()?;
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            let task = runner_shell::get(&data_dir, &task.id)?;
            let answering = answers(server.port);
            let over = !task.is_running();
            if !(answering || over || Instant::now() >= deadline) {
                std::thread::sleep(LOOK_AGAIN);
                continue;
            }
            let read = || runner_shell::output(&data_dir, &task, 0).map(|output| output.text);
            let mut output = read()?;
            if account == ServerAccount::Missing && !was_running {
                let deadline = Instant::now() + FIRST_WORDS;
                while !over && !needs_an_account(&output, account) && Instant::now() < deadline {
                    std::thread::sleep(LOOK_AGAIN);
                    output = read()?;
                }
            }
            if needs_an_account(&output, account) {
                if !over {
                    runner_shell::stop(&data_dir, &task.id)?;
                }
                return Err(without_an_account(&server));
            }
            return Ok(outcome(&task, &server, was_running, answering, output));
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

fn outcome(
    task: &RunnerShell,
    server: &DevServer,
    was_running: bool,
    answering: bool,
    output: String,
) -> Value {
    let (output, _) = output_cap::cap_tail(output, OUTPUT_BYTES);
    let mut result = json!({ "id": task.id, "status": task.status, "output": output });
    if !task.is_running() {
        result["exit_code"] = json!(task.exit_code);
        result["error"] = json!(format!("\"{}\" ended instead of going on", server.name));
    } else if answering {
        result["address"] = json!(server.address());
        result["already_running"] = json!(was_running);
    } else {
        result["note"] = json!(format!(
            "It runs, but nothing answers on port {} yet. The output may name another port; if so, tell the user, who can change it in Settings → Automation.",
            server.port
        ));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(name: &str, folder: &str, port: u16) -> DevServer {
        DevServer {
            name: name.to_string(),
            command: "npm run dev".to_string(),
            folder: folder.to_string(),
            port,
        }
    }

    #[test]
    fn a_server_is_found_by_its_name() {
        let saved = vec![server("Web", "", 5173), server("API", "api", 8000)];
        assert_eq!(named(saved.clone(), " api ").unwrap().port, 8000);
        let error = named(saved, "docs").unwrap_err();
        assert!(error.contains("Web, API"), "{error}");
    }

    #[test]
    fn a_server_that_needs_the_account_says_where_to_set_it_up() {
        let said = "Error: spawn EPERM\n    at ChildProcess.spawn";
        assert!(needs_an_account(said, ServerAccount::Missing));
        assert!(needs_an_account(
            "Error: spawnSync C:\\node.exe EPERM",
            ServerAccount::Missing
        ));
        assert!(!needs_an_account(said, ServerAccount::SetUp));
        assert!(!needs_an_account(said, ServerAccount::NotNeeded));
        assert!(!needs_an_account(
            "ready on port 5173",
            ServerAccount::Missing
        ));
        let told = without_an_account(&server("Web", "app", 5173));
        assert!(told.contains("Dev servers"), "{told}");
        assert!(told.contains("`npm run dev` in app"), "{told}");
        assert!(told.contains(":5173"), "{told}");
    }

    #[test]
    fn on_windows_the_question_says_what_it_opens() {
        let server = server("Web", "", 5173);
        let asked = question(&server, ServerAccount::Missing);
        assert!(asked.contains("user folder stays closed"), "{asked}");
        assert!(asked.contains("use the network"), "{asked}");
        assert!(asked.contains("add files"), "{asked}");
        assert!(!asked.contains("names"), "{asked}");
        assert!(question(&server, ServerAccount::SetUp).contains("sees names only"));
        assert!(!question(&server, ServerAccount::NotNeeded).contains("Windows"));
    }

    #[test]
    fn the_longest_question_is_shown_in_full() {
        let longest = DevServer {
            name: "n".repeat(dev_servers::MAX_NAME_CHARS),
            command: "c".repeat(dev_servers::MAX_COMMAND_CHARS),
            folder: "f".repeat(dev_servers::MAX_FOLDER_CHARS),
            port: 1,
        };
        for asked in [
            background_shell_tool::with_note(&question(&longest, ServerAccount::NotNeeded), true),
            question(&longest, ServerAccount::SetUp),
        ] {
            assert!(asked.chars().count() <= crate::permission::MAX_QUESTION_CHARS);
        }
    }

    #[test]
    fn a_folder_stays_in_the_project() {
        let base = std::env::temp_dir().join(format!("lm-dev-{}", uuid::Uuid::new_v4()));
        let root = base.join("project");
        std::fs::create_dir_all(root.join("web")).unwrap();
        std::fs::create_dir_all(base.join("other")).unwrap();
        let root = root.canonicalize().unwrap();
        assert_eq!(folder_of(&root, &server("a", "", 1)).unwrap(), root);
        assert_eq!(
            folder_of(&root, &server("a", "web", 1)).unwrap(),
            root.join("web")
        );
        assert!(folder_of(&root, &server("a", "missing", 1)).is_err());
        assert!(folder_of(&root, &server("a", "../other", 1)).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("other"), root.join("link")).unwrap();
            assert!(folder_of(&root, &server("a", "link", 1)).is_err());
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_port_answers_once_something_listens() {
        for address in ["127.0.0.1:0", "[::1]:0"] {
            // Not every machine has IPv6.
            let Ok(listener) = std::net::TcpListener::bind(address) else {
                continue;
            };
            let port = listener.local_addr().unwrap().port();
            assert!(answers(port), "{address}");
            drop(listener);
            assert!(!answers(port), "{address}");
        }
    }
}
