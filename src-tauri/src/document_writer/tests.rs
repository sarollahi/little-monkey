use std::path::{Path, PathBuf};

use super::*;
use crate::document_preview;

/// A folder that is gone after the test.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("little-monkey-documents-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn no_files(path: &str) -> Result<PathBuf, String> {
    Err(format!("'{path}' is not in the workspace"))
}

fn make(path: &str, content: &str) -> Document {
    prepare(Path::new(path), content, &no_files)
        .unwrap()
        .expect("a document")
}

/// What the agent gets when it reads the document back.
fn read_back(path: &str, content: &str) -> String {
    let folder = Folder::new();
    let file = folder.0.join(path);
    std::fs::write(&file, make(path, content).bytes).unwrap();
    document_preview::as_text(&file, path).unwrap()
}

#[test]
fn leaves_every_other_file_alone() {
    for path in ["notes.md", "table.csv", "Makefile", "old.doc", "docx"] {
        assert!(prepare(Path::new(path), "# Hi", &no_files).unwrap().is_none(), "{path}");
    }
    let written_as_pdf = prepare(Path::new("a.pdf"), "%PDF-1.4\n%%EOF", &no_files);
    assert!(written_as_pdf.unwrap().is_none());
}

#[test]
fn refuses_a_document_without_content() {
    for path in ["a.docx", "a.xlsx", "a.pptx", "a.pdf"] {
        assert!(prepare(Path::new(path), " \n", &no_files).is_err(), "{path}");
    }
}

#[test]
fn says_what_it_makes_and_what_it_replaces() {
    let deck = make("deck.PPTX", "# One\n\n---\n\n# Two\n\n- point");
    assert_eq!(
        deck.describe_for_permission("deck.PPTX", false),
        "Create deck.PPTX, a PowerPoint presentation (2 slides)"
    );
    assert!(deck
        .describe_for_permission("deck.PPTX", true)
        .contains("replaces the file"));
    let book = make("b.xlsx", "a,b\n1,2");
    assert_eq!(
        book.describe_result("b.xlsx"),
        format!("Wrote {} bytes to b.xlsx, an Excel workbook (1 sheet).", book.bytes.len())
    );
}

#[test]
fn a_word_document_reads_back_as_it_was_written() {
    let text = read_back(
        "report.docx",
        "# Växjö & <Malmö>\n\nSome **bold** words.\n\n## Part\n\n- one\n  - two\n\n| A | B |\n|---|---:|\n| x | 1 |\n",
    );
    for part in ["# Växjö & <Malmö>", "Some bold words.", "## Part", "- one", "  - two", "| A | B |", "| x | 1 |"] {
        assert!(text.contains(part), "{part} is missing in:\n{text}");
    }
}

#[test]
fn a_workbook_keeps_values_and_formulas_apart() {
    let content = "# Costs\n\n| Item | Amount |\n|---|---|\n| Rent | 1,200.50 |\n| Phone | 0701234567 |\n| Total | =SUM(B2:B3) |\n\n# Notes\n\nname,city\nÅsa,Malmö\n";
    let text = read_back("costs.xlsx", content);
    for part in ["# Costs", "| Rent | 1200.5 |", "| Phone | 0701234567 |", "| Total | =SUM(B2:B3) |", "# Notes", "| Åsa | Malmö |"] {
        assert!(text.contains(part), "{part} is missing in:\n{text}");
    }
}

#[test]
fn a_formula_that_reaches_outside_becomes_text() {
    let book = make("b.xlsx", "| A |\n|---|\n| =WEBSERVICE(\"http://x\") |\n");
    assert!(book.describe_result("b.xlsx").contains("was written as text"));
}

#[test]
fn slides_keep_their_order_and_their_notes() {
    let text = read_back("deck.pptx", "# Start\n\nHello\n\n---\n\n# Next\n\n- a\n- b\n\nNotes: say this\n");
    let start = text.find("# Start").expect("the first slide");
    let next = text.find("# Next").expect("the second slide");
    assert!(start < next);
    assert!(text.contains("Notes: say this"), "{text}");
}

#[test]
fn a_pdf_has_its_pages_and_a_right_index() {
    let long = "A sentence that fills the page a little more.\n\n".repeat(120);
    let pdf = make("a.pdf", &format!("# Title\n\n{long}"));
    assert!(pdf.size.as_deref().is_some_and(|size| size != "1 page"));
    assert!(pdf.bytes.starts_with(b"%PDF-"));
    let find = |wanted: &[u8]| pdf.bytes.windows(wanted.len()).rposition(|window| window == wanted);
    let index = find(b"startxref").expect("startxref") + b"startxref".len();
    let place: usize = String::from_utf8_lossy(&pdf.bytes[index..])
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(pdf.bytes[place..].starts_with(b"xref"));
}

#[test]
fn a_pdf_refuses_a_script_it_would_draw_wrong() {
    let refused = prepare(Path::new("a.pdf"), "# تقرير", &no_files).err().expect("refused");
    assert!(refused.contains(".docx"), "{refused}");
}

#[test]
fn a_picture_comes_from_the_workspace_only() {
    let folder = Folder::new();
    let mut picture = Vec::new();
    let mut encoder = png::Encoder::new(&mut picture, 2, 2);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().unwrap().write_image_data(&[200; 12]).unwrap();
    std::fs::create_dir(folder.0.join("docs")).unwrap();
    std::fs::write(folder.0.join("docs/my chart.png"), &picture).unwrap();
    let resolve = |path: &str| {
        let path = Path::new(path);
        let outside = path.is_absolute() || path.components().any(|part| part.as_os_str() == "..");
        if outside { Err("outside".to_string()) } else { Ok(folder.0.join(path)) }
    };
    for path in ["docs/a.docx", "docs/a.pptx", "docs/a.pdf"] {
        let with = |source: &str| prepare(Path::new(path), &format!("# T\n\n![Chart]({source})"), &resolve);
        assert!(with("my%20chart.png").unwrap().is_some(), "{path}");
        assert!(with("docs/my%20chart.png").unwrap().is_some(), "{path}");
        assert!(with("missing.png").is_err(), "{path}");
        assert!(with("/etc/passwd").is_err(), "{path}");
        assert!(with("../../secret.png").is_err(), "{path}");
    }
}
