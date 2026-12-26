//! PDF documents.
//!
//! Western text uses the fonts every PDF reader has. Other letters come from a
//! font of this computer, of which only the shapes in use are put into the file.
//! Scripts whose letters change shape or run right to left are refused with a
//! clear message instead of being written wrongly.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::io::Write as _;
use std::rc::Rc;

use flate2::{write::ZlibEncoder, Compression};

use super::font::{Font, Fonts};
use super::markdown::{plain, Align, Block, Inline, Marker, Style};
use super::picture::{is_on_the_web, jpeg_channels, Picture, Pictures};
use super::widths::{HELVETICA, HELVETICA_BOLD};
use super::{column_shares, is_right_to_left};

/// A4, in points.
const PAGE_WIDTH: f64 = 595.28;
const PAGE_HEIGHT: f64 = 841.89;
const MARGIN: f64 = 64.0;
const TEXT_WIDTH: f64 = PAGE_WIDTH - 2.0 * MARGIN;
const BOTTOM: f64 = PAGE_HEIGHT - MARGIN;

const BODY: f64 = 10.5;
const LEADING: f64 = 1.4;
const CODE: f64 = 9.0;
const INDENT: f64 = 18.0;
const MAX_PIXELS: u64 = 60_000_000;

type Color = [u8; 3];
const BLACK: Color = [0x1a, 0x1a, 0x1a];
const MUTED: Color = [0x59, 0x59, 0x59];
const BLUE: Color = [0x05, 0x63, 0xc1];
const LINE: Color = [0xbf, 0xbf, 0xbf];
const SHADE: Color = [0xf2, 0xf2, 0xf2];
const HEADER_SHADE: Color = [0xed, 0xed, 0xed];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FontId {
    /// Helvetica is 0 and Courier 4, plus 1 for bold and 2 for slanted.
    Standard(u8),
    System(usize),
}

const STANDARD: [&str; 8] = [
    "Helvetica", "Helvetica-Bold", "Helvetica-Oblique", "Helvetica-BoldOblique",
    "Courier", "Courier-Bold", "Courier-Oblique", "Courier-BoldOblique",
];

#[derive(Debug, Clone, PartialEq)]
struct Look {
    size: f64,
    bold: bool,
    italic: bool,
    mono: bool,
    strike: bool,
    shaded: bool,
    color: Color,
    link: Option<Rc<str>>,
}

impl Look {
    fn body(size: f64, color: Color) -> Self {
        Self {
            size,
            bold: false,
            italic: false,
            mono: false,
            strike: false,
            shaded: false,
            color,
            link: None,
        }
    }

    fn with(&self, style: &Style) -> Self {
        let mut look = self.clone();
        look.bold |= style.bold;
        look.italic |= style.italic;
        look.strike |= style.strike;
        if style.code {
            look.mono = true;
            look.shaded = true;
            look.size *= 0.93;
        }
        if let Some(link) = &style.link {
            look.color = BLUE;
            look.link = Some(link.as_str().into());
        }
        look
    }
}

#[derive(Clone, Copy)]
struct Glyph {
    letter: char,
    font: FontId,
    code: u16,
    width: f64,
    look: usize,
}

enum Line {
    Text(Vec<Glyph>),
    Picture { index: usize, width: f64, height: f64 },
}

#[derive(Default)]
struct Page {
    /// Shades and lines that lie behind the text.
    behind: String,
    front: String,
    links: Vec<([f64; 4], Rc<str>)>,
}

struct Bookmark {
    level: u8,
    title: String,
    page: usize,
    top: f64,
}

struct Writer<'a> {
    pages: Vec<Page>,
    /// How far down the page the next thing goes.
    y: f64,
    /// Space wanted above the next thing, unless it starts a page.
    gap: f64,
    fonts: Fonts,
    looks: Vec<Look>,
    pictures: &'a Pictures,
    counters: HashMap<u32, u32>,
    bookmarks: Vec<Bookmark>,
    left_out: BTreeSet<char>,
}

/// The file, its number of pages, and the signs no font could draw.
pub(super) fn write(blocks: &[Block], title: &str, pictures: &Pictures) -> Result<(Vec<u8>, usize, String), String> {
    let mut writer = Writer {
        pages: vec![Page::default()],
        y: MARGIN,
        gap: 0.0,
        fonts: Fonts::default(),
        looks: Vec::new(),
        pictures,
        counters: HashMap::new(),
        bookmarks: Vec::new(),
        left_out: BTreeSet::new(),
    };
    writer.blocks(blocks, MARGIN, TEXT_WIDTH, BLACK)?;
    // A page break at the very end does not make an empty page.
    while writer.pages.len() > 1 && writer.pages.last().is_some_and(|page| page.behind.is_empty() && page.front.is_empty()) {
        writer.pages.pop();
    }
    let count = writer.pages.len();
    let left_out = writer.left_out.iter().map(char::to_string).collect::<Vec<_>>().join(" ");
    Ok((writer.assemble(title)?, count, left_out))
}

/// The code of a letter in Windows' Western alphabet.
fn western(c: char) -> Option<u8> {
    const UPPER: [u32; 32] = [
        0x20ac, 0, 0x201a, 0x0192, 0x201e, 0x2026, 0x2020, 0x2021, 0x02c6, 0x2030, 0x0160, 0x2039, 0x0152, 0, 0x017d, 0,
        0, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014, 0x02dc, 0x2122, 0x0161, 0x203a, 0x0153, 0, 0x017e, 0x0178,
    ];
    let code = c as u32;
    match code {
        0x20..=0x7e | 0xa0..=0xac | 0xae..=0xff => Some(code as u8),
        0..=0x1f | 0x7f..=0x9f | 0xad => None,
        _ => UPPER.iter().position(|known| *known == code).map(|at| 0x80 + at as u8),
    }
}

/// Letters of these scripts join, move or change with their neighbors, or run
/// right to left. Drawn one by one they would be wrong.
fn needs_shaping(c: char) -> bool {
    is_right_to_left(c)
        || matches!(c, '\u{900}'..='\u{dff}' | '\u{f00}'..='\u{109f}' | '\u{1780}'..='\u{18af}' | '\u{1a20}'..='\u{1aaf}' | '\u{a840}'..='\u{abff}')
}

/// Can the line end between these two letters?
fn can_break(before: char, after: char) -> bool {
    let is_wide = |c: char| matches!(c, '\u{2e80}'..='\u{d7ff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}');
    if "、。，．）」』】〉》！？：；…ー)]}!?:;,.".contains(after) || "（「『【〈《".contains(before) {
        return false;
    }
    match before {
        ' ' => after != ' ',
        '-' | '/' | '–' | '—' => after.is_alphabetic(),
        _ => is_wide(before) || is_wide(after),
    }
}

impl Writer<'_> {
    fn page(&mut self) -> &mut Page {
        self.pages.last_mut().expect("never empty")
    }

    fn at_top(&self) -> bool {
        self.y <= MARGIN
    }

    fn new_page(&mut self) {
        self.pages.push(Page::default());
        self.y = MARGIN;
        self.gap = 0.0;
    }

    /// Adds the space that is due and starts a page when `height` does not fit.
    fn make_room(&mut self, height: f64) {
        if !self.at_top() {
            self.y += self.gap;
        }
        self.gap = 0.0;
        if self.y + height > BOTTOM && !self.at_top() {
            self.new_page();
        }
    }

    fn want_gap(&mut self, gap: f64) {
        self.gap = self.gap.max(gap);
    }

    fn look(&mut self, look: Look) -> usize {
        match self.looks.iter().position(|known| *known == look) {
            Some(index) => index,
            None => {
                self.looks.push(look);
                self.looks.len() - 1
            }
        }
    }

    fn glyphs(&mut self, text: &str, look: usize, out: &mut Vec<Glyph>) -> Result<(), String> {
        let Look { size, bold, italic, mono, .. } = self.looks[look];
        for letter in text.chars() {
            let letter = match letter {
                '\u{2009}' | '\u{202f}' | '\t' => ' ',
                '\u{2010}' | '\u{2011}' => '-',
                '\u{2212}' => '–',
                // Marks that only tell a program how to show their neighbor.
                '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{1f3fb}'..='\u{1f3ff}' => continue,
                letter => letter,
            };
            if let Some(code) = western(letter) {
                let table = if bold { &HELVETICA_BOLD } else { &HELVETICA };
                let width = if mono { 600 } else { table[usize::from(code) - 32] };
                out.push(Glyph {
                    letter,
                    font: FontId::Standard(u8::from(bold) + 2 * u8::from(italic) + 4 * u8::from(mono)),
                    code: u16::from(code),
                    width: f64::from(width) * size / 1000.0,
                    look,
                });
                continue;
            }
            if letter.is_control() {
                continue;
            }
            if needs_shaping(letter) {
                return Err(format!(
                    "A PDF cannot be written in the script of '{letter}' yet. Create a Word document (.docx) instead; it can be saved as a PDF from there"
                ));
            }
            match self.fonts.find(letter) {
                Some((font, code, width)) => out.push(Glyph {
                    letter,
                    font: FontId::System(font),
                    code,
                    width: width * size / 1000.0,
                    look,
                }),
                None if letter.is_alphabetic() => {
                    return Err(format!(
                        "No font on this computer can draw '{letter}' in a PDF. Create a Word document (.docx) instead"
                    ))
                }
                None => {
                    self.left_out.insert(letter);
                }
            }
        }
        Ok(())
    }

    fn lines(&mut self, text: &[Inline], width: f64, base: &Look) -> Result<Vec<Line>, String> {
        let mut lines = Vec::new();
        let mut glyphs = Vec::new();
        for inline in text {
            match inline {
                Inline::Text { text, style } => {
                    let look = self.look(base.with(style));
                    self.glyphs(text, look, &mut glyphs)?;
                }
                Inline::Break => {
                    wrap(without_leading_spaces(&glyphs), width, &mut lines);
                    glyphs.clear();
                }
                Inline::Picture { alt, source } => {
                    if let Some((index, picture)) = self.pictures.get(source) {
                        if glyphs.iter().any(|glyph| glyph.letter != ' ') {
                            wrap(without_leading_spaces(&glyphs), width, &mut lines);
                        }
                        glyphs.clear();
                        let (width, height) = picture.fit(width, (BOTTOM - MARGIN) * 0.9, 72.0);
                        lines.push(Line::Picture { index, width, height });
                    } else {
                        let style = Style {
                            link: is_on_the_web(source).then(|| source.clone()),
                            ..Style::default()
                        };
                        let look = self.look(base.with(&style));
                        self.glyphs(if alt.is_empty() { source } else { alt }, look, &mut glyphs)?;
                    }
                }
            }
        }
        let glyphs = without_leading_spaces(&glyphs);
        if !glyphs.is_empty() {
            wrap(glyphs, width, &mut lines);
        }
        Ok(lines)
    }

    fn line_height(&self, line: &Line, size: f64) -> f64 {
        match line {
            Line::Text(_) => size * LEADING,
            Line::Picture { height, .. } => height + 4.0,
        }
    }

    fn blocks(&mut self, blocks: &[Block], x: f64, width: f64, color: Color) -> Result<(), String> {
        for block in blocks {
            self.block(block, x, width, color)?;
        }
        Ok(())
    }

    fn block(&mut self, block: &Block, x: f64, width: f64, color: Color) -> Result<(), String> {
        match block {
            Block::Heading { level, text } => {
                let size = [20.0, 15.5, 13.0, 11.5, BODY, BODY][usize::from(*level) - 1];
                let mut look = Look::body(size, if *level == 6 { MUTED } else { color });
                look.bold = true;
                let lines = self.lines(text, width, &look)?;
                let height: f64 = lines.iter().map(|line| self.line_height(line, size * 0.9)).sum();
                self.want_gap(size * 1.1);
                // A heading stays with the first lines below it.
                self.make_room(height + 3.0 * BODY * LEADING);
                self.bookmarks.push(Bookmark {
                    level: *level,
                    title: plain(text),
                    page: self.pages.len() - 1,
                    top: self.y,
                });
                for line in &lines {
                    self.draw(line, x, width, Align::Left, size * 0.9);
                }
                self.want_gap(size * 0.4);
            }
            Block::Paragraph(text) => {
                self.text(text, x, width, &Look::body(BODY, color))?;
                self.want_gap(BODY * 0.75);
            }
            Block::Item { depth, list, marker, text } => {
                let x = x + INDENT * f64::from(*depth);
                let mark = match marker {
                    Marker::Bullet if depth % 2 == 0 => "•".to_string(),
                    Marker::Bullet => "–".into(),
                    Marker::Task(true) => "[x]".into(),
                    Marker::Task(false) => "[ ]".into(),
                    Marker::Number(start) => {
                        let number = self.counters.entry(*list).and_modify(|n| *n = n.saturating_add(1)).or_insert(*start);
                        format!("{number}.")
                    }
                };
                let look = self.look(Look::body(BODY, color));
                let mut glyphs = Vec::new();
                self.glyphs(&mark, look, &mut glyphs)?;
                let room = (width_of(&glyphs) + 5.0).max(INDENT);
                self.make_room(BODY * LEADING);
                let (page, y) = (self.pages.len(), self.y);
                self.draw(&Line::Text(glyphs), x, width, Align::Left, BODY);
                if self.pages.len() == page {
                    self.y = y;
                }
                let narrower = width - INDENT * f64::from(*depth) - room;
                if self.text(text, x + room, narrower.max(60.0), &Look::body(BODY, color))? == 0 {
                    self.y += BODY * LEADING;
                }
                self.want_gap(BODY * 0.3);
            }
            Block::Nested { depth, block } => {
                let by = INDENT * (f64::from(*depth) + 1.0);
                self.block(block, x + by, (width - by).max(60.0), color)?;
            }
            Block::Quote(inner) => {
                self.make_room(BODY * LEADING);
                let (page, top) = (self.pages.len() - 1, self.y);
                self.blocks(inner, x + 14.0, (width - 14.0).max(60.0), MUTED)?;
                let last = self.pages.len() - 1;
                for at in page..=last {
                    let from = if at == page { top } else { MARGIN };
                    let to = if at == last { self.y } else { BOTTOM };
                    fill(&mut self.pages[at].behind, x + 2.0, from, 2.5, to - from, LINE);
                }
                self.want_gap(BODY * 0.75);
            }
            Block::Code(code) => self.code(code, x, width)?,
            Block::Table { align, header, rows } => self.table(align, header, rows, x, width, color)?,
            Block::Rule => {
                self.want_gap(BODY);
                self.make_room(2.0);
                let y = self.y;
                fill(&mut self.page().behind, x, y, width, 0.7, LINE);
                self.y += 1.0;
                self.want_gap(BODY);
            }
            Block::PageBreak => {
                if !self.at_top() {
                    self.new_page();
                }
            }
        }
        Ok(())
    }

    /// Returns how many lines it took.
    fn text(&mut self, text: &[Inline], x: f64, width: f64, look: &Look) -> Result<usize, String> {
        let lines = self.lines(text, width, look)?;
        for (at, line) in lines.iter().enumerate() {
            let mut height = self.line_height(line, look.size);
            // No single first line at the end of a page.
            if at == 0 && lines.len() > 2 {
                height += self.line_height(&lines[1], look.size);
            }
            self.make_room(height);
            self.draw(line, x, width, Align::Left, look.size);
        }
        Ok(lines.len())
    }

    /// Draws a line at the current place and moves below it.
    fn draw(&mut self, line: &Line, x: f64, width: f64, align: Align, size: f64) {
        let height = self.line_height(line, size);
        let own_width = match line {
            Line::Text(glyphs) => width_of(glyphs),
            Line::Picture { width, .. } => *width,
        };
        let mut x = match align {
            Align::Left => x,
            Align::Center => x + (width - own_width) / 2.0,
            Align::Right => x + width - own_width,
        };
        match line {
            Line::Picture { index, width, height } => {
                let bottom = PAGE_HEIGHT - self.y - height;
                let _ = writeln!(
                    self.page().front,
                    "q {width:.2} 0 0 {height:.2} {x:.2} {bottom:.2} cm /I{index} Do Q"
                );
            }
            Line::Text(glyphs) => {
                let baseline = self.y + height * 0.5 + size * 0.35;
                let mut rest = glyphs.as_slice();
                while let Some(first) = rest.first() {
                    let length = rest.iter().take_while(|g| g.look == first.look && g.font == first.font).count();
                    let (run, after) = rest.split_at(length);
                    let run_width = width_of(run);
                    self.draw_run(run, x, baseline, run_width);
                    x += run_width;
                    rest = after;
                }
            }
        }
        self.y += height;
    }

    fn draw_run(&mut self, run: &[Glyph], x: f64, baseline: f64, width: f64) {
        let look = self.looks[run[0].look].clone();
        let size = look.size;
        let y = PAGE_HEIGHT - baseline;
        let page = self.page();
        if look.shaded {
            fill(&mut page.behind, x - 1.0, baseline - size * 0.8, width + 2.0, size * 1.1, SHADE);
        }
        let (name, codes) = match run[0].font {
            FontId::Standard(font) => (format!("F{font}"), run.iter().fold(String::new(), |mut out, glyph| {
                let _ = write!(out, "{:02x}", glyph.code);
                out
            })),
            FontId::System(font) => (format!("S{font}"), run.iter().fold(String::new(), |mut out, glyph| {
                let _ = write!(out, "{:04x}", glyph.code);
                out
            })),
        };
        let color = color(look.color);
        // A system font has one weight here; an outline makes it look bold.
        let bold = if look.bold && matches!(run[0].font, FontId::System(_)) {
            format!("{color} RG {:.2} w 2 Tr ", size / 28.0)
        } else {
            "0 Tr ".into()
        };
        let _ = writeln!(page.front, "BT {color} rg {bold}/{name} {size:.2} Tf {x:.2} {y:.2} Td <{codes}> Tj ET");
        if look.link.is_some() {
            fill(&mut page.front, x, baseline + size * 0.12, width, size * 0.05, look.color);
        }
        if look.strike {
            fill(&mut page.front, x, baseline - size * 0.28, width, size * 0.06, look.color);
        }
        if let Some(link) = look.link {
            page.links.push(([x, y - size * 0.25, x + width, y + size * 0.85], link));
        }
    }

    fn code(&mut self, code: &str, x: f64, width: f64) -> Result<(), String> {
        const PADDING: f64 = 8.0;
        let mut look = Look::body(CODE, BLACK);
        look.mono = true;
        let look = self.look(look);
        let mut lines = Vec::new();
        for line in code.split('\n') {
            let mut glyphs = Vec::new();
            self.glyphs(line, look, &mut glyphs)?;
            let mut wrapped = Vec::new();
            wrap(&glyphs, width - 2.0 * PADDING, &mut wrapped);
            lines.extend(wrapped.into_iter().filter_map(|line| match line {
                Line::Text(glyphs) => Some(glyphs),
                Line::Picture { .. } => None,
            }));
        }
        let height = CODE * 1.3;
        self.want_gap(BODY * 0.5);
        let mut rest = lines.as_slice();
        while !rest.is_empty() {
            self.make_room(2.0 * PADDING + height * rest.len().min(3) as f64);
            let fits = (((BOTTOM - self.y - 2.0 * PADDING) / height) as usize).clamp(1, rest.len());
            let (now, later) = rest.split_at(fits);
            let y = self.y;
            fill(&mut self.page().behind, x, y, width, 2.0 * PADDING + height * fits as f64, SHADE);
            self.y += PADDING;
            for line in now {
                let baseline = self.y + height * 0.5 + CODE * 0.3;
                let mut at = x + PADDING;
                let mut row = line.as_slice();
                while let Some(first) = row.first() {
                    let length = row.iter().take_while(|glyph| glyph.font == first.font).count();
                    let (run, after) = row.split_at(length);
                    let run_width = width_of(run);
                    self.draw_run(run, at, baseline, run_width);
                    at += run_width;
                    row = after;
                }
                self.y += height;
            }
            self.y += PADDING;
            rest = later;
            if !rest.is_empty() {
                self.new_page();
            }
        }
        self.want_gap(BODY);
        Ok(())
    }

    fn table(
        &mut self,
        align: &[Align],
        header: &[Vec<Inline>],
        rows: &[Vec<Vec<Inline>>],
        x: f64,
        width: f64,
        color: Color,
    ) -> Result<(), String> {
        const PADDING: f64 = 5.0;
        let size = if header.len() > 6 { 8.0 } else { 9.5 };
        let look = Look::body(size, color);
        let mut bold = look.clone();
        bold.bold = true;
        let widths = self.column_widths(header, rows, width, 2.0 * PADDING, &bold)?;
        let mut all = Vec::with_capacity(rows.len() + 1);
        for (at, row) in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)).enumerate() {
            let mut cells = Vec::with_capacity(widths.len());
            for (column, width) in widths.iter().enumerate() {
                let text = row.get(column).map(Vec::as_slice).unwrap_or_default();
                cells.push(self.lines(text, width - 2.0 * PADDING, if at == 0 { &bold } else { &look })?);
            }
            all.push(cells);
        }
        let row_height = |cells: &[Vec<Line>], writer: &Self| {
            let tallest = cells
                .iter()
                .map(|lines| lines.iter().map(|line| writer.line_height(line, size)).sum::<f64>())
                .fold(size * LEADING, f64::max);
            tallest + 2.0 * PADDING * 0.7
        };
        let head_height = row_height(&all[0], self);
        self.want_gap(BODY * 0.5);
        // The header is not left alone at the end of a page.
        let first_row = all.get(1).map_or(0.0, |cells| row_height(cells, self));
        self.make_room(head_height + first_row.min(200.0));
        for (at, cells) in all.iter().enumerate() {
            let height = row_height(cells, self);
            if at > 0 && self.y + height > BOTTOM && !self.at_top() {
                self.new_page();
                if head_height < 200.0 {
                    self.row(&all[0], &widths, align, x, size, PADDING, true);
                }
            }
            self.row(cells, &widths, align, x, size, PADDING, at == 0);
        }
        self.want_gap(BODY);
        Ok(())
    }

    /// Shares the width by the length of the texts, but leaves every column
    /// room for its longest word where that is possible.
    fn column_widths(
        &mut self,
        header: &[Vec<Inline>],
        rows: &[Vec<Vec<Inline>>],
        width: f64,
        padding: f64,
        look: &Look,
    ) -> Result<Vec<f64>, String> {
        let mut widths: Vec<f64> = column_shares(header, rows).iter().map(|share| share * width).collect();
        let look = self.look(look.clone());
        let mut least = Vec::new();
        for column in 0..widths.len() {
            let mut longest: f64 = 0.0;
            for cell in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)).filter_map(|row| row.get(column)) {
                for word in plain(cell).split_whitespace() {
                    let mut glyphs = Vec::new();
                    self.glyphs(word, look, &mut glyphs)?;
                    longest = longest.max(width_of(&glyphs));
                }
            }
            least.push((longest + padding + 0.5).min(width / 2.0));
        }
        if least.iter().sum::<f64>() < width {
            let missing: f64 = widths.iter().zip(&least).map(|(width, least)| (least - width).max(0.0)).sum();
            let spare: f64 = widths.iter().zip(&least).map(|(width, least)| (width - least).max(0.0)).sum();
            for (width, least) in widths.iter_mut().zip(&least) {
                *width = if *width < *least { *least } else { *width - missing * (*width - least) / spare.max(0.001) };
            }
        }
        Ok(widths)
    }

    /// Draws one row. A row higher than a page goes on on the next one.
    #[allow(clippy::too_many_arguments)]
    fn row(&mut self, cells: &[Vec<Line>], widths: &[f64], align: &[Align], x: f64, size: f64, padding: f64, header: bool) {
        let above = padding * 0.7;
        let mut done = vec![0; cells.len()];
        loop {
            let top = self.y;
            let mut bottom = top + size * LEADING + 2.0 * above;
            let mut left = x;
            for (column, lines) in cells.iter().enumerate() {
                self.y = top + above;
                while let Some(line) = lines.get(done[column]) {
                    let fits = self.y + self.line_height(line, size) + above <= BOTTOM;
                    // Something has to go on every page, or this never ends.
                    if !fits && !(top <= MARGIN && self.y <= top + above) {
                        break;
                    }
                    self.draw(
                        line,
                        left + padding,
                        widths[column] - 2.0 * padding,
                        align.get(column).copied().unwrap_or(Align::Left),
                        size,
                    );
                    done[column] += 1;
                }
                bottom = bottom.max(self.y + above);
                left += widths[column];
            }
            let total: f64 = widths.iter().sum();
            let behind = &mut self.page().behind;
            // In front of everything this row put behind its text.
            let mut frame = String::new();
            if header {
                fill(&mut frame, x, top, total, bottom - top, HEADER_SHADE);
            }
            for y in [top, bottom] {
                fill(&mut frame, x, y - 0.25, total, 0.5, LINE);
            }
            let mut edge = x;
            for width in std::iter::once(&0.0).chain(widths) {
                edge += width;
                fill(&mut frame, edge - 0.25, top, 0.5, bottom - top, LINE);
            }
            behind.insert_str(0, &frame);
            self.y = bottom;
            if done.iter().zip(cells).all(|(done, lines)| *done >= lines.len()) {
                return;
            }
            self.new_page();
        }
    }

    fn assemble(self, title: &str) -> Result<Vec<u8>, String> {
        let mut file = Objects::default();
        let catalog = file.reserve();
        let tree = file.reserve();
        let info = file.reserve();

        let mut fonts = String::new();
        for (at, name) in STANDARD.iter().enumerate() {
            let id = file.add(format!("<</Type/Font/Subtype/Type1/BaseFont/{name}/Encoding/WinAnsiEncoding>>"));
            let _ = write!(fonts, "/F{at} {id} 0 R");
        }
        for (at, font) in self.fonts.open.iter().enumerate() {
            if !font.used.is_empty() {
                let id = add_font(&mut file, font, at)?;
                let _ = write!(fonts, "/S{at} {id} 0 R");
            }
        }
        let mut images = String::new();
        for (at, picture) in self.pictures.iter().enumerate() {
            let id = add_picture(&mut file, picture)?;
            let _ = write!(images, "/I{at} {id} 0 R");
        }
        let resources = file.add(format!("<</Font<<{fonts}>>/XObject<<{images}>>>>"));

        let mut page_ids = Vec::with_capacity(self.pages.len());
        for page in &self.pages {
            let content = file.add_stream("", format!("{}{}", page.behind, page.front).as_bytes(), true)?;
            let mut links = String::new();
            for ([left, bottom, right, top], url) in &page.links {
                let id = file.add(format!(
                    "<</Type/Annot/Subtype/Link/Border[0 0 0]/Rect[{left:.2} {bottom:.2} {right:.2} {top:.2}]/A<</S/URI/URI{}>>>>",
                    ascii_string(url)
                ));
                let _ = write!(links, "{id} 0 R ");
            }
            page_ids.push(file.add(format!(
                "<</Type/Page/Parent {tree} 0 R/MediaBox[0 0 {PAGE_WIDTH} {PAGE_HEIGHT}]/Resources {resources} 0 R/Contents {content} 0 R/Annots[{links}]>>"
            )));
        }
        let kids: String = page_ids.iter().map(|id| format!("{id} 0 R ")).collect();
        file.set(tree, format!("<</Type/Pages/Count {}/Kids[{kids}]>>", page_ids.len()));
        let outline = add_outline(&mut file, &self.bookmarks, &page_ids);
        file.set(
            catalog,
            format!("<</Type/Catalog/Pages {tree} 0 R/ViewerPreferences<</DisplayDocTitle true>>{outline}>>"),
        );
        file.set(info, format!("<</Title{}/Producer(Little Monkey)>>", text_string(title)));
        Ok(file.finish(catalog, info))
    }
}

fn width_of(glyphs: &[Glyph]) -> f64 {
    glyphs.iter().map(|glyph| glyph.width).sum()
}

fn without_leading_spaces(glyphs: &[Glyph]) -> &[Glyph] {
    let spaces = glyphs.iter().take_while(|glyph| glyph.letter == ' ').count();
    &glyphs[spaces..]
}

/// Spaces at the very start stay, since they are the indentation of code.
fn wrap(glyphs: &[Glyph], width: f64, lines: &mut Vec<Line>) {
    let before = lines.len();
    let mut line: Vec<Glyph> = Vec::new();
    let mut line_width = 0.0;
    let mut break_at = None;
    let finish = |mut line: Vec<Glyph>| {
        while line.last().is_some_and(|glyph| glyph.letter == ' ') {
            line.pop();
        }
        Line::Text(line)
    };
    for glyph in glyphs {
        if let Some(last) = line.last() {
            if can_break(last.letter, glyph.letter) {
                break_at = Some(line.len());
            }
        }
        // A space may stick out, since it is not drawn.
        while line_width + glyph.width > width && glyph.letter != ' ' && !line.is_empty() {
            let rest = line.split_off(break_at.take().unwrap_or(line.len()));
            lines.push(finish(std::mem::replace(&mut line, rest)));
            line_width = width_of(&line);
        }
        if line.is_empty() && glyph.letter == ' ' && lines.len() > before {
            continue;
        }
        line.push(*glyph);
        line_width += glyph.width;
    }
    lines.push(finish(line));
}

fn color(color: Color) -> String {
    let [red, green, blue] = color.map(|part| f64::from(part) / 255.0);
    format!("{red:.3} {green:.3} {blue:.3}")
}

/// A filled rectangle; `y` counts from the top of the page.
fn fill(out: &mut String, x: f64, y: f64, width: f64, height: f64, with: Color) {
    let bottom = PAGE_HEIGHT - y - height;
    let _ = writeln!(out, "{} rg {x:.2} {bottom:.2} {width:.2} {height:.2} re f", color(with));
}

/// Text of any script, for titles and bookmarks.
fn text_string(text: &str) -> String {
    let mut out = String::from("<feff");
    for unit in text.encode_utf16() {
        let _ = write!(out, "{unit:04x}");
    }
    out.push('>');
    out
}

/// A web address. Letters outside ASCII are written the way browsers send them.
fn ascii_string(text: &str) -> String {
    let mut out = String::from("(");
    for byte in text.bytes() {
        match byte {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(char::from(byte));
            }
            0x21..=0x7e => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out.push(')');
    out
}

fn deflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(data)
        .and_then(|()| encoder.finish())
        .map_err(|e| format!("Could not compress the document: {e}"))
}

/// The numbered objects a PDF is made of.
#[derive(Default)]
struct Objects {
    bodies: Vec<Vec<u8>>,
}

impl Objects {
    fn reserve(&mut self) -> usize {
        self.bodies.push(Vec::new());
        self.bodies.len()
    }

    fn add(&mut self, body: String) -> usize {
        self.bodies.push(body.into_bytes());
        self.bodies.len()
    }

    fn set(&mut self, id: usize, body: String) {
        self.bodies[id - 1] = body.into_bytes();
    }

    /// `entries` are further entries of the stream's dictionary.
    fn add_stream(&mut self, entries: &str, data: &[u8], compress: bool) -> Result<usize, String> {
        let packed;
        let (data, filter) = if compress {
            packed = deflate(data)?;
            (packed.as_slice(), "/Filter/FlateDecode")
        } else {
            (data, "")
        };
        let mut body = format!("<<{entries}{filter}/Length {}>>\nstream\n", data.len()).into_bytes();
        body.extend(data);
        body.extend(b"\nendstream");
        self.bodies.push(body);
        Ok(self.bodies.len())
    }

    fn finish(self, catalog: usize, info: usize) -> Vec<u8> {
        // The second line tells programs that the file is not text.
        let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets = Vec::with_capacity(self.bodies.len());
        for (at, body) in self.bodies.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n", at + 1).bytes());
            out.extend(body);
            out.extend(b"\nendobj\n");
        }
        let start = out.len();
        let count = self.bodies.len() + 1;
        out.extend(format!("xref\n0 {count}\n0000000000 65535 f \n").bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").bytes());
        }
        out.extend(format!("trailer\n<</Size {count}/Root {catalog} 0 R/Info {info} 0 R>>\nstartxref\n{start}\n%%EOF\n").bytes());
        out
    }
}

fn add_font(file: &mut Objects, font: &Font, number: usize) -> Result<usize, String> {
    let data = font.subset().ok_or_else(|| format!("The font {} could not be put into the PDF", font.name))?;
    let stream = file.add_stream(&format!("/Length1 {}", data.len()), &data, true)?;
    // Six capital letters mark a font that is not complete.
    let tag: String = (0..6u32).map(|at| char::from(b'A' + ((number as u32 >> (at * 4)) % 26) as u8)).collect();
    let name = format!("{tag}+{}", font.name);
    let metrics = font.metrics();
    let [left, bottom, right, top] = metrics.bounds;
    let descriptor = file.add(format!(
        "<</Type/FontDescriptor/FontName/{name}/Flags 4/FontBBox[{left} {bottom} {right} {top}]/ItalicAngle {}/Ascent {}/Descent {}/CapHeight {}/StemV 80/FontFile2 {stream} 0 R>>",
        metrics.slant, metrics.ascent, metrics.descent, metrics.cap_height
    ));
    let widths: String = font.used.keys().map(|glyph| format!("{glyph}[{:.0}]", font.width(*glyph))).collect();
    let descendant = file.add(format!(
        "<</Type/Font/Subtype/CIDFontType2/BaseFont/{name}/CIDSystemInfo<</Registry(Adobe)/Ordering(Identity)/Supplement 0>>/FontDescriptor {descriptor} 0 R/CIDToGIDMap/Identity/W[{widths}]>>"
    ));
    // Which letter each shape is, so that text can be searched and copied.
    let mut map = String::from("/CIDInit/ProcSet findresource begin 12 dict begin begincmap/CIDSystemInfo<</Registry(Adobe)/Ordering(UCS)/Supplement 0>>def/CMapName/Adobe-Identity-UCS def/CMapType 2 def\n1 begincodespacerange<0000><ffff>endcodespacerange\n");
    let used: Vec<_> = font.used.iter().collect();
    for chunk in used.chunks(100) {
        let _ = writeln!(map, "{} beginbfchar", chunk.len());
        for (glyph, letter) in chunk {
            let mut units = [0; 2];
            let text: String = letter.encode_utf16(&mut units).iter().map(|unit| format!("{unit:04x}")).collect();
            let _ = writeln!(map, "<{glyph:04x}><{text}>");
        }
        map.push_str("endbfchar\n");
    }
    map.push_str("endcmap CMapName currentdict/CMap defineresource pop end end");
    let unicode = file.add_stream("", map.as_bytes(), true)?;
    Ok(file.add(format!(
        "<</Type/Font/Subtype/Type0/BaseFont/{name}/Encoding/Identity-H/DescendantFonts[{descendant} 0 R]/ToUnicode {unicode} 0 R>>"
    )))
}

fn add_picture(file: &mut Objects, picture: &Picture) -> Result<usize, String> {
    let (width, height) = (picture.width, picture.height);
    let size = format!("/Type/XObject/Subtype/Image/Width {width}/Height {height}/BitsPerComponent 8");
    if picture.jpeg {
        let space = match jpeg_channels(&picture.bytes) {
            Some(1) => "/DeviceGray",
            // Programs store the four printing colors of a JPEG inverted.
            Some(4) => "/DeviceCMYK/Decode[1 0 1 0 1 0 1 0]",
            _ => "/DeviceRGB",
        };
        return file.add_stream(&format!("{size}/ColorSpace{space}/Filter/DCTDecode"), &picture.bytes, false);
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err("A picture has too many pixels for a PDF".into());
    }
    let broken = |e: png::DecodingError| format!("A picture could not be read: {e}");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&picture.bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    decoder.set_limits(png::Limits {
        bytes: MAX_PIXELS as usize * 4,
    });
    let mut reader = decoder.read_info().map_err(broken)?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("A picture is too large")?];
    let frame = reader.next_frame(&mut pixels).map_err(broken)?;
    pixels.truncate(frame.buffer_size());
    let channels = frame.color_type.samples();
    let colors = if channels > 2 { 3 } else { 1 };
    let mut mask = String::new();
    if channels != colors {
        let alpha: Vec<u8> = pixels.chunks_exact(channels).map(|pixel| pixel[colors]).collect();
        if alpha.iter().any(|value| *value != 255) {
            let id = file.add_stream(&format!("{size}/ColorSpace/DeviceGray"), &alpha, true)?;
            mask = format!("/SMask {id} 0 R");
        }
        pixels = pixels.chunks_exact(channels).flat_map(|pixel| &pixel[..colors]).copied().collect();
    }
    let space = if colors == 3 { "/DeviceRGB" } else { "/DeviceGray" };
    file.add_stream(&format!("{size}/ColorSpace{space}{mask}"), &pixels, true)
}

/// The headings as bookmarks. Gives the entry for the catalog.
fn add_outline(file: &mut Objects, bookmarks: &[Bookmark], pages: &[usize]) -> String {
    if bookmarks.len() < 2 {
        return String::new();
    }
    let root = file.reserve();
    let ids: Vec<usize> = bookmarks.iter().map(|_| file.reserve()).collect();
    // The heading each one stands under.
    let mut parents: Vec<Option<usize>> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for (at, bookmark) in bookmarks.iter().enumerate() {
        while open.last().is_some_and(|last| bookmarks[*last].level >= bookmark.level) {
            open.pop();
        }
        parents.push(open.last().copied());
        open.push(at);
    }
    let mut by_parent: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (at, parent) in parents.iter().enumerate() {
        by_parent.entry(*parent).or_default().push(at);
    }
    let ends = |list: &[usize]| format!("/First {} 0 R/Last {} 0 R", ids[list[0]], ids[list[list.len() - 1]]);
    for list in by_parent.values() {
        for (place, at) in list.iter().enumerate() {
            let bookmark = &bookmarks[*at];
            let mut body = format!(
                "<</Title{}/Parent {} 0 R/Dest[{} 0 R/XYZ null {:.2} null]",
                text_string(&bookmark.title),
                parents[*at].map_or(root, |parent| ids[parent]),
                pages[bookmark.page.min(pages.len() - 1)],
                PAGE_HEIGHT - bookmark.top + 6.0
            );
            if place > 0 {
                let _ = write!(body, "/Prev {} 0 R", ids[list[place - 1]]);
            }
            if let Some(next) = list.get(place + 1) {
                let _ = write!(body, "/Next {} 0 R", ids[*next]);
            }
            if let Some(inner) = by_parent.get(&Some(*at)) {
                // A negative count keeps the entries below closed.
                let _ = write!(body, "{}/Count -{}", ends(inner), inner.len());
            }
            body.push_str(">>");
            file.set(ids[*at], body);
        }
    }
    let top = &by_parent[&None];
    file.set(root, format!("<</Type/Outlines{}/Count {}>>", ends(top), top.len()));
    format!("/Outlines {root} 0 R")
}
