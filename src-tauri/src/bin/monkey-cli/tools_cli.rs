//! Agent file/shell tools for the CLI — ported 1:1 from
//! `src-tauri/src/tools.rs`'s logic, but reusing `little_monkey_lib::workspace`
//! directly (the actual sandboxing: canonicalization, `..`-traversal and
//! symlink-escape rejection) rather than re-implementing it. The only real
//! difference from the GUI's tools is how permission is asked for — see
//! `permission.rs` — since there's no window here to emit a
//! `permission://request` event to.

use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, SystemTime};

use globset::GlobBuilder;
use little_monkey_lib::{checkpoints, document_writer, file_tools, memory, workspace, AppState};
use regex::Regex;
use walkdir::WalkDir;

use crate::permission::TerminalPermissions;

const GREP_SKIP_DIRS: [&str; 4] = [".git", "node_modules", "target", "dist"];
const GLOB_SKIP_DIRS: [&str; 10] = [
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    "__pycache__",
    ".venv",
    "venv",
    ".cache",
];
const GREP_MAX_MATCHES: usize = 200;
const GLOB_MAX_MATCHES: usize = 300;
const SHELL_TIMEOUT: Duration = Duration::from_secs(120);

/// Resolves (creating the app-data dir if necessary) `<app-data>/memories.json`
/// — the same file `memory.rs::memories_file_path` resolves via an
/// `AppHandle`. `None` only when the OS data dir can't be resolved or
/// created, mirroring `checkpoints_cli::base_dir`'s tolerance.
fn memories_file_path() -> Option<std::path::PathBuf> {
    let dir = little_monkey_lib::app_paths::data_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join("memories.json"))
}

/// `args` is the model's own tool call: `path`, and optionally `start_line` and
/// `end_line`. The result is numbered and bounded — see
/// [`file_tools::read_for_agent`].
pub fn read_file(state: &AppState, args: &serde_json::Value) -> Result<String, String> {
    let path = args["path"].as_str().unwrap_or_default();
    let (resolved, _) = workspace::resolve_path_and_root(state, path)?;
    if !resolved.is_file() {
        return Err(format!("'{path}' is not a file"));
    }
    let range = file_tools::LineRange::from_args(
        line_argument(args, "start_line")?,
        line_argument(args, "end_line")?,
    )?;
    file_tools::read_for_agent(&resolved, path, range)
}

/// The same for a program (`run_program`), which works on the text itself: no
/// line numbers and nothing left out. A file or range over `max_bytes` is an
/// error, because half of it would look like all of it.
pub fn read_plain(
    state: &AppState,
    args: &serde_json::Value,
    max_bytes: usize,
) -> Result<String, String> {
    let path = args["path"].as_str().unwrap_or_default();
    let (resolved, _) = workspace::resolve_path_and_root(state, path)?;
    if !resolved.is_file() {
        return Err(format!("'{path}' is not a file"));
    }
    let range = file_tools::LineRange::from_args(
        line_argument(args, "start_line")?,
        line_argument(args, "end_line")?,
    )?;
    let size = resolved
        .metadata()
        .map_err(|error| format!("Failed to read '{path}': {error}"))?
        .len();
    if size > file_tools::READ_MAX_FILE_BYTES {
        return Err(format!(
            "'{path}' is too large to read ({size} bytes; the limit is {}). Use grep to find the part you need.",
            file_tools::READ_MAX_FILE_BYTES
        ));
    }
    let text = file_tools::read_raw(&resolved, path, range)?;
    if text.len() > max_bytes {
        return Err(format!(
            "'{path}' has {} bytes here; a program can take {max_bytes} at once. Read it in parts with start_line and end_line, or use grep.",
            text.len()
        ));
    }
    Ok(text)
}

/// A line number that is present but unusable is an error, not a silent read of
/// the whole file the model did not ask for.
fn line_argument(args: &serde_json::Value, name: &str) -> Result<Option<i64>, String> {
    match args.get(name) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => value
            .as_i64()
            .map(Some)
            .ok_or_else(|| format!("{name} must be a whole number")),
    }
}

pub fn list_dir(state: &AppState, path: &str) -> Result<Vec<serde_json::Value>, String> {
    let (resolved, _) = workspace::resolve_path_and_root(state, path)?;
    if !resolved.is_dir() {
        return Err(format!("'{path}' is not a directory"));
    }

    let read_dir =
        std::fs::read_dir(&resolved).map_err(|e| format!("Failed to list '{path}': {e}"))?;
    let mut entries = Vec::new();
    for entry in read_dir {
        let entry = entry.map_err(|e| format!("Failed to read entry in '{path}': {e}"))?;
        let metadata = entry
            .metadata()
            .map_err(|e| format!("Failed to stat entry in '{path}': {e}"))?;
        entries.push(serde_json::json!({
            "name": entry.file_name().to_string_lossy().to_string(),
            "is_dir": metadata.is_dir(),
            "size": metadata.len(),
        }));
    }
    entries.sort_by(|a, b| {
        a["name"]
            .as_str()
            .unwrap_or_default()
            .cmp(b["name"].as_str().unwrap_or_default())
    });
    Ok(entries)
}

/// CLI counterpart of the desktop `tool_glob` command. It uses the same
/// workspace resolver, skip list, matching semantics, recency ordering, and
/// result cap so a model sees the same read-only file-discovery capability
/// no matter which client owns the turn.
pub fn glob(state: &AppState, pattern: &str, path: Option<&str>) -> Result<Vec<String>, String> {
    let matcher = GlobBuilder::new(pattern)
        .literal_separator(false)
        .build()
        .map_err(|error| format!("Invalid glob pattern '{pattern}': {error}"))?
        .compile_matcher();
    let (search_root, workspace_root) =
        workspace::resolve_path_and_root(state, path.unwrap_or("."))?;
    if !search_root.is_dir() {
        return Err(format!("'{}' is not a directory", path.unwrap_or(".")));
    }

    let walker = WalkDir::new(&search_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            !entry.file_type().is_dir()
                || entry.depth() == 0
                || match entry.file_name().to_str() {
                    Some(name) => !GLOB_SKIP_DIRS.contains(&name),
                    None => true,
                }
        });
    let mut matches = Vec::new();
    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let scoped_relative = entry
            .path()
            .strip_prefix(&search_root)
            .unwrap_or_else(|_| entry.path());
        if !matcher.is_match(scoped_relative) {
            continue;
        }
        let display_path = workspace::display_relative_path(
            entry
                .path()
                .strip_prefix(&workspace_root)
                .unwrap_or_else(|_| entry.path()),
        );
        let modified = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        matches.push((modified, display_path));
    }
    matches.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    matches.truncate(GLOB_MAX_MATCHES);
    Ok(matches.into_iter().map(|(_, path)| path).collect())
}

pub fn grep(
    state: &AppState,
    pattern: &str,
    path: Option<&str>,
    structure: bool,
) -> Result<Vec<serde_json::Value>, String> {
    let regex = Regex::new(pattern).map_err(|e| format!("Invalid regex '{pattern}': {e}"))?;
    let (search_root, _display_root) =
        workspace::resolve_path_and_root(state, path.unwrap_or("."))?;

    let mut matches = Vec::new();
    let walker = WalkDir::new(&search_root)
        .into_iter()
        .filter_entry(|entry| {
            if entry.file_type().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    return !GREP_SKIP_DIRS.contains(&name);
                }
            }
            true
        });

    'outer: for entry in walker {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let content = match std::fs::read_to_string(entry.path()) {
            Ok(content) => content,
            Err(_) => continue, // binary or unreadable — skip silently
        };
        let display_path = workspace::display_relative_path(
            entry
                .path()
                .strip_prefix(&search_root)
                .unwrap_or_else(|_| entry.path()),
        );

        for (idx, line) in content.lines().enumerate() {
            if regex.is_match(line) {
                let mut row = serde_json::json!({
                    "file": display_path, "line": idx + 1, "text": line,
                });
                if structure {
                    if let Some(hint) = little_monkey_lib::structural_grep::nearest_declaration(
                        entry.path(), &content, idx + 1,
                    ) {
                        row["structure"] = hint;
                    }
                }
                matches.push(row);
                if matches.len() >= GREP_MAX_MATCHES {
                    break 'outer;
                }
            }
        }
    }
    Ok(matches)
}

/// `checkpoint_id` is the current turn's checkpoint (opened by
/// `agent::run_turn`), so the pre-mutation backup lands there — same
/// `record_original` hook the GUI's `tool_write_file` uses.
pub async fn write_file(
    state: &AppState,
    perms: &mut TerminalPermissions,
    path: &str,
    content: &str,
    checkpoint_id: Option<&str>,
) -> Result<String, String> {
    // Resolved BEFORE the permission prompt (mirroring the GUI's
    // `tool_write_file`, which reorders for the identical reason as of its
    // own Phase 2) so `"smart"` mode's `path_risk_floor` check has an actual
    // sandboxed/canonicalized target to consult, and an invalid path fails
    // before a prompt is even shown.
    let (resolved, root) = workspace::resolve_path_and_root(state, path)?;

    let document = document_writer::prepare(std::path::Path::new(path), content, &|picture| {
        workspace::resolve_path_and_root(state, picture).map(|(resolved, _)| resolved)
    })?;
    let detail = match &document {
        Some(document) => document.describe_for_permission(path, resolved.exists()),
        None => format!("Write {} bytes to {}", content.len(), path),
    };
    perms
        .request_with_path("write_file", &detail, &resolved, &root)
        .await?;

    checkpoints::record_original(state, checkpoint_id, &resolved)?;
    if let Some(parent) = resolved.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create parent directories for '{path}': {e}"))?;
    }
    let bytes = document
        .as_ref()
        .map_or(content.as_bytes(), |document| &document.bytes);
    std::fs::write(&resolved, bytes).map_err(|e| format!("Failed to write '{path}': {e}"))?;
    Ok(match &document {
        Some(document) => document.describe_result(path),
        None => format!("Wrote {} bytes to {}", content.len(), path),
    })
}

/// Every replacement an `edit_file` call asks for: `old_string`/`new_string`/
/// `replace_all`, then `additional_edits`.
fn edits_from_args(args: &serde_json::Value) -> Result<Vec<file_tools::EditRequest>, String> {
    let additional = match args.get("additional_edits") {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|e| format!("Invalid additional_edits: {e}"))?,
    };
    file_tools::collect_edits(
        args["old_string"].as_str().unwrap_or_default().to_string(),
        args["new_string"].as_str().unwrap_or_default().to_string(),
        args["replace_all"].as_bool().unwrap_or(false),
        additional,
    )
}

/// What `edit_file` would change, as its permission question shows it.
pub fn describe_edit(state: &AppState, args: &serde_json::Value) -> Result<String, String> {
    let path = args["path"].as_str().unwrap_or_default();
    let edits = edits_from_args(args)?;
    let (resolved, _) = workspace::resolve_path_and_root(state, path)?;
    let current =
        std::fs::read_to_string(&resolved).map_err(|e| format!("Failed to read '{path}': {e}"))?;
    Ok(file_tools::describe_for_permission(path, &file_tools::plan_edits(path, &current, &edits)?))
}

/// `args` is the model's own tool call. `checkpoint_id`: see `write_file`
/// above.
///
/// The file is read again after the permission prompt, exactly as the desktop's
/// `tool_edit_file` does: a prompt can stay open for as long as the user likes,
/// and writing the text prepared before it would undo whatever else changed the
/// file in the meantime.
pub async fn edit_file(
    state: &AppState,
    perms: &mut TerminalPermissions,
    args: &serde_json::Value,
    checkpoint_id: Option<&str>,
) -> Result<String, String> {
    let path = args["path"].as_str().unwrap_or_default();
    let edits = edits_from_args(args)?;

    let (resolved, root) = workspace::resolve_path_and_root(state, path)?;
    if !resolved.is_file() {
        return Err(format!("'{path}' is not a file"));
    }

    let current =
        std::fs::read_to_string(&resolved).map_err(|e| format!("Failed to read '{path}': {e}"))?;
    let approved = file_tools::plan_edits(path, &current, &edits)?;

    let detail = file_tools::describe_for_permission(path, &approved);
    perms
        .request_with_path("edit_file", &detail, &resolved, &root)
        .await?;

    let _write_guard = state
        .file_write_lock
        .lock()
        .map_err(|_| "File-write lock poisoned".to_string())?;
    let fresh =
        std::fs::read_to_string(&resolved).map_err(|e| format!("Failed to read '{path}': {e}"))?;
    let plan = file_tools::confirm_plan(path, &fresh, &edits, &approved)?;

    checkpoints::record_original(state, checkpoint_id, &resolved)?;

    std::fs::write(&resolved, &plan.updated)
        .map_err(|e| format!("Failed to write '{path}': {e}"))?;
    Ok(file_tools::describe_result(path, &plan))
}

/// `checkpoint_id`: no snapshotting happens for shell commands (side effects
/// aren't captured), but it flags the owning checkpoint's `shell_ran` so
/// `/revert` and the manifest are honest about partial coverage — same
/// `record_shell` hook the GUI's `tool_run_shell` uses.
pub async fn run_shell(
    state: &AppState,
    perms: &mut TerminalPermissions,
    command: &str,
    cwd: Option<&str>,
    checkpoint_id: Option<&str>,
) -> Result<serde_json::Value, String> {
    perms.request("run_shell", command).await?;
    checkpoints::record_shell(state, checkpoint_id)?;

    let (cwd_path, workspace_root) = match cwd {
        Some(c) => workspace::resolve_path_and_root(state, c)?,
        None => {
            let root = workspace::primary_root_canon(state)?;
            (root.clone(), root)
        }
    };

    let command = Box::pin(little_monkey_lib::workspace_shell::run_to_output(
        &workspace_root,
        &cwd_path,
        command,
        SHELL_TIMEOUT,
        // The same ceiling the desktop shell tool uses, and for the same reason:
        // this output goes straight into a model's context window.
        Some(little_monkey_lib::output_cap::MODEL_OUTPUT_CAP),
        // No per-call override from the CLI either, so the shell class defaults
        // are what apply — the same bounds the desktop tool runs under, which is
        // the point of both clients sharing this entry point.
        little_monkey_lib::process_table::ProcessLimits::default(),
    ));
    let output = until_we_end(state, command).await.map_err(|error| {
        if error.kind() == std::io::ErrorKind::TimedOut {
            format!(
                "Command timed out after {} seconds",
                SHELL_TIMEOUT.as_secs()
            )
        } else {
            format!("Failed to run command: {error}")
        }
    })?;

    record_foreground_shell(&cwd_path, &output);

    Ok(serde_json::json!({
        "stdout": String::from_utf8_lossy(&output.stdout),
        "stderr": little_monkey_lib::workspace_shell::with_advice(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ),
        "code": output.exit_code,
    }))
}

/// What a confined command gives. It has a process group of its own, so a signal that ends
/// this process, as when a turn is stopped, does not reach it. Where somebody listens for
/// those (`end_steps_on_signals`), the command ends first and its caller gets no answer.
/// It comes on the heap, because each step that hands it on would take its size of the stack.
pub(crate) async fn until_we_end<T>(
    state: &AppState,
    command: Pin<Box<impl Future<Output = T>>>,
) -> T {
    let running = state.running_commands.begin().await;
    let output = running.until_app_quits(command).await;
    running.finish().await;
    match output {
        Some(output) => output,
        None => std::future::pending().await,
    }
}

/// Records this CLI shell on the same process table the desktop writes to.
///
/// Both clients already share the enforcement — `run_to_output` is one entry
/// point — and this is the other half of "the authority boundary cannot drift by
/// client": a `monkey processes list` on a machine where the agent ran from the
/// terminal shows the same rows, with the same effective limits and the same
/// typed breach, as one where it ran from the window.
///
/// One write rather than the desktop's two, because this client has no separate
/// spawn and wait to sit between: `run_to_output` returns when the command is
/// already terminal, so `reconcile` admits and closes the row in a single call.
///
/// Fail-soft throughout, and deliberately without creating a ledger that does not
/// exist: a shell must not fail because bookkeeping could not be written, and a
/// read-only tool invocation must not leave a database behind as a side effect.
pub(crate) fn record_foreground_shell(
    cwd: &std::path::Path,
    output: &little_monkey_lib::workspace_shell::ShellOutput,
) {
    use little_monkey_lib::process_table::{ExitStatus, ProcessExit, ProcessState};

    let Some(data_dir) = crate::app_data_dir() else {
        return;
    };
    let path = data_dir.join("profile-v1.sqlite3");
    if !path.exists() {
        return;
    }
    let Ok(ledger) = little_monkey_lib::run_ledger::RunLedger::open(&path) else {
        return;
    };
    let mut projection = little_monkey_lib::workspace_shell::foreground_projection(
        &format!("fgsh-{}", uuid::Uuid::new_v4()),
        ProcessState::Exited,
        cwd,
        output.identity,
        output.limits,
        Some(output.containment.clone()),
        Some(output.usage),
    );
    projection.exit = Some(match &output.breach {
        Some(breach) => ProcessExit::limit_exceeded(breach.clone()),
        None => ProcessExit {
            status: match output.exit_code {
                Some(0) => ExitStatus::Succeeded,
                _ => ExitStatus::Failed,
            },
            code: output.exit_code,
            signal: None,
            reason: None,
            breach: None,
        },
    });
    let now = crate::durable_run::unix_time_ms().unwrap_or(0);
    let _ = ledger
        .process_table()
        .reconcile(&projection, i64::try_from(now).unwrap_or(i64::MAX));
}

/// Saves a durable fact to `<app-data>/memories.json` for the current
/// workspace root — the CLI's `remember` tool, mirroring the GUI's
/// `tool_remember` (see `tools.rs`). Permission-gated like the other
/// mutating tools; no `checkpoint_id` (a fact isn't a workspace file for a
/// checkpoint to snapshot or revert) and no `memory_lock`-equivalent (the
/// CLI is single-process, so there's no concurrent split-pane writer to
/// serialize against).
pub async fn remember(
    state: &AppState,
    perms: &mut TerminalPermissions,
    text: &str,
) -> Result<memory::Fact, String> {
    perms.request("remember", text).await?;
    let root = workspace::primary_root_canon(state)?;
    let path = memories_file_path()
        .ok_or_else(|| "Could not resolve the app data directory".to_string())?;
    memory::add_fact_impl(&path, &root.to_string_lossy(), text, "agent", None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permission::PermissionMode;
    use little_monkey_lib::workspace::WorkspaceRoot;

    struct TestWorkspace {
        root: std::path::PathBuf,
        state: AppState,
    }

    impl TestWorkspace {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "little-monkey-cli-glob-{}",
                uuid::Uuid::new_v4().simple()
            ));
            std::fs::create_dir_all(root.join("src/nested")).unwrap();
            std::fs::create_dir_all(root.join("target/debug")).unwrap();
            std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
            std::fs::write(root.join("src/nested/lib.rs"), "pub fn value() {}\n").unwrap();
            std::fs::write(root.join("target/debug/generated.rs"), "ignored\n").unwrap();
            std::fs::write(root.join("src/readme.md"), "not rust\n").unwrap();
            let state = AppState::default();
            *state.workspace_roots.lock().unwrap() = vec![WorkspaceRoot {
                id: "primary".to_string(),
                path: root.clone(),
                label: "workspace".to_string(),
            }];
            Self { root, state }
        }
    }

    impl Drop for TestWorkspace {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn read_file_numbers_lines_and_honours_a_range() {
        let workspace = TestWorkspace::new();
        std::fs::write(
            workspace.root.join("src/main.rs"),
            "one\ntwo\nthree\nfour\n",
        )
        .unwrap();
        let read = |args: serde_json::Value| read_file(&workspace.state, &args);

        let whole = read(serde_json::json!({ "path": "src/main.rs" })).unwrap();
        assert_eq!(whole, "1\tone\n2\ttwo\n3\tthree\n4\tfour\n");
        let part =
            read(serde_json::json!({ "path": "src/main.rs", "start_line": 2, "end_line": 3 }))
                .unwrap();
        assert!(part.starts_with("2\ttwo\n3\tthree\n"), "{part}");
        assert!(part.contains("[Showing lines 2-3 of 4.]"), "{part}");

        let error =
            read(serde_json::json!({ "path": "src/main.rs", "start_line": "2" })).unwrap_err();
        assert_eq!(error, "start_line must be a whole number");
    }

    #[tokio::test]
    async fn edit_file_applies_every_replacement_or_none() {
        let workspace = TestWorkspace::new();
        let file = workspace.root.join("src/main.rs");
        std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
        let mut perms = TerminalPermissions::new(PermissionMode::Bypass);

        let failing = serde_json::json!({
            "path": "src/main.rs", "old_string": "one", "new_string": "1",
            "additional_edits": [{ "old_string": "missing", "new_string": "x" }]
        });
        let error = edit_file(&workspace.state, &mut perms, &failing, None)
            .await
            .unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\ntwo\nthree\n");

        let working = serde_json::json!({
            "path": "src/main.rs", "old_string": "one", "new_string": "1",
            "additional_edits": [{ "old_string": "three", "new_string": "3" }]
        });
        let message = edit_file(&workspace.state, &mut perms, &working, None)
            .await
            .unwrap();
        assert!(message.starts_with("Edited src/main.rs"), "{message}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1\ntwo\n3\n");

        let malformed = serde_json::json!({
            "path": "src/main.rs", "old_string": "1", "new_string": "one", "additional_edits": "two"
        });
        let error = edit_file(&workspace.state, &mut perms, &malformed, None)
            .await
            .unwrap_err();
        assert!(error.starts_with("Invalid additional_edits"), "{error}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1\ntwo\n3\n");
    }

    #[test]
    fn grep_structural_hints_share_desktop_semantics_and_respect_scope() {
        let workspace = TestWorkspace::new();
        std::fs::write(workspace.root.join("src/main.rs"),
            "pub fn handler() {\n    let important = 1;\n    println!(\"important={important}\");\n}\n").unwrap();
        let plain = grep(&workspace.state, "important", Some("src"), false).unwrap();
        assert_eq!(plain.len(), 2);
        assert!(plain[0].get("structure").is_none());
        let structured = grep(&workspace.state, "important", Some("src"), true).unwrap();
        assert_eq!(structured.len(), 2);
        for item in &structured {
            assert_eq!(item["structure"]["name"], "handler");
            assert_eq!(item["structure"]["declaration_line"], 1);
            assert_eq!(item["structure"]["confidence"], "ast_containment");
            assert_eq!(item["structure"]["region"]["method"], "syn_ast");
        }
        assert!(grep(&workspace.state, "important", Some("../"), true).is_err());
        assert!(grep(&workspace.state, "[", Some("src"), true).is_err());
    }

    #[test]
    fn glob_matches_desktop_contract_and_stays_in_workspace() {
        let workspace = TestWorkspace::new();
        let matches = glob(&workspace.state, "**/*.rs", None).unwrap();
        assert_eq!(matches.len(), 2);
        assert!(matches.contains(&"src/main.rs".to_string()));
        assert!(matches.contains(&"src/nested/lib.rs".to_string()));
        assert!(!matches.iter().any(|path| path.starts_with("target/")));

        let scoped = glob(&workspace.state, "**/*.rs", Some("src")).unwrap();
        assert_eq!(scoped.len(), 2);
        assert!(glob(&workspace.state, "[", None)
            .unwrap_err()
            .contains("Invalid glob pattern"));
        assert!(glob(&workspace.state, "**/*", Some("../"))
            .unwrap_err()
            .contains("escapes the workspace root"));
    }
}
