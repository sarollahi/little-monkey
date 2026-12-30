//! One daemon per profile. Keep the kernel lock on a stable file: the PID
//! marker must remain readable (also on Windows) and disappears on clean exit.
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(super) struct DaemonLock {
    marker: PathBuf,
    // Keep both handles until after the marker is removed. Older daemons
    // created daemon.lock exclusively and kept it open for their lifetime.
    _pid_file: File,
    guard: File,
}

impl DaemonLock {
    pub(super) fn acquire(path: &Path) -> Result<Self, String> {
        let mut options = OpenOptions::new();
        options.write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let guard = options
            .create(true)
            .truncate(false)
            .open(path.with_extension("guard"))
            .map_err(|e| format!("Failed to open daemon guard: {e}"))?;
        // A concurrent fork can inherit even a short-lived probe until exec.
        // Allow a brief handoff, but never wait indefinitely for a live daemon.
        for attempt in 0..=5 {
            match guard.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if attempt < 5 => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err("Daemon is already running for this profile".to_string());
                }
                Err(TryLockError::Error(e)) => {
                    return Err(format!("Failed to lock daemon guard: {e}"))
                }
            }
        }

        // Only the guard owner may recover a marker. A PID may have been
        // assigned to another program or even a thread since the last boot.
        let mut create = || options.create_new(true).open(path);
        let mut file = match create() {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if legacy_owner(path).map_err(|e| format!("Failed to inspect daemon lock: {e}"))? {
                    return Err("Daemon is already running for this profile".to_string());
                }
                match fs::remove_file(path) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => {
                        return Err(format!("Failed to clear stale daemon lock: {e}"))
                    }
                    _ => {}
                }
                create().map_err(|e| format!("Failed to replace daemon lock: {e}"))?
            }
            Err(e) => return Err(format!("Failed to create daemon lock: {e}")),
        };
        writeln!(file, "{}", std::process::id())
            .and_then(|_| file.sync_all())
            .map_err(|e| format!("Failed to publish daemon PID: {e}"))?;
        Ok(Self {
            marker: path.to_owned(),
            _pid_file: file,
            guard,
        })
    }
}

impl Drop for DaemonLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.marker);
        // Never unlink the guard. Another opener could lock a different inode.
        // A child between fork and exec can briefly inherit the descriptor.
        let _ = self.guard.unlock();
    }
}

#[cfg(unix)]
fn legacy_owner(path: &Path) -> io::Result<bool> {
    // A previous version wrote only decimal digits and a newline. Don't
    // follow a link, block on a FIFO or read arbitrary data as a PID.
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::other("Expected a regular daemon PID file"));
    }
    if metadata.len() > 32 {
        return Ok(false);
    }
    let bytes = fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let Ok(pid) = text.trim().parse::<i32>() else {
        return Ok(false);
    };
    if pid <= 0 {
        return Ok(false);
    }
    legacy_has_file(pid, path)
}

#[cfg(target_os = "linux")]
fn legacy_has_file(pid: i32, path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let marker = fs::metadata(path)?;
    let entries = match fs::read_dir(format!("/proc/{pid}/fd")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            // A PID reused by another user cannot own our private marker.
            return Ok(fs::metadata(format!("/proc/{pid}"))?.uid() == marker.uid());
        }
        Err(e) => return Err(e),
    };
    for entry in entries {
        match fs::metadata(entry?.path()) {
            Ok(fd) if fd.dev() == marker.dev() && fd.ino() == marker.ino() => return Ok(true),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(false)
}

#[cfg(target_os = "macos")]
fn legacy_has_file(pid: i32, path: &Path) -> io::Result<bool> {
    // Limit the system tool to the old PID AND this exact file.
    let output = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-t", "-a", "-p", &pid.to_string(), "--"])
        .arg(path)
        .output()?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) if output.stderr.is_empty() => Ok(false),
        _ => Err(io::Error::other(
            "Could not check the old daemon's open files",
        )),
    }
}

#[cfg(windows)]
fn legacy_owner(path: &Path) -> io::Result<bool> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
    // Refuse to share with a writer. Every old daemon holds a writable handle.
    match OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)
    {
        Ok(_) => Ok(false),
        Err(e) if e.raw_os_error() == Some(32) => Ok(true),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    struct Profile(PathBuf);

    impl Profile {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("lm-lock-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            Self(root.join("daemon.lock"))
        }
    }

    impl Drop for Profile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    #[test]
    fn a_reused_live_pid_and_an_incomplete_marker_are_recoverable() {
        let path = Profile::new();
        for stale in [
            std::process::id().to_string(),
            String::new(),
            "broken".into(),
        ] {
            fs::write(&path.0, stale).unwrap();
            let owner = DaemonLock::acquire(&path.0).unwrap();
            assert_eq!(
                fs::read_to_string(&path.0).unwrap().trim(),
                std::process::id().to_string()
            );
            drop(owner);
            assert!(!path.0.exists());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_reused_thread_id_does_not_prevent_startup() {
        let path = Profile::new();
        // Linux also accepts a thread ID in kill(pid, 0).
        let tid = fs::read_link("/proc/thread-self").unwrap();
        fs::write(&path.0, tid.file_name().unwrap().as_encoded_bytes()).unwrap();
        DaemonLock::acquire(&path.0).unwrap();
    }

    #[test]
    fn an_upgrade_respects_a_live_legacy_writer() {
        let path = Profile::new();
        let mut old = File::create_new(&path.0).unwrap();
        writeln!(old, "{}", std::process::id()).unwrap();
        assert!(matches!(DaemonLock::acquire(&path.0), Err(e) if e.contains("already running")));
        drop(old);
        DaemonLock::acquire(&path.0).unwrap();
    }

    #[test]
    fn only_one_owner_per_profile_even_if_the_pid_file_is_lost() {
        let path = Profile::new();
        let other = Profile::new();
        let first = DaemonLock::acquire(&path.0).unwrap();
        let _independent = DaemonLock::acquire(&other.0).unwrap();
        fs::remove_file(&path.0).unwrap();
        assert!(matches!(DaemonLock::acquire(&path.0), Err(e) if e.contains("already running")));
        drop(first);
        DaemonLock::acquire(&path.0).unwrap();
    }

    #[test]
    fn process_exit_releases_the_guard_without_running_drop() {
        const CHILD: &str = "LITTLE_MONKEY_LOCK_TEST_CHILD";
        if let Some(path) = std::env::var_os(CHILD) {
            let _owner = DaemonLock::acquire(Path::new(&path)).unwrap();
            std::process::exit(42);
        }
        let path = Profile::new();
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!(
                    "{}::process_exit_releases_the_guard_without_running_drop",
                    module_path!().split_once("::").unwrap().1
                ),
            ])
            .env(CHILD, &path.0)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(42));
        assert!(path.0.exists());
        DaemonLock::acquire(&path.0).unwrap();
    }
}
