//! PowerPoint presentations.
//!
//! A line of `---` starts a slide; without any, every main heading does. The
//! first heading is the slide's title. Text gets smaller until the slide holds
//! it, and what still does not fit goes on on another slide, because text that
//! runs off a slide is lost to the audience.

use super::markdown::{self, plain, Align, Block, Inline, Marker, Style};
use super::package::{add_root, content_types, escape, Package, Relationships, OFFICE_RELATIONSHIPS};
use super::picture::{is_on_the_web, Picture, Pictures};
use super::{column_shares, reads_right_to_left};

/// 16:9, in points. The file itself counts in 12,700ths of a point.
const WIDTH: f64 = 960.0;
const HEIGHT: f64 = 540.0;
const EMU: f64 = 12_700.0;
const LEFT: f64 = 60.0;
const BODY_WIDTH: f64 = WIDTH - 2.0 * LEFT;
const BODY_TOP: f64 = 126.0;
const BODY_HEIGHT: f64 = HEIGHT - BODY_TOP - 36.0;

/// Text sizes to try, largest first. Smaller than the last is hard to read
/// from the back of a room.
const SIZES: [f64; 6] = [24.0, 20.0, 18.0, 16.0, 14.0, 12.0];
const GAP: f64 = 12.0;

pub(super) struct Slides {
    items: Vec<Slide>,
}

struct Slide {
    title: Vec<Inline>,
    blocks: Vec<Block>,
    notes: Vec<Block>,
}

impl Slides {
    pub fn title(&self) -> Option<String> {
        self.items.iter().map(|slide| plain(&slide.title)).find(|title| !title.is_empty())
    }

    /// Everything that may hold a picture.
    pub fn blocks(&self) -> Vec<Block> {
        self.items
            .iter()
            .flat_map(|slide| std::iter::once(Block::Paragraph(slide.title.clone())).chain(slide.blocks.iter().cloned()))
            .collect()
    }
}

pub(super) fn read(content: &str) -> Result<Slides, String> {
    // Right below a line of text, `---` would make that line a heading.
    let mut in_code = false;
    let mut source = String::with_capacity(content.len() + 64);
    for (at, line) in content.lines().enumerate() {
        let text = line.trim();
        if text.starts_with("```") {
            in_code = !in_code;
        }
        let separates = !in_code && at > 0 && text.len() >= 3 && text.chars().all(|c| c == '-');
        if separates && !source.starts_with("---\n") {
            source.push('\n');
        }
        source.push_str(line);
        if !in_code && !separates && at > 0 {
            // On a slide, lines that were written apart stay apart.
            source.push_str("  ");
        }
        source.push('\n');
    }
    let blocks = markdown::parse(&source);
    let mut parts: Vec<Vec<Block>> = Vec::new();
    if blocks.iter().any(|block| matches!(block, Block::Rule | Block::PageBreak)) {
        parts.extend(
            blocks
                .split(|block| matches!(block, Block::Rule | Block::PageBreak))
                .filter(|part| !part.is_empty())
                .map(<[Block]>::to_vec),
        );
    } else {
        let level = |block: &Block| match block {
            Block::Heading { level, .. } => Some(*level),
            _ => None,
        };
        let highest = blocks.iter().filter_map(level).min().unwrap_or(1);
        for block in blocks {
            // `# Title` once and `##` for each slide is as common as `#` for all.
            if parts.is_empty() || level(&block).is_some_and(|level| level <= highest.max(2)) {
                parts.push(Vec::new());
            }
            parts.last_mut().expect("not empty").push(block);
        }
    }
    let items: Vec<Slide> = parts.into_iter().map(slide).collect();
    if items.is_empty() {
        return Err("There is no content for the PowerPoint presentation".into());
    }
    Ok(Slides { items })
}

fn slide(mut blocks: Vec<Block>) -> Slide {
    let notes_at = blocks.iter().position(|block| match block {
        Block::Paragraph(text) | Block::Heading { text, .. } => {
            let text = plain(text).to_lowercase();
            ["notes:", "note:", "speaker notes", "speaker note"].iter().any(|start| text.starts_with(start))
        }
        _ => false,
    });
    let mut notes = notes_at.map(|at| blocks.split_off(at)).unwrap_or_default();
    if let Some(first) = notes.first_mut() {
        let text = match first {
            Block::Paragraph(text) | Block::Heading { text, .. } => plain(text),
            _ => String::new(),
        };
        let text = text.split_once(':').map_or("", |(_, rest)| rest).trim().to_string();
        *first = Block::Paragraph(vec![Inline::Text { text, style: Style::default() }]);
    }
    let title = match blocks.iter().position(|block| matches!(block, Block::Heading { .. })) {
        Some(0) => match blocks.remove(0) {
            Block::Heading { text, .. } => text,
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    Slide { title, blocks, notes }
}

/// One paragraph of a text box.
#[derive(Clone)]
struct Paragraph {
    text: Vec<Inline>,
    /// How far in, and the mark or number in front.
    level: Option<u8>,
    mark: Option<Marker>,
    list: u32,
    heading: bool,
    quote: bool,
    /// Further paragraphs of a list item stand below its text.
    hanging: bool,
}

#[derive(Clone)]
struct Table {
    align: Vec<Align>,
    header: Vec<Vec<Inline>>,
    rows: Vec<Vec<Vec<Inline>>>,
}

#[derive(Clone)]
enum Element {
    Text(Vec<Paragraph>),
    Code(Vec<String>),
    Table(Table),
}

/// What one slide shows: elements above each other, and pictures beside them.
struct Page {
    elements: Vec<Element>,
    size: f64,
    pictures: Vec<(String, String)>,
}

#[derive(Default)]
struct Content {
    elements: Vec<Element>,
    pictures: Vec<(String, String)>,
    counters: std::collections::HashMap<u32, u32>,
}

impl Content {
    fn add(&mut self, blocks: &[Block], known: &Pictures, level: Option<u8>, quote: bool) {
        for block in blocks {
            let mut paragraph = Paragraph {
                text: Vec::new(),
                level,
                mark: None,
                list: 0,
                heading: false,
                quote,
                hanging: level.is_some(),
            };
            match block {
                Block::Heading { text, .. } => {
                    paragraph.text = self.without_pictures(text, known);
                    paragraph.heading = true;
                    self.push(paragraph);
                }
                Block::Paragraph(text) => {
                    paragraph.text = self.without_pictures(text, known);
                    self.push(paragraph);
                }
                Block::Item { depth, list, marker, text } => {
                    paragraph.text = self.without_pictures(text, known);
                    paragraph.level = Some(*depth);
                    paragraph.hanging = false;
                    paragraph.list = *list;
                    paragraph.mark = Some(match marker {
                        Marker::Number(start) => {
                            let number = self.counters.entry(*list).and_modify(|n| *n = n.saturating_add(1)).or_insert(*start);
                            Marker::Number(*number)
                        }
                        other => *other,
                    });
                    self.push(paragraph);
                }
                Block::Nested { depth, block } => self.add(std::slice::from_ref(&**block), known, Some(*depth), quote),
                Block::Quote(inner) => self.add(inner, known, level, true),
                Block::Code(code) => self.elements.push(Element::Code(code.lines().map(str::to_string).collect())),
                Block::Table { align, header, rows } => self.elements.push(Element::Table(Table {
                    align: align.clone(),
                    header: header.clone(),
                    rows: rows.clone(),
                })),
                Block::Rule | Block::PageBreak => {}
            }
        }
    }

    fn push(&mut self, paragraph: Paragraph) {
        if paragraph.text.is_empty() && paragraph.mark.is_none() {
            return;
        }
        if let Some(Element::Text(paragraphs)) = self.elements.last_mut() {
            paragraphs.push(paragraph);
        } else {
            self.elements.push(Element::Text(vec![paragraph]));
        }
    }

    /// A picture stands beside the text, not in the middle of a sentence.
    fn without_pictures(&mut self, text: &[Inline], known: &Pictures) -> Vec<Inline> {
        let mut out: Vec<Inline> = Vec::new();
        for inline in text {
            match inline {
                Inline::Picture { alt, source } if known.get(source).is_some() => {
                    self.pictures.push((alt.clone(), source.clone()));
                }
                Inline::Picture { alt, source } => out.push(Inline::Text {
                    text: if alt.is_empty() { source.clone() } else { alt.clone() },
                    style: Style {
                        link: is_on_the_web(source).then(|| source.clone()),
                        ..Style::default()
                    },
                }),
                other => out.push(other.clone()),
            }
        }
        if plain(&out).is_empty() {
            out.clear();
        }
        out
    }
}

/// An estimate that is rather too high: the real width depends on a font this
/// program does not have at hand.
fn text_width(text: &str, size: f64) -> f64 {
    text.chars()
        .map(|c| match c {
            '\u{2e80}'..='\u{ffef}' => 1.0,
            'i' | 'l' | 'j' | 't' | 'f' | 'r' | ' ' | '.' | ',' | '\'' | ':' | ';' | '|' => 0.31,
            'm' | 'w' | 'M' | 'W' | '%' | '@' => 0.88,
            c if c.is_uppercase() => 0.66,
            _ => 0.54,
        })
        .sum::<f64>()
        * size
}

fn text_lines(text: &[Inline], width: f64, size: f64) -> f64 {
    text.split(|inline| *inline == Inline::Break)
        .map(|line| (text_width(&plain(line), size) * 1.04 / width).ceil().max(1.0))
        .sum()
}

impl Paragraph {
    fn indent(&self, size: f64) -> f64 {
        self.level.map_or(0.0, |level| f64::from(level) * size * 1.15 + self.mark_width(size))
    }

    /// Room for the mark, which for a number has to hold two digits.
    fn mark_width(&self, size: f64) -> f64 {
        size * if matches!(self.mark, Some(Marker::Number(_))) { 1.6 } else { 1.15 }
    }

    fn height(&self, width: f64, size: f64) -> f64 {
        text_lines(&self.text, width - self.indent(size), size) * size * 1.2 + size * 0.4
    }
}

const CELL_PADDING: f64 = 6.0;

impl Table {
    fn text_size(&self, size: f64) -> f64 {
        (size * 0.85).min(if self.header.len() > 5 { 14.0 } else { 18.0 })
    }

    fn row_heights(&self, width: f64, size: f64) -> Vec<f64> {
        let size = self.text_size(size);
        let shares = column_shares(&self.header, &self.rows);
        std::iter::once(&self.header)
            .chain(&self.rows)
            .map(|row| {
                let lines = row
                    .iter()
                    .zip(&shares)
                    .map(|(cell, share)| text_lines(cell, (share * width - 2.0 * CELL_PADDING).max(20.0), size))
                    .fold(1.0, f64::max);
                lines * size * 1.2 + 2.0 * 3.6
            })
            .collect()
    }
}

impl Element {
    fn height(&self, width: f64, size: f64) -> f64 {
        match self {
            Self::Text(paragraphs) => paragraphs.iter().map(|paragraph| paragraph.height(width, size)).sum(),
            Self::Code(lines) => {
                let size = code_size(size);
                let per_line = ((width - 20.0) / (size * 0.6)).max(1.0);
                let count: f64 = lines.iter().map(|line| (line.chars().count() as f64 / per_line).ceil().max(1.0)).sum();
                count * size * 1.2 + 16.0
            }
            Self::Table(table) => table.row_heights(width, size).iter().sum(),
        }
    }

    /// Takes as much as fits off the front. At least one part always goes, so
    /// that a huge one cannot keep the rest waiting for ever.
    fn split(self, width: f64, size: f64, room: f64, is_first: bool) -> (Option<Self>, Option<Self>) {
        let count = |heights: &[f64], mut room: f64, least: usize| {
            let mut fits = 0;
            for height in heights {
                room -= height;
                if room < 0.0 {
                    break;
                }
                fits += 1;
            }
            fits.max(if is_first { least } else { 0 })
        };
        match self {
            Self::Text(mut paragraphs) => {
                let heights: Vec<f64> = paragraphs.iter().map(|paragraph| paragraph.height(width, size)).collect();
                let mut fits = count(&heights, room, 1);
                // A heading does not stay behind without its text.
                while fits > 1 && fits < paragraphs.len() && paragraphs[fits - 1].heading {
                    fits -= 1;
                }
                let rest = paragraphs.split_off(fits.min(paragraphs.len()));
                (non_empty(paragraphs).map(Self::Text), non_empty(rest).map(Self::Text))
            }
            Self::Code(mut lines) => {
                let heights: Vec<f64> = lines.iter().map(|line| Self::Code(vec![line.clone()]).height(width, size) - 16.0).collect();
                let fits = count(&heights, room - 16.0, 1);
                let rest = lines.split_off(fits.min(lines.len()));
                (non_empty(lines).map(Self::Code), non_empty(rest).map(Self::Code))
            }
            Self::Table(mut table) => {
                let heights = table.row_heights(width, size);
                let fits = count(&heights[1..], room - heights[0], 1);
                if fits == 0 && !table.rows.is_empty() {
                    return (None, Some(Self::Table(table)));
                }
                let rest = table.rows.split_off(fits.min(table.rows.len()));
                let rest = non_empty(rest).map(|rows| Self::Table(Table { rows, ..table.clone() }));
                (Some(Self::Table(table)), rest)
            }
        }
    }
}

fn non_empty<T>(items: Vec<T>) -> Option<Vec<T>> {
    (!items.is_empty()).then_some(items)
}

fn code_size(size: f64) -> f64 {
    (size * 0.75).clamp(10.0, 16.0)
}

fn paginate(content: Content) -> Vec<Page> {
    let mut pages = Vec::new();
    let mut pictures = content.pictures;
    let mut elements = content.elements;
    loop {
        let width = text_area(!pictures.is_empty() && !elements.is_empty());
        let total = |size: f64| {
            elements.iter().map(|element| element.height(width, size)).sum::<f64>() + GAP * elements.len().saturating_sub(1) as f64
        };
        if let Some(size) = SIZES.into_iter().find(|size| total(*size) <= BODY_HEIGHT) {
            pages.push(Page { elements, size, pictures });
            return pages;
        }
        // Too much for one slide even at the smallest size, so it is spread
        // over several at one that reads well.
        let size = 16.0;
        let mut room = BODY_HEIGHT;
        let mut now = Vec::new();
        let mut later = Vec::new();
        for element in elements {
            if !later.is_empty() {
                later.push(element);
                continue;
            }
            let (fits, rest) = element.split(width, size, room, now.is_empty());
            if let Some(fits) = fits {
                room -= fits.height(width, size) + GAP;
                now.push(fits);
            }
            later.extend(rest);
        }
        pages.push(Page {
            elements: now,
            size,
            pictures: std::mem::take(&mut pictures),
        });
        if later.is_empty() {
            return pages;
        }
        elements = later;
    }
}

fn text_area(beside_pictures: bool) -> f64 {
    if beside_pictures {
        BODY_WIDTH * 0.54
    } else {
        BODY_WIDTH
    }
}

struct SlideWriter<'a> {
    shapes: String,
    relationships: Relationships,
    pictures: &'a Pictures,
    next_id: u32,
}

/// The file and its number of slides.
pub(super) fn write(slides: &Slides, title: &str, pictures: &Pictures) -> Result<(Vec<u8>, usize), String> {
    let mut package = Package::default();
    let kind = |name: &str| -> &'static str {
        match name {
            "main" => "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
            "slide" => "application/vnd.openxmlformats-officedocument.presentationml.slide+xml",
            "layout" => "application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml",
            "master" => "application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml",
            "notes" => "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml",
            "notesMaster" => "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml",
            _ => "application/vnd.openxmlformats-officedocument.theme+xml",
        }
    };
    let mut types = vec![
        ("/ppt/presentation.xml".to_string(), kind("main")),
        ("/ppt/slideMasters/slideMaster1.xml".into(), kind("master")),
        ("/ppt/theme/theme1.xml".into(), kind("theme")),
    ];
    let mut relationships = Relationships::default();
    let master_id = relationships.add("slideMaster", "slideMasters/slideMaster1.xml");
    let has_notes = slides.items.iter().any(|slide| !slide.notes.is_empty());
    let notes_master_id = has_notes.then(|| relationships.add("notesMaster", "notesMasters/notesMaster1.xml"));
    relationships.add("theme", "theme/theme1.xml");

    let mut list = String::new();
    let mut count = 0;
    for (at, slide) in slides.items.iter().enumerate() {
        let mut content = Content::default();
        content.add(&slide.blocks, pictures, None, false);
        for (alt, source) in slide.title.iter().filter_map(|inline| match inline {
            Inline::Picture { alt, source } if pictures.get(source).is_some() => Some((alt, source)),
            _ => None,
        }) {
            content.pictures.push((alt.clone(), source.clone()));
        }
        let title: Vec<Inline> = slide.title.iter().filter(|inline| !matches!(inline, Inline::Picture { .. })).cloned().collect();
        let is_title_slide = at == 0 && slides.items.len() > 1 && !title.is_empty() && is_subtitle(&content);
        let pages = paginate(content);
        for (page_at, page) in pages.iter().enumerate() {
            count += 1;
            let mut writer = SlideWriter {
                shapes: String::new(),
                relationships: Relationships::default(),
                pictures,
                next_id: 2,
            };
            let layout = match (is_title_slide, page.elements.first()) {
                (true, _) => 1,
                (_, Some(Element::Text(_))) => 2,
                _ => 3,
            };
            writer.relationships.add("slideLayout", &format!("../slideLayouts/slideLayout{layout}.xml"));
            if is_title_slide {
                writer.title_slide(&title, page);
            } else {
                writer.title(&title);
                writer.body(page);
            }
            // The notes belong to the first slide of a long one.
            if page_at == 0 && !slide.notes.is_empty() {
                writer.relationships.add("notesSlide", &format!("../notesSlides/notesSlide{count}.xml"));
                add_notes(&mut package, &slide.notes, count)?;
                types.push((format!("/ppt/notesSlides/notesSlide{count}.xml"), kind("notes")));
            }
            package.add_xml(
                &format!("ppt/slides/slide{count}.xml"),
                &format!("<p:sld {}>{}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>", namespaces(), tree(&writer.shapes)),
            )?;
            package.add_xml(&format!("ppt/slides/_rels/slide{count}.xml.rels"), &writer.relationships.to_xml())?;
            types.push((format!("/ppt/slides/slide{count}.xml"), kind("slide")));
            let id = relationships.add("slide", &format!("slides/slide{count}.xml"));
            list.push_str(&format!("<p:sldId id=\"{}\" r:id=\"{id}\"/>", 255 + count));
        }
    }
    let notes_list = notes_master_id
        .map(|id| format!("<p:notesMasterIdLst><p:notesMasterId r:id=\"{id}\"/></p:notesMasterIdLst>"))
        .unwrap_or_default();
    package.add_xml(
        "ppt/presentation.xml",
        &format!(
            "<p:presentation {}><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"{master_id}\"/></p:sldMasterIdLst>{notes_list}<p:sldIdLst>{list}</p:sldIdLst>\
             <p:sldSz cx=\"{}\" cy=\"{}\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/><p:defaultTextStyle>{PLAIN_TEXT}</p:defaultTextStyle></p:presentation>",
            namespaces(), emu(WIDTH), emu(HEIGHT)
        ),
    )?;
    package.add_xml("ppt/_rels/presentation.xml.rels", &relationships.to_xml())?;
    package.add_xml("ppt/theme/theme1.xml", &theme())?;
    add_master(&mut package, &mut types, kind("layout"))?;
    if has_notes {
        package.add_xml("ppt/theme/theme2.xml", &theme())?;
        types.push(("/ppt/theme/theme2.xml".into(), kind("theme")));
        types.push(("/ppt/notesMasters/notesMaster1.xml".into(), kind("notesMaster")));
        package.add_xml(
            "ppt/notesMasters/notesMaster1.xml",
            &format!("<p:notesMaster {}><p:cSld>{BACKGROUND}{}</p:cSld>{COLOR_MAP}</p:notesMaster>", namespaces(), shape_tree(&notes_shapes("", true))),
        )?;
        let mut relationships = Relationships::default();
        relationships.add("theme", "../theme/theme2.xml");
        package.add_xml("ppt/notesMasters/_rels/notesMaster1.xml.rels", &relationships.to_xml())?;
    }
    for (index, picture) in pictures.iter().enumerate() {
        package.add(&format!("ppt/media/image{}.{}", index + 1, picture.extension()), &picture.bytes, false)?;
    }
    add_root(&mut package, "ppt/presentation.xml", title, &mut types)?;
    package.add_xml("[Content_Types].xml", &content_types(&types))?;
    Ok((package.finish()?, count))
}

/// A few short lines below the first title are a subtitle.
fn is_subtitle(content: &Content) -> bool {
    content.pictures.is_empty()
        && match content.elements.as_slice() {
            [] => true,
            [Element::Text(paragraphs)] => {
                paragraphs.len() <= 3
                    && paragraphs.iter().all(|p| p.mark.is_none() && !p.quote && plain(&p.text).chars().count() <= 120)
            }
            _ => false,
        }
}

fn namespaces() -> String {
    format!(
        "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"{OFFICE_RELATIONSHIPS}\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\""
    )
}

fn emu(points: f64) -> i64 {
    (points * EMU).round() as i64
}

fn shape_tree(shapes: &str) -> String {
    format!(
        "<p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
         <p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>{shapes}</p:spTree>"
    )
}

fn tree(shapes: &str) -> String {
    format!("<p:cSld>{}</p:cSld>", shape_tree(shapes))
}

fn place(x: f64, y: f64, width: f64, height: f64) -> String {
    format!(
        "<a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/>",
        emu(x), emu(y), emu(width), emu(height)
    )
}

/// A shape that takes its look from the layout.
fn placeholder(id: u32, name: &str, kind: &str, position: &str, body: &str) -> String {
    let position = if position.is_empty() { String::new() } else { format!("<a:xfrm>{position}</a:xfrm>") };
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph {kind}/></p:nvPr></p:nvSpPr>\
         <p:spPr>{position}</p:spPr><p:txBody>{body}</p:txBody></p:sp>"
    )
}

impl SlideWriter<'_> {
    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    fn title(&mut self, title: &[Inline]) {
        let id = self.id();
        // Long titles get smaller instead of running into the text.
        let size = [32.0, 28.0, 24.0, 20.0]
            .into_iter()
            .find(|size| text_lines(title, BODY_WIDTH - 15.0, *size) * size * 1.1 <= 74.0)
            .unwrap_or(18.0);
        let text = self.paragraph_xml(title, "", size, false);
        self.shapes.push_str(&placeholder(id, "Title", "type=\"title\"", "", &format!("<a:bodyPr/><a:lstStyle/>{text}")));
    }

    fn title_slide(&mut self, title: &[Inline], page: &Page) {
        let id = self.id();
        let size = [48.0, 40.0, 32.0]
            .into_iter()
            .find(|size| text_lines(title, 760.0, *size) * size * 1.1 <= 160.0)
            .unwrap_or(26.0);
        let text = self.paragraph_xml(title, "", size, false);
        self.shapes.push_str(&placeholder(id, "Title", "type=\"ctrTitle\"", "", &format!("<a:bodyPr/><a:lstStyle/>{text}")));
        if let Some(Element::Text(paragraphs)) = page.elements.first() {
            let mut body = String::from("<a:bodyPr/><a:lstStyle/>");
            for paragraph in paragraphs {
                body.push_str(&self.paragraph_xml(&paragraph.text, "", 22.0, false));
            }
            let id = self.id();
            self.shapes.push_str(&placeholder(id, "Subtitle", "type=\"subTitle\" idx=\"1\"", "", &body));
        }
    }

    fn body(&mut self, page: &Page) {
        let mut y = BODY_TOP;
        let width = text_area(!page.pictures.is_empty() && !page.elements.is_empty());
        for (at, element) in page.elements.iter().enumerate() {
            let height = element.height(width, page.size);
            match element {
                Element::Text(paragraphs) => {
                    let body = self.text_body(paragraphs, page.size);
                    let id = self.id();
                    // The last text may use the room below it.
                    let height = if at + 1 == page.elements.len() { (BODY_TOP + BODY_HEIGHT - y).max(height) } else { height };
                    let position = place(LEFT, y, width, height);
                    if at == 0 {
                        self.shapes.push_str(&placeholder(id, "Content", "idx=\"1\"", &position, &body));
                    } else {
                        self.shapes.push_str(&text_box(id, "Text", &position, "<a:noFill/>", &body));
                    }
                }
                Element::Code(lines) => {
                    let size = (code_size(page.size) * 100.0) as u32;
                    let mut body = String::from("<a:bodyPr wrap=\"square\" lIns=\"127000\" tIns=\"101600\" rIns=\"127000\" bIns=\"101600\"/><a:lstStyle/>");
                    for line in lines {
                        body.push_str(&format!(
                            "<a:p><a:r><a:rPr sz=\"{size}\" noProof=\"1\"><a:latin typeface=\"Consolas\"/><a:cs typeface=\"Consolas\"/></a:rPr><a:t>{}</a:t></a:r></a:p>",
                            escape(line)
                        ));
                    }
                    let id = self.id();
                    self.shapes.push_str(&text_box(id, "Code", &place(LEFT, y, width, height), "<a:solidFill><a:srgbClr val=\"F2F2F2\"/></a:solidFill>", &body));
                }
                Element::Table(table) => self.table(table, page.size, y, width),
            }
            y += height + GAP;
        }
        self.place_pictures(page, width);
    }

    fn place_pictures(&mut self, page: &Page, text_width: f64) {
        let shown: Vec<(&str, usize, &Picture)> = page
            .pictures
            .iter()
            .filter_map(|(alt, source)| self.pictures.get(source).map(|(index, picture)| (alt.as_str(), index, picture)))
            .collect();
        if shown.is_empty() {
            return;
        }
        let count = shown.len() as f64;
        let beside_text = !page.elements.is_empty();
        // Beside text they stand above each other, alone next to each other.
        let (left, width) = if beside_text {
            (LEFT + text_width + 24.0, BODY_WIDTH - text_width - 24.0)
        } else {
            (LEFT, BODY_WIDTH)
        };
        let (cell_width, cell_height) = if beside_text {
            (width, (BODY_HEIGHT - GAP * (count - 1.0)) / count)
        } else {
            ((width - GAP * (count - 1.0)) / count, BODY_HEIGHT)
        };
        for (at, (alt, index, picture)) in shown.into_iter().enumerate() {
            // Small pictures may grow to twice their size on a slide.
            let (own_width, own_height) = (f64::from(picture.width), f64::from(picture.height));
            let scale = (cell_width / own_width).min(cell_height / own_height).min(1.5);
            let (width, height) = (own_width * scale, own_height * scale);
            let (x, y) = if beside_text {
                (left, BODY_TOP + at as f64 * (cell_height + GAP))
            } else {
                (left + at as f64 * (cell_width + GAP), BODY_TOP)
            };
            let position = place(x + (cell_width - width) / 2.0, y + (cell_height - height) / 2.0, width, height);
            let id = self.id();
            let target = self.relationships.add("image", &format!("../media/image{}.{}", index + 1, picture.extension()));
            self.shapes.push_str(&format!(
                "<p:pic><p:nvPicPr><p:cNvPr id=\"{id}\" name=\"Picture {id}\" descr=\"{}\"/><p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>\
                 <p:blipFill><a:blip r:embed=\"{target}\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>\
                 <p:spPr><a:xfrm>{position}</a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>",
                escape(alt)
            ));
        }
    }

    fn text_body(&mut self, paragraphs: &[Paragraph], size: f64) -> String {
        let mut out = String::from("<a:bodyPr lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\"><a:normAutofit/></a:bodyPr><a:lstStyle/>");
        for paragraph in paragraphs {
            let indent = emu(paragraph.indent(size));
            let own = emu(paragraph.mark_width(size));
            let level = paragraph.level.unwrap_or(0);
            let mark = match paragraph.mark {
                Some(Marker::Bullet) => format!("<a:buFont typeface=\"Arial\"/><a:buChar char=\"{}\"/>", if level % 2 == 0 { "•" } else { "–" }),
                Some(Marker::Task(done)) => format!("<a:buFont typeface=\"Segoe UI Symbol\"/><a:buChar char=\"{}\"/>", if done { "☒" } else { "☐" }),
                Some(Marker::Number(number)) => {
                    // A list from 1 is counted by PowerPoint itself. One that
                    // goes on from the slide before names every number, which is
                    // the only way all programs show the right ones.
                    let first = paragraphs.iter().find(|other| other.list == paragraph.list && other.mark.is_some());
                    let start = match first.and_then(|first| first.mark) {
                        Some(Marker::Number(1)) => String::new(),
                        _ => format!(" startAt=\"{}\"", number.clamp(1, 32_767)),
                    };
                    format!("<a:buFont typeface=\"+mj-lt\"/><a:buAutoNum type=\"arabicPeriod\"{start}/>")
                }
                None => "<a:buNone/>".into(),
            };
            let hanging = if paragraph.mark.is_some() { -own } else { 0 };
            let properties = format!("marL=\"{indent}\" indent=\"{hanging}\" lvl=\"{}\"", level.min(8));
            let mut text = paragraph.text.clone();
            for inline in &mut text {
                if let Inline::Text { style, .. } = inline {
                    style.bold |= paragraph.heading;
                    style.italic |= paragraph.quote;
                }
            }
            out.push_str(&self.paragraph_with(&text, &properties, &mark, size, true));
        }
        out
    }

    fn paragraph_xml(&mut self, text: &[Inline], properties: &str, size: f64, spaced: bool) -> String {
        self.paragraph_with(text, properties, "", size, spaced)
    }

    fn paragraph_with(&mut self, text: &[Inline], properties: &str, mark: &str, size: f64, spaced: bool) -> String {
        let right_to_left = if reads_right_to_left(&plain(text)) { " algn=\"r\" rtl=\"1\"" } else { "" };
        let spacing = if spaced {
            format!("<a:spcBef><a:spcPts val=\"0\"/></a:spcBef><a:spcAft><a:spcPts val=\"{}\"/></a:spcAft>", (size * 40.0) as u32)
        } else {
            String::new()
        };
        let runs = self.runs(text, size, false);
        format!("<a:p><a:pPr {properties}{right_to_left}>{spacing}{mark}</a:pPr>{runs}</a:p>")
    }

    fn runs(&mut self, text: &[Inline], size: f64, bold: bool) -> String {
        let mut out = String::new();
        let points = (size * 100.0).round() as u32;
        for inline in text {
            let (text, style) = match inline {
                Inline::Break => {
                    out.push_str("<a:br/>");
                    continue;
                }
                Inline::Picture { alt, .. } => (alt, &Style::default()),
                Inline::Text { text, style } => (text, style),
            };
            let mut attributes = format!("sz=\"{points}\"");
            if style.bold || bold {
                attributes.push_str(" b=\"1\"");
            }
            if style.italic {
                attributes.push_str(" i=\"1\"");
            }
            if style.strike {
                attributes.push_str(" strike=\"sngStrike\"");
            }
            let mut inner = String::new();
            if style.code {
                inner.push_str("<a:latin typeface=\"Consolas\"/><a:cs typeface=\"Consolas\"/>");
            }
            if let Some(url) = &style.link {
                inner.push_str(&format!("<a:hlinkClick r:id=\"{}\"/>", self.relationships.add_link(url)));
            }
            out.push_str(&format!("<a:r><a:rPr {attributes}>{inner}</a:rPr><a:t>{}</a:t></a:r>", escape(text)));
        }
        out
    }

    fn table(&mut self, table: &Table, size: f64, y: f64, width: f64) {
        let heights = table.row_heights(width, size);
        let size = table.text_size(size);
        let columns: Vec<i64> = column_shares(&table.header, &table.rows).iter().map(|share| emu(share * width)).collect();
        let right_to_left = table.header.iter().any(|cell| reads_right_to_left(&plain(cell)));
        let mut out = format!("<a:tbl><a:tblPr{} firstRow=\"1\"/><a:tblGrid>", if right_to_left { " rtl=\"1\"" } else { "" });
        for column in &columns {
            out.push_str(&format!("<a:gridCol w=\"{column}\"/>"));
        }
        out.push_str("</a:tblGrid>");
        for (at, row) in std::iter::once(&table.header).chain(&table.rows).enumerate() {
            out.push_str(&format!("<a:tr h=\"{}\">", emu(heights[at])));
            for column in 0..columns.len() {
                let text = row.get(column).map(Vec::as_slice).unwrap_or_default();
                let align = match table.align.get(column) {
                    Some(Align::Center) => "ctr",
                    Some(Align::Right) => "r",
                    _ if right_to_left => "r",
                    _ => "l",
                };
                let runs = self.runs(text, size, at == 0);
                let runs = if runs.is_empty() { format!("<a:endParaRPr sz=\"{}\"/>", (size * 100.0) as u32) } else { runs };
                let mut look = String::new();
                for side in ["lnL", "lnR", "lnT", "lnB"] {
                    look.push_str(&format!("<a:{side} w=\"6350\"><a:solidFill><a:srgbClr val=\"BFBFBF\"/></a:solidFill></a:{side}>"));
                }
                look.push_str(if at == 0 { "<a:solidFill><a:srgbClr val=\"EDEDED\"/></a:solidFill>" } else { "<a:noFill/>" });
                out.push_str(&format!(
                    "<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr algn=\"{align}\"/>{runs}</a:p></a:txBody><a:tcPr marL=\"{0}\" marR=\"{0}\" marT=\"45720\" marB=\"45720\" anchor=\"ctr\">{look}</a:tcPr></a:tc>",
                    emu(CELL_PADDING)
                ));
            }
            out.push_str("</a:tr>");
        }
        out.push_str("</a:tbl>");
        let id = self.id();
        let position = place(LEFT, y, width, heights.iter().sum());
        self.shapes.push_str(&format!(
            "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"{id}\" name=\"Table {id}\"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>\
             <p:xfrm>{position}</p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\">{out}</a:graphicData></a:graphic></p:graphicFrame>"
        ));
    }
}

fn text_box(id: u32, name: &str, position: &str, fill: &str, body: &str) -> String {
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name} {id}\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr>\
         <p:spPr><a:xfrm>{position}</a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>{fill}</p:spPr><p:txBody>{body}</p:txBody></p:sp>"
    )
}

fn add_notes(package: &mut Package, notes: &[Block], number: usize) -> Result<(), String> {
    fn lines(blocks: &[Block], out: &mut Vec<String>) {
        for block in blocks {
            match block {
                Block::Heading { text, .. } | Block::Paragraph(text) => out.push(plain(text)),
                Block::Item { marker, text, .. } => out.push(match marker {
                    Marker::Number(number) => format!("{number}. {}", plain(text)),
                    _ => format!("• {}", plain(text)),
                }),
                Block::Nested { block, .. } => lines(std::slice::from_ref(&**block), out),
                Block::Quote(inner) => lines(inner, out),
                Block::Code(code) => out.extend(code.lines().map(str::to_string)),
                Block::Table { header, rows, .. } => out.extend(
                    std::iter::once(header)
                        .chain(rows)
                        .map(|row| row.iter().map(|cell| plain(cell)).collect::<Vec<_>>().join(" | ")),
                ),
                Block::Rule | Block::PageBreak => {}
            }
        }
    }
    let mut text = Vec::new();
    lines(notes, &mut text);
    let body: String = text
        .iter()
        .filter(|line| !line.is_empty())
        .map(|line| format!("<a:p><a:r><a:rPr/><a:t>{}</a:t></a:r></a:p>", escape(line)))
        .collect();
    package.add_xml(
        &format!("ppt/notesSlides/notesSlide{number}.xml"),
        &format!("<p:notes {}>{}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>", namespaces(), tree(&notes_shapes(&body, false))),
    )?;
    let mut relationships = Relationships::default();
    relationships.add("notesMaster", "../notesMasters/notesMaster1.xml");
    relationships.add("slide", &format!("../slides/slide{number}.xml"));
    package.add_xml(&format!("ppt/notesSlides/_rels/notesSlide{number}.xml.rels"), &relationships.to_xml())
}

fn notes_shapes(body: &str, master: bool) -> String {
    let (picture, text) = if master {
        (place(54.0, 90.0, 432.0, 243.0), place(54.0, 346.0, 432.0, 283.0))
    } else {
        (String::new(), String::new())
    };
    let position = if picture.is_empty() { String::new() } else { format!("<a:xfrm>{picture}</a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>") };
    let body = if body.is_empty() { "<a:p><a:endParaRPr/></a:p>" } else { body };
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"sldImg\"/></p:nvPr></p:nvSpPr><p:spPr>{position}</p:spPr></p:sp>{}",
        placeholder(3, "Notes", "type=\"body\" idx=\"1\"", &text, &format!("<a:bodyPr/><a:lstStyle/>{body}"))
    )
}

const BACKGROUND: &str = "<p:bg><p:bgPr><a:solidFill><a:schemeClr val=\"bg1\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>";
/// Text boxes and tables take the font of the theme from here.
const PLAIN_TEXT: &str = "<a:lvl1pPr marL=\"0\" algn=\"l\"><a:defRPr sz=\"1800\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mn-lt\"/><a:ea typeface=\"+mn-ea\"/><a:cs typeface=\"+mn-cs\"/></a:defRPr></a:lvl1pPr>";
const COLOR_MAP: &str = "<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>";

fn add_master(package: &mut Package, types: &mut Vec<(String, &'static str)>, layout_type: &'static str) -> Result<(), String> {
    const EMPTY: &str = "<a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr/></a:p>";
    let title_place = place(LEFT, 34.0, BODY_WIDTH, 78.0);
    let body_place = place(LEFT, BODY_TOP, BODY_WIDTH, BODY_HEIGHT);
    let title_body = "<a:bodyPr lIns=\"0\" rIns=\"0\" anchor=\"b\"><a:normAutofit/></a:bodyPr><a:lstStyle/><a:p><a:endParaRPr/></a:p>";
    let mut relationships = Relationships::default();
    let mut list = String::new();
    let layouts = [
        ("Title Slide", "title", format!(
            "{}{}",
            placeholder(2, "Title", "type=\"ctrTitle\"", &place(100.0, 130.0, 760.0, 170.0), "<a:bodyPr anchor=\"b\"><a:normAutofit/></a:bodyPr><a:lstStyle><a:lvl1pPr algn=\"ctr\"><a:defRPr sz=\"4800\"/></a:lvl1pPr></a:lstStyle><a:p><a:endParaRPr/></a:p>"),
            placeholder(3, "Subtitle", "type=\"subTitle\" idx=\"1\"", &place(100.0, 314.0, 760.0, 110.0), "<a:bodyPr><a:normAutofit/></a:bodyPr><a:lstStyle><a:lvl1pPr marL=\"0\" indent=\"0\" algn=\"ctr\"><a:buNone/><a:defRPr sz=\"2200\"><a:solidFill><a:srgbClr val=\"595959\"/></a:solidFill></a:defRPr></a:lvl1pPr></a:lstStyle><a:p><a:endParaRPr/></a:p>")
        )),
        ("Title and Content", "obj", format!("{}{}", placeholder(2, "Title", "type=\"title\"", "", EMPTY), placeholder(3, "Content", "idx=\"1\"", "", EMPTY))),
        ("Title Only", "titleOnly", placeholder(2, "Title", "type=\"title\"", "", EMPTY)),
    ];
    for (at, (name, kind, shapes)) in layouts.iter().enumerate() {
        let number = at + 1;
        let id = relationships.add("slideLayout", &format!("../slideLayouts/slideLayout{number}.xml"));
        list.push_str(&format!("<p:sldLayoutId id=\"{}\" r:id=\"{id}\"/>", 2_147_483_649u64 + at as u64));
        package.add_xml(
            &format!("ppt/slideLayouts/slideLayout{number}.xml"),
            &format!(
                "<p:sldLayout {} type=\"{kind}\" preserve=\"1\"><p:cSld name=\"{name}\">{}</p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>",
                namespaces(), shape_tree(shapes)
            ),
        )?;
        let mut own = Relationships::default();
        own.add("slideMaster", "../slideMasters/slideMaster1.xml");
        package.add_xml(&format!("ppt/slideLayouts/_rels/slideLayout{number}.xml.rels"), &own.to_xml())?;
        types.push((format!("/ppt/slideLayouts/slideLayout{number}.xml"), layout_type));
    }
    relationships.add("theme", "../theme/theme1.xml");
    let mut levels = String::new();
    for level in 1..=9 {
        levels.push_str(&format!(
            "<a:lvl{level}pPr marL=\"{}\" indent=\"-285750\" algn=\"l\"><a:buFont typeface=\"Arial\"/><a:buChar char=\"•\"/><a:defRPr sz=\"2000\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mn-lt\"/><a:ea typeface=\"+mn-ea\"/><a:cs typeface=\"+mn-cs\"/></a:defRPr></a:lvl{level}pPr>",
            285_750 * level
        ));
    }
    package.add_xml(
        "ppt/slideMasters/slideMaster1.xml",
        &format!(
            "<p:sldMaster {}><p:cSld>{BACKGROUND}{}</p:cSld>{COLOR_MAP}<p:sldLayoutIdLst>{list}</p:sldLayoutIdLst><p:txStyles>\
             <p:titleStyle><a:lvl1pPr algn=\"l\"><a:lnSpc><a:spcPct val=\"90000\"/></a:lnSpc><a:buNone/><a:defRPr sz=\"3200\" b=\"1\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mj-lt\"/><a:ea typeface=\"+mj-ea\"/><a:cs typeface=\"+mj-cs\"/></a:defRPr></a:lvl1pPr></p:titleStyle>\
             <p:bodyStyle>{levels}</p:bodyStyle><p:otherStyle>{PLAIN_TEXT}</p:otherStyle></p:txStyles></p:sldMaster>",
            namespaces(),
            shape_tree(&format!(
                "{}{}",
                placeholder(2, "Title", "type=\"title\"", &title_place, title_body),
                placeholder(3, "Content", "type=\"body\" idx=\"1\"", &body_place, "<a:bodyPr lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\"><a:normAutofit/></a:bodyPr><a:lstStyle/><a:p><a:endParaRPr/></a:p>")
            ))
        ),
    )?;
    package.add_xml("ppt/slideMasters/_rels/slideMaster1.xml.rels", &relationships.to_xml())
}

fn theme() -> String {
    let mut colors = String::from("<a:dk1><a:srgbClr val=\"1A1A1A\"/></a:dk1><a:lt1><a:srgbClr val=\"FFFFFF\"/></a:lt1><a:dk2><a:srgbClr val=\"44546A\"/></a:dk2><a:lt2><a:srgbClr val=\"E7E6E6\"/></a:lt2>");
    for (at, color) in ["2F6DB5", "D9822B", "3E8E5A", "8A5FB0", "C24D4D", "5C7080"].iter().enumerate() {
        colors.push_str(&format!("<a:accent{0}><a:srgbClr val=\"{color}\"/></a:accent{0}>", at + 1));
    }
    colors.push_str("<a:hlink><a:srgbClr val=\"0563C1\"/></a:hlink><a:folHlink><a:srgbClr val=\"954F72\"/></a:folHlink>");
    let font = |name: &str| format!("<a:{name}Font><a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:{name}Font>");
    let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>".repeat(3);
    let lines: String = [6_350, 12_700, 19_050]
        .iter()
        .map(|width| format!("<a:ln w=\"{width}\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:prstDash val=\"solid\"/></a:ln>"))
        .collect();
    let effects = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    format!(
        "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"Plain\"><a:themeElements><a:clrScheme name=\"Plain\">{colors}</a:clrScheme>\
         <a:fontScheme name=\"Plain\">{}{}</a:fontScheme><a:fmtScheme name=\"Plain\"><a:fillStyleLst>{fill}</a:fillStyleLst><a:lnStyleLst>{lines}</a:lnStyleLst>\
         <a:effectStyleLst>{effects}</a:effectStyleLst><a:bgFillStyleLst>{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>",
        font("major"), font("minor")
    )
}
