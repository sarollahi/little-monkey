//! Shows Word, Excel and PowerPoint files, PDFs and pictures from the workspace.
//!
//! PDFs and pictures go to the web view as they are, which draws them itself.
//! Office files are read here into text, tables and slides. Nothing in them is
//! run and nothing they link to is loaded: macros, formulas and external
//! references are ignored, and a formula shows the value saved with it.
//!
//! The agent's `read_file` gets the same content as Markdown, see [`as_text`].

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use serde::Serialize;

use crate::safe_zip::{SafeZip, ZipLimits};

const MAX_OFFICE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_VIEW_BYTES: u64 = 128 * 1024 * 1024;
const ZIP_LIMITS: ZipLimits = ZipLimits {
    entries: 20_000,
    member_bytes: 128 * 1024 * 1024,
    total_bytes: 512 * 1024 * 1024,
    compression_ratio: 1_000,
};

// More than anyone reads in a side panel, and little enough to draw at once.
const MAX_BLOCKS: usize = 2_000;
const MAX_TABLE_ROWS: usize = 200;
const MAX_SHEETS: usize = 50;
const MAX_ROWS: usize = 500;
const MAX_COLUMNS: usize = 50;
const MAX_SLIDES: usize = 300;
const MAX_TEXT_CHARS: usize = 20_000;

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DocumentPreview {
    Text { blocks: Vec<Block>, truncated: bool },
    Sheets { sheets: Vec<Sheet>, truncated: bool },
    Slides { slides: Vec<Slide>, truncated: bool },
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Block {
    Heading { level: u8, text: String },
    Paragraph { text: String },
    ListItem { level: u8, text: String },
    Table { rows: Vec<Vec<String>> },
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Sheet {
    name: String,
    /// From row 1 and column A on, without the empty ends.
    rows: Vec<Vec<String>>,
    truncated: bool,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Slide {
    title: String,
    lines: Vec<String>,
    notes: Vec<String>,
}

/// Reads a `.docx`, `.xlsx` or `.pptx` file of the workspace.
#[tauri::command(rename_all = "snake_case")]
pub async fn document_preview(
    state: tauri::State<'_, crate::AppState>,
    path: String,
    workspace_root_override: Option<String>,
) -> Result<DocumentPreview, String> {
    let bytes = read_workspace_file(&state, &path, workspace_root_override, MAX_OFFICE_BYTES)?;
    tauri::async_runtime::spawn_blocking(move || preview(&extension(&path), &bytes))
        .await
        .map_err(|error| error.to_string())?
}

/// Returns a PDF or a picture of the workspace, for the web view to draw.
#[tauri::command(rename_all = "snake_case")]
pub async fn file_view_bytes(
    state: tauri::State<'_, crate::AppState>,
    path: String,
    workspace_root_override: Option<String>,
) -> Result<tauri::ipc::Response, String> {
    let bytes = read_workspace_file(&state, &path, workspace_root_override, MAX_VIEW_BYTES)?;
    if !is_what_it_says(&extension(&path), &bytes) {
        return Err(format!("'{path}' is not a valid file of its type"));
    }
    Ok(tauri::ipc::Response::new(bytes))
}

fn read_workspace_file(
    state: &crate::AppState,
    path: &str,
    workspace_root_override: Option<String>,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let (resolved, _) = crate::agent_worktrees::resolve_with_override(
        state,
        path,
        workspace_root_override.as_deref(),
    )?;
    let failed = |error: std::io::Error| format!("Failed to read '{path}': {error}");
    let metadata = std::fs::metadata(&resolved).map_err(failed)?;
    if !metadata.is_file() {
        return Err(format!("'{path}' is not a file"));
    }
    if metadata.len() > limit {
        return Err(format!(
            "'{path}' is too large to show here (over {} MB)",
            limit / 1024 / 1024
        ));
    }
    std::fs::read(&resolved).map_err(failed)
}

fn extension(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Whether the content is of the type that the name promises, so that nothing
/// else ever reaches the viewer of that type.
fn is_what_it_says(extension: &str, bytes: &[u8]) -> bool {
    let start = &bytes[..bytes.len().min(1024)];
    match extension {
        "pdf" => start.windows(5).any(|window| window == b"%PDF-"),
        "png" => start.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" | "jpeg" => start.starts_with(b"\xff\xd8\xff"),
        "gif" => start.starts_with(b"GIF87a") || start.starts_with(b"GIF89a"),
        "webp" => start.starts_with(b"RIFF") && start.get(8..12) == Some(b"WEBP"),
        "bmp" => start.starts_with(b"BM"),
        "ico" => start.starts_with(&[0, 0, 1, 0]),
        "avif" => start.get(4..8) == Some(b"ftyp"),
        _ => false,
    }
}

fn preview(extension: &str, bytes: &[u8]) -> Result<DocumentPreview, String> {
    // Office puts a file with a password into another container.
    if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        return Err("This file has a password or is in an old Office format".to_string());
    }
    let zip = SafeZip::open(bytes, &ZIP_LIMITS).map_err(|error| error.to_string())?;
    match extension {
        "docx" => read_document(&zip),
        "xlsx" | "xlsm" => read_workbook(&zip, Formulas::WithoutValue),
        "pptx" => read_presentation(&zip),
        _ => Err(format!("Files of the type '{extension}' cannot be shown")),
    }
}

/// Whether [`as_text`] reads this file.
pub(crate) fn is_office_file(path: &Path) -> bool {
    matches!(
        extension(&path.to_string_lossy()).as_str(),
        "docx" | "xlsx" | "xlsm" | "pptx"
    )
}

/// The content of an Office file for the agent, in the Markdown that
/// `write_file` takes for such a file. A formula stands next to its value.
pub(crate) fn as_text(resolved: &Path, path: &str) -> Result<String, String> {
    let failed = |error: std::io::Error| format!("Failed to read '{path}': {error}");
    if std::fs::metadata(resolved).map_err(failed)?.len() > MAX_OFFICE_BYTES {
        return Err(format!("'{path}' is too large to read (over 64 MB)"));
    }
    let bytes = std::fs::read(resolved).map_err(failed)?;
    bytes_as_text(&bytes, path)
}

/// [`as_text`] for a file that is already in memory. `path` says what it is.
pub(crate) fn bytes_as_text(bytes: &[u8], path: &str) -> Result<String, String> {
    let read = || match extension(path).as_str() {
        "xlsx" | "xlsm" if !bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) => {
            let zip = SafeZip::open(bytes, &ZIP_LIMITS).map_err(|error| error.to_string())?;
            read_workbook(&zip, Formulas::Always)
        }
        extension => preview(extension, bytes),
    };
    let document = read().map_err(|error| format!("Failed to read '{path}': {error}"))?;
    Ok(markdown(&document))
}

/// The text of a PDF, with an empty line between paragraphs. A scanned one has
/// none.
#[cfg(feature = "pdf-extraction")]
pub(crate) fn pdf_text(bytes: &[u8]) -> Result<String, String> {
    let text = pdf_extract::extract_text_from_mem(bytes)
        .map_err(|error| format!("The PDF could not be read: {error}"))?;
    let paragraphs: Vec<String> = text
        .replace('\u{000c}', "\n\n")
        .split("\n\n")
        .map(|paragraph| paragraph.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|paragraph| !paragraph.is_empty())
        .collect();
    if paragraphs.is_empty() {
        return Err("The PDF has no text; it may be a scan".to_string());
    }
    Ok(paragraphs.join("\n\n"))
}

#[cfg(not(feature = "pdf-extraction"))]
pub(crate) fn pdf_text(_bytes: &[u8]) -> Result<String, String> {
    Err("This build cannot read PDF files".to_string())
}

fn markdown(document: &DocumentPreview) -> String {
    let mut out = String::new();
    let table = |out: &mut String, rows: &[Vec<String>]| {
        for (index, row) in rows.iter().enumerate() {
            let cells: Vec<String> = row
                .iter()
                .map(|cell| cell.replace('|', "\\|").replace('\n', " "))
                .collect();
            out.push_str(&format!("| {} |\n", cells.join(" | ")));
            if index == 0 {
                out.push_str(&format!("|{}\n", " --- |".repeat(row.len())));
            }
        }
    };
    let truncated = match document {
        DocumentPreview::Text { blocks, truncated } => {
            for block in blocks {
                match block {
                    Block::Heading { level, text } => {
                        let marks = "#".repeat(usize::from(*level).clamp(1, 6));
                        out.push_str(&format!("\n{marks} {text}\n\n"));
                    }
                    Block::Paragraph { text } => out.push_str(&format!("{text}\n\n")),
                    Block::ListItem { level, text } => {
                        out.push_str(&format!("{}- {text}\n", "  ".repeat(usize::from(*level))));
                    }
                    Block::Table { rows } => {
                        out.push('\n');
                        table(&mut out, rows);
                        out.push('\n');
                    }
                }
            }
            *truncated
        }
        DocumentPreview::Sheets { sheets, truncated } => {
            for sheet in sheets {
                out.push_str(&format!("# {}\n\n", sheet.name));
                table(&mut out, &sheet.rows);
                out.push('\n');
            }
            *truncated || sheets.iter().any(|sheet| sheet.truncated)
        }
        DocumentPreview::Slides { slides, truncated } => {
            for (index, slide) in slides.iter().enumerate() {
                if index > 0 {
                    out.push_str("---\n\n");
                }
                if !slide.title.is_empty() {
                    out.push_str(&format!("# {}\n\n", slide.title));
                }
                for line in &slide.lines {
                    out.push_str(&format!("{line}\n"));
                }
                if !slide.notes.is_empty() {
                    out.push_str(&format!("\nNotes: {}\n", slide.notes.join("\n")));
                }
                out.push('\n');
            }
            *truncated
        }
    };
    if truncated {
        out.push_str("[The rest of this file is not shown: it is too long.]\n");
    }
    out.trim_start_matches('\n').to_string()
}

// XML

enum Node<'a> {
    Open(&'a [u8], &'a BytesStart<'a>),
    Close(&'a [u8]),
    Text(&'a str),
}

fn local(name: &[u8]) -> &[u8] {
    name.rsplit(|byte| *byte == b':').next().unwrap_or(name)
}

/// Walks through an XML file, with names without their prefix. An empty element
/// opens and closes, and text comes with its entities replaced.
/// `visit` returns `false` to stop early.
fn walk(xml: &[u8], mut visit: impl FnMut(Node<'_>) -> bool) -> Result<(), String> {
    let failed = |error: &dyn std::fmt::Display| format!("The file is damaged: {error}");
    let mut reader = Reader::from_reader(xml);
    loop {
        let more = match reader.read_event().map_err(|error| failed(&error))? {
            Event::Start(start) => visit(Node::Open(local(start.name().as_ref()), &start)),
            Event::Empty(start) => {
                let name = start.name();
                visit(Node::Open(local(name.as_ref()), &start))
                    && visit(Node::Close(local(name.as_ref())))
            }
            Event::End(end) => visit(Node::Close(local(end.name().as_ref()))),
            Event::Text(text) => visit(Node::Text(&text.decode().map_err(|error| failed(&error))?)),
            Event::CData(text) => {
                visit(Node::Text(&text.decode().map_err(|error| failed(&error))?))
            }
            Event::GeneralRef(reference) => {
                if let Some(character) = reference
                    .resolve_char_ref()
                    .map_err(|error| failed(&error))?
                {
                    visit(Node::Text(character.encode_utf8(&mut [0; 4])))
                } else {
                    let name = reference.decode().map_err(|error| failed(&error))?;
                    visit(Node::Text(
                        quick_xml::escape::resolve_predefined_entity(&name).unwrap_or_default(),
                    ))
                }
            }
            Event::Eof => return Ok(()),
            _ => true,
        };
        if !more {
            return Ok(());
        }
    }
}

fn attribute(element: &BytesStart<'_>, wanted: &str) -> Option<String> {
    element
        .attributes()
        .with_checks(false)
        .flatten()
        .find(|attribute| local(attribute.key.as_ref()) == wanted.as_bytes())
        .map(
            |attribute| match attribute.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                Ok(value) => value.into_owned(),
                Err(_) => String::from_utf8_lossy(&attribute.value).into_owned(),
            },
        )
}

/// `r:id`, which some elements have next to an `id` of their own.
fn relationship_id(element: &BytesStart<'_>) -> Option<String> {
    element
        .attributes()
        .with_checks(false)
        .flatten()
        .find(|attribute| attribute.key.as_ref().ends_with(b":id"))
        .map(|attribute| String::from_utf8_lossy(&attribute.value).into_owned())
}

/// What the parts that `part` refers to are called in the archive, by ID.
fn relationships(zip: &SafeZip<'_>, part: &str) -> Result<HashMap<String, String>, String> {
    let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
    let mut targets = HashMap::new();
    let Some(xml) = read(zip, &format!("{folder}/_rels/{file}.rels"))? else {
        return Ok(targets);
    };
    walk(&xml, |node| {
        if let Node::Open(b"Relationship", element) = node {
            let external = attribute(element, "TargetMode").as_deref() == Some("External");
            if let (Some(id), Some(target), false) = (
                attribute(element, "Id"),
                attribute(element, "Target"),
                external,
            ) {
                targets.insert(id, resolve(folder, &target));
            }
        }
        true
    })?;
    Ok(targets)
}

fn resolve(folder: &str, target: &str) -> String {
    let mut parts: Vec<&str> = match target.starts_with('/') {
        true => Vec::new(),
        false => folder.split('/').collect(),
    };
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

fn read(zip: &SafeZip<'_>, name: &str) -> Result<Option<Vec<u8>>, String> {
    zip.read(name).map_err(|error| error.to_string())
}

fn require(zip: &SafeZip<'_>, name: &str) -> Result<Vec<u8>, String> {
    read(zip, name)?.ok_or_else(|| format!("The file is damaged: it has no {name}"))
}

fn push_text(text: &mut String, more: &str) {
    if text.len() < MAX_TEXT_CHARS {
        text.push_str(more);
    }
}

// Word

/// What a paragraph is, from its style or from its own settings.
#[derive(Debug, Default, Clone, Copy)]
struct Role {
    heading: Option<u8>,
    list_level: Option<u8>,
}

#[derive(Default)]
struct Paragraph {
    text: String,
    role: Role,
}

/// The role of each paragraph style. The IDs are in the language of the program
/// that made the file; the names of the built-in styles are not.
fn paragraph_styles(zip: &SafeZip<'_>) -> Result<HashMap<String, Role>, String> {
    let mut styles = HashMap::<String, Role>::new();
    let Some(xml) = read(zip, "word/styles.xml")? else {
        return Ok(styles);
    };
    let mut id = String::new();
    walk(&xml, |node| {
        let Node::Open(name, element) = node else {
            return true;
        };
        if name == b"style" {
            id = attribute(element, "styleId").unwrap_or_default();
            return true;
        }
        let role = styles.entry(id.clone()).or_default();
        let value = || {
            attribute(element, "val")
                .unwrap_or_default()
                .to_ascii_lowercase()
        };
        match name {
            b"name" => {
                let name = value();
                role.heading = match name.strip_prefix("heading ") {
                    Some(level) => level.parse().ok(),
                    None => (name == "title").then_some(1),
                };
            }
            b"outlineLvl" => {
                let level = value().parse::<u8>().ok().filter(|level| *level < 9);
                role.heading = role.heading.or(level.map(|level| level + 1));
            }
            b"ilvl" | b"numId" => read_list_level(role, name, &value()),
            _ => {}
        }
        true
    })?;
    Ok(styles)
}

/// A paragraph with a numbering is in a list, also if it does not say how deep.
/// Number 0 takes it out of the list of its style.
fn read_list_level(role: &mut Role, name: &[u8], value: &str) {
    if name == b"ilvl" {
        role.list_level = value.parse().ok();
    } else if value == "0" {
        role.list_level = None;
    } else {
        role.list_level.get_or_insert(0);
    }
}

fn read_document(zip: &SafeZip<'_>) -> Result<DocumentPreview, String> {
    let styles = paragraph_styles(zip)?;
    let xml = require(zip, "word/document.xml")?;
    let mut blocks = Vec::new();
    let mut truncated = false;
    // More than one while in a text box, which is part of a paragraph.
    let mut paragraphs = Vec::<Paragraph>::new();
    // A table in a table becomes text of the cell it is in.
    let mut table_depth = 0_usize;
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut in_text = false;
    // Text that Word does not show, or has a second time for older programs.
    let mut hidden = 0_usize;

    walk(&xml, |node| {
        match node {
            Node::Open(b"Fallback" | b"moveFrom" | b"del", _) => hidden += 1,
            Node::Close(b"Fallback" | b"moveFrom" | b"del") => hidden = hidden.saturating_sub(1),
            _ if hidden > 0 => {}
            Node::Open(b"tbl", _) => {
                table_depth += 1;
                if table_depth == 1 {
                    rows.clear();
                }
            }
            Node::Close(b"tbl") => {
                table_depth = table_depth.saturating_sub(1);
                if table_depth == 0 {
                    truncated |= rows.len() > MAX_TABLE_ROWS;
                    rows.truncate(MAX_TABLE_ROWS);
                    if rows.iter().flatten().any(|cell| !cell.is_empty()) {
                        blocks.push(Block::Table {
                            rows: std::mem::take(&mut rows),
                        });
                    }
                }
            }
            Node::Open(b"tr", _) if table_depth == 1 && rows.len() <= MAX_TABLE_ROWS => {
                rows.push(Vec::new())
            }
            Node::Open(b"tc", _) if table_depth == 1 => {
                if let Some(row) = rows.last_mut() {
                    row.push(String::new());
                }
            }
            Node::Open(b"p", _) => paragraphs.push(Paragraph::default()),
            Node::Open(b"t", _) => in_text = true,
            Node::Close(b"t") => in_text = false,
            Node::Text(text) if in_text => {
                if let Some(paragraph) = paragraphs.last_mut() {
                    push_text(&mut paragraph.text, text);
                }
            }
            Node::Open(name, element) => {
                let Some(paragraph) = paragraphs.last_mut() else {
                    return true;
                };
                let value = || attribute(element, "val").unwrap_or_default();
                match name {
                    b"pStyle" => paragraph.role = styles.get(&value()).copied().unwrap_or_default(),
                    b"ilvl" | b"numId" => read_list_level(&mut paragraph.role, name, &value()),
                    b"tab" => push_text(&mut paragraph.text, "\t"),
                    b"br" | b"cr" => push_text(&mut paragraph.text, "\n"),
                    b"noBreakHyphen" => push_text(&mut paragraph.text, "-"),
                    _ => {}
                }
            }
            Node::Close(b"p") => {
                let Paragraph { text, role } = paragraphs.pop().unwrap_or_default();
                let text = text.trim().to_string();
                if text.is_empty() {
                } else if table_depth > 0 {
                    if let Some(cell) = rows.last_mut().and_then(|row| row.last_mut()) {
                        if !cell.is_empty() {
                            push_text(cell, "\n");
                        }
                        push_text(cell, &text);
                    }
                } else {
                    blocks.push(match (role.heading, role.list_level) {
                        (Some(level), _) => Block::Heading { level, text },
                        (_, Some(level)) => Block::ListItem { level, text },
                        _ => Block::Paragraph { text },
                    });
                }
            }
            _ => {}
        }
        truncated |= blocks.len() > MAX_BLOCKS;
        blocks.len() <= MAX_BLOCKS
    })?;
    blocks.truncate(MAX_BLOCKS);
    Ok(DocumentPreview::Text { blocks, truncated })
}

// Excel

#[derive(Debug, Clone, Copy, PartialEq)]
enum NumberFormat {
    Plain,
    Percent(usize),
    Date,
    Time,
    DateTime,
}

fn built_in_format(id: u32) -> NumberFormat {
    match id {
        9 => NumberFormat::Percent(0),
        10 => NumberFormat::Percent(2),
        14..=17 => NumberFormat::Date,
        18..=21 | 45..=47 => NumberFormat::Time,
        22 => NumberFormat::DateTime,
        _ => NumberFormat::Plain,
    }
}

fn number_format(code: &str) -> NumberFormat {
    // Only the part for positive numbers, without quoted text, [colours] and
    // characters that are escaped or only take up space.
    let mut plain = String::new();
    let mut characters = code.chars();
    while let Some(character) = characters.next() {
        match character {
            ';' => break,
            '"' => while characters.next().is_some_and(|character| character != '"') {},
            '[' => {
                let inside: String = characters
                    .by_ref()
                    .take_while(|character| *character != ']')
                    .collect();
                // [h] counts hours, also beyond a day.
                if matches!(
                    inside.to_ascii_lowercase().trim_matches(['h', 'm', 's']),
                    ""
                ) {
                    plain.push_str(&inside);
                }
            }
            '\\' | '_' | '*' => {
                characters.next();
            }
            character => plain.push(character.to_ascii_lowercase()),
        }
    }
    if plain.contains("general") {
        return NumberFormat::Plain;
    }
    let date = plain.contains(['y', 'd']) || (plain.contains("mmm"));
    let time = plain.contains(['h', 's']);
    match (date, time) {
        (true, true) => NumberFormat::DateTime,
        (true, false) => NumberFormat::Date,
        (false, true) => NumberFormat::Time,
        (false, false) if plain.contains('%') => {
            NumberFormat::Percent(plain.split_once('.').map_or(0, |(_, decimals)| {
                decimals
                    .chars()
                    .take_while(|character| *character == '0')
                    .count()
            }))
        }
        (false, false) => NumberFormat::Plain,
    }
}

/// The number format of each cell style, in the order the cells count them.
fn cell_formats(zip: &SafeZip<'_>) -> Result<Vec<NumberFormat>, String> {
    let mut formats = Vec::new();
    let Some(xml) = read(zip, "xl/styles.xml")? else {
        return Ok(formats);
    };
    let mut custom = HashMap::new();
    let mut in_cells = false;
    walk(&xml, |node| {
        match node {
            Node::Open(b"numFmt", element) => {
                if let (Some(id), Some(code)) = (
                    attribute(element, "numFmtId"),
                    attribute(element, "formatCode"),
                ) {
                    custom.insert(id, number_format(&code));
                }
            }
            Node::Open(b"cellXfs", _) => in_cells = true,
            Node::Close(b"cellXfs") => in_cells = false,
            Node::Open(b"xf", element) if in_cells => {
                let id = attribute(element, "numFmtId").unwrap_or_default();
                formats.push(match custom.get(&id) {
                    Some(format) => *format,
                    None => built_in_format(id.parse().unwrap_or(0)),
                });
            }
            _ => {}
        }
        true
    })?;
    Ok(formats)
}

fn shared_strings(zip: &SafeZip<'_>) -> Result<Vec<String>, String> {
    let mut strings = Vec::new();
    let Some(xml) = read(zip, "xl/sharedStrings.xml")? else {
        return Ok(strings);
    };
    let mut text = String::new();
    let mut in_text = false;
    // How to pronounce the text, in Japanese files.
    let mut in_phonetic = false;
    walk(&xml, |node| {
        match node {
            Node::Open(b"si", _) => text.clear(),
            Node::Close(b"si") => strings.push(std::mem::take(&mut text)),
            Node::Open(b"rPh", _) => in_phonetic = true,
            Node::Close(b"rPh") => in_phonetic = false,
            Node::Open(b"t", _) => in_text = !in_phonetic,
            Node::Close(b"t") => in_text = false,
            Node::Text(more) if in_text => push_text(&mut text, more),
            _ => {}
        }
        true
    })?;
    Ok(strings)
}

/// `BC12` is column 54 (from 0) in row 11.
fn cell_position(reference: &str) -> Option<(usize, usize)> {
    let digits = reference.find(|character: char| character.is_ascii_digit())?;
    let (letters, row) = reference.split_at(digits);
    let column = letters.chars().try_fold(0_usize, |column, letter| {
        let value = letter.to_digit(36).filter(|value| *value >= 10)? as usize - 9;
        column.checked_mul(26)?.checked_add(value)
    })?;
    Some((
        row.parse::<usize>().ok()?.checked_sub(1)?,
        column.checked_sub(1)?,
    ))
}

/// Excel calculates with 15 digits, which hides that 0.1 + 0.2 is not quite 0.3.
fn plain_number(value: f64) -> String {
    format!("{value:.14e}")
        .parse::<f64>()
        .unwrap_or(value)
        .to_string()
}

fn shown_number(raw: &str, format: NumberFormat, from_1904: bool) -> String {
    let Some(value) = raw
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && value.abs() < 1e15)
    else {
        return raw.to_string();
    };
    let date_time = || {
        // Excel believes that 1900 was a leap year, so days before March are off by one.
        let days = value.floor();
        let first = if from_1904 {
            chrono::NaiveDate::from_ymd_opt(1904, 1, 1)
        } else {
            chrono::NaiveDate::from_ymd_opt(1899, 12, if days < 60.0 { 31 } else { 30 })
        }?;
        let seconds = ((value - days) * 86_400.0).round() as i64;
        first
            .and_hms_opt(0, 0, 0)?
            .checked_add_signed(chrono::TimeDelta::try_days(days as i64)?)?
            .checked_add_signed(chrono::TimeDelta::try_seconds(seconds)?)
    };
    let shown = match format {
        NumberFormat::Plain => None,
        NumberFormat::Percent(decimals) => Some(format!("{:.*}%", decimals.min(10), value * 100.0)),
        // Hours can count beyond a day, for example in a time sheet.
        NumberFormat::Time if value >= 0.0 => {
            let seconds = (value * 86_400.0).round() as u64;
            Some(format!(
                "{:02}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            ))
        }
        NumberFormat::Date if value >= 0.0 => {
            date_time().map(|date| date.format("%Y-%m-%d").to_string())
        }
        NumberFormat::DateTime if value >= 0.0 => {
            date_time().map(|date| date.format("%Y-%m-%d %H:%M").to_string())
        }
        _ => None,
    };
    shown.unwrap_or_else(|| plain_number(value))
}

fn read_workbook(zip: &SafeZip<'_>, formulas: Formulas) -> Result<DocumentPreview, String> {
    let targets = relationships(zip, "xl/workbook.xml")?;
    let mut listed = Vec::new();
    let mut from_1904 = false;
    walk(&require(zip, "xl/workbook.xml")?, |node| {
        match node {
            Node::Open(b"workbookPr", element) => {
                from_1904 = matches!(
                    attribute(element, "date1904").as_deref(),
                    Some("1" | "true")
                );
            }
            Node::Open(b"sheet", element) => {
                let shown = !attribute(element, "state")
                    .is_some_and(|state| state.to_ascii_lowercase().contains("hidden"));
                let part = relationship_id(element).and_then(|id| targets.get(&id));
                // A sheet that is only a chart has no cells.
                if let (true, Some(part)) =
                    (shown, part.filter(|part| part.contains("/worksheets/")))
                {
                    listed.push((attribute(element, "name").unwrap_or_default(), part.clone()));
                }
            }
            _ => {}
        }
        true
    })?;
    let strings = shared_strings(zip)?;
    let formats = cell_formats(zip)?;
    let truncated = listed.len() > MAX_SHEETS;
    listed.truncate(MAX_SHEETS);
    let sheets = listed
        .into_iter()
        .map(|(name, part)| {
            let (rows, truncated) =
                read_sheet(&require(zip, &part)?, &strings, &formats, from_1904, formulas)?;
            Ok(Sheet {
                name,
                rows,
                truncated,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(DocumentPreview::Sheets { sheets, truncated })
}

/// Which cells show their formula.
#[derive(Clone, Copy, PartialEq)]
enum Formulas {
    /// The ones that were saved without a value: such a file was not opened in
    /// a spreadsheet program yet, and the cell would look empty.
    WithoutValue,
    /// All of them, behind their value.
    Always,
}

fn read_sheet(
    xml: &[u8],
    strings: &[String],
    formats: &[NumberFormat],
    from_1904: bool,
    formulas: Formulas,
) -> Result<(Vec<Vec<String>>, bool), String> {
    let mut cells = BTreeMap::<(usize, usize), String>::new();
    let mut truncated = false;
    // Where the next cell is if it does not say so itself.
    let mut next = (0, 0);
    let mut kind = String::new();
    let mut format = NumberFormat::Plain;
    let mut value = String::new();
    let mut in_value = false;
    let mut formula = String::new();
    let mut in_formula = false;
    walk(xml, |node| {
        match node {
            Node::Open(b"row", element) => {
                let row = attribute(element, "r")
                    .and_then(|row| row.parse::<usize>().ok()?.checked_sub(1));
                next = (row.unwrap_or(next.0), 0);
            }
            Node::Close(b"row") => next = (next.0 + 1, 0),
            Node::Open(b"c", element) => {
                next = attribute(element, "r")
                    .and_then(|cell| cell_position(&cell))
                    .unwrap_or(next);
                kind = attribute(element, "t").unwrap_or_default();
                format = attribute(element, "s")
                    .and_then(|style| formats.get(style.parse::<usize>().ok()?).copied())
                    .unwrap_or(NumberFormat::Plain);
                value.clear();
                formula.clear();
            }
            Node::Open(b"f", _) => in_formula = true,
            Node::Close(b"f") => in_formula = false,
            Node::Text(text) if in_formula => push_text(&mut formula, text),
            Node::Open(b"v" | b"t", _) => in_value = true,
            Node::Close(b"v" | b"t") => in_value = false,
            Node::Text(text) if in_value => push_text(&mut value, text),
            Node::Close(b"c") => {
                let shown = match kind.as_str() {
                    "s" => value
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| strings.get(index).cloned()),
                    "b" => Some(if value.trim() == "1" { "TRUE" } else { "FALSE" }.to_string()),
                    "" | "n" => Some(shown_number(value.trim(), format, from_1904)),
                    _ => Some(value.clone()),
                }
                .unwrap_or_default();
                let formula = formula.trim();
                let shown = if value.is_empty() && !formula.is_empty() {
                    format!("={formula}")
                } else if formulas == Formulas::Always && !formula.is_empty() {
                    format!("{shown} [={formula}]")
                } else if value.is_empty() {
                    String::new()
                } else {
                    shown
                };
                if !shown.is_empty() {
                    if next.0 < MAX_ROWS && next.1 < MAX_COLUMNS {
                        cells.insert(next, shown);
                    } else {
                        truncated = true;
                    }
                }
                next.1 += 1;
            }
            _ => {}
        }
        !(truncated && next.0 >= MAX_ROWS)
    })?;
    let height = cells.keys().map(|(row, _)| row + 1).max().unwrap_or(0);
    let width = cells
        .keys()
        .map(|(_, column)| column + 1)
        .max()
        .unwrap_or(0);
    let mut rows = vec![vec![String::new(); width]; height];
    for ((row, column), shown) in cells {
        rows[row][column] = shown;
    }
    Ok((rows, truncated))
}

// PowerPoint

/// The text of a slide or of its notes, by the kind of the box that it is in.
fn slide_text(xml: &[u8]) -> Result<Vec<(String, String)>, String> {
    let mut lines = Vec::new();
    let mut kind = String::new();
    let mut line = String::new();
    let mut row = None::<Vec<String>>;
    let mut in_text = false;
    let mut hidden = 0_usize;
    walk(xml, |node| {
        match node {
            Node::Open(b"Fallback", _) => hidden += 1,
            Node::Close(b"Fallback") => hidden = hidden.saturating_sub(1),
            _ if hidden > 0 => {}
            Node::Open(b"sp" | b"graphicFrame", _) => kind.clear(),
            Node::Open(b"ph", element) => {
                kind = attribute(element, "type").unwrap_or_else(|| "body".to_string())
            }
            Node::Open(b"tr", _) => row = Some(Vec::new()),
            Node::Open(b"tc", _) => {
                if let Some(cells) = &mut row {
                    cells.push(String::new());
                }
            }
            Node::Close(b"tr") => {
                let cells = row.take().unwrap_or_default();
                if cells.iter().any(|cell| !cell.is_empty()) {
                    lines.push((kind.clone(), cells.join(" | ")));
                }
            }
            Node::Open(b"p", _) => line.clear(),
            Node::Open(b"t", _) => in_text = true,
            Node::Close(b"t") => in_text = false,
            Node::Text(text) if in_text => push_text(&mut line, text),
            Node::Open(b"br", _) => push_text(&mut line, "\n"),
            Node::Close(b"p") => {
                let text = line.trim();
                if text.is_empty() {
                } else if let Some(cell) = row.as_mut().and_then(|cells| cells.last_mut()) {
                    if !cell.is_empty() {
                        push_text(cell, " ");
                    }
                    push_text(cell, text);
                } else {
                    lines.push((kind.clone(), text.to_string()));
                }
                line.clear();
            }
            _ => {}
        }
        true
    })?;
    // The same on every slide.
    lines.retain(|(kind, _)| !matches!(kind.as_str(), "sldNum" | "dt" | "ftr" | "hdr"));
    Ok(lines)
}

fn read_presentation(zip: &SafeZip<'_>) -> Result<DocumentPreview, String> {
    let targets = relationships(zip, "ppt/presentation.xml")?;
    let mut parts = Vec::new();
    walk(&require(zip, "ppt/presentation.xml")?, |node| {
        if let Node::Open(b"sldId", element) = node {
            parts.extend(relationship_id(element).and_then(|id| targets.get(&id).cloned()));
        }
        true
    })?;
    let truncated = parts.len() > MAX_SLIDES;
    parts.truncate(MAX_SLIDES);
    let slides = parts
        .iter()
        .map(|part| {
            let mut slide = Slide::default();
            for (kind, text) in slide_text(&require(zip, part)?)? {
                if matches!(kind.as_str(), "title" | "ctrTitle") && slide.title.is_empty() {
                    slide.title = text;
                } else {
                    slide.lines.push(text);
                }
            }
            let related = relationships(zip, part)?;
            if let Some(notes) = related.values().find(|part| part.contains("/notesSlides/")) {
                let lines = slide_text(&require(zip, notes)?)?;
                slide.notes = lines
                    .into_iter()
                    .filter(|(kind, _)| kind == "body")
                    .map(|(_, text)| text)
                    .collect();
            }
            Ok(slide)
        })
        .collect::<Result<_, String>>()?;
    Ok(DocumentPreview::Slides { slides, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safe_zip::stored_zip;

    fn office(files: &[(&str, &str)]) -> Vec<u8> {
        stored_zip(
            &files
                .iter()
                .map(|(name, body)| (*name, body.as_bytes(), 0))
                .collect::<Vec<_>>(),
        )
    }

    fn rels(targets: &[(&str, &str)]) -> String {
        let targets: String = targets
            .iter()
            .map(|(id, target)| format!(r#"<Relationship Id="{id}" Target="{target}"/>"#))
            .collect();
        format!("<Relationships>{targets}</Relationships>")
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn reads_headings_lists_and_tables_of_a_word_file() {
        let styles = r#"<w:styles>
            <w:style w:styleId="berschrift2"><w:name w:val="heading 2"/></w:style>
            <w:style w:styleId="Liste"><w:name w:val="List Bullet"/><w:pPr><w:numPr><w:numId w:val="3"/></w:numPr></w:pPr></w:style>
            </w:styles>"#;
        let document = r#"<w:document><w:body>
            <w:p><w:pPr><w:pStyle w:val="berschrift2"/></w:pPr><w:r><w:t>R&amp;D &#8211; </w:t></w:r><w:r><w:t>plan</w:t></w:r></w:p>
            <w:p><w:r><w:t>Kept</w:t></w:r><w:del><w:r><w:delText>gone</w:delText></w:r></w:del><w:r><w:br/><w:t>next line</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="Liste"/></w:pPr><w:r><w:t>First</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>Deeper</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="Liste"/><w:numPr><w:numId w:val="0"/></w:numPr></w:pPr><w:r><w:t>No list</w:t></w:r></w:p>
            <w:p/>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc><w:tc>
              <w:tbl><w:tr><w:tc><w:p><w:r><w:t>inner</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/></w:tc></w:tr></w:tbl>
            <w:p><w:r><w:t>Before </w:t></w:r><w:r><mc:AlternateContent>
              <mc:Choice><w:txbxContent><w:p><w:r><w:t>In a box</w:t></w:r></w:p></w:txbxContent></mc:Choice>
              <mc:Fallback><w:txbxContent><w:p><w:r><w:t>In a box</w:t></w:r></w:p></w:txbxContent></mc:Fallback>
              </mc:AlternateContent></w:r><w:r><w:t>after</w:t></w:r></w:p>
            </w:body></w:document>"#;
        let text = |text: &str| Block::Paragraph {
            text: text.to_string(),
        };
        assert_eq!(
            preview(
                "docx",
                &office(&[("word/document.xml", document), ("word/styles.xml", styles)])
            )
            .unwrap(),
            DocumentPreview::Text {
                blocks: vec![
                    Block::Heading {
                        level: 2,
                        text: "R&D \u{2013} plan".to_string()
                    },
                    text("Kept\nnext line"),
                    Block::ListItem {
                        level: 0,
                        text: "First".to_string()
                    },
                    Block::ListItem {
                        level: 1,
                        text: "Deeper".to_string()
                    },
                    text("No list"),
                    Block::Table {
                        rows: vec![strings(&["A\nB", "inner"])]
                    },
                    text("In a box"),
                    text("Before after"),
                ],
                truncated: false,
            }
        );
    }

    #[test]
    fn reads_the_sheets_of_a_workbook_in_its_order_and_with_its_formats() {
        let workbook = r#"<workbook><sheets>
            <sheet name="Second &amp; last" sheetId="7" r:id="rId2"/>
            <sheet name="Secret" state="hidden" r:id="rId1"/>
            <sheet name="Chart" r:id="rId4"/>
            <sheet name="First" r:id="rId1"/></sheets></workbook>"#;
        let styles = r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="[$-409]d\-mmm\-yy;@"/></numFmts>
            <cellStyleXfs><xf numFmtId="9"/></cellStyleXfs>
            <cellXfs><xf numFmtId="0"/><xf numFmtId="164"/><xf numFmtId="10"/><xf numFmtId="22"/><xf numFmtId="46"/></cellXfs></styleSheet>"#;
        let first = r#"<worksheet><sheetData>
            <row r="2"><c r="B2" t="s"><v>1</v></c><c r="C2" s="1"><v>45291</v></c><c r="D2" s="2"><v>0.1234</v></c></row>
            <row><c><v>0.30000000000000004</v></c><c t="b"><v>1</v></c><c t="e"><v>#DIV/0!</v></c>
              <c t="str"><f>A1&amp;"x"</f><v> x</v></c><c s="3"><v>45291.75</v></c><c s="4"><v>1.5</v></c><c s="1"/></row>
            </sheetData></worksheet>"#;
        let second = r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>here</t></is></c><c r="BA1"><v>1</v></c></row></sheetData></worksheet>"#;
        let links = rels(&[
            ("rId1", "worksheets/sheet1.xml"),
            ("rId2", "/xl/worksheets/sheet2.xml"),
            ("rId4", "chartsheets/sheet1.xml"),
        ]);
        let file = office(&[
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", &links),
            ("xl/styles.xml", styles),
            ("xl/sharedStrings.xml", "<sst><si><t>no</t></si><si><r><t>Due </t></r><r><t>on</t></r><rPh><t>x</t></rPh></si></sst>"),
            ("xl/worksheets/sheet1.xml", first),
            ("xl/worksheets/sheet2.xml", second),
        ]);
        assert_eq!(
            preview("xlsx", &file).unwrap(),
            DocumentPreview::Sheets {
                sheets: vec![
                    Sheet {
                        name: "Second & last".to_string(),
                        rows: vec![strings(&["here"])],
                        truncated: true
                    },
                    Sheet {
                        name: "First".to_string(),
                        rows: vec![
                            strings(&["", "", "", "", "", ""]),
                            strings(&["", "Due on", "2023-12-31", "12.34%", "", ""]),
                            strings(&[
                                "0.3",
                                "TRUE",
                                "#DIV/0!",
                                " x",
                                "2023-12-31 18:00",
                                "36:00:00"
                            ]),
                        ],
                        truncated: false,
                    },
                ],
                truncated: false,
            }
        );
    }

    #[test]
    fn understands_number_formats_and_old_dates() {
        for (code, format) in [
            ("General", NumberFormat::Plain),
            ("#,##0.00\\ \"days\";[Red]-0", NumberFormat::Plain),
            ("0.0%", NumberFormat::Percent(1)),
            ("yyyy-mm-dd", NumberFormat::Date),
            ("mmmm", NumberFormat::Date),
            ("[h]:mm", NumberFormat::Time),
            ("[$-F400]h:mm:ss\\ AM/PM", NumberFormat::Time),
            ("dd/mm/yyyy hh:mm", NumberFormat::DateTime),
        ] {
            assert_eq!(number_format(code), format, "{code}");
        }
        assert_eq!(shown_number("1", NumberFormat::Date, false), "1900-01-01");
        assert_eq!(shown_number("61", NumberFormat::Date, false), "1900-03-01");
        assert_eq!(shown_number("0", NumberFormat::Date, true), "1904-01-01");
        assert_eq!(shown_number("-5", NumberFormat::Date, false), "-5");
        assert_eq!(shown_number("1e300", NumberFormat::Date, false), "1e300");
        assert_eq!(
            shown_number("999999999999", NumberFormat::Date, false),
            "999999999999"
        );
        assert_eq!(cell_position("BC12"), Some((11, 54)));
        assert_eq!(cell_position("A0"), None);
        assert_eq!(cell_position("12"), None);
    }

    #[test]
    fn reads_slides_in_the_order_they_are_shown() {
        let shape = |kind: &str, text: &str| {
            format!(
                r#"<p:sp><p:nvPr><p:ph {kind}/></p:nvPr><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"#
            )
        };
        let one = format!(
            r#"<p:sld>{}{}{}<p:graphicFrame><a:tbl><a:tr><a:tc><a:p><a:r><a:t>x</a:t></a:r></a:p></a:tc><a:tc><a:p><a:r><a:t>y</a:t></a:r></a:p></a:tc></a:tr></a:tbl></p:graphicFrame></p:sld>"#,
            shape(r#"type="title""#, "Plan"),
            shape(r#"idx="1""#, "Point"),
            shape(r#"type="sldNum""#, "2"),
        );
        let links = rels(&[("rId5", "slides/slide1.xml"), ("rId6", "slides/slide2.xml")]);
        let file = office(&[
            (
                "ppt/presentation.xml",
                r#"<p:presentation><p:sldIdLst><p:sldId id="257" r:id="rId6"/><p:sldId id="256" r:id="rId5"/></p:sldIdLst></p:presentation>"#,
            ),
            ("ppt/_rels/presentation.xml.rels", &links),
            ("ppt/slides/slide1.xml", &one),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                &rels(&[("rId1", "../notesSlides/notesSlide1.xml")]),
            ),
            (
                "ppt/notesSlides/notesSlide1.xml",
                &format!(
                    "<p:notes>{}{}</p:notes>",
                    shape(r#"type="body""#, "Say hello"),
                    shape(r#"type="sldNum""#, "2")
                ),
            ),
            (
                "ppt/slides/slide2.xml",
                &format!("<p:sld>{}</p:sld>", shape(r#"type="ctrTitle""#, "Welcome")),
            ),
        ]);
        assert_eq!(
            preview("pptx", &file).unwrap(),
            DocumentPreview::Slides {
                slides: vec![
                    Slide {
                        title: "Welcome".to_string(),
                        ..Slide::default()
                    },
                    Slide {
                        title: "Plan".to_string(),
                        lines: strings(&["Point", "x | y"]),
                        notes: strings(&["Say hello"])
                    },
                ],
                truncated: false,
            }
        );
    }

    #[test]
    fn stops_at_the_limits() {
        let paragraphs = "<w:p><w:r><w:t>x</w:t></w:r></w:p>".repeat(MAX_BLOCKS + 5);
        let file = office(&[(
            "word/document.xml",
            &format!("<w:document>{paragraphs}</w:document>"),
        )]);
        let Ok(DocumentPreview::Text {
            blocks,
            truncated: true,
        }) = preview("docx", &file)
        else {
            panic!("not cut off");
        };
        assert_eq!(blocks.len(), MAX_BLOCKS);

        let rows = "<row><c><v>1</v></c></row>".repeat(MAX_ROWS + 5);
        let (rows, truncated) = read_sheet(
            format!("<sheetData>{rows}</sheetData>").as_bytes(),
            &[],
            &[],
            false,
            Formulas::WithoutValue,
        )
        .unwrap();
        assert_eq!((rows.len(), truncated), (MAX_ROWS, true));
    }

    #[test]
    fn a_formula_shows_when_it_has_no_value_and_always_for_the_agent() {
        let xml = r#"<sheetData><row><c><f>A2&amp;"x"</f></c><c><f>1+1</f><v>2</v></c><c><v>3</v></c></row></sheetData>"#;
        let read = |formulas| read_sheet(xml.as_bytes(), &[], &[], false, formulas).unwrap().0;
        assert_eq!(read(Formulas::WithoutValue), [strings(&["=A2&\"x\"", "2", "3"])]);
        assert_eq!(read(Formulas::Always), [strings(&["=A2&\"x\"", "2 [=1+1]", "3"])]);
    }

    #[test]
    fn refuses_what_is_not_the_file_it_says() {
        assert!(preview("docx", b"hello").is_err());
        assert!(preview("docx", &office(&[("other.xml", "<a/>")]))
            .unwrap_err()
            .contains("word/document.xml"));
        assert!(preview("docx", &[0xd0, 0xcf, 0x11, 0xe0, 0, 0])
            .unwrap_err()
            .contains("password"));
        assert!(
            preview("docx", &office(&[("word/document.xml", "<a></b>")]))
                .unwrap_err()
                .contains("damaged")
        );
        assert!(is_what_it_says("pdf", b"\n%PDF-1.7 ..."));
        assert!(!is_what_it_says("pdf", b"<html>"));
        assert!(is_what_it_says("webp", b"RIFF1234WEBPVP8 "));
        assert!(!is_what_it_says("svg", b"<svg/>"));
    }
}
