//! Saves a text file that the user edited in the Files tab.
//!
//! This is the user's own edit, so it asks for no permission. It is not a tool
//! of the agent: `tool_write_file` and `tool_edit_file` are, and they ask.

use std::path::Path;

/// Writes `content` to a text file of the workspace, unless the file no longer
/// holds `opened`, the text the user started from. Returns whether it was
/// written, so that the page can ask what to do about the other change.
#[tauri::command(rename_all = "snake_case")]
pub async fn file_save(
    state: tauri::State<'_, crate::AppState>,
    path: String,
    opened: String,
    content: String,
) -> Result<bool, String> {
    let (resolved, _) = crate::workspace::resolve_path_and_root(state.inner(), &path)?;
    // The agent's tools hold the same lock, so none of them can write between
    // the comparison and the write.
    let _guard = state
        .file_write_lock
        .lock()
        .map_err(|_| "File-write lock poisoned".to_string())?;
    save(&resolved, &opened, &content).map_err(|error| format!("Failed to save '{path}': {error}"))
}

/// A deleted file is an error, not a reason to make it again.
fn save(file: &Path, opened: &str, content: &str) -> std::io::Result<bool> {
    if std::fs::read(file)? != opened.as_bytes() {
        return Ok(false);
    }
    std::fs::write(file, content)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::save;
    use std::path::PathBuf;

    /// An empty folder that is deleted again, also when a test fails.
    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("lm-file-save-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&path).unwrap();
            Folder(path)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn writes_only_over_the_text_that_was_opened() {
        let folder = Folder::new();
        let file = folder.0.join("notes.txt");
        std::fs::write(&file, "one\r\n").unwrap();

        assert!(save(&file, "one\r\n", "two\r\n").unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two\r\n");

        // Changed by someone else since it was opened.
        assert!(!save(&file, "one\r\n", "three").unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two\r\n");
    }

    #[test]
    fn does_not_bring_back_a_deleted_file() {
        let folder = Folder::new();
        let file = folder.0.join("gone.txt");
        assert!(save(&file, "", "text").is_err());
        assert!(!file.exists());
    }
}
