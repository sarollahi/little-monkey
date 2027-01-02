//! A file from a web page that goes into the project: what it is called, where it
//! goes, and what about it the user has to hear of. The page chose the name and
//! the content, so nothing of either is taken as it is.

use std::io::Write;
use std::path::{Path, PathBuf};

use little_monkey_lib::{checkpoints, permissions, workspace, AppState};

/// Where a file goes when nobody said so.
pub const FOLDER: &str = "downloads";
const MOST_NAME_CHARS: usize = 120;
const MOST_COPIES: usize = 1000;

/// Endings that a double click starts.
const PROGRAMS: &[&str] = &[
    "app", "appimage", "apk", "bat", "bin", "cmd", "com", "command", "cpl", "deb", "desktop",
    "dll", "dmg", "exe", "gadget", "hta", "jar", "js", "jse", "lnk", "msi", "msix", "pif", "pkg",
    "ps1", "py", "reg", "rpm", "run", "scr", "sh", "url", "vb", "vbe", "vbs", "workflow", "wsf",
];

/// The ending that goes with a kind of file, for a name that has none.
const ENDINGS: &[(&str, &str)] = &[
    ("application/json", "json"),
    ("application/pdf", "pdf"),
    ("application/zip", "zip"),
    ("image/gif", "gif"),
    ("image/jpeg", "jpg"),
    ("image/png", "png"),
    ("image/svg+xml", "svg"),
    ("image/webp", "webp"),
    ("text/csv", "csv"),
    ("text/html", "html"),
    ("text/plain", "txt"),
];

fn ending(name: &str) -> String {
    Path::new(name)
        .extension()
        .map(|ending| ending.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Signs that change the reading direction. With one, `gpj.exe` looks like the
/// end of a picture's name.
fn turns_text(letter: char) -> bool {
    matches!(letter, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// `name` as one part of a path that every system takes.
pub fn plain_name(name: &str, kind: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let plain: String = last
        .chars()
        .map(|letter| match letter {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            letter => letter,
        })
        .filter(|letter| !letter.is_control() && !turns_text(*letter))
        .collect();
    let mut plain = plain.trim_matches(['.', ' ']).to_string();
    if plain.is_empty() {
        plain = "download".to_string();
    }
    if ending(&plain).is_empty() {
        if let Some((_, ending)) = ENDINGS.iter().find(|(known, _)| *known == kind) {
            plain = format!("{plain}.{ending}");
        }
    }
    let stem = plain.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let numbered = |start: &str| {
        stem.strip_prefix(start)
            .is_some_and(|rest| rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit())
    };
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
        plain = format!("_{plain}");
    }
    let count = plain.chars().count();
    if count > MOST_NAME_CHARS {
        let tail = format!(".{}", ending(&plain));
        let keep = MOST_NAME_CHARS.saturating_sub(tail.chars().count());
        let start: String = plain.chars().take(keep).collect();
        plain = format!("{start}{tail}");
    }
    plain
}

/// Whether it can run as a program, by its name or by how it begins.
pub fn is_program(name: &str, content: &[u8]) -> bool {
    const BEGINNINGS: &[&[u8]] = &[
        b"MZ",
        b"\x7fELF",
        b"#!",
        b"\xcf\xfa\xed\xfe",
        b"\xce\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
    ];
    PROGRAMS.contains(&ending(name).as_str())
        || BEGINNINGS.iter().any(|start| content.starts_with(start))
}

/// A sign-in page in place of the file is a page, whatever the link was called.
pub fn is_page_instead(name: &str, kind: &str) -> bool {
    let wants_page = ["", "htm", "html", "xhtml", "php", "asp", "aspx"];
    kind == "text/html" && !wants_page.contains(&ending(name).as_str())
}

/// Where a file with this name goes. `wanted` is what the agent asked for: a
/// folder, or a whole path. Nothing that is there already is replaced.
pub fn place(
    state: &AppState,
    wanted: Option<&str>,
    name: &str,
) -> Result<(PathBuf, PathBuf), String> {
    let wanted = wanted.map(str::trim).filter(|path| !path.is_empty());
    let path = match wanted {
        None => format!("{FOLDER}/{name}"),
        Some(path) if path.ends_with(['/', '\\']) => format!("{path}{name}"),
        Some(path) => {
            let is_folder = workspace::resolve_path_and_root(state, path)
                .is_ok_and(|(resolved, _)| resolved.is_dir());
            // Without an ending it can only be a folder that is not there yet.
            if is_folder || ending(path).is_empty() {
                format!("{path}/{name}")
            } else {
                path.to_string()
            }
        }
    };
    let (resolved, root) = workspace::resolve_path_and_root(state, &path)?;
    Ok((free(&resolved)?, root))
}

fn free(path: &Path) -> Result<PathBuf, String> {
    if !path.exists() {
        return Ok(path.to_path_buf());
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ending = path
        .extension()
        .map(|ending| format!(".{}", ending.to_string_lossy()))
        .unwrap_or_default();
    (2..MOST_COPIES)
        .map(|number| path.with_file_name(format!("{stem} ({number}){ending}")))
        .find(|path| !path.exists())
        .ok_or_else(|| "There are too many files with this name".to_string())
}

/// Why the user is asked in every mode, if they have to be.
pub fn reason_to_ask(path: &Path, root: &Path, content: &[u8]) -> Option<String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if is_program(&name, content) {
        return Some("it can run as a program".to_string());
    }
    permissions::path_risk_floor(path, root).map(str::to_string)
}

/// Writes it, so that going back to before this answer takes it away again.
pub fn write(
    state: &AppState,
    checkpoint: Option<&str>,
    path: &Path,
    content: &[u8],
) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("The file could not be saved: {error}");
    checkpoints::record_original(state, checkpoint, path)?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(failed)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(failed)?;
    file.write_all(content).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_a_page_stays_a_name() {
        let name = |name: &str| plain_name(name, "text/csv");
        assert_eq!(name("Report 2026.csv"), "Report 2026.csv");
        assert_eq!(name("../../.ssh/authorized_keys"), "authorized_keys.csv");
        assert_eq!(name(r"C:\Windows\a.csv"), "a.csv");
        assert_eq!(name("..."), "download.csv");
        assert_eq!(name(""), "download.csv");
        assert_eq!(name(".bashrc"), "bashrc.csv");
        assert_eq!(name("a\u{0}b\n?.csv"), "ab_.csv");
        assert_eq!(name("con.csv"), "_con.csv");
        assert_eq!(name("com1.csv"), "_com1.csv");
        assert_eq!(name("company’s – plan….csv"), "company’s – plan….csv");
        assert_eq!(name("photo\u{202e}gpj.exe"), "photogpj.exe");
        assert_eq!(plain_name("get", "application/unknown"), "get");
        let long = name(&format!("{}.csv", "é".repeat(400)));
        assert!(long.ends_with(".csv") && long.chars().count() == MOST_NAME_CHARS);
    }

    #[test]
    fn a_program_is_known_by_its_name_or_its_content() {
        assert!(is_program("Setup.EXE", b""));
        assert!(is_program("report.pdf", b"MZ\x90"));
        assert!(is_program("notes.txt", b"#!/bin/sh"));
        assert!(!is_program("report.pdf", b"%PDF-1.7"));
        assert!(is_page_instead("report.pdf", "text/html"));
        assert!(!is_page_instead("index.html", "text/html"));
        assert!(!is_page_instead("report.pdf", "application/pdf"));
    }

    #[test]
    fn nothing_is_replaced_or_written_outside_the_project() {
        let root = std::env::temp_dir().join(format!("lm-saved-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("docs")).unwrap();
        let state = AppState::default();
        *state.workspace_roots.lock().unwrap() = vec![workspace::WorkspaceRoot {
            id: "root".to_string(),
            path: root.clone(),
            label: "root".to_string(),
        }];
        let at = |wanted: Option<&str>| {
            let (path, root) = place(&state, wanted, "a.csv").unwrap();
            workspace::display_relative_path(path.strip_prefix(root).unwrap())
        };
        assert_eq!(at(None), "downloads/a.csv");
        assert_eq!(at(Some("docs")), "docs/a.csv");
        assert_eq!(at(Some("new/folder")), "new/folder/a.csv");
        assert_eq!(at(Some("docs/b.csv")), "docs/b.csv");
        assert!(place(&state, Some("../out"), "a.csv").is_err());

        let (path, base) = place(&state, None, "a.csv").unwrap();
        write(&state, None, &path, b"1").unwrap();
        assert!(write(&state, None, &path, b"2").is_err());
        assert_eq!(at(None), "downloads/a (2).csv");
        assert_eq!(std::fs::read(&path).unwrap(), b"1");

        assert_eq!(reason_to_ask(&path, &base, b"1"), None);
        assert!(reason_to_ask(&base.join("a.sh"), &base, b"").is_some());
        assert!(reason_to_ask(&base.join(".git/hooks/x"), &base, b"").is_some());
        std::fs::remove_dir_all(root).unwrap();
    }
}
