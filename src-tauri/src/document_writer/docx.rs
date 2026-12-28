//! Word documents.
//!
//! Headings, lists, quotes and code use Word's own styles, so a reader can
//! change how all of them look at once and get a table of contents.

use super::markdown::{plain, Align, Block, Inline, Marker, Style};
use super::package::{add_root, content_types, escape, Package, Relationships, OFFICE_RELATIONSHIPS};
use super::picture::{is_on_the_web, Pictures};
use super::{column_shares, reads_right_to_left};

/// A4 with margins of 2.54 cm, in twentieths of a point.
const PAGE: (u32, u32) = (11_906, 16_838);
const MARGIN: u32 = 1_440;
const TEXT_WIDTH: u32 = PAGE.0 - 2 * MARGIN;
/// English Metric Units, the measure of pictures.
const EMU_PER_INCH: f64 = 914_400.0;
const EMU_PER_TWENTIETH: f64 = 635.0;

const NAMESPACES: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
    xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
    xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
    xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"";

struct Writer<'a> {
    body: String,
    relationships: Relationships,
    pictures: &'a Pictures,
    /// The lists that need numbers, with their depth and first number.
    numbered: Vec<(u32, u8, u32)>,
    drawings: u32,
    /// Word puts no space below a table, so the text after one asks for it.
    below_table: bool,
}

pub(super) fn write(blocks: &[Block], title: &str, pictures: &Pictures) -> Result<Vec<u8>, String> {
    let mut writer = Writer {
        body: String::new(),
        relationships: Relationships::default(),
        pictures,
        numbered: Vec::new(),
        drawings: 0,
        below_table: false,
    };
    writer.relationships.add("styles", "styles.xml");
    writer.relationships.add("numbering", "numbering.xml");
    writer.relationships.add("settings", "settings.xml");
    writer.relationships.add("fontTable", "fontTable.xml");
    writer.blocks(blocks, 0, "");

    let mut package = Package::default();
    let word = |part: &str| format!("/word/{part}.xml");
    let mut types = vec![
        (word("document"), "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"),
        (word("styles"), "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"),
        (word("numbering"), "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"),
        (word("settings"), "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"),
        (word("fontTable"), "application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml"),
    ];
    add_root(&mut package, "word/document.xml", title, &mut types)?;
    package.add_xml("[Content_Types].xml", &content_types(&types))?;
    package.add_xml(
        "word/document.xml",
        &format!(
            "<w:document {NAMESPACES} xmlns:r=\"{OFFICE_RELATIONSHIPS}\"><w:body>{}<w:sectPr><w:pgSz w:w=\"{}\" w:h=\"{}\"/>\
             <w:pgMar w:top=\"{MARGIN}\" w:right=\"{MARGIN}\" w:bottom=\"{MARGIN}\" w:left=\"{MARGIN}\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>",
            writer.body, PAGE.0, PAGE.1
        ),
    )?;
    package.add_xml("word/styles.xml", &styles())?;
    package.add_xml("word/numbering.xml", &numbering(&writer.numbered))?;
    // Where a font is missing, this tells the program what kind to take instead.
    package.add_xml(
        "word/fontTable.xml",
        &format!(
            "<w:fonts {NAMESPACES}><w:font w:name=\"Calibri\"><w:charset w:val=\"00\"/><w:family w:val=\"swiss\"/><w:pitch w:val=\"variable\"/></w:font>\
             <w:font w:name=\"Consolas\"><w:altName w:val=\"Courier New\"/><w:charset w:val=\"00\"/><w:family w:val=\"modern\"/><w:pitch w:val=\"fixed\"/></w:font></w:fonts>"
        ),
    )?;
    package.add_xml(
        "word/settings.xml",
        &format!(
            "<w:settings {NAMESPACES}><w:defaultTabStop w:val=\"720\"/><w:compat>\
             <w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>"
        ),
    )?;
    package.add_xml("word/_rels/document.xml.rels", &writer.relationships.to_xml())?;
    for (index, picture) in pictures.iter().enumerate() {
        package.add(
            &format!("word/media/image{}.{}", index + 1, picture.extension()),
            &picture.bytes,
            false,
        )?;
    }
    package.finish()
}

impl Writer<'_> {
    /// `indent` is how far the blocks are moved in, in twentieths of a point,
    /// and `style` the paragraph style that surrounds them.
    fn blocks(&mut self, blocks: &[Block], indent: u32, style: &str) {
        for (at, block) in blocks.iter().enumerate() {
            self.block(block, indent, style);
            // Word joins two tables that follow each other, and wants a
            // paragraph after a table at the end.
            if matches!(block, Block::Table { .. })
                && matches!(blocks.get(at + 1), None | Some(Block::Table { .. }))
            {
                self.body.push_str("<w:p/>");
            }
        }
    }

    fn block(&mut self, block: &Block, indent: u32, style: &str) {
        let indented = |by: u32| match by {
            0 => String::new(),
            by => format!("<w:ind w:left=\"{by}\"/>"),
        };
        match block {
            Block::Heading { level, text } => {
                self.paragraph(&format!("Heading{level}"), "", "", &indented(indent), text);
            }
            Block::Paragraph(text) => self.paragraph(style, "", "", &indented(indent), text),
            Block::Item { depth, marker: Marker::Task(done), text, .. } => {
                // The box stands where the bullet would.
                let left = indent + 720 * (u32::from(*depth) + 1);
                let mark = Inline::Text {
                    text: if *done { "☒\t" } else { "☐\t" }.into(),
                    style: Style::default(),
                };
                let text: Vec<Inline> = std::iter::once(mark).chain(text.iter().cloned()).collect();
                let place = format!("<w:ind w:left=\"{left}\" w:hanging=\"360\"/>");
                self.paragraph("ListParagraph", "", "", &place, &text);
            }
            Block::Item { depth, list, marker, text } => {
                let number = match marker {
                    Marker::Number(start) => {
                        if !self.numbered.iter().any(|(id, ..)| id == list) {
                            self.numbered.push((*list, *depth, *start));
                        }
                        // 1 is the list with bullets.
                        list + 1
                    }
                    _ => 1,
                };
                let numbering = format!(
                    "<w:numPr><w:ilvl w:val=\"{depth}\"/><w:numId w:val=\"{number}\"/></w:numPr>"
                );
                self.paragraph("ListParagraph", &numbering, "", "", text);
            }
            Block::Nested { depth, block } => {
                self.block(block, indent + 720 * (u32::from(*depth) + 1), style);
            }
            Block::Code(code) => {
                let mut lines = String::new();
                for (at, line) in code.split('\n').enumerate() {
                    if at > 0 {
                        lines.push_str("<w:br/>");
                    }
                    lines.push_str(&format!("<w:t xml:space=\"preserve\">{}</w:t>", escape(line)));
                }
                self.body.push_str(&format!(
                    "<w:p><w:pPr><w:pStyle w:val=\"Code\"/>{}</w:pPr><w:r>{lines}</w:r></w:p>",
                    indented(indent)
                ));
            }
            Block::Quote(inner) => self.blocks(inner, indent, "Quote"),
            Block::Table { align, header, rows } => self.table(align, header, rows, indent),
            Block::Rule => self.body.push_str(
                "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"BFBFBF\"/></w:pBdr></w:pPr></w:p>",
            ),
            Block::PageBreak => self
                .body
                .push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>"),
        }
    }

    fn paragraph(&mut self, style: &str, numbering: &str, align: &str, indent: &str, text: &[Inline]) {
        let right_to_left = reads_right_to_left(&plain(text));
        let mut properties = String::new();
        if !style.is_empty() {
            properties.push_str(&format!("<w:pStyle w:val=\"{style}\"/>"));
        }
        properties.push_str(numbering);
        if right_to_left {
            properties.push_str("<w:bidi/>");
        }
        if std::mem::take(&mut self.below_table) && !style.starts_with("Heading") {
            properties.push_str("<w:spacing w:before=\"200\"/>");
        }
        properties.push_str(indent);
        properties.push_str(align);
        let runs = self.runs(text, false);
        self.body
            .push_str(&format!("<w:p><w:pPr>{properties}</w:pPr>{runs}</w:p>"));
    }

    fn runs(&mut self, text: &[Inline], bold: bool) -> String {
        let mut out = String::new();
        for inline in text {
            match inline {
                Inline::Break => out.push_str("<w:r><w:br/></w:r>"),
                Inline::Text { text, style } => out.push_str(&self.run(text, style, bold)),
                Inline::Picture { alt, source } => out.push_str(&self.picture(alt, source)),
            }
        }
        out
    }

    fn run(&mut self, text: &str, style: &Style, bold: bool) -> String {
        let mut properties = String::new();
        if style.code {
            properties.push_str("<w:rStyle w:val=\"CodeText\"/>");
        } else if style.link.is_some() {
            properties.push_str("<w:rStyle w:val=\"Hyperlink\"/>");
        }
        if style.bold || bold {
            properties.push_str("<w:b/><w:bCs/>");
        }
        if style.italic {
            properties.push_str("<w:i/><w:iCs/>");
        }
        if style.strike {
            properties.push_str("<w:strike/>");
        }
        if reads_right_to_left(text) {
            properties.push_str("<w:rtl/>");
        }
        let run = format!(
            "<w:r><w:rPr>{properties}</w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
            escape(text).replace('\t', "</w:t><w:tab/><w:t xml:space=\"preserve\">")
        );
        match &style.link {
            Some(url) => format!(
                "<w:hyperlink r:id=\"{}\">{run}</w:hyperlink>",
                self.relationships.add_link(url)
            ),
            None => run,
        }
    }

    fn picture(&mut self, alt: &str, source: &str) -> String {
        let Some((index, picture)) = self.pictures.get(source) else {
            let style = Style {
                link: is_on_the_web(source).then(|| source.to_string()),
                ..Style::default()
            };
            return self.run(if alt.is_empty() { source } else { alt }, &style, false);
        };
        let (width, height) = picture.fit(
            f64::from(TEXT_WIDTH) * EMU_PER_TWENTIETH,
            f64::from(PAGE.1 - 2 * MARGIN - 1_000) * EMU_PER_TWENTIETH,
            EMU_PER_INCH,
        );
        let size = format!("cx=\"{}\" cy=\"{}\"", width as u64, height as u64);
        let target = format!("media/image{}.{}", index + 1, picture.extension());
        let id = self.relationships.add("image", &target);
        self.drawings += 1;
        let number = self.drawings;
        let alt = escape(alt);
        format!(
            "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent {size}/>\
             <wp:docPr id=\"{number}\" name=\"Picture {number}\" descr=\"{alt}\"/>\
             <wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect=\"1\"/></wp:cNvGraphicFramePr>\
             <a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic>\
             <pic:nvPicPr><pic:cNvPr id=\"{number}\" name=\"Picture {number}\" descr=\"{alt}\"/><pic:cNvPicPr/></pic:nvPicPr>\
             <pic:blipFill><a:blip r:embed=\"{id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
             <pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext {size}/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr>\
             </pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"
        )
    }

    fn table(&mut self, align: &[Align], header: &[Vec<Inline>], rows: &[Vec<Vec<Inline>>], indent: u32) {
        let width = TEXT_WIDTH.saturating_sub(indent).max(2_000);
        let columns: Vec<u32> = column_shares(header, rows)
            .iter()
            .map(|share| (share * f64::from(width)) as u32)
            .collect();
        let right_to_left = header.iter().any(|cell| reads_right_to_left(&plain(cell)));
        let mut out = format!(
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/>{}<w:tblW w:w=\"{width}\" w:type=\"dxa\"/>{}<w:tblLayout w:type=\"fixed\"/>\
             <w:tblLook w:val=\"0420\" w:firstRow=\"1\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"0\" w:noVBand=\"1\"/></w:tblPr><w:tblGrid>",
            if right_to_left { "<w:bidiVisual/>" } else { "" },
            if indent > 0 { format!("<w:tblInd w:w=\"{indent}\" w:type=\"dxa\"/>") } else { String::new() },
        );
        for column in &columns {
            out.push_str(&format!("<w:gridCol w:w=\"{column}\"/>"));
        }
        out.push_str("</w:tblGrid>");
        let all = std::iter::once((header, true)).chain(rows.iter().map(|row| (row.as_slice(), false)));
        for (row, is_header) in all {
            out.push_str("<w:tr><w:trPr><w:cantSplit/>");
            if is_header {
                out.push_str("<w:tblHeader/>");
            }
            out.push_str("</w:trPr>");
            for (at, column) in columns.iter().enumerate() {
                let shade = if is_header {
                    "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"EDEDED\"/>"
                } else {
                    ""
                };
                let text = row.get(at).map(Vec::as_slice).unwrap_or_default();
                let justify = match align.get(at) {
                    Some(Align::Center) => "<w:jc w:val=\"center\"/>",
                    Some(Align::Right) => "<w:jc w:val=\"right\"/>",
                    _ => "",
                };
                let bidi = if reads_right_to_left(&plain(text)) { "<w:bidi/>" } else { "" };
                let runs = self.runs(text, is_header);
                out.push_str(&format!(
                    "<w:tc><w:tcPr><w:tcW w:w=\"{column}\" w:type=\"dxa\"/>{shade}</w:tcPr>\
                     <w:p><w:pPr><w:pStyle w:val=\"TableText\"/>{bidi}{justify}</w:pPr>{runs}</w:p></w:tc>"
                ));
            }
            out.push_str("</w:tr>");
        }
        out.push_str("</w:tbl>");
        self.body.push_str(&out);
        self.below_table = true;
    }
}

fn numbering(numbered: &[(u32, u8, u32)]) -> String {
    let mut out = format!("<w:numbering {NAMESPACES}>");
    for (id, is_numbered) in [(0, false), (1, true)] {
        out.push_str(&format!(
            "<w:abstractNum w:abstractNumId=\"{id}\"><w:multiLevelType w:val=\"hybridMultilevel\"/>"
        ));
        for level in 0..9u32 {
            let (format, text) = if is_numbered {
                let format = ["decimal", "lowerLetter", "lowerRoman"][level as usize % 3];
                (format, format!("%{}.", level + 1))
            } else {
                ("bullet", ["•", "◦", "▪"][level as usize % 3].to_string())
            };
            out.push_str(&format!(
                "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{format}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/>\
                 <w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
                720 * (level + 1)
            ));
        }
        out.push_str("</w:abstractNum>");
    }
    out.push_str("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>");
    for (list, depth, start) in numbered {
        out.push_str(&format!(
            "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride w:ilvl=\"{depth}\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride></w:num>",
            list + 1
        ));
    }
    out.push_str("</w:numbering>");
    out
}

fn styles() -> String {
    let mut out = format!(
        "<w:styles {NAMESPACES}><w:docDefaults><w:rPrDefault><w:rPr>\
         <w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:cs=\"Calibri\"/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/></w:rPr></w:rPrDefault>\
         <w:pPrDefault><w:pPr><w:spacing w:after=\"160\" w:line=\"264\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>\
         <w:style w:type=\"character\" w:default=\"1\" w:styleId=\"DefaultParagraphFont\"><w:name w:val=\"Default Paragraph Font\"/></w:style>\
         <w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/>\
         <w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>"
    );
    for (level, size, before, after) in [
        (1, 36, 360, 160),
        (2, 28, 320, 120),
        (3, 24, 280, 100),
        (4, 22, 240, 80),
        (5, 22, 200, 80),
        (6, 22, 200, 80),
    ] {
        let look = match level {
            5 => "<w:i/><w:iCs/>",
            6 => "<w:color w:val=\"595959\"/>",
            _ => "<w:b/><w:bCs/>",
        };
        out.push_str(&format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{level}\"><w:name w:val=\"heading {level}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/>\
             <w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"{before}\" w:after=\"{after}\" w:line=\"240\" w:lineRule=\"auto\"/><w:outlineLvl w:val=\"{}\"/></w:pPr>\
             <w:rPr>{look}<w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/></w:rPr></w:style>",
            level - 1
        ));
    }
    out.push_str(
        "<w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/><w:pPr><w:spacing w:after=\"80\"/></w:pPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/>\
         <w:pPr><w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"10\" w:color=\"BFBFBF\"/></w:pBdr><w:ind w:left=\"360\"/></w:pPr><w:rPr><w:color w:val=\"595959\"/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:customStyle=\"1\" w:styleId=\"Code\"><w:name w:val=\"Code\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/>\
         <w:pPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F2F2F2\"/><w:spacing w:line=\"240\" w:lineRule=\"auto\"/></w:pPr>\
         <w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:noProof/><w:sz w:val=\"19\"/><w:szCs w:val=\"19\"/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:customStyle=\"1\" w:styleId=\"TableText\"><w:name w:val=\"Table Text\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:spacing w:before=\"40\" w:after=\"40\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr></w:style>\
         <w:style w:type=\"character\" w:customStyle=\"1\" w:styleId=\"CodeText\"><w:name w:val=\"Code Text\"/><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:noProof/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F2F2F2\"/></w:rPr></w:style>\
         <w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:rPr><w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/></w:rPr></w:style>\
         <w:style w:type=\"table\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/><w:basedOn w:val=\"TableNormal\"/><w:tblPr><w:tblBorders>",
    );
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        out.push_str(&format!(
            "<w:{side} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"BFBFBF\"/>"
        ));
    }
    out.push_str("</w:tblBorders></w:tblPr></w:style></w:styles>");
    out
}
