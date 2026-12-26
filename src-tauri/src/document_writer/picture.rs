//! Pictures a document shows: PNG and JPEG files from the workspace.

use std::collections::HashMap;

use super::markdown::{Block, Inline};

pub(super) struct Picture {
    pub bytes: Vec<u8>,
    pub jpeg: bool,
    pub width: u32,
    pub height: u32,
}

impl Picture {
    fn read(bytes: Vec<u8>) -> Option<Self> {
        let (jpeg, (width, height)) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            (false, png_size(&bytes)?)
        } else if bytes.starts_with(&[0xff, 0xd8]) {
            (true, jpeg_size(&bytes)?)
        } else {
            return None;
        };
        (width > 0 && height > 0).then_some(Self {
            bytes,
            jpeg,
            width,
            height,
        })
    }

    pub fn extension(&self) -> &'static str {
        if self.jpeg {
            "jpeg"
        } else {
            "png"
        }
    }

    /// The largest size that fits the space and keeps the shape. A picture is
    /// never drawn larger than it is at 96 dots per inch. All in the same unit,
    /// of which `per_inch` make an inch.
    pub fn fit(&self, max_width: f64, max_height: f64, per_inch: f64) -> (f64, f64) {
        let width = f64::from(self.width) * per_inch / 96.0;
        let height = f64::from(self.height) * per_inch / 96.0;
        let scale = (max_width / width).min(max_height / height).min(1.0);
        (width * scale, height * scale)
    }
}

fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let at = |offset: usize| {
        Some(u32::from_be_bytes(
            bytes.get(offset..offset + 4)?.try_into().ok()?,
        ))
    };
    (bytes.get(12..16)? == b"IHDR").then_some((at(16)?, at(20)?))
}

fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        match marker {
            0xff => at += 1,
            0x01 | 0xd0..=0xd8 => at += 2,
            // The frame header, whatever way the picture is coded.
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                let two = |offset: usize| {
                    Some(u32::from(u16::from_be_bytes(
                        bytes.get(offset..offset + 2)?.try_into().ok()?,
                    )))
                };
                return Some((two(at + 7)?, two(at + 5)?));
            }
            _ => {
                let length = u16::from_be_bytes(bytes.get(at + 2..at + 4)?.try_into().ok()?);
                at += 2 + usize::from(length);
            }
        }
    }
}

/// Number of color channels of a JPEG file: 1, 3 or 4.
pub(super) fn jpeg_channels(bytes: &[u8]) -> Option<u8> {
    let mut at = 2;
    loop {
        let marker = *bytes.get(at + 1)?;
        match marker {
            0xff => at += 1,
            0x01 | 0xd0..=0xd8 => at += 2,
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                return bytes.get(at + 9).copied()
            }
            _ => {
                let length = u16::from_be_bytes(bytes.get(at + 2..at + 4)?.try_into().ok()?);
                at += 2 + usize::from(length);
            }
        }
    }
}

const MAX_PICTURES_BYTES: usize = 100 * 1024 * 1024;

/// Every picture of a document, read once however often it is used.
#[derive(Default)]
pub(super) struct Pictures {
    items: Vec<Picture>,
    by_source: HashMap<String, usize>,
}

impl Pictures {
    /// `load` reads a file of the workspace. A picture on the web is not
    /// fetched: the document shows its description and links to it.
    pub fn load(
        blocks: &[Block],
        load: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Self, String> {
        let mut sources = Vec::new();
        collect(blocks, &mut sources);
        let mut pictures = Self::default();
        let mut total = 0;
        for source in sources {
            if is_on_the_web(&source) || pictures.by_source.contains_key(&source) {
                continue;
            }
            let bytes = load(&source).map_err(|e| format!("Could not add the picture '{source}': {e}"))?;
            total += bytes.len();
            if total > MAX_PICTURES_BYTES {
                return Err("The pictures of this document are larger than 100 MB together".into());
            }
            let picture = Picture::read(bytes)
                .ok_or_else(|| format!("Could not add the picture '{source}': only PNG and JPEG files work"))?;
            pictures.by_source.insert(source, pictures.items.len());
            pictures.items.push(picture);
        }
        Ok(pictures)
    }

    pub fn get(&self, source: &str) -> Option<(usize, &Picture)> {
        let index = *self.by_source.get(source)?;
        Some((index, &self.items[index]))
    }

    pub fn iter(&self) -> impl Iterator<Item = &Picture> {
        self.items.iter()
    }
}

pub(super) fn is_on_the_web(source: &str) -> bool {
    source.contains("://") || source.starts_with("data:")
}

fn collect(blocks: &[Block], sources: &mut Vec<String>) {
    fn from_text(text: &[Inline], sources: &mut Vec<String>) {
        for inline in text {
            if let Inline::Picture { source, .. } = inline {
                sources.push(source.clone());
            }
        }
    }
    for block in blocks {
        match block {
            Block::Heading { text, .. } | Block::Paragraph(text) | Block::Item { text, .. } => from_text(text, sources),
            Block::Table { header, rows, .. } => {
                header.iter().for_each(|cell| from_text(cell, sources));
                rows.iter().flatten().for_each(|cell| from_text(cell, sources));
            }
            Block::Nested { block, .. } => collect(std::slice::from_ref(&**block), sources),
            Block::Quote(inner) => collect(inner, sources),
            Block::Code(_) | Block::Rule | Block::PageBreak => {}
        }
    }
}
