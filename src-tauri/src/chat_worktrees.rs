//! A Git worktree for a chat: its own folder and branch, so that what the
//! agent does there stays out of the user's checkout until it is merged.
//!
//! Unlike the worktrees of [`crate::agent_worktrees`], which one subagent uses
//! and the app cleans up, these belong to the user. One is only made and only
//! removed when the user asks for it, and its branch is never deleted.
//!
//! They live in `<profile data dir>/chat-worktrees/`. Nothing else is put
//! there, so being directly inside that folder is what makes a worktree ours
//! to remove.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;

use crate::{workspace, AppState};

const DIR_NAME: &str = "chat-worktrees";
const MAX_NAME_CHARS: usize = 40;

/// Picking a free name and taking it are two steps.
static CREATING: Mutex<()> = Mutex::new(());

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct ChatWorktree {
    /// What to open: the same folder of the repository that was open.
    pub path: String,
    pub branch: String,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct ChatWorktreeInfo {
    /// The checkout it was made from, or that repository's main one.
    pub repository: String,
    /// Files that exist nowhere else: changed or new, and not committed.
    pub uncommitted: usize,
}

fn git(root: &Path, args: &[&str]) -> Result<Output, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(root).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // no console window
    }
    command
        .output()
        .map_err(|error| format!("Failed to run git: {error}"))
}

fn git_ok(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = git(root, args)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// Git does not take Windows' `\\?\` paths, and `canonicalize` returns them.
fn canonical(path: &Path) -> Result<PathBuf, String> {
    let path = path
        .canonicalize()
        .map_err(|error| format!("{} is not accessible: {error}", path.display()))?;
    let text = path.to_string_lossy();
    Ok(match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => path,
    })
}

/// A chat's first words as a name for a folder and a branch.
fn slug(text: &str) -> String {
    let mut slug = String::new();
    for character in text.chars() {
        if slug.len() >= MAX_NAME_CHARS {
            break;
        }
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() { "chat" } else { slug }.to_string()
}

fn create(data_root: &Path, folder: &Path, name: &str) -> Result<ChatWorktree, String> {
    let folder = canonical(folder)?;
    let checkout = canonical(Path::new(&git_ok(
        &folder,
        &["rev-parse", "--show-toplevel"],
    )?))?;
    let inside = folder
        .strip_prefix(&checkout)
        .map_err(|_| "The open folder is not inside its own repository".to_string())?;
    let base = data_root.join(DIR_NAME);
    std::fs::create_dir_all(&base)
        .map_err(|error| format!("Failed to create {}: {error}", base.display()))?;
    let base = canonical(&base)?;

    let repository = slug(
        &repository_of(&checkout)?
            .file_name()
            .unwrap_or_default()
            .to_string_lossy(),
    );
    let name = slug(name);
    let _creating = CREATING.lock().unwrap_or_else(|error| error.into_inner());
    for attempt in 1..100 {
        let name = if attempt == 1 {
            name.clone()
        } else {
            format!("{name}-{attempt}")
        };
        let branch = format!("chat/{name}");
        let target = base.join(format!("{repository}-{name}"));
        let reference = format!("refs/heads/{branch}");
        if target.exists()
            || git(&checkout, &["rev-parse", "--verify", "--quiet", &reference])?
                .status
                .success()
        {
            continue;
        }
        git_ok(
            &checkout,
            &[
                "worktree",
                "add",
                "-b",
                &branch,
                &target.to_string_lossy(),
                "HEAD",
            ],
        )?;
        // A folder that was never committed is not in the worktree.
        let opened = Some(target.join(inside))
            .filter(|path| path.is_dir())
            .unwrap_or(target);
        return Ok(ChatWorktree {
            path: canonical(&opened)?.to_string_lossy().to_string(),
            branch,
        });
    }
    Err(format!("There are too many worktrees named {name}"))
}

/// The main checkout of the repository `checkout` belongs to.
fn repository_of(checkout: &Path) -> Result<PathBuf, String> {
    let list = git_ok(checkout, &["worktree", "list", "--porcelain"])?;
    list.lines()
        .find_map(|line| line.strip_prefix("worktree "))
        .map(PathBuf::from)
        .ok_or_else(|| "Git did not name the repository".to_string())
}

/// The worktree `folder` is in, if it is one of ours.
fn own_worktree(data_root: &Path, folder: &Path) -> Option<PathBuf> {
    let base = canonical(&data_root.join(DIR_NAME)).ok()?;
    let folder = canonical(folder).ok()?;
    let name = folder.strip_prefix(&base).ok()?.components().next()?;
    let worktree = base.join(name);
    let top = git_ok(&worktree, &["rev-parse", "--show-toplevel"]).ok()?;
    (canonical(Path::new(&top)).ok()? == worktree).then_some(worktree)
}

fn info(data_root: &Path, folder: &Path) -> Result<Option<ChatWorktreeInfo>, String> {
    let Some(worktree) = own_worktree(data_root, folder) else {
        return Ok(None);
    };
    let changes = git_ok(
        &worktree,
        &["status", "--porcelain", "--untracked-files=all"],
    )?;
    Ok(Some(ChatWorktreeInfo {
        repository: repository_of(&worktree)?.to_string_lossy().to_string(),
        uncommitted: changes.lines().count(),
    }))
}

/// Removes the folder and keeps the branch. Refuses while there is anything
/// that is not committed. Returns the folder that is gone.
fn remove(data_root: &Path, folder: &Path) -> Result<PathBuf, String> {
    let worktree = own_worktree(data_root, folder)
        .ok_or("This is not a worktree Little Monkey made for a chat")?;
    let repository = repository_of(&worktree)?;
    // Without `--force`, Git itself refuses to lose changed or new files.
    git_ok(
        &repository,
        &["worktree", "remove", &worktree.to_string_lossy()],
    )?;
    Ok(worktree)
}

fn data_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    use crate::profiles::ProfileScopedPaths;
    app.profile_data_dir()
        .map_err(|error| format!("Failed to resolve app data dir: {error}"))
}

/// Makes a worktree of the open repository at its last commit.
#[tauri::command(async)]
pub fn chat_worktree_create(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    name: String,
) -> Result<ChatWorktree, String> {
    let folder = workspace::primary_root_canon(state.inner())?;
    create(&data_root(&app)?, &folder, &name)
}

/// About the open folder, or `None` if it is not in a worktree made for a chat.
#[tauri::command(async)]
pub fn chat_worktree_info(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<ChatWorktreeInfo>, String> {
    let folder = workspace::primary_root_canon(state.inner())?;
    info(&data_root(&app)?, &folder)
}

#[tauri::command(async)]
pub fn chat_worktree_remove(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    path: String,
) -> Result<(), String> {
    let data_root = data_root(&app)?;
    let open = workspace::primary_root_canon(state.inner())?;
    if own_worktree(&data_root, &open)
        .is_some_and(|worktree| own_worktree(&data_root, Path::new(&path)) == Some(worktree))
    {
        return Err("Open another folder first".to_string());
    }
    let removed = remove(&data_root, Path::new(&path))?;
    workspace::forget_recent(&app, &removed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("chat-worktrees-{}", uuid::Uuid::new_v4()));
            let fixture = Self(root);
            let repository = fixture.repository();
            std::fs::create_dir_all(repository.join("app")).unwrap();
            std::fs::write(repository.join("app/a.txt"), "one\n").unwrap();
            for args in [
                &["init", "-q", "-b", "main"][..],
                &["config", "user.email", "test@example.com"],
                &["config", "user.name", "Test"],
                // Git for Windows checks text files out with CRLF by default.
                &["config", "core.autocrlf", "false"],
                &["add", "-A"],
                &["commit", "-qm", "first"],
            ] {
                git_ok(&repository, args).unwrap();
            }
            fixture
        }

        fn repository(&self) -> PathBuf {
            self.0.join("My Shop")
        }

        fn data(&self) -> PathBuf {
            self.0.join("data")
        }

        fn create(&self, name: &str) -> ChatWorktree {
            create(&self.data(), &self.repository(), name).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn names_are_short_and_plain() {
        assert_eq!(slug("Fix the login test!"), "fix-the-login-test");
        assert_eq!(slug("../../etc; rm -rf ~"), "etc-rm-rf");
        assert_eq!(slug("修复登录"), "chat");
        assert!(slug(&"long words ".repeat(20)).len() <= MAX_NAME_CHARS);
    }

    #[test]
    fn has_its_own_folder_and_branch_at_the_last_commit() {
        let fixture = Fixture::new();
        std::fs::write(fixture.repository().join("app/a.txt"), "not committed\n").unwrap();
        let first = fixture.create("Fix the login");
        assert_eq!(first.branch, "chat/fix-the-login");
        assert!(first.path.ends_with("my-shop-fix-the-login"));
        assert_eq!(
            std::fs::read_to_string(Path::new(&first.path).join("app/a.txt")).unwrap(),
            "one\n"
        );
        assert_eq!(
            fixture.create("Fix the login").branch,
            "chat/fix-the-login-2"
        );
    }

    #[test]
    fn opens_the_same_folder_inside_the_worktree() {
        let fixture = Fixture::new();
        let app = fixture.repository().join("app");
        let inside = create(&fixture.data(), &app, "x").unwrap();
        assert!(Path::new(&inside.path).ends_with("my-shop-x/app"));
        let found = info(&fixture.data(), Path::new(&inside.path))
            .unwrap()
            .unwrap();
        assert_eq!(
            canonical(Path::new(&found.repository)).unwrap(),
            canonical(&fixture.repository()).unwrap()
        );
    }

    #[test]
    fn is_removed_only_when_everything_is_committed_and_leaves_its_branch() {
        let fixture = Fixture::new();
        let made = fixture.create("x");
        let path = Path::new(&made.path);
        std::fs::write(path.join("new.txt"), "work\n").unwrap();
        assert_eq!(info(&fixture.data(), path).unwrap().unwrap().uncommitted, 1);
        assert!(remove(&fixture.data(), path).is_err());
        assert!(path.join("new.txt").exists());

        git_ok(path, &["add", "-A"]).unwrap();
        git_ok(path, &["commit", "-qm", "work"]).unwrap();
        remove(&fixture.data(), path).unwrap();
        assert!(!path.exists());
        let kept = git_ok(&fixture.repository(), &["show", "chat/x:new.txt"]).unwrap();
        assert_eq!(kept, "work");
    }

    #[test]
    fn nothing_else_can_be_removed() {
        let fixture = Fixture::new();
        fixture.create("x");
        let elsewhere = fixture.0.join("elsewhere");
        git_ok(
            &fixture.repository(),
            &["worktree", "add", "-q", &elsewhere.to_string_lossy()],
        )
        .unwrap();
        let plain = fixture.data().join(DIR_NAME).join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        for path in [
            elsewhere,
            fixture.repository(),
            plain,
            fixture.data().join(DIR_NAME),
        ] {
            assert_eq!(info(&fixture.data(), &path).unwrap(), None);
            assert!(remove(&fixture.data(), &path).is_err());
            assert!(path.exists());
        }
    }
}
