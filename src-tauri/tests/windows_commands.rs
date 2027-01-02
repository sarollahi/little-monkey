//! Commands of the agent on Windows with the real Node, npm and Git: what they need
//! works, and what they must not reach stays closed. How is in
//! `src/windows_commands.rs`.
//!
//! Only on a CI machine: it changes who may see `C:\`, which takes an administrator.
#![cfg(windows)]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use little_monkey_lib::process_table::ProcessLimits;
use little_monkey_lib::windows_commands;
use little_monkey_lib::workspace_shell::{self, ConfinedProgram, FoldersAbove, ShellOutput};

/// What Vite 7, esbuild and most other tools do: talk to a child over a pipe, and
/// start another one without its output.
const CHILDREN: &str = r#"
const { execFileSync, spawnSync, fork } = require("child_process");
if (process.argv[2] === "child") {
  process.send("over a pipe");
} else {
  console.log("version", execFileSync(process.execPath, ["-p", "1 + 1"]).toString().trim());
  console.log("quiet", spawnSync(process.execPath, ["-v"], { stdio: "ignore" }).status);
  const reads = "process.stdin.on('end', () => console.log('end')).resume()";
  const read = spawnSync(process.execPath, ["-e", reads], { stdio: ["ignore", "pipe", "inherit"], timeout: 20000 });
  console.log("nothing to read:", String(read.stdout).trim());
  fork(__filename, ["child"]).on("message", (text) => console.log(text));
}
"#;
const REAL_PATHS: &str = r#"
const fs = require("fs");
const wanted = fs.realpathSync("package.json");
const same = (found) => found.toLowerCase() === wanted.toLowerCase();
fs.realpath.native("package.json", (error, found) => {
  fs.promises.realpath("package.json").then((third) => {
    console.log("real", same(fs.realpathSync.native("package.json")), !error && same(found), same(third));
  });
});
"#;
const NETWORK: &str = r#"
const socket = require("net").connect(+process.argv[2], "127.0.0.1");
const say = (text) => { console.log(text); process.exit(); };
socket.on("connect", () => say("CONNECTED")).on("error", (error) => say("no " + error.code));
setTimeout(() => say("no answer"), 5000);
"#;

struct Project {
    base: PathBuf,
    workspace: PathBuf,
}

impl Project {
    fn create() -> Self {
        let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
        let base = home.join(format!("lm commands {}", uuid::Uuid::new_v4().simple()));
        let workspace = base.join("project");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(base.join("secret.txt"), "the secret").unwrap();
        for (name, content) in [
            (
                "package.json",
                r#"{"name":"x","scripts":{"hi":"node -p 6*7"}}"#,
            ),
            ("children.js", CHILDREN),
            ("paths.js", REAL_PATHS),
            ("network.js", NETWORK),
        ] {
            std::fs::write(workspace.join(name), content).unwrap();
        }
        let workspace = workspace.canonicalize().unwrap();
        Self { base, workspace }
    }

    async fn run(&self, command: &str) -> ShellOutput {
        let before = Instant::now();
        let output = workspace_shell::run_to_output(
            &self.workspace,
            &self.workspace,
            command,
            Duration::from_secs(60),
            None,
            ProcessLimits::default(),
        )
        .await
        .unwrap_or_else(|error| panic!("{command}: {error}"));
        println!(
            "[{:?}] {command}\n    -> {:?}\n{}{}",
            before.elapsed(),
            output.exit_code,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        output
    }

    async fn says(&self, command: &str) -> String {
        let output = self.run(command).await;
        assert_eq!(output.exit_code, Some(0), "{command}");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// A program of the app gets its arguments as they are, though `cmd` is in between.
async fn arguments_arrive(workspace: &Path) {
    let mut program = ConfinedProgram::new(workspace, workspace).unwrap();
    let node = std::env::split_paths(&program.search_path())
        .map(|folder| folder.join("node.exe"))
        .find(|path| path.is_file())
        .unwrap();
    let report = program.folder().join("report.json");
    let args: Vec<std::ffi::OsString> = [
        "-e",
        "require('fs').writeFileSync(process.argv[1], JSON.stringify([process.env.KIND, ...process.argv.slice(2)]))",
        report.to_str().unwrap(),
        "--pattern=^(?:adds|it's \"quoted\" & done)$",
        "%PATH% ^ ! > made.txt | more",
        "ends with \\",
        "",
    ]
    .map(Into::into)
    .into();
    let output = program
        .run(
            node.as_os_str(),
            &args,
            &[("KIND", "a value".into())],
            Duration::from_secs(60),
            None,
            ProcessLimits::default(),
        )
        .await
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.exit_code, Some(0), "{said}");
    let arrived: Vec<String> =
        serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    assert_eq!(arrived[0], "a value");
    assert_eq!(
        arrived[1..],
        args[3..]
            .iter()
            .map(|arg| arg.to_str().unwrap().to_string())
            .collect::<Vec<_>>()
    );
    assert!(!workspace.join("made.txt").exists());
}

/// Puts `C:\` back as it was, whatever happens in between, and takes away the copy of
/// `monkey-cli` that does it.
struct Allowed(PathBuf);

impl Drop for Allowed {
    fn drop(&mut self) {
        let _ = windows_commands::set_sees_folders_above(&self.0, false);
        let _ = std::fs::remove_file(&self.0);
    }
}

/// How many programs of the kind that keeps the session of a command there are.
fn helpers() -> usize {
    let listed = std::process::Command::new("tasklist")
        .args(["/FO", "CSV", "/NH", "/FI", "IMAGENAME eq monkey-cli.exe"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter(|line| line.contains("monkey-cli.exe"))
        .count()
}

#[tokio::test]
async fn node_npm_and_git_work_and_everything_else_stays_closed() {
    if std::env::var_os("CI").is_none() {
        eprintln!("skipped: this is not a CI machine");
        return;
    }
    // Where the app looks for it: beside the program that runs.
    let program = std::env::current_exe()
        .unwrap()
        .with_file_name("monkey-cli.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_monkey-cli"), &program).unwrap();
    let _allowed = Allowed(program.clone());
    let project = Project::create();
    let helpers_before = helpers();

    // Without an administrator: everything that only needs `NUL`.
    assert_eq!(workspace_shell::folders_above(), Ok(FoldersAbove::Closed));
    let said = project.says("echo a>nul 2>nul && type nul && echo b").await;
    assert_eq!(said, "b");
    for closed in ["node -p 1", "git init -q ."] {
        let refused = project.run(closed).await;
        assert_ne!(refused.exit_code, Some(0), "{closed}");
        let refused = String::from_utf8_lossy(&refused.stderr).into_owned();
        let told = workspace_shell::with_advice(refused);
        assert!(told.contains("Commands on Windows"), "{told}");
    }

    windows_commands::set_sees_folders_above(&program, true).unwrap();
    assert_eq!(workspace_shell::folders_above(), Ok(FoldersAbove::Open));

    let commit = "git -c user.name=x -c user.email=x@example.com commit -q -m first";
    let said = project
        .says(&format!(
            "git init -q . && git add . && {commit} && git log --format=%s"
        ))
        .await;
    assert_eq!(said, "first");
    assert_eq!(project.says("node -p 1+1").await, "2");
    assert!(project.says("npm run hi").await.ends_with("42"));
    let said = project.says("node children.js").await;
    let said: Vec<&str> = said.lines().map(str::trim).collect();
    assert_eq!(
        said,
        [
            "version 2",
            "quiet 0",
            "nothing to read: end",
            "over a pipe"
        ]
    );
    assert_eq!(project.says("node paths.js").await, "real true true true");
    arguments_arrive(&project.workspace).await;
    // More at once than there are pipes waiting.
    let many = "node -e \"for(let i=0;i<30;i++)require('child_process').spawn('cmd',['/c','echo a>nul 2>nul && echo k'],{stdio:['ignore','inherit','inherit']})\"";
    let said = project.says(many).await;
    assert_eq!(
        said.lines().filter(|line| line.trim() == "k").count(),
        30,
        "{said}"
    );

    // The names in the folders above, and nothing else.
    let names = project.says("dir /b \"..\"").await;
    assert!(names.contains("secret.txt"), "{names}");
    for closed in [
        "type ..\\secret.txt",
        "echo x> ..\\made.txt",
        "echo x> C:\\made-by-a-command.txt",
        "echo x> C:\\Users\\made-by-a-command.txt",
    ] {
        let output = project.run(closed).await;
        assert_ne!(output.exit_code, Some(0), "{closed}");
        assert!(!String::from_utf8_lossy(&output.stdout).contains("the secret"));
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let said = project.says(&format!("node network.js {port}")).await;
    assert!(said.starts_with("no "), "{said}");

    // Nothing is left of what kept the sessions.
    let deadline = Instant::now() + Duration::from_secs(10);
    while helpers() > helpers_before {
        assert!(Instant::now() < deadline, "{} are left", helpers());
        std::thread::sleep(Duration::from_millis(200));
    }

    windows_commands::set_sees_folders_above(&program, false).unwrap();
    assert_eq!(workspace_shell::folders_above(), Ok(FoldersAbove::Closed));
    assert_ne!(project.run("node -p 1").await.exit_code, Some(0));
    assert!(!Path::new("C:\\made-by-a-command.txt").exists());
}
