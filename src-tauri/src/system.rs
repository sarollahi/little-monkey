//! OS-level actions surfaced from the folder/branch badges in the git status
//! bar: revealing the workspace folder in the file manager, opening a
//! terminal at it. Like git.rs, these are direct human-initiated UI actions,
//! not agent tools, so they bypass the permission system in `permissions.rs`.

use std::path::Path;
use std::process::Command;

use tauri::{
    AppHandle, DragDropEvent, Manager, Runtime, Webview, WebviewEvent, WebviewUrl,
    WebviewWindowBuilder,
};
use tauri_plugin_fs::FsExt;

#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMemoryInfo {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// Physical memory the OS can hand out to a new process without swapping.
///
/// Deliberately not `system_memory::available()` on macOS. That crate sums
/// `active + free`, which counts pages a process is *using right now* as
/// available and leaves out the inactive pages that are the largest
/// reclaimable pool on a Mac. The two errors do not cancel: the figure tracks
/// whatever the busiest app happens to be holding, so an admission decision
/// made from it flips for reasons that have nothing to do with how much memory
/// is free. A daemon job reserving more than the understated figure is held
/// forever, on a machine with the memory to run it.
///
/// `free_count` already includes `speculative_count`, so adding speculative
/// separately would double-count it. Purgeable pages are counted because the
/// kernel drops them on demand rather than swapping.
#[cfg(target_os = "macos")]
pub(crate) fn available_memory_bytes() -> u64 {
    let mut stats = std::mem::MaybeUninit::<libc::vm_statistics64_data_t>::uninit();
    let mut count = libc::HOST_VM_INFO64_COUNT;
    // SAFETY: the kernel writes `count` u32-sized fields into a buffer sized
    // from the same struct definition `count` is derived from, and the value is
    // read only after a success status.
    let status = unsafe {
        libc::host_statistics64(
            mach2::mach_init::mach_host_self(),
            libc::HOST_VM_INFO64,
            stats.as_mut_ptr().cast(),
            &mut count,
        )
    };
    // SAFETY: `_SC_PAGESIZE` takes no pointer and cannot fail for a valid name.
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if status != libc::KERN_SUCCESS || page_size <= 0 {
        // A probe the kernel refused is not a reason to report zero free bytes,
        // which would hold every queued job. Fall back to the crate's figure.
        return system_memory::available();
    }
    // SAFETY: `host_statistics64` returned success, so the struct is initialized.
    let stats = unsafe { stats.assume_init() };
    let pages = u64::from(stats.free_count)
        + u64::from(stats.inactive_count)
        + u64::from(stats.purgeable_count);
    pages.saturating_mul(page_size as u64)
}

/// Physical memory the OS can hand out to a new process without swapping.
///
/// Deliberately not `system_memory::available()` on Linux either. That crate
/// returns `sysinfo.freeram`, which is only the pages holding nothing at all.
/// Linux keeps that figure near zero on purpose by filling idle memory with page
/// cache it drops on demand, so a machine with gigabytes to give reports almost
/// none. Admission then subtracts its reserve from that, lands on a budget of
/// zero, and holds every local model however small. `MemAvailable` is the
/// kernel's own estimate of what a new process can have.
#[cfg(target_os = "linux")]
pub(crate) fn available_memory_bytes() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|meminfo| parse_mem_available(&meminfo))
        // Kernels before 3.14 have no `MemAvailable`, and a sandbox can hide
        // `/proc`. Fall back to the crate's figure, which understates but is
        // measured, rather than reporting zero or reconstructing an estimate.
        .unwrap_or_else(system_memory::available)
}

/// `MemAvailable` from the text of `/proc/meminfo`, in bytes. The kernel prints
/// the unit as `kB` but means KiB.
#[cfg(target_os = "linux")]
fn parse_mem_available(meminfo: &str) -> Option<u64> {
    let value = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let kib: u64 = value.trim().strip_suffix("kB")?.trim_end().parse().ok()?;
    kib.checked_mul(1024)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn available_memory_bytes() -> u64 {
    system_memory::available()
}

pub(crate) fn total_memory_bytes() -> u64 {
    system_memory::total()
}

/// Returns a point-in-time physical-memory snapshot for comparison launch
/// planning. The third-party syscall wrapper documents that a platform call
/// may panic; convert that into an ordinary IPC error so model selection can
/// conservatively queue local branches instead of crashing the app.
#[tauri::command]
pub fn system_memory_info() -> Result<SystemMemoryInfo, String> {
    std::panic::catch_unwind(|| SystemMemoryInfo {
        total_bytes: system_memory::total(),
        available_bytes: available_memory_bytes(),
    })
    .map_err(|_| "Failed to read system memory information".to_string())
}

/// Reveal `path` in the OS file manager (Finder on macOS, Explorer on
/// Windows, the default file manager elsewhere on Unix).
#[tauri::command]
pub fn reveal_in_finder(path: String) -> Result<(), String> {
    reveal_in_finder_impl(Path::new(&path))
}

#[cfg(target_os = "macos")]
fn reveal_in_finder_impl(path: &Path) -> Result<(), String> {
    Command::new("open")
        .arg("-R")
        .arg(path)
        .status()
        .map_err(|e| format!("Failed to open Finder: {}", e))?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn reveal_in_finder_impl(path: &Path) -> Result<(), String> {
    Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .status()
        .map_err(|e| format!("Failed to open Explorer: {}", e))?;
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn reveal_in_finder_impl(path: &Path) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(path)
        .status()
        .map_err(|e| format!("Failed to open file manager: {}", e))?;
    Ok(())
}

/// Open a new terminal window at `path`.
#[tauri::command]
pub fn open_in_terminal(path: String) -> Result<(), String> {
    open_in_terminal_impl(Path::new(&path))
}

#[cfg(target_os = "macos")]
fn open_in_terminal_impl(path: &Path) -> Result<(), String> {
    Command::new("open")
        .arg("-a")
        .arg("Terminal")
        .arg(path)
        .status()
        .map_err(|e| format!("Failed to open Terminal: {}", e))?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_in_terminal_impl(path: &Path) -> Result<(), String> {
    Command::new("cmd")
        .args(["/C", "start", "cmd", "/K", "cd", "/d"])
        .arg(path)
        .status()
        .map_err(|e| format!("Failed to open terminal: {}", e))?;
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn open_in_terminal_impl(path: &Path) -> Result<(), String> {
    Command::new("x-terminal-emulator")
        .current_dir(path)
        .spawn()
        .map_err(|e| format!("Failed to open terminal: {}", e))?;
    Ok(())
}

/// Open `path` in an external code editor, for the session menu's "Open in"
/// submenu. `editor` is `"cursor"` or `"vscode"` (anything else falls back
/// to VS Code).
#[tauri::command]
pub fn open_in_editor(path: String, editor: String) -> Result<(), String> {
    open_in_editor_impl(Path::new(&path), &editor)
}

#[cfg(target_os = "macos")]
fn open_in_editor_impl(path: &Path, editor: &str) -> Result<(), String> {
    let app_name = if editor == "cursor" {
        "Cursor"
    } else {
        "Visual Studio Code"
    };
    Command::new("open")
        .arg("-a")
        .arg(app_name)
        .arg(path)
        .status()
        .map_err(|e| format!("Failed to open {}: {}", app_name, e))?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_in_editor_impl(path: &Path, editor: &str) -> Result<(), String> {
    let bin = if editor == "cursor" { "cursor" } else { "code" };
    Command::new("cmd")
        .args(["/C", bin])
        .arg(path)
        .status()
        .map_err(|e| format!("Failed to open {}: {}", bin, e))?;
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn open_in_editor_impl(path: &Path, editor: &str) -> Result<(), String> {
    let bin = if editor == "cursor" { "cursor" } else { "code" };
    Command::new(bin)
        .arg(path)
        .spawn()
        .map_err(|e| format!("Failed to open {}: {}", bin, e))?;
    Ok(())
}

/// Whether `label` is one of the app's own windows, as opposed to a page in the
/// browser pane. The same two patterns as `capabilities/default.json`.
fn is_app_window(label: &str) -> bool {
    label == "main" || label.starts_with("session-")
}

/// Lets the app read what the user drops on it, as the file picker does for
/// what they pick there. The fs plugin does this itself only for windows with a
/// single webview, and the browser pane needs the multi-webview kind.
pub fn allow_reading_dropped_files<R: Runtime>(webview: &Webview<R>, event: &WebviewEvent) {
    let WebviewEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event else {
        return;
    };
    if !is_app_window(webview.label()) {
        return;
    }
    let scope = webview.fs_scope();
    for path in paths {
        let allowed = if path.is_dir() {
            scope.allow_directory(path, false)
        } else {
            scope.allow_file(path)
        };
        if let Err(error) = allowed {
            eprintln!("Cannot read a dropped file: {error}");
        }
    }
}

/// The label and address of a session's window, or of one of its panels'.
fn session_window(session_id: &str, panel: Option<&str>) -> Result<(String, String), String> {
    let Some(panel) = panel else {
        return Ok((
            format!("session-{session_id}"),
            format!("index.html?session={session_id}"),
        ));
    };
    if panel.is_empty() || !panel.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(format!("\"{panel}\" is not a panel."));
    }
    Ok((
        format!("session-{session_id}-{panel}"),
        format!("index.html?session={session_id}&panel={panel}"),
    ))
}

/// Open (or focus, if already open) a second app window pre-selecting
/// `session_id` (read via `?session=` in `src/main.tsx` on boot — see
/// `useSessionStore.switchSession`). Backs the session menu's "Open in >
/// New window" action ("Split view" is an in-window pane now — see
/// `openSplit` in src/store/sessionStore.ts and App.tsx).
///
/// With `panel`, the window starts with that panel of the right sidebar
/// filling it (read via `?panel=` in App.tsx), and is a window of its own next
/// to the session's.
#[tauri::command]
pub fn open_session_window(
    app: AppHandle,
    session_id: String,
    panel: Option<String>,
) -> Result<(), String> {
    let (label, url) = session_window(&session_id, panel.as_deref())?;

    if let Some(existing) = app.get_webview_window(&label) {
        return existing.set_focus().map_err(|e| e.to_string());
    }

    let builder = WebviewWindowBuilder::new(&app, label, WebviewUrl::App(url.into()))
        .title("Little Monkey")
        .inner_size(1280.0, 800.0);

    // Same chrome as the main window (tauri.conf.json): traffic lights
    // overlay the webview so the sidebar/workspace panels reach the top
    // instead of sitting under a native title bar.
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);

    let window = builder.build().map_err(|e| e.to_string())?;
    crate::linux_microphone::allow(window.as_ref());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_gets_a_window_of_its_own_next_to_its_sessions() {
        assert_eq!(
            session_window("1f0c", None).unwrap(),
            ("session-1f0c".into(), "index.html?session=1f0c".into())
        );
        let (label, url) = session_window("1f0c", Some("backgroundTasks")).unwrap();
        assert_eq!(url, "index.html?session=1f0c&panel=backgroundTasks");
        assert!(is_app_window(&label));
        assert_ne!(label, "session-1f0c");
        assert!(session_window("1f0c", Some("x&session=2")).is_err());
        assert!(session_window("1f0c", Some("")).is_err());
    }

    #[test]
    fn only_the_apps_own_windows_count_as_such() {
        assert!(is_app_window("main"));
        assert!(is_app_window("session-1f0c"));
        assert!(!is_app_window("browser-pane-1"));
        assert!(!is_app_window("companion-overlay"));
    }

    #[test]
    fn memory_info_reports_sane_byte_counts_on_supported_desktop_targets() {
        let info = system_memory_info().expect("system memory query");
        assert!(info.total_bytes > 0);
        assert!(info.available_bytes <= info.total_bytes);
    }

    /// The bug this guards: a figure built from `active + free` reports pages
    /// in use as available and omits the inactive pool, so it can land *below*
    /// what the machine can really hand out. Any machine with idle inactive
    /// pages fails this if the summation goes back to counting `active`.
    #[test]
    fn available_memory_is_never_more_than_the_machine_has() {
        let available = available_memory_bytes();
        assert!(available > 0, "a running machine has some memory to hand out");
        assert!(available <= system_memory::total());
    }

    /// Figures from a 16 GB machine whose daemon held a 0.5B model for want of
    /// "1.0 GiB more system memory" with over 6 GiB available: `MemFree` was the
    /// number being read.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_available_memory_counts_reclaimable_cache() {
        let meminfo = "MemTotal:       16273280 kB\n\
                       MemFree:          803552 kB\n\
                       MemAvailable:    6577232 kB\n\
                       Buffers:         1034592 kB\n\
                       Cached:          6569256 kB\n";
        assert_eq!(parse_mem_available(meminfo), Some(6_577_232 * 1024));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_meminfo_without_a_usable_mem_available_is_not_guessed() {
        for meminfo in [
            "",
            "MemTotal:       16273280 kB\nMemFree:          803552 kB\n",
            "MemAvailable:\n",
            "MemAvailable:    lots kB\n",
            "MemAvailable:    6577232\n",
            "MemAvailable:    18446744073709551615 kB\n",
        ] {
            assert_eq!(parse_mem_available(meminfo), None, "{meminfo:?}");
        }
    }
}
