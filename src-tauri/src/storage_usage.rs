//! What this app keeps on disk, and how to get some of it back.
//!
//! Sizes are measured when the page asks and never remembered, so they cannot
//! go stale. Only two things are deleted from here, because nothing else does
//! it: the undo history, and agent worktrees that were left behind. Models,
//! knowledge and the rest are managed on their own pages, which know what is in
//! use.

use std::collections::BTreeMap;
#[cfg(unix)]
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::Manager;

use crate::process_table::{ProcessFilter, ProcessKind, ProcessTable, ProcessTableError};
use crate::profiles::ProfileScopedPaths;
use crate::studio_tools::is_tool_folder;
use crate::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StorageKind {
    Models,
    Engines,
    Chats,
    UndoHistory,
    Worktrees,
    Studio,
    Knowledge,
    Extensions,
    Updates,
    Backups,
    BackgroundService,
    Webview,
    OtherProfiles,
    Other,
}

/// Which kind of data a file or folder directly inside the data directory is.
/// A name this list does not know counts as [`StorageKind::Other`], so that the
/// kinds always add up to the whole.
fn kind_of(name: &str) -> StorageKind {
    use StorageKind::*;
    match name {
        "models" | "m3" | "m3-quantization" | "local-whisper-v1" => Models,
        crate::lora_training::FOLDER => Models,
        "runtimes" | "mlx" | "m3-components" | "studio-tools" => Engines,
        crate::lora_training::TRAINER_FOLDER => Engines,
        "content-v1" | "browser-v1" | "m7-companion-v1" => Chats,
        "checkpoints" | crate::remote_checkpoints::FOLDER => UndoHistory,
        "agent-worktrees"
        | "chat-worktrees"
        | "workspace-snapshots"
        | "m5-delivery-v1"
        | "sandbox-runs"
        | "execution-runner"
        | "execution-results" => Worktrees,
        "studio-v1" => Studio,
        "knowledge-v2" | "stacks" | "indexes" | "connector-cache" => Knowledge,
        "extensions-v1"
        | "m4"
        | "native-skills-v1"
        | "bundled-mcp-servers"
        | "skill-learning-v1"
        | "local_apps" => Extensions,
        "updates" => Updates,
        "backups" => Backups,
        "daemon" => BackgroundService,
        "WebKitCache" | "CacheStorage" | "localstorage" | "storage" | "mediakeys" | "EBWebView"
        | "browser-panel-data" => {
            Webview
        }
        crate::profiles::PROFILES_DIR => OtherProfiles,
        _ if name.starts_with("chat_sessions") => Chats,
        _ if name.starts_with("extension-marketplace-") => Extensions,
        _ => Other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageEntry {
    pub kind: StorageKind,
    pub bytes: u64,
    /// The largest file or folder of this kind, to open in the file manager.
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageReport {
    pub root: PathBuf,
    pub total_bytes: u64,
    /// Largest first.
    pub entries: Vec<StorageEntry>,
    /// Free space on the disk that holds `root`, or `None` when the system
    /// does not say.
    pub free_bytes: Option<u64>,
    /// Files that could not be measured, so that a partial sum is not mistaken
    /// for a complete one.
    pub unreadable: u64,
}

#[derive(Default)]
struct Meter {
    /// Files with more than one name take their space only once.
    #[cfg(unix)]
    linked: HashSet<(u64, u64)>,
    unreadable: u64,
}

impl Meter {
    /// What `path` takes on disk. Links are counted, not followed: what they
    /// point to may lie anywhere. What a running tool has unpacked directly in
    /// `path` is left out.
    fn measure(&mut self, path: &Path) -> u64 {
        let mut bytes = 0;
        for entry in walkdir::WalkDir::new(path)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| entry.depth() != 1 || !is_tool_folder(entry.file_name()))
        {
            match entry.and_then(|entry| entry.metadata()) {
                Ok(metadata) => bytes += self.size_of(&metadata),
                // Files come and go while the app works.
                Err(error)
                    if error.io_error().map(std::io::Error::kind)
                        == Some(std::io::ErrorKind::NotFound) => {}
                Err(_) => self.unreadable += 1,
            }
        }
        bytes
    }

    /// The space really taken, which is less than the length for the sparse
    /// files that downloads leave.
    #[cfg(unix)]
    fn size_of(&mut self, metadata: &std::fs::Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        if metadata.is_file()
            && metadata.nlink() > 1
            && !self.linked.insert((metadata.dev(), metadata.ino()))
        {
            return 0;
        }
        metadata.blocks() * 512
    }

    #[cfg(not(unix))]
    fn size_of(&mut self, metadata: &std::fs::Metadata) -> u64 {
        if metadata.is_file() {
            metadata.len()
        } else {
            0
        }
    }
}

#[cfg(unix)]
pub(crate) fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is a C string, and `stats` is only read after the call
    // reports that it has filled it in.
    let stats = unsafe {
        if libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) != 0 {
            return None;
        }
        stats.assume_init()
    };
    #[allow(clippy::unnecessary_cast)] // The field widths differ per system.
    (stats.f_bavail as u64).checked_mul(stats.f_frsize as u64)
}

#[cfg(windows)]
pub(crate) fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut available = 0_u64;
    // SAFETY: `path` ends with a zero, and the two pointers that are null are
    // documented as optional.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

/// `webview` holds the folders outside `root` where the system keeps the
/// window's cache. A folder that lies inside `root` is already counted there.
fn report(root: &Path, webview: &[PathBuf]) -> StorageReport {
    struct Sum {
        bytes: u64,
        largest: u64,
        path: PathBuf,
    }
    let mut meter = Meter::default();
    let mut sums: BTreeMap<StorageKind, Sum> = BTreeMap::new();
    let mut add = |kind: StorageKind, path: PathBuf| {
        let bytes = meter.measure(&path);
        let sum = sums.entry(kind).or_insert_with(|| Sum {
            bytes: 0,
            largest: 0,
            path: path.clone(),
        });
        sum.bytes += bytes;
        if bytes > sum.largest {
            sum.largest = bytes;
            sum.path = path;
        }
    };

    let mut unlisted = 0;
    match std::fs::read_dir(root) {
        Ok(children) => {
            for child in children.flatten() {
                add(kind_of(&child.file_name().to_string_lossy()), child.path());
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => unlisted = 1,
    }
    for folder in webview {
        if folder.is_dir() && !folder.starts_with(root) && !root.starts_with(folder) {
            add(StorageKind::Webview, folder.clone());
            // On Linux, running tools are unpacked beside it.
            let children = std::fs::read_dir(folder).into_iter().flatten().flatten();
            for tool in children.filter(|child| is_tool_folder(&child.file_name())) {
                add(StorageKind::Engines, tool.path());
            }
        }
    }

    let mut entries: Vec<StorageEntry> = sums
        .into_iter()
        .filter(|(_, sum)| sum.bytes > 0)
        .map(|(kind, sum)| StorageEntry {
            kind,
            bytes: sum.bytes,
            path: sum.path,
        })
        .collect();
    entries.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.kind.cmp(&b.kind)));
    StorageReport {
        root: root.to_path_buf(),
        total_bytes: entries.iter().map(|entry| entry.bytes).sum(),
        entries,
        free_bytes: free_bytes(root),
        unreadable: meter.unreadable + unlisted,
    }
}

fn data_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.profile_data_dir()
        .map_err(|error| format!("Failed to resolve app data dir: {error}"))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn storage_report(app: tauri::AppHandle) -> Result<StorageReport, String> {
    let root = data_dir(&app)?;
    let mut webview = Vec::new();
    for folder in [app.path().app_cache_dir(), app.path().app_local_data_dir()]
        .into_iter()
        .flatten()
    {
        if !webview.contains(&folder) {
            webview.push(folder);
        }
    }
    blocking(move || Ok(report(&root, &webview))).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StorageCleanup {
    pub removed: usize,
    /// Left alone because something in them would be lost, or may be in use.
    pub kept: usize,
}

/// Deletes the file versions kept for undoing finished turns.
#[tauri::command]
pub async fn storage_clear_undo_history(app: tauri::AppHandle) -> Result<StorageCleanup, String> {
    let folder = crate::checkpoints::checkpoints_base_dir(&app)?;
    blocking(move || {
        let state = app.state::<AppState>();
        // Held until the end, so that no undo can start in the middle.
        let locks = state
            .checkpoint_locks
            .lock()
            .map_err(|_| "Checkpoint lock poisoned".to_string())?;
        if !locks.is_empty() {
            return Err("An undo is running. Try again when it is done.".to_string());
        }
        let (mut removed, mut kept) = crate::checkpoints::clear_finished(&folder);
        // Those of chats on other computers that work here.
        let remote = folder.with_file_name(crate::remote_checkpoints::FOLDER);
        let (removed_remote, kept_remote) = crate::checkpoints::clear_finished(&remote);
        removed += removed_remote;
        kept += kept_remote;
        Ok(StorageCleanup { removed, kept })
    })
    .await
}

/// Whether something is under way that may be using a worktree.
fn agents_are_running(table: &ProcessTable<'_>) -> Result<bool, ProcessTableError> {
    let live = table.list(&ProcessFilter {
        kinds: vec![
            ProcessKind::Subagent,
            ProcessKind::CrewMember,
            ProcessKind::DaemonJob,
            ProcessKind::WorkflowRun,
        ],
        live_only: true,
        ..ProcessFilter::default()
    })?;
    Ok(!live.is_empty())
}

/// Deletes agent worktrees that nobody needs any more.
#[tauri::command]
pub async fn storage_clear_worktrees(app: tauri::AppHandle) -> Result<StorageCleanup, String> {
    let root = data_dir(&app)?;
    blocking(move || {
        let busy = crate::process_commands::with_process_table(
            &app,
            app.state::<AppState>().inner(),
            agents_are_running,
        )?;
        if busy {
            return Err("An agent is working. Try again when it is done.".to_string());
        }
        let (removed, kept) = crate::agent_worktrees::remove_abandoned(&root)?;
        Ok(StorageCleanup { removed, kept })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir()
                .join(format!("little-monkey-storage-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).expect("create");
            Folder(path)
        }

        fn write(&self, name: &str, kib: usize) {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("create");
            // Not zeros, which some file systems store as nothing.
            std::fs::write(path, vec![7_u8; kib * 1024]).expect("write");
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn bytes(report: &StorageReport, kind: StorageKind) -> u64 {
        report
            .entries
            .iter()
            .find(|entry| entry.kind == kind)
            .map_or(0, |entry| entry.bytes)
    }

    #[test]
    fn everything_is_counted_once_and_adds_up() {
        let data = Folder::new();
        data.write("models/a/model.gguf", 900);
        data.write("chat_sessions.json", 40);
        data.write("content-v1/blobs/x", 60);
        data.write("something-new/file", 20);
        let cache = Folder::new();
        cache.write("Cache/entry", 200);

        let report = report(&data.0, &[cache.0.clone(), data.0.join("models")]);

        assert!(bytes(&report, StorageKind::Models) >= 900 * 1024);
        assert!(bytes(&report, StorageKind::Models) < 1000 * 1024);
        assert!(bytes(&report, StorageKind::Chats) >= 100 * 1024);
        assert!(bytes(&report, StorageKind::Other) >= 20 * 1024);
        assert!(bytes(&report, StorageKind::Webview) >= 200 * 1024);
        assert_eq!(report.entries[0].kind, StorageKind::Models);
        assert_eq!(report.entries[0].path, data.0.join("models"));
        assert_eq!(
            report.total_bytes,
            report.entries.iter().map(|entry| entry.bytes).sum::<u64>()
        );
        assert_eq!(report.unreadable, 0);
        assert!(report.free_bytes.is_some_and(|free| free > 0));
    }

    /// They lie in the cache folder on Linux, and are no cache of the window.
    #[test]
    fn what_a_running_tool_has_unpacked_counts_as_an_engine() {
        let data = Folder::new();
        let cache = Folder::new();
        cache.write("Cache/entry", 100);
        cache.write("lm-tool-0123456789ab/_MEI1/library", 800);

        let report = report(&data.0, &[cache.0.clone()]);

        assert!(bytes(&report, StorageKind::Engines) >= 800 * 1024);
        let webview = bytes(&report, StorageKind::Webview);
        assert!((100 * 1024..200 * 1024).contains(&webview), "{webview}");
    }

    #[test]
    fn a_missing_data_folder_is_empty() {
        let data = Folder::new();
        let report = report(&data.0.join("missing"), &[]);
        assert!(report.entries.is_empty());
        assert_eq!((report.total_bytes, report.unreadable), (0, 0));
    }

    #[cfg(unix)]
    #[test]
    fn links_do_not_count_what_they_point_to() {
        let data = Folder::new();
        let outside = Folder::new();
        outside.write("big", 800);
        data.write("models/a", 400);
        std::fs::hard_link(data.0.join("models/a"), data.0.join("models/b")).expect("hard link");
        std::os::unix::fs::symlink(&outside.0, data.0.join("models/outside")).expect("symlink");

        let models = bytes(&report(&data.0, &[]), StorageKind::Models);
        assert!((400 * 1024..500 * 1024).contains(&models), "{models}");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_read_is_reported() {
        use std::os::unix::fs::PermissionsExt;
        let data = Folder::new();
        data.write("models/private/file", 10);
        let private = data.0.join("models/private");
        let set = |mode| {
            std::fs::set_permissions(&private, std::fs::Permissions::from_mode(mode))
                .expect("permissions")
        };
        set(0o000);
        // Root reads everything, and some build machines run as root.
        let readable = std::fs::read_dir(&private).is_ok();
        let report = report(&data.0, &[]);
        set(0o700);
        assert!(readable || report.unreadable == 1);
    }
}
