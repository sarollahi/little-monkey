//! Fonts of this computer, for the letters the built-in PDF fonts lack.
//!
//! Only the shapes a document uses go into the file. Fonts with TrueType
//! outlines work; the others (`CFF`) would have to be embedded whole, which for
//! a Chinese font means 20 MB, so they are passed over.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use ttf_parser::{Face, GlyphId, Tag};

pub(super) struct Font {
    data: Vec<u8>,
    index: u32,
    pub name: String,
    units: f64,
    /// The glyphs in use and the letter each of them shows.
    pub used: BTreeMap<u16, char>,
}

/// What a PDF says about a font, in thousandths of the font size.
pub(super) struct Metrics {
    pub ascent: i32,
    pub descent: i32,
    pub cap_height: i32,
    pub bounds: [i32; 4],
    pub slant: i32,
}

impl Font {
    fn open(path: &Path, index: u32) -> Option<Self> {
        let data = std::fs::read(path).ok()?;
        let face = Face::parse(&data, index).ok()?;
        let has_outlines = face.raw_face().table(Tag::from_bytes(b"glyf")).is_some()
            && face.raw_face().table(Tag::from_bytes(b"loca")).is_some();
        if !has_outlines || face.is_variable() || !allows_embedding(&face) {
            return None;
        }
        let units = f64::from(face.units_per_em());
        let name = face
            .names()
            .into_iter()
            .filter(|name| name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
            .find_map(|name| name.to_string())
            .unwrap_or_else(|| "Font".into());
        let name = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        Some(Self {
            index,
            name,
            units,
            used: BTreeMap::new(),
            data,
        })
    }

    fn face(&self) -> Face<'_> {
        Face::parse(&self.data, self.index).expect("was parsed when it was opened")
    }

    /// The glyph for a letter and its width.
    fn glyph(&self, letter: char) -> Option<(u16, f64)> {
        let face = self.face();
        let glyph = face.glyph_index(letter).filter(|glyph| glyph.0 != 0)?;
        // A color emoji font knows the letter but has no outline for it.
        let drawn = face.glyph_bounding_box(glyph).is_some() || letter.is_whitespace();
        let width = f64::from(face.glyph_hor_advance(glyph)?) * 1000.0 / self.units;
        drawn.then_some((glyph.0, width))
    }

    pub fn width(&self, glyph: u16) -> f64 {
        f64::from(self.face().glyph_hor_advance(GlyphId(glyph)).unwrap_or(0)) * 1000.0 / self.units
    }

    pub fn metrics(&self) -> Metrics {
        let face = self.face();
        let scale = |value: i16| (f64::from(value) * 1000.0 / self.units).round() as i32;
        let bounds = face.global_bounding_box();
        Metrics {
            ascent: scale(face.ascender()),
            descent: scale(face.descender()),
            cap_height: scale(face.capital_height().unwrap_or(face.ascender())),
            bounds: [scale(bounds.x_min), scale(bounds.y_min), scale(bounds.x_max), scale(bounds.y_max)],
            slant: face.italic_angle().round() as i32,
        }
    }

    /// The font file with only the glyphs in use. Every glyph keeps its number,
    /// so the ones left out are simply empty.
    pub fn subset(&self) -> Option<Vec<u8>> {
        let face = self.face();
        let raw = face.raw_face();
        let table = |tag: &[u8; 4]| raw.table(Tag::from_bytes(tag));
        let (glyf, loca, head) = (table(b"glyf")?, table(b"loca")?, table(b"head")?);
        let long = u16_at(head, 50)? != 0;
        let count = usize::from(face.number_of_glyphs());
        let outline = |glyph: usize| {
            let offset = |at: usize| {
                if long {
                    u32_at(loca, at * 4).map(|o| o as usize)
                } else {
                    u16_at(loca, at * 2).map(|o| usize::from(o) * 2)
                }
            };
            glyf.get(offset(glyph)?..offset(glyph + 1)?)
        };
        let mut wanted: Vec<usize> = std::iter::once(0).chain(self.used.keys().map(|g| usize::from(*g))).collect();
        let mut at = 0;
        while at < wanted.len() {
            for part in parts(outline(wanted[at]).unwrap_or_default()) {
                if part < count && !wanted.contains(&part) {
                    wanted.push(part);
                }
            }
            at += 1;
        }
        wanted.sort_unstable();
        let mut new_glyf = Vec::new();
        let mut new_loca = Vec::with_capacity((count + 1) * 4);
        for glyph in 0..count {
            new_loca.extend((new_glyf.len() as u32).to_be_bytes());
            if wanted.binary_search(&glyph).is_ok() {
                new_glyf.extend(outline(glyph).unwrap_or_default());
                while new_glyf.len() % 4 != 0 {
                    new_glyf.push(0);
                }
            }
        }
        new_loca.extend((new_glyf.len() as u32).to_be_bytes());
        let mut new_head = head.to_vec();
        new_head.get_mut(8..12)?.fill(0);
        new_head.get_mut(50..52)?.copy_from_slice(&1u16.to_be_bytes());

        let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![(*b"glyf", new_glyf), (*b"head", new_head), (*b"loca", new_loca)];
        for tag in [b"cvt ", b"fpgm", b"hhea", b"hmtx", b"maxp", b"prep"] {
            if let Some(data) = table(tag) {
                tables.push((*tag, data.to_vec()));
            }
        }
        tables.sort_by_key(|(tag, _)| *tag);
        Some(assemble(&tables))
    }
}

/// The font says itself whether it may be put into a document.
fn allows_embedding(face: &Face<'_>) -> bool {
    !matches!(face.permissions(), Some(ttf_parser::Permissions::Restricted))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The glyphs an accented letter is put together from.
fn parts(outline: &[u8]) -> Vec<usize> {
    let mut parts = Vec::new();
    if u16_at(outline, 0).is_none_or(|contours| contours & 0x8000 == 0) {
        return parts;
    }
    let mut at = 10;
    while let (Some(flags), Some(glyph)) = (u16_at(outline, at), u16_at(outline, at + 2)) {
        parts.push(usize::from(glyph));
        at += 4 + if flags & 0x0001 != 0 { 4 } else { 2 };
        at += match flags {
            f if f & 0x0008 != 0 => 2,
            f if f & 0x0040 != 0 => 4,
            f if f & 0x0080 != 0 => 8,
            _ => 0,
        };
        if flags & 0x0020 == 0 {
            break;
        }
    }
    parts
}

fn assemble(tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let count = tables.len() as u16;
    let power = 15 - count.leading_zeros() as u16;
    let range = (1u16 << power) * 16;
    let mut out = vec![0, 1, 0, 0];
    for value in [count, range, power, count * 16 - range] {
        out.extend(value.to_be_bytes());
    }
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in tables {
        out.extend(tag);
        let sum = data.chunks(4).fold(0u32, |sum, chunk| {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            sum.wrapping_add(u32::from_be_bytes(word))
        });
        out.extend(sum.to_be_bytes());
        out.extend((offset as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// The fonts a document needed so far, and the files to look in for more.
pub(super) struct Fonts {
    pub open: Vec<Font>,
    files: Option<Vec<PathBuf>>,
    next_file: usize,
    found: HashMap<char, Option<(usize, u16, f64)>>,
}

/// Fonts that cover many alphabets come first. The rest follow in any order.
const PREFERRED: &[&str] = &[
    "dejavusans.ttf", "notosans-regular.ttf", "liberationsans-regular.ttf", "arial.ttf", "arial unicode.ttf",
    "segoeui.ttf", "droidsansfallbackfull.ttf", "droidsansfallback.ttf", "wqy-microhei.ttc", "wqy-zenhei.ttc",
    "msyh.ttc", "simsun.ttc", "malgun.ttf", "msgothic.ttc", "yugothm.ttc", "meiryo.ttc", "nanumgothic.ttf",
    "seguisym.ttf", "symbola.ttf", "freesans.ttf",
];

/// Opening every font of a computer with thousands of them would take too long.
const MAX_FILES_OPENED: usize = 60;

impl Default for Fonts {
    fn default() -> Self {
        Self {
            open: Vec::new(),
            files: None,
            next_file: 0,
            found: HashMap::new(),
        }
    }
}

impl Fonts {
    /// The font, glyph and width for a letter, from any font that has it.
    pub fn find(&mut self, letter: char) -> Option<(usize, u16, f64)> {
        if let Some(found) = self.found.get(&letter) {
            return *found;
        }
        let mut found = self.in_open_fonts(letter, 0);
        while found.is_none() {
            let files = self.files.get_or_insert_with(font_files);
            let Some(path) = files.get(self.next_file).filter(|_| self.next_file < MAX_FILES_OPENED).cloned() else {
                break;
            };
            self.next_file += 1;
            let is_collection = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ttc"));
            if let Some(font) = Font::open(&path, 0) {
                self.open.push(font);
                found = self.in_open_fonts(letter, self.open.len() - 1);
            } else if is_collection {
                continue;
            }
        }
        if let Some((font, glyph, _)) = found {
            self.open[font].used.insert(glyph, letter);
        }
        self.found.insert(letter, found);
        found
    }

    fn in_open_fonts(&self, letter: char, from: usize) -> Option<(usize, u16, f64)> {
        (from..self.open.len()).find_map(|index| {
            let (glyph, width) = self.open[index].glyph(letter)?;
            Some((index, glyph, width))
        })
    }
}

fn font_files() -> Vec<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    let folders: Vec<PathBuf> = if cfg!(target_os = "macos") {
        vec![
            "/System/Library/Fonts/Supplemental".into(),
            "/System/Library/Fonts".into(),
            "/Library/Fonts".into(),
            home.join("Library/Fonts"),
        ]
    } else if cfg!(windows) {
        let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
        vec![windows.join("Fonts"), home.join("AppData\\Local\\Microsoft\\Windows\\Fonts")]
    } else {
        vec![
            "/usr/share/fonts".into(),
            "/usr/local/share/fonts".into(),
            home.join(".local/share/fonts"),
            home.join(".fonts"),
        ]
    };
    let mut files = Vec::new();
    for folder in folders {
        list_fonts(&folder, 0, &mut files);
    }
    files.sort_by_cached_key(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let rank = PREFERRED.iter().position(|known| *known == name).unwrap_or(PREFERRED.len());
        // Upright letters of normal weight before bold and slanted ones.
        let is_plain = !["bold", "italic", "oblique", "light", "black", "mono", "condensed", "narrow"]
            .iter()
            .any(|word| name.contains(word));
        (rank, !is_plain, name)
    });
    files
}

fn list_fonts(folder: &Path, depth: u8, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth < 5 {
                list_fonts(&path, depth + 1, files);
            }
        } else if path.extension().is_some_and(|e| ["ttf", "ttc"].iter().any(|known| e.eq_ignore_ascii_case(known))) {
            files.push(path);
        }
    }
}
