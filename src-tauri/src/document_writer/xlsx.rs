//! Excel workbooks.
//!
//! Every heading starts a sheet. Below it is a Markdown table or plain CSV.
//! Numbers, dates, percentages and amounts become real values, and a cell that
//! starts with `=` becomes a formula. Excel works the formulas out when it
//! opens the file, so the file itself holds no results.

use std::collections::HashMap;

use super::formula::{self, Formula};
use super::markdown::{self, inline, plain, Align, Inline};
use super::package::{add_root, content_types, escape, Package, Relationships, OFFICE_RELATIONSHIPS};
use super::Note;

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const MAX_COLUMNS: usize = 16_384;
const MAX_ROWS: usize = 1_048_576;
const MAX_CELL_CHARS: usize = 32_767;

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
    Formula(Formula),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
struct Look {
    bold: bool,
    header: bool,
    wrap: bool,
    /// "right" or "center" where the table asks for it.
    align: &'static str,
    format: String,
}

struct Row {
    cells: Vec<(Value, Look)>,
}

struct Sheet {
    name: String,
    rows: Vec<Row>,
    /// The first row names the columns, so it stays in sight.
    has_header: bool,
}

pub(super) struct Workbook {
    sheets: Vec<Sheet>,
    pub notes: Vec<Note>,
}

impl Workbook {
    pub fn read(source: &str) -> Result<Self, String> {
        let source = source.replace("\r\n", "\n");
        let mut sections: Vec<(Option<String>, Vec<&str>)> = vec![(None, Vec::new())];
        for line in source.lines() {
            let level = line.bytes().take_while(|b| *b == b'#').count();
            if (1..=6).contains(&level) && line[level..].starts_with(' ') {
                sections.push((Some(plain(&inline(line[level..].trim()))), Vec::new()));
            } else {
                sections.last_mut().expect("never empty").1.push(line);
            }
        }
        let mut workbook = Self {
            sheets: Vec::new(),
            notes: Vec::new(),
        };
        for (name, lines) in sections {
            let (rows, has_header) = read_rows(&lines, &mut workbook.notes);
            if rows.is_empty() {
                continue;
            }
            if rows.len() > MAX_ROWS || rows.iter().any(|row| row.cells.len() > MAX_COLUMNS) {
                return Err("The table has more rows or columns than Excel can hold".into());
            }
            let name = workbook.sheet_name(name.as_deref().unwrap_or("Sheet1"));
            workbook.sheets.push(Sheet {
                name,
                rows,
                has_header,
            });
        }
        if workbook.sheets.is_empty() {
            return Err("There is no table in the content. Write a Markdown table or CSV, with a line '# Name' above it for each sheet".into());
        }
        Ok(workbook)
    }

    pub fn sheet_count(&self) -> usize {
        self.sheets.len()
    }

    /// A name Excel accepts: at most 31 characters, without some signs, and
    /// different from the other sheets.
    fn sheet_name(&self, wanted: &str) -> String {
        let clean: String = wanted
            .chars()
            .map(|c| if matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\') || c.is_control() { ' ' } else { c })
            .collect();
        let clean = clean.trim().trim_matches('\'').trim();
        let clean = if clean.is_empty() || clean.eq_ignore_ascii_case("history") {
            format!("Sheet{}", self.sheets.len() + 1)
        } else {
            clean.to_string()
        };
        let mut name = utf16_prefix(&clean, 31);
        let mut number = 2;
        while self.sheets.iter().any(|sheet| sheet.name.to_lowercase() == name.to_lowercase()) {
            let ending = format!(" ({number})");
            name = format!("{}{ending}", utf16_prefix(&clean, 31 - ending.len()));
            number += 1;
        }
        name
    }

    pub fn write(&self, title: &str) -> Result<Vec<u8>, String> {
        let mut strings = Strings::default();
        let mut looks = Looks::default();
        let mut package = Package::default();
        let mut relationships = Relationships::default();
        let mut types = vec![("/xl/workbook.xml".to_string(), "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml")];
        let mut list = String::new();
        for (index, sheet) in self.sheets.iter().enumerate() {
            let number = index + 1;
            let id = relationships.add("worksheet", &format!("worksheets/sheet{number}.xml"));
            list.push_str(&format!("<sheet name=\"{}\" sheetId=\"{number}\" r:id=\"{id}\"/>", escape(&sheet.name)));
            types.push((format!("/xl/worksheets/sheet{number}.xml"), "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"));
            package.add_xml(&format!("xl/worksheets/sheet{number}.xml"), &sheet.to_xml(index == 0, &mut strings, &mut looks))?;
        }
        relationships.add("styles", "styles.xml");
        relationships.add("sharedStrings", "sharedStrings.xml");
        types.push(("/xl/styles.xml".into(), "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"));
        types.push(("/xl/sharedStrings.xml".into(), "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"));
        package.add_xml(
            "xl/workbook.xml",
            &format!("<workbook xmlns=\"{MAIN}\" xmlns:r=\"{OFFICE_RELATIONSHIPS}\"><sheets>{list}</sheets><calcPr calcId=\"191029\" fullCalcOnLoad=\"1\"/></workbook>"),
        )?;
        package.add_xml("xl/_rels/workbook.xml.rels", &relationships.to_xml())?;
        package.add_xml("xl/styles.xml", &looks.to_xml())?;
        package.add_xml("xl/sharedStrings.xml", &strings.to_xml())?;
        add_root(&mut package, "xl/workbook.xml", title, &mut types)?;
        package.add_xml("[Content_Types].xml", &content_types(&types))?;
        package.finish()
    }
}

fn utf16_prefix(text: &str, limit: usize) -> String {
    let mut length = 0;
    text.chars()
        .take_while(|c| {
            length += c.len_utf16();
            length <= limit
        })
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// The rows of one sheet. Text around Markdown tables gets a row of its own.
fn read_rows(lines: &[&str], notes: &mut Vec<Note>) -> (Vec<Row>, bool) {
    let has_table = (0..lines.len()).any(|at| markdown::raw_table(lines, at).is_some());
    let mut rows = Vec::new();
    if !has_table {
        let text = lines.join("\n");
        let text = text.trim_matches('\n');
        // A model often puts CSV in a code block.
        let text = match text.strip_prefix("```") {
            Some(rest) => rest.split_once('\n').map_or("", |(_, rest)| rest).trim_end().trim_end_matches("```"),
            None => text,
        };
        for (at, record) in csv(text).into_iter().enumerate() {
            rows.push(Row {
                cells: record.iter().map(|cell| cell_value(cell, cell, at == 0, false, notes)).collect(),
            });
        }
        let has_header = rows.len() > 1 && rows[0].cells.iter().all(|(value, _)| matches!(value, Value::Text(_)));
        if !has_header {
            rows.iter_mut().take(1).flat_map(|row| &mut row.cells).for_each(|(_, look)| look.header = false);
        }
        format_totals(&mut rows);
        return (rows, has_header);
    }
    let mut at = 0;
    let mut has_header = false;
    while at < lines.len() {
        if let Some((align, table, next)) = markdown::raw_table(lines, at) {
            if rows.is_empty() {
                has_header = true;
            } else {
                rows.push(Row { cells: Vec::new() });
            }
            let first = rows.len();
            for (index, row) in table.iter().enumerate() {
                let cells = row.iter().zip(&align).map(|(cell, align)| {
                    let text = inline(cell);
                    let bold = !text.is_empty()
                        && text.iter().all(|part| matches!(part, Inline::Text { style, .. } if style.bold));
                    let (value, mut look) = cell_value(cell, &plain(&text), index == 0, bold, notes);
                    look.align = match align {
                        Align::Left => "",
                        Align::Center => "center",
                        Align::Right => "right",
                    };
                    (value, look)
                });
                rows.push(Row { cells: cells.collect() });
            }
            format_totals(&mut rows[first..]);
            at = next;
        } else {
            let text = lines[at].trim();
            if !text.is_empty() && !text.starts_with("```") && !markdown::is_rule(text) {
                if rows.last().is_some_and(|row| row.cells.len() > 1) {
                    rows.push(Row { cells: Vec::new() });
                }
                rows.push(Row {
                    cells: vec![(Value::Text(plain(&inline(text))), Look::default())],
                });
            }
            at += 1;
        }
    }
    (rows, has_header)
}

/// The sum of amounts is an amount, and the latest of some dates a date. Excel
/// does not see that in a file, so such a formula takes the format above it.
fn format_totals(rows: &mut [Row]) {
    const SAME_KIND: &[&str] = &["SUM", "AVERAGE", "MIN", "MAX", "MEDIAN", "SUBTOTAL", "SUMIF", "AVERAGEIF", "SUMIFS", "AVERAGEIFS", "ROUND"];
    for at in 1..rows.len() {
        for column in 0..rows[at].cells.len() {
            let Value::Formula(formula) = &rows[at].cells[column].0 else {
                continue;
            };
            if !SAME_KIND.contains(&formula.text.split('(').next().unwrap_or_default()) {
                continue;
            }
            let above: Vec<&str> = rows[..at]
                .iter()
                .rev()
                .filter_map(|row| row.cells.get(column))
                .filter(|(value, _)| matches!(value, Value::Number(_)))
                .map(|(_, look)| look.format.as_str())
                .collect();
            let format = match above.first().copied().unwrap_or_default() {
                nearest if nearest.contains('y') || above.iter().all(|format| *format == nearest) => nearest,
                nearest if nearest.contains('%') => "0.0%",
                _ if above.iter().any(|format| format.contains(".0")) => "#,##0.00",
                _ => "#,##0",
            };
            rows[at].cells[column].1.format = format.to_string();
        }
    }
}

/// Comma, semicolon or tab, whichever the first line has most of.
fn csv(text: &str) -> Vec<Vec<String>> {
    let first = text.lines().next().unwrap_or_default();
    let separator = [',', ';', '\t']
        .into_iter()
        .max_by_key(|mark| (first.matches(*mark).count(), *mark == ','))
        .unwrap_or(',');
    let mut rows = vec![vec![String::new()]];
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let row = rows.last_mut().expect("never empty");
        let cell = row.last_mut().expect("never empty");
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            '\n' if !quoted => rows.push(vec![String::new()]),
            c if c == separator && !quoted => row.push(String::new()),
            c => cell.push(c),
        }
    }
    while rows.last().is_some_and(|row| row.iter().all(|cell| cell.trim().is_empty())) {
        rows.pop();
    }
    rows
}

/// `raw` is what was written and `text` the same without Markdown marks, which
/// would otherwise eat the `*` of a formula.
fn cell_value(raw: &str, text: &str, header: bool, bold: bool, notes: &mut Vec<Note>) -> (Value, Look) {
    let mut look = Look {
        bold,
        header,
        wrap: text.chars().count() > 60 || text.contains('\n'),
        ..Look::default()
    };
    let raw = raw.trim().trim_matches('*').trim_matches('`').trim();
    if raw.starts_with('=') && raw.len() > 1 && !header {
        return match formula::check(&raw[1..]) {
            Ok(formula) => {
                look.wrap = false;
                (Value::Formula(formula), look)
            }
            Err(reason) => {
                notes.push(Note::FormulaAsText {
                    formula: raw.chars().take(60).collect(),
                    reason,
                });
                (Value::Text(raw.to_string()), look)
            }
        };
    }
    let text = text.trim();
    if text.is_empty() {
        return (Value::Empty, look);
    }
    if !header {
        if let Some((value, format)) = typed(text) {
            look.format = format;
            return (value, look);
        }
    }
    (Value::Text(text.chars().take(MAX_CELL_CHARS).collect()), look)
}

/// A number, date, percentage, amount or truth value, with the format that
/// shows it the way it was written.
fn typed(text: &str) -> Option<(Value, String)> {
    match text {
        "TRUE" | "true" => return Some((Value::Bool(true), String::new())),
        "FALSE" | "false" => return Some((Value::Bool(false), String::new())),
        _ => {}
    }
    if let Some((date, format)) = date(text) {
        return Some((Value::Number(date), format.into()));
    }
    let (negative, rest) = match text.strip_prefix(['-', '−']) {
        Some(rest) => (true, rest.trim_start()),
        None => (false, text),
    };
    let sign = if negative { -1.0 } else { 1.0 };
    if let Some(number) = rest.strip_suffix('%') {
        let (value, _, decimals) = number_text(number.trim_end())?;
        return Some((Value::Number(sign * value / 100.0), format!("0{}%", fraction(decimals))));
    }
    if let Some(symbol) = rest.chars().next().filter(|c| matches!(c, '$' | '€' | '£' | '¥')) {
        let (value, grouped, decimals) = number_text(rest[symbol.len_utf8()..].trim_start())?;
        let whole = if grouped || value >= 1000.0 { "#,##0" } else { "0" };
        return Some((Value::Number(sign * value), format!("\"{symbol}\"{whole}{}", fraction(decimals))));
    }
    let (value, grouped, decimals) = number_text(rest)?;
    let format = match (grouped, decimals) {
        (true, decimals) => format!("#,##0{}", fraction(decimals)),
        // Keeps the zeros of "2.50".
        (false, decimals) if decimals > 0 && rest.ends_with('0') => format!("0{}", fraction(decimals)),
        _ => String::new(),
    };
    Some((Value::Number(sign * value), format))
}

fn fraction(decimals: usize) -> String {
    match decimals {
        0 => String::new(),
        decimals => format!(".{}", "0".repeat(decimals)),
    }
}

/// Reads "1234.5" and "1,234.5". A leading zero, as in a phone number or post
/// code, and more digits than Excel keeps both mean text.
fn number_text(text: &str) -> Option<(f64, bool, usize)> {
    let (whole, decimals) = text.split_once('.').unwrap_or((text, ""));
    if text.ends_with('.') || !decimals.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let grouped = whole.contains(',');
    let digits: String = if grouped {
        let mut groups = whole.split(',');
        let first = groups.next()?;
        if !(1..=3).contains(&first.len()) || !groups.all(|group| group.len() == 3) {
            return None;
        }
        whole.replace(',', "")
    } else {
        whole.to_string()
    };
    if digits.is_empty()
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || (digits.len() > 1 && digits.starts_with('0'))
        || digits.len() + decimals.len() > 15
    {
        return None;
    }
    let value = format!("{digits}.{decimals}0").parse().ok()?;
    Some((value, grouped, decimals.len()))
}

/// "2026-01-31", with a time or without, as Excel counts days.
fn date(text: &str) -> Option<(f64, &'static str)> {
    use chrono::{NaiveDate, NaiveDateTime, Timelike};
    let first = NaiveDate::from_ymd_opt(1900, 3, 1)?;
    // Excel takes 1900 for a leap year, so its count is only right from March.
    let days = |date: NaiveDate| (date >= first).then(|| (date - first).num_days() as f64 + 61.0);
    if text.len() == 10 {
        let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
        return Some((days(date)?, "yyyy-mm-dd"));
    }
    let text = text.replace('T', " ");
    let (time, format) = if let Ok(time) = NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M") {
        (time, "yyyy-mm-dd hh:mm")
    } else {
        (NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M:%S").ok()?, "yyyy-mm-dd hh:mm:ss")
    };
    let part = f64::from(time.num_seconds_from_midnight()) / 86_400.0;
    Some((days(time.date())? + part, format))
}

fn column_name(mut index: usize) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + (index % 26) as u8);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    name.reverse();
    String::from_utf8_lossy(&name).into_owned()
}

impl Sheet {
    fn to_xml(&self, selected: bool, strings: &mut Strings, looks: &mut Looks) -> String {
        let columns = self.rows.iter().map(|row| row.cells.len()).max().unwrap_or(1).max(1);
        let mut out = format!("<worksheet xmlns=\"{MAIN}\"><sheetPr><pageSetUpPr fitToPage=\"1\"/></sheetPr><sheetViews><sheetView workbookViewId=\"0\"");
        if selected {
            out.push_str(" tabSelected=\"1\"");
        }
        if self.has_header {
            out.push_str("><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/><selection pane=\"bottomLeft\"/></sheetView>");
        } else {
            out.push_str("/>");
        }
        out.push_str("</sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><cols>");
        for column in 0..columns {
            out.push_str(&format!(
                "<col min=\"{0}\" max=\"{0}\" width=\"{1}\" customWidth=\"1\"/>",
                column + 1,
                self.width(column)
            ));
        }
        out.push_str("</cols><sheetData>");
        for (at, row) in self.rows.iter().enumerate() {
            if row.cells.is_empty() {
                continue;
            }
            let number = at + 1;
            out.push_str(&format!("<row r=\"{number}\">"));
            for (column, (value, look)) in row.cells.iter().enumerate() {
                let place = format!("{}{number}", column_name(column));
                let style = looks.index(look);
                let start = format!("<c r=\"{place}\" s=\"{style}\"");
                out.push_str(&match value {
                    Value::Empty if style == 0 => continue,
                    Value::Empty => format!("{start}/>"),
                    Value::Text(text) => format!("{start} t=\"s\"><v>{}</v></c>", strings.index(text)),
                    Value::Number(number) => format!("{start}><v>{number}</v></c>"),
                    Value::Bool(value) => format!("{start} t=\"b\"><v>{}</v></c>", u8::from(*value)),
                    Value::Formula(formula) if formula.array => {
                        format!("{start}><f t=\"array\" ref=\"{place}\">{}</f></c>", escape(&formula.text))
                    }
                    Value::Formula(formula) => format!("{start}><f>{}</f></c>", escape(&formula.text)),
                });
            }
            out.push_str("</row>");
        }
        out.push_str("</sheetData><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/><pageSetup fitToHeight=\"0\"/></worksheet>");
        out
    }

    /// Wide enough for the text, between 9 and 60 characters. A row with a
    /// single cell is a note above a table and may run over the next columns.
    fn width(&self, column: usize) -> f64 {
        let longest = self
            .rows
            .iter()
            .filter(|row| row.cells.len() > 1 || self.rows.iter().all(|row| row.cells.len() <= 1))
            .filter_map(|row| row.cells.get(column))
            .map(|(value, look)| match value {
                Value::Text(text) => {
                    let widest = text.lines().map(text_width).max().unwrap_or(0);
                    widest + usize::from(look.header)
                }
                Value::Number(number) => format!("{number:.2}").len().max(look.format.len()) + 1,
                Value::Formula(_) => 12,
                Value::Bool(_) | Value::Empty => 0,
            })
            .max()
            .unwrap_or(0);
        longest.clamp(8, 59) as f64 + 1.5
    }
}

/// Chinese, Japanese and Korean signs take the room of two letters.
fn text_width(text: &str) -> usize {
    text.chars().map(|c| if ('\u{1100}'..'\u{ffe0}').contains(&c) && c > '\u{2e7f}' { 2 } else { 1 }).sum()
}

#[derive(Default)]
struct Strings {
    items: Vec<String>,
    index: HashMap<String, usize>,
    uses: usize,
}

impl Strings {
    fn index(&mut self, text: &str) -> usize {
        self.uses += 1;
        if let Some(index) = self.index.get(text) {
            return *index;
        }
        self.items.push(text.to_string());
        self.index.insert(text.to_string(), self.items.len() - 1);
        self.items.len() - 1
    }

    fn to_xml(&self) -> String {
        let mut out = format!("<sst xmlns=\"{MAIN}\" count=\"{}\" uniqueCount=\"{}\">", self.uses, self.items.len());
        for text in &self.items {
            let keep = if text.trim() == text { "" } else { " xml:space=\"preserve\"" };
            out.push_str(&format!("<si><t{keep}>{}</t></si>", escape(text)));
        }
        out.push_str("</sst>");
        out
    }
}

/// The cell styles in use. The first one is Excel's own default.
struct Looks {
    items: Vec<Look>,
}

impl Default for Looks {
    fn default() -> Self {
        Self {
            items: vec![Look::default()],
        }
    }
}

impl Looks {
    fn index(&mut self, look: &Look) -> usize {
        match self.items.iter().position(|item| item == look) {
            Some(index) => index,
            None => {
                self.items.push(look.clone());
                self.items.len() - 1
            }
        }
    }

    fn to_xml(&self) -> String {
        let mut formats: Vec<&str> = Vec::new();
        let mut cells = String::new();
        for look in &self.items {
            let format = if look.format.is_empty() {
                0
            } else {
                let index = formats.iter().position(|known| *known == look.format).unwrap_or_else(|| {
                    formats.push(&look.format);
                    formats.len() - 1
                });
                // Numbers below 164 belong to Excel.
                164 + index
            };
            let font = usize::from(look.bold || look.header);
            let fill = if look.header { 2 } else { 0 };
            cells.push_str(&format!(
                "<xf numFmtId=\"{format}\" fontId=\"{font}\" fillId=\"{fill}\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\" applyFont=\"1\" applyFill=\"1\" applyAlignment=\"1\"><alignment vertical=\"top\"{}{}/></xf>",
                if look.align.is_empty() { String::new() } else { format!(" horizontal=\"{}\"", look.align) },
                if look.wrap { " wrapText=\"1\"" } else { "" }
            ));
        }
        let mut out = format!("<styleSheet xmlns=\"{MAIN}\">");
        if !formats.is_empty() {
            out.push_str(&format!("<numFmts count=\"{}\">", formats.len()));
            for (index, format) in formats.iter().enumerate() {
                out.push_str(&format!("<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>", 164 + index, escape(format)));
            }
            out.push_str("</numFmts>");
        }
        out.push_str(&format!(
            "<fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font></fonts>\
             <fills count=\"3\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill><fill><patternFill patternType=\"solid\"><fgColor rgb=\"FFEDEDED\"/><bgColor indexed=\"64\"/></patternFill></fill></fills>\
             <borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>\
             <cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
             <cellXfs count=\"{}\">{cells}</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>",
            self.items.len()
        ));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(text: &str) -> Option<(f64, String)> {
        match typed(text)? {
            (Value::Number(number), format) => Some((number, format)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn values_keep_what_they_mean() {
        assert_eq!(number("12"), Some((12.0, String::new())));
        assert_eq!(number("-1,234.50"), Some((-1234.5, "#,##0.00".into())));
        assert_eq!(number("2.50"), Some((2.5, "0.00".into())));
        assert_eq!(number("12.5%"), Some((0.125, "0.0%".into())));
        assert_eq!(number("$1200"), Some((1200.0, "\"$\"#,##0".into())));
        // 2026-01-31 is day 46053 in Excel.
        assert_eq!(number("2026-01-31"), Some((46_053.0, "yyyy-mm-dd".into())));
        assert_eq!(number("2026-01-31 12:00"), Some((46_053.5, "yyyy-mm-dd hh:mm".into())));
        assert_eq!(typed("TRUE"), Some((Value::Bool(true), String::new())));
        for text in ["007", "+46701234567", "1.2.3", "1,23", "12345678901234567890", "3-4", "2026-13-01", "1e5", "NaN", "inf", ".", "-", "$", "%"] {
            assert_eq!(typed(text), None, "{text}");
        }
    }

    #[test]
    fn a_sheet_per_heading_and_names_excel_accepts() {
        let long = "x".repeat(40);
        let book = Workbook::read(&format!(
            "# Title\n\n## Q1/Q2: a\n| a | b |\n|---|---|\n| 1 | =A2*2*3 |\n\n## q1 q2  a\na,b\n1,2\n\n## {long}\n1;2\n## {long}\n3;4\n"
        ))
        .unwrap();
        let names: Vec<_> = book.sheets.iter().map(|sheet| sheet.name.as_str()).collect();
        assert_eq!(names[0], "Q1 Q2  a");
        assert_eq!(names[1], "q1 q2  a (2)");
        assert_eq!(names[2].len(), 31);
        assert!(names[3].ends_with(" (2)") && names[3].len() == 31);
        assert_eq!(
            book.sheets[0].rows[1].cells[1].0,
            Value::Formula(Formula { text: "A2*2*3".into(), array: false })
        );
        assert!(Workbook::read("# Only a heading\n").is_err());
    }

    #[test]
    fn csv_reads_quotes_and_other_separators() {
        assert_eq!(
            csv("a,\"b, \"\"c\"\"\nd\"\n1,2\n\n"),
            vec![vec!["a".to_string(), "b, \"c\"\nd".into()], vec!["1".into(), "2".into()]]
        );
        assert_eq!(csv("a;b\n1,5;2")[1], vec!["1,5", "2"]);
    }

    #[test]
    fn columns_go_on_after_z() {
        assert_eq!([0, 25, 26, 701, 702].map(column_name), ["A", "Z", "AA", "ZZ", "AAA"]);
    }
}
