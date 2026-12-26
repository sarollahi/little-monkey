//! Writes real Word, Excel, PowerPoint and PDF files.
//!
//! `write_file` hands over the text the model wrote when the path ends in
//! `.docx`, `.xlsx`, `.pptx` or `.pdf`. The text is Markdown (or CSV for a
//! workbook), which models write reliably, and what comes out is a document
//! with real headings, lists, tables, cells and slides. Without this the text
//! itself would land in the file, which no Office program can open.
//!
//! Nothing here starts a program or reaches the network. Pictures come from the
//! workspace, through a reader the caller supplies.

mod docx;
mod font;
mod formula;
mod markdown;
mod package;
mod pdf;
mod picture;
mod pptx;
mod widths;
mod xlsx;

use std::path::{Path, PathBuf};

use markdown::{plain, Inline};
use picture::Pictures;

const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;
const MAX_PICTURE_BYTES: u64 = 30 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    Excel,
    PowerPoint,
    Pdf,
}

impl Kind {
    fn of(path: &Path) -> Option<Self> {
        Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "docx" => Self::Word,
            "xlsx" => Self::Excel,
            "pptx" => Self::PowerPoint,
            "pdf" => Self::Pdf,
            _ => return None,
        })
    }

    /// With its article, for a sentence.
    fn a_name(self) -> String {
        format!("{} {}", if self == Self::Excel { "an" } else { "a" }, self.name())
    }

    fn name(self) -> &'static str {
        match self {
            Self::Word => "Word document",
            Self::Excel => "Excel workbook",
            Self::PowerPoint => "PowerPoint presentation",
            Self::Pdf => "PDF document",
        }
    }
}

/// Something in the document is not quite what was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Note {
    FormulaAsText { formula: String, reason: &'static str },
    SignsLeftOut(String),
}

impl std::fmt::Display for Note {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FormulaAsText { formula, reason } => write!(f, "'{formula}' was written as text, because {reason}."),
            Self::SignsLeftOut(signs) => write!(f, "No font on this computer can draw these signs, so they were left out: {signs}"),
        }
    }
}

/// A finished document that has not been written to disk yet.
pub struct Document {
    pub bytes: Vec<u8>,
    kind: Kind,
    /// "3 slides", "2 sheets", "4 pages".
    size: Option<String>,
    notes: Vec<Note>,
}

impl Document {
    /// What the permission prompt says.
    pub fn describe_for_permission(&self, path: &str, replaces: bool) -> String {
        let mut out = format!("Create {path}, {}", self.describe());
        if replaces {
            out.push_str(". This replaces the file that is there now, with all of its layout.");
        }
        out
    }

    /// What the model reads afterwards. It starts like every other successful
    /// `write_file`, because callers recognize one by that.
    pub fn describe_result(&self, path: &str) -> String {
        let mut out = format!("Wrote {} bytes to {path}, {}.", self.bytes.len(), self.describe());
        const SHOWN: usize = 10;
        for note in self.notes.iter().take(SHOWN) {
            out.push_str(&format!("\nNote: {note}"));
        }
        if self.notes.len() > SHOWN {
            out.push_str(&format!("\nNote: {} more like this.", self.notes.len() - SHOWN));
        }
        out
    }

    fn describe(&self) -> String {
        match &self.size {
            Some(size) => format!("{} ({size})", self.kind.a_name()),
            None => self.kind.a_name(),
        }
    }
}

/// The bytes of a document made from a text in a chat, for the window to save
/// where the person chose. `format` is the extension.
#[tauri::command(async)]
pub fn document_from_text(
    state: tauri::State<'_, crate::AppState>,
    format: String,
    text: String,
) -> Result<tauri::ipc::Response, String> {
    let name = PathBuf::from(format!("document.{format}"));
    let document = prepare(&name, &text, &|picture| {
        crate::agent_worktrees::resolve_with_override(state.inner(), picture, None)
            .map(|(resolved, _)| resolved)
    })?;
    document
        .map(|document| tauri::ipc::Response::new(document.bytes))
        .ok_or_else(|| format!("'{format}' is not a document format"))
}

/// Makes the document `path` names, or gives `None` when `path` is an ordinary
/// text file. `resolve` turns a path the text mentions into one inside the
/// workspace and refuses anything else.
pub fn prepare(
    path: &Path,
    content: &str,
    resolve: &dyn Fn(&str) -> Result<PathBuf, String>,
) -> Result<Option<Document>, String> {
    let Some(kind) = Kind::of(path) else {
        return Ok(None);
    };
    if content.trim().is_empty() {
        return Err(format!("There is no content for the {}", kind.name()));
    }
    if content.len() > MAX_TEXT_BYTES {
        return Err("The text of a document may be up to 8 MB".into());
    }
    // A model that writes the file format itself means what it says. Only PDF
    // can be written as text.
    if kind == Kind::Pdf && content.starts_with("%PDF-") {
        return Ok(None);
    }
    let load = |source: &str| {
        let source = percent_decoded(source.strip_prefix("./").unwrap_or(source));
        // As in other Markdown files, a picture is looked for beside the
        // document first.
        let beside = path.parent().map(|folder| folder.join(&source));
        let file = match beside.as_deref().and_then(Path::to_str).map(resolve) {
            Some(Ok(file)) if file.is_file() => file,
            _ => resolve(&source)?,
        };
        let size = std::fs::metadata(&file).map_err(|e| e.to_string())?.len();
        if size > MAX_PICTURE_BYTES {
            return Err("it is larger than 30 MB".into());
        }
        std::fs::read(&file).map_err(|e| e.to_string())
    };
    let fallback_title = || path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let counted = |count: usize, one: &str| Some(format!("{count} {one}{}", if count == 1 { "" } else { "s" }));
    let (bytes, size, notes) = match kind {
        Kind::Excel => {
            let workbook = xlsx::Workbook::read(content)?;
            (workbook.write(&fallback_title())?, counted(workbook.sheet_count(), "sheet"), workbook.notes)
        }
        Kind::PowerPoint => {
            let slides = pptx::read(content)?;
            let pictures = Pictures::load(&slides.blocks(), &load)?;
            let title = slides.title().unwrap_or_else(fallback_title);
            let (bytes, count) = pptx::write(&slides, &title, &pictures)?;
            (bytes, counted(count, "slide"), Vec::new())
        }
        Kind::Word | Kind::Pdf => {
            let blocks = markdown::parse(content);
            if blocks.is_empty() {
                return Err(format!("There is no content for the {}", kind.name()));
            }
            let pictures = Pictures::load(&blocks, &load)?;
            let title = markdown::title(&blocks).unwrap_or_else(fallback_title);
            if kind == Kind::Word {
                (docx::write(&blocks, &title, &pictures)?, None, Vec::new())
            } else {
                let (bytes, pages, left_out) = pdf::write(&blocks, &title, &pictures)?;
                let notes = if left_out.is_empty() { Vec::new() } else { vec![Note::SignsLeftOut(left_out)] };
                (bytes, counted(pages, "page"), notes)
            }
        }
    };
    Ok(Some(Document {
        bytes,
        kind,
        size,
        notes,
    }))
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// Whether the first letter that has a direction is Hebrew, Arabic or related.
fn reads_right_to_left(text: &str) -> bool {
    text.chars().find(|c| c.is_alphabetic()).is_some_and(is_right_to_left)
}

fn is_right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}' | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
}

/// How much of the width each column of a table gets: by its longest cell, but
/// neither next to nothing nor nearly everything.
fn column_shares(header: &[Vec<Inline>], rows: &[Vec<Vec<Inline>>]) -> Vec<f64> {
    let weights: Vec<f64> = (0..header.len())
        .map(|column| {
            let cells = std::iter::once(header).chain(rows.iter().map(Vec::as_slice));
            let mut longest = 0;
            let mut longest_word = 0;
            for cell in cells.filter_map(|row| row.get(column)) {
                let text = plain(cell);
                longest = longest.max(text.chars().count());
                longest_word = longest_word.max(text.split_whitespace().map(|word| word.chars().count()).max().unwrap_or(0));
            }
            (longest.min(45).max(longest_word.min(30)) as f64).max(5.0) + 2.0
        })
        .collect();
    let total: f64 = weights.iter().sum();
    weights.iter().map(|weight| weight / total).collect()
}

#[cfg(test)]
mod tests;
