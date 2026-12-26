//! The container of `.docx`, `.xlsx` and `.pptx`: a ZIP file of XML parts.
//!
//! `flate2` compresses and checksums, so this needs no ZIP library. The parts
//! are small, which is why there is no ZIP64, and every entry carries the same
//! fixed date, so equal input gives an equal file.

use std::io::Write;

use flate2::{write::DeflateEncoder, Compression, Crc};

/// 1980-01-01, the first day a ZIP entry can name.
const DOS_DATE: u16 = 0x0021;

#[derive(Default)]
pub(super) struct Package {
    bytes: Vec<u8>,
    directory: Vec<u8>,
    entries: u16,
}

impl Package {
    pub fn add_xml(&mut self, name: &str, body: &str) -> Result<(), String> {
        let xml = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{body}");
        self.add(name, xml.as_bytes(), true)
    }

    /// `compress` is off for pictures, which are compressed already.
    pub fn add(&mut self, name: &str, data: &[u8], compress: bool) -> Result<(), String> {
        let too_large = || "The document is too large".to_string();
        let mut crc = Crc::new();
        crc.update(data);
        let packed = if compress {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder
                .write_all(data)
                .and_then(|()| encoder.finish())
                .map_err(|e| format!("Could not compress the document: {e}"))?
        } else {
            data.to_vec()
        };
        let offset = u32::try_from(self.bytes.len()).map_err(|_| too_large())?;
        let packed_size = u32::try_from(packed.len()).map_err(|_| too_large())?;
        let size = u32::try_from(data.len()).map_err(|_| too_large())?;
        self.entries = self.entries.checked_add(1).ok_or_else(too_large)?;

        // The fields the local header and the directory share.
        let mut shared = Vec::with_capacity(26);
        shared.extend(20u16.to_le_bytes()); // version needed
        shared.extend(0x0800u16.to_le_bytes()); // names are UTF-8
        shared.extend((if compress { 8u16 } else { 0 }).to_le_bytes());
        shared.extend(0u16.to_le_bytes()); // time
        shared.extend(DOS_DATE.to_le_bytes());
        shared.extend(crc.sum().to_le_bytes());
        shared.extend(packed_size.to_le_bytes());
        shared.extend(size.to_le_bytes());
        shared.extend((name.len() as u16).to_le_bytes());
        shared.extend(0u16.to_le_bytes()); // extra field

        self.bytes.extend(b"PK\x03\x04");
        self.bytes.extend(&shared);
        self.bytes.extend(name.as_bytes());
        self.bytes.extend(packed);

        self.directory.extend(b"PK\x01\x02");
        self.directory.extend(20u16.to_le_bytes()); // made by
        self.directory.extend(&shared);
        self.directory.extend([0u8; 10]); // comment, disk, attributes
        self.directory.extend(offset.to_le_bytes());
        self.directory.extend(name.as_bytes());
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<u8>, String> {
        let offset = u32::try_from(self.bytes.len())
            .map_err(|_| "The document is too large".to_string())?;
        let length = self.directory.len() as u32;
        self.bytes.append(&mut self.directory);
        self.bytes.extend(b"PK\x05\x06\0\0\0\0");
        self.bytes.extend(self.entries.to_le_bytes());
        self.bytes.extend(self.entries.to_le_bytes());
        self.bytes.extend(length.to_le_bytes());
        self.bytes.extend(offset.to_le_bytes());
        self.bytes.extend(0u16.to_le_bytes());
        Ok(self.bytes)
    }
}

/// Text for an XML element or attribute. Characters XML 1.0 does not allow at
/// all, such as most control characters, are left out: one of them would make
/// the whole document unreadable.
pub(super) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\u{9}' | '\u{a}' | '\u{d}' => out.push(c),
            c if (c as u32) < 0x20 || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

pub(super) const RELATIONSHIPS: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships";
pub(super) const OFFICE_RELATIONSHIPS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The relationships of one part: what `rId1`, `rId2`, … in it stand for.
#[derive(Default)]
pub(super) struct Relationships {
    items: Vec<(String, String, bool)>,
}

impl Relationships {
    /// Returns the id. The same target gets the same id again.
    pub fn add(&mut self, kind: &str, target: &str) -> String {
        self.insert(kind, target, false)
    }

    pub fn add_link(&mut self, url: &str) -> String {
        self.insert("hyperlink", url, true)
    }

    fn insert(&mut self, kind: &str, target: &str, external: bool) -> String {
        let item = (kind.to_string(), target.to_string(), external);
        let index = match self.items.iter().position(|existing| *existing == item) {
            Some(index) => index,
            None => {
                self.items.push(item);
                self.items.len() - 1
            }
        };
        format!("rId{}", index + 1)
    }

    pub fn to_xml(&self) -> String {
        let mut out = format!("<Relationships xmlns=\"{RELATIONSHIPS}\">");
        for (index, (kind, target, external)) in self.items.iter().enumerate() {
            out.push_str(&format!(
                "<Relationship Id=\"rId{}\" Type=\"{OFFICE_RELATIONSHIPS}/{kind}\" Target=\"{}\"{}/>",
                index + 1,
                escape(target),
                if *external { " TargetMode=\"External\"" } else { "" }
            ));
        }
        out.push_str("</Relationships>");
        out
    }
}

/// `[Content_Types].xml`: the type of every part. Pictures go by extension.
pub(super) fn content_types(overrides: &[(String, &str)]) -> String {
    let mut out = String::from(
        "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Default Extension=\"png\" ContentType=\"image/png\"/>\
         <Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/>",
    );
    for (part, kind) in overrides {
        out.push_str(&format!(
            "<Override PartName=\"{}\" ContentType=\"{kind}\"/>",
            escape(part)
        ));
    }
    out.push_str("</Types>");
    out
}

/// Adds what every Office file has: the relationship to its main part and the
/// document properties, which name the title and the program.
pub(super) fn add_root(
    package: &mut Package,
    main_part: &str,
    title: &str,
    types: &mut Vec<(String, &'static str)>,
) -> Result<(), String> {
    package.add_xml(
        "_rels/.rels",
        &format!(
            "<Relationships xmlns=\"{RELATIONSHIPS}\">\
             <Relationship Id=\"rId1\" Type=\"{OFFICE_RELATIONSHIPS}/officeDocument\" Target=\"{main_part}\"/>\
             <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
             <Relationship Id=\"rId3\" Type=\"{OFFICE_RELATIONSHIPS}/extended-properties\" Target=\"docProps/app.xml\"/>\
             </Relationships>"
        ),
    )?;
    package.add_xml(
        "docProps/core.xml",
        &format!(
            "<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>",
            escape(title)
        ),
    )?;
    package.add_xml(
        "docProps/app.xml",
        "<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>Little Monkey</Application></Properties>",
    )?;
    types.push((
        "/docProps/core.xml".into(),
        "application/vnd.openxmlformats-package.core-properties+xml",
    ));
    types.push((
        "/docProps/app.xml".into(),
        "application/vnd.openxmlformats-officedocument.extended-properties+xml",
    ));
    Ok(())
}
