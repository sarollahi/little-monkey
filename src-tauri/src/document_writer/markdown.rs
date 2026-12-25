//! The Markdown a document is written from.
//!
//! This is the part of GitHub's Markdown that models use in documents:
//! headings, paragraphs, lists, tables, code, quotes, pictures and the usual
//! inline styles. It is forgiving where models are careless, for example about
//! how far a nested list is indented. What it does not know stays as text.

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Inline {
    Text { text: String, style: Style },
    Break,
    Picture { alt: String, source: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Marker {
    Bullet,
    Number(u32),
    Task(bool),
}

pub(super) type Cell = Vec<Inline>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Block {
    Heading {
        level: u8,
        text: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    /// `list` is the same for all items of one list, so that a second numbered
    /// list starts again at its own first number.
    Item {
        depth: u8,
        list: u32,
        marker: Marker,
        text: Vec<Inline>,
    },
    /// Something other than a list inside a list item.
    Nested {
        depth: u8,
        block: Box<Block>,
    },
    Code(String),
    Quote(Vec<Block>),
    Table {
        align: Vec<Align>,
        header: Vec<Cell>,
        rows: Vec<Vec<Cell>>,
    },
    Rule,
    PageBreak,
}

/// Lists and quotes deeper than this are read as text. It also bounds the
/// recursion, whatever the input is.
const MAX_DEPTH: u8 = 8;

pub(super) fn parse(source: &str) -> Vec<Block> {
    let source = source.replace("\r\n", "\n").replace('\t', "    ");
    let lines: Vec<&str> = strip_front_matter(&source).lines().collect();
    let mut lists = 0;
    blocks(&lines, 0, &mut lists)
}

/// Settings for other programs at the top of a Markdown file, between two
/// lines of `---`. A document has no use for them.
fn strip_front_matter(source: &str) -> &str {
    let Some(rest) = source.strip_prefix("---\n") else {
        return source;
    };
    let Some(end) = rest.find("\n---\n") else {
        return source;
    };
    let is_settings = rest[..end].lines().all(|line| {
        line.trim().is_empty() || line.starts_with(' ') || line.starts_with('-') || {
            line.split_once(':')
                .is_some_and(|(key, _)| !key.is_empty() && !key.contains(' '))
        }
    });
    if is_settings {
        &rest[end + 5..]
    } else {
        source
    }
}

/// The text of a block without its styles.
pub(super) fn plain(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text { text, .. } => out.push_str(text),
            Inline::Break => out.push(' '),
            Inline::Picture { alt, .. } => out.push_str(alt),
        }
    }
    out.trim().to_string()
}

/// The first heading, which names the document.
pub(super) fn title(blocks: &[Block]) -> Option<String> {
    blocks.iter().find_map(|block| match block {
        Block::Heading { text, .. } => Some(plain(text)).filter(|text| !text.is_empty()),
        _ => None,
    })
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn dedent(line: &str, by: usize) -> &str {
    &line[indent(line).min(by)..]
}

fn blocks(lines: &[&str], depth: u8, lists: &mut u32) -> Vec<Block> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        let text = line.trim();
        if text.is_empty() {
            at += 1;
        } else if let Some(fence) = fence(line) {
            let (code, next) = fenced_code(lines, at, fence);
            out.push(Block::Code(code));
            at = next;
        } else if is_page_break(text) {
            out.push(Block::PageBreak);
            at += 1;
        } else if text.starts_with("<!--") {
            // A comment is not part of the document.
            while at < lines.len() && !lines[at].contains("-->") {
                at += 1;
            }
            at += 1;
        } else if let Some((level, text)) = heading(text) {
            out.push(Block::Heading {
                level,
                text: inline(text),
            });
            at += 1;
        } else if is_rule(text) {
            out.push(Block::Rule);
            at += 1;
        } else if let Some((table, next)) = table(lines, at) {
            out.push(table);
            at = next;
        } else if text.starts_with('>') && depth < MAX_DEPTH {
            let mut inner = Vec::new();
            while at < lines.len() && lines[at].trim_start().starts_with('>') {
                let rest = &lines[at].trim_start()[1..];
                inner.push(rest.strip_prefix(' ').unwrap_or(rest));
                at += 1;
            }
            out.push(Block::Quote(blocks(&inner, depth + 1, lists)));
        } else if depth < MAX_DEPTH && list_marker(line).is_some() {
            at = list(lines, at, depth, lists, &mut out);
        } else {
            let start = at;
            at += 1;
            while at < lines.len() && !ends_paragraph(lines, at) {
                at += 1;
            }
            // `Title` over a line of `===` or `---` is a heading too.
            if at < lines.len() && at == start + 1 {
                let under = lines[at].trim();
                let level = if under.len() >= 3 && under.chars().all(|c| c == '=') {
                    Some(1)
                } else if under.len() >= 3 && under.chars().all(|c| c == '-') {
                    Some(2)
                } else {
                    None
                };
                if let Some(level) = level {
                    out.push(Block::Heading {
                        level,
                        text: inline(text),
                    });
                    at += 1;
                    continue;
                }
            }
            let joined: Vec<&str> = lines[start..at].iter().map(|l| l.trim_start()).collect();
            out.push(Block::Paragraph(inline(&joined.join("\n"))));
        }
    }
    out
}

fn ends_paragraph(lines: &[&str], at: usize) -> bool {
    let text = lines[at].trim();
    text.is_empty()
        || fence(lines[at]).is_some()
        || heading(text).is_some()
        || is_rule(text)
        || is_page_break(text)
        || text.starts_with('>')
        || (text.len() >= 3 && text.chars().all(|c| c == '='))
        // A line such as "2025. A good year" goes on with the sentence.
        || list_marker(lines[at]).is_some_and(|(marker, ..)| !matches!(marker, Marker::Number(n) if n != 1))
        || table(lines, at).is_some()
}

fn heading(text: &str) -> Option<(u8, &str)> {
    let level = text.bytes().take_while(|b| *b == b'#').count();
    let rest = &text[level..];
    if !(1..=6).contains(&level) || !rest.starts_with(' ') {
        return None;
    }
    let rest = rest.trim();
    let without_closing = rest.trim_end_matches('#');
    Some((
        level as u8,
        if without_closing.ends_with(' ') || without_closing.is_empty() {
            without_closing.trim_end()
        } else {
            rest
        },
    ))
}

pub(super) fn is_rule(text: &str) -> bool {
    let mut marks = text.chars().filter(|c| *c != ' ');
    let Some(first) = marks.next() else {
        return false;
    };
    matches!(first, '-' | '*' | '_') && marks.clone().count() >= 2 && marks.all(|c| c == first)
}

fn is_page_break(text: &str) -> bool {
    let text: String = text
        .chars()
        .filter(|c| c.is_ascii_alphabetic() || *c == '\\' || *c == '<')
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(text.as_str(), "<pagebreak" | "\\pagebreak" | "\\newpage")
}

/// The mark and length of an opening code fence, and how far it is indented.
fn fence(line: &str) -> Option<(char, usize, usize)> {
    let text = line.trim_start_matches(' ');
    let mark = text.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let length = text.chars().take_while(|c| *c == mark).count();
    (length >= 3 && !text[length..].contains('`')).then_some((mark, length, indent(line)))
}

fn fenced_code(lines: &[&str], start: usize, opening: (char, usize, usize)) -> (String, usize) {
    let (mark, length, by) = opening;
    let mut at = start + 1;
    let mut code = Vec::new();
    while at < lines.len() {
        let text = lines[at].trim();
        if text.len() >= length && text.chars().all(|c| c == mark) {
            return (code.join("\n"), at + 1);
        }
        code.push(dedent(lines[at], by));
        at += 1;
    }
    (code.join("\n"), at)
}

/// The marker, where it starts and where the text after it starts.
fn list_marker(line: &str) -> Option<(Marker, usize, usize)> {
    let start = indent(line);
    let text = &line[start..];
    let (marker, width) = if text.starts_with(['-', '*', '+', '•']) {
        (Marker::Bullet, text.chars().next()?.len_utf8())
    } else {
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=9).contains(&digits) || !text[digits..].starts_with(['.', ')']) {
            return None;
        }
        (Marker::Number(text[..digits].parse().ok()?), digits + 1)
    };
    let rest = &text[width..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    let spaces = indent(rest).clamp(1, 4);
    if marker == Marker::Bullet {
        let after = rest.trim_start();
        let done = match after.get(..3) {
            Some("[ ]") => Some(false),
            Some("[x]" | "[X]") => Some(true),
            _ => None,
        };
        if let Some(done) = done.filter(|_| after[3..].starts_with(' ')) {
            let text_at = line.len() - after.len() + 4;
            return Some((Marker::Task(done), start, text_at));
        }
    }
    Some((marker, start, (start + width + spaces).min(line.len())))
}

fn list(lines: &[&str], mut at: usize, depth: u8, lists: &mut u32, out: &mut Vec<Block>) -> usize {
    *lists += 1;
    let id = *lists;
    let Some((first, base, _)) = list_marker(lines[at]) else {
        return at;
    };
    let numbered = matches!(first, Marker::Number(_));
    while at < lines.len() {
        let Some((marker, start, text_at)) = list_marker(lines[at]) else {
            break;
        };
        if matches!(marker, Marker::Number(_)) != numbered || start > base + 1 || is_rule(lines[at].trim()) {
            break;
        }
        // Two spaces are enough to put something inside this item, even where
        // the marker is wider.
        let inside = start + 2;
        let mut item = vec![&lines[at][text_at..]];
        at += 1;
        while at < lines.len() {
            let line = lines[at];
            if line.trim().is_empty() {
                let next = lines[at..].iter().find(|l| !l.trim().is_empty());
                if next.is_none_or(|next| indent(next) < inside) {
                    break;
                }
                item.push("");
            } else if indent(line) >= inside {
                item.push(dedent(line, text_at.min(indent(line).max(inside))));
            } else if list_marker(line).is_some() || ends_paragraph(lines, at) {
                break;
            } else {
                item.push(line.trim_start());
            }
            at += 1;
        }
        let mut inner = blocks(&item, depth + 1, lists).into_iter().peekable();
        let text = match inner.next_if(|block| matches!(block, Block::Paragraph(_))) {
            Some(Block::Paragraph(text)) => text,
            _ => Vec::new(),
        };
        out.push(Block::Item {
            depth,
            list: id,
            marker,
            text,
        });
        out.extend(inner.map(|block| match block {
            Block::Item { .. } | Block::Nested { .. } => block,
            block => Block::Nested {
                depth,
                block: Box::new(block),
            },
        }));
        // Blank lines between two items of the same list.
        let mut next = at;
        while next < lines.len() && lines[next].trim().is_empty() {
            next += 1;
        }
        if next < lines.len() && list_marker(lines[next]).is_some() {
            at = next;
        }
    }
    at
}

/// The cells of one table row. A `|` in a code span or after a backslash
/// belongs to the text.
fn split_row(line: &str) -> Vec<String> {
    let text = line.trim();
    let text = text.strip_prefix('|').unwrap_or(text);
    let mut cells = vec![String::new()];
    let mut in_code = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                chars.next();
                cells.last_mut().expect("never empty").push('|');
            }
            '|' if !in_code => cells.push(String::new()),
            c => {
                if c == '`' {
                    in_code = !in_code;
                }
                cells.last_mut().expect("never empty").push(c);
            }
        }
    }
    if text.ends_with('|') && cells.len() > 1 {
        cells.pop();
    }
    cells.iter().map(|cell| cell.trim().to_string()).collect()
}

fn alignments(line: &str) -> Option<Vec<Align>> {
    if !line.contains('-') || !line.contains(['|', ':']) {
        return None;
    }
    split_row(line)
        .iter()
        .map(|cell| {
            let dashes = cell.trim_start_matches(':').trim_end_matches(':');
            if dashes.is_empty() || !dashes.chars().all(|c| c == '-') {
                return None;
            }
            Some(match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => Align::Center,
                (false, true) => Align::Right,
                _ => Align::Left,
            })
        })
        .collect()
}

/// The raw cells of the table that starts at `at`, header first, with the line
/// after it.
pub(super) fn raw_table(lines: &[&str], at: usize) -> Option<(Vec<Align>, Vec<Vec<String>>, usize)> {
    if !lines[at].contains('|') {
        return None;
    }
    let align = alignments(lines.get(at + 1)?)?;
    let header = split_row(lines[at]);
    if header.len() != align.len() {
        return None;
    }
    let mut rows = vec![header];
    let mut next = at + 2;
    while next < lines.len() && lines[next].contains('|') && !lines[next].trim().is_empty() {
        let mut row = split_row(lines[next]);
        row.resize(align.len(), String::new());
        rows.push(row);
        next += 1;
    }
    Some((align, rows, next))
}

fn table(lines: &[&str], at: usize) -> Option<(Block, usize)> {
    let (align, rows, next) = raw_table(lines, at)?;
    let mut rows = rows
        .iter()
        .map(|row| row.iter().map(|cell| inline(cell)).collect::<Vec<_>>());
    let header = rows.next()?;
    let rows = rows.collect();
    Some((
        Block::Table {
            align,
            header,
            rows,
        },
        next,
    ))
}

pub(super) fn inline(text: &str) -> Vec<Inline> {
    let chars: Vec<char> = text.chars().collect();
    let mut writer = InlineWriter::default();
    writer.read(&chars, &Style::default(), 0);
    writer.out
}

#[derive(Default)]
struct InlineWriter {
    out: Vec<Inline>,
}

impl InlineWriter {
    fn push(&mut self, c: char, style: &Style) {
        if let Some(Inline::Text { text, style: last }) = self.out.last_mut() {
            if last == style {
                text.push(c);
                return;
            }
        }
        self.out.push(Inline::Text {
            text: c.to_string(),
            style: style.clone(),
        });
    }

    fn push_all(&mut self, chars: &[char], style: &Style) {
        chars.iter().for_each(|c| self.push(*c, style));
    }

    fn line_break(&mut self) {
        if let Some(Inline::Text { text, .. }) = self.out.last_mut() {
            text.truncate(text.trim_end().len());
        }
        self.out.push(Inline::Break);
    }

    fn read(&mut self, chars: &[char], style: &Style, depth: u8) {
        let mut at = 0;
        while at < chars.len() {
            at += self.read_one(chars, at, style, depth);
        }
    }

    /// Reads what starts at `at` and returns how many characters it took.
    fn read_one(&mut self, chars: &[char], at: usize, style: &Style, depth: u8) -> usize {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        let nested = depth < MAX_DEPTH;
        match c {
            '\\' if next == Some('\n') => {
                self.line_break();
                return 2;
            }
            '\\' if next.is_some_and(|n| n.is_ascii_punctuation()) => {
                self.push(chars[at + 1], style);
                return 2;
            }
            '\n' => {
                if at >= 2 && chars[at - 1] == ' ' && chars[at - 2] == ' ' {
                    self.line_break();
                } else {
                    self.push(' ', style);
                }
                return 1;
            }
            '`' => {
                let run = run_length(chars, at, '`');
                if let Some(end) = closing_ticks(chars, at + run, run) {
                    let mut code = &chars[at + run..end];
                    if code.len() > 2 && code[0] == ' ' && code[code.len() - 1] == ' ' {
                        code = &code[1..code.len() - 1];
                    }
                    let style = Style {
                        code: true,
                        ..style.clone()
                    };
                    self.push_all(code, &style);
                    return end + run - at;
                }
                self.push_all(&chars[at..at + run], style);
                return run;
            }
            '!' if next == Some('[') => {
                if let Some((label, url, end)) = link(chars, at + 1) {
                    self.out.push(Inline::Picture {
                        alt: chars[label.0..label.1].iter().collect(),
                        source: url,
                    });
                    return end - at;
                }
            }
            '[' if nested => {
                if let Some((label, url, end)) = link(chars, at) {
                    let style = Style {
                        link: Some(url).filter(|url| is_safe_link(url)),
                        ..style.clone()
                    };
                    self.read(&chars[label.0..label.1], &style, depth + 1);
                    return end - at;
                }
            }
            '<' => {
                if let Some(end) = chars[at..].iter().position(|c| *c == '>') {
                    let tag: String = chars[at + 1..at + end].iter().collect();
                    if matches!(tag.trim_end_matches('/').trim(), "br" | "BR") {
                        self.line_break();
                        return end + 1;
                    }
                    if is_web_address(&tag) && !tag.contains(char::is_whitespace) {
                        let shown = tag.strip_prefix("mailto:").unwrap_or(&tag).to_string();
                        let style = Style {
                            link: Some(tag),
                            ..style.clone()
                        };
                        shown.chars().for_each(|c| self.push(c, &style));
                        return end + 1;
                    }
                }
            }
            '*' | '_' | '~' if nested => {
                let run = run_length(chars, at, c);
                if let Some((used, end)) = emphasis(chars, at, c, run) {
                    let mut style = style.clone();
                    match (c, used) {
                        ('~', _) => style.strike = true,
                        (_, 1) => style.italic = true,
                        (_, 2) => style.bold = true,
                        _ => {
                            style.bold = true;
                            style.italic = true;
                        }
                    }
                    self.read(&chars[at + used..end], &style, depth + 1);
                    return end + used - at;
                }
                self.push_all(&chars[at..at + run], style);
                return run;
            }
            '&' => {
                if let Some((decoded, length)) = entity(&chars[at..]) {
                    self.push(decoded, style);
                    return length;
                }
            }
            'h' if style.link.is_none() && (at == 0 || !chars[at - 1].is_alphanumeric()) => {
                let end = address_end(chars, at);
                let url: String = chars[at..end].iter().collect();
                if url.len() > 9 && is_web_address(&url) {
                    let style = Style {
                        link: Some(url),
                        ..style.clone()
                    };
                    self.push_all(&chars[at..end], &style);
                    return end - at;
                }
            }
            _ => {}
        }
        self.push(c, style);
        1
    }
}

fn run_length(chars: &[char], at: usize, mark: char) -> usize {
    chars[at..].iter().take_while(|c| **c == mark).count()
}

fn closing_ticks(chars: &[char], mut at: usize, length: usize) -> Option<usize> {
    while at < chars.len() {
        if chars[at] == '`' {
            let run = run_length(chars, at, '`');
            if run == length {
                return Some(at);
            }
            at += run;
        } else {
            at += 1;
        }
    }
    None
}

/// Where the text of `[text](address)` starts and ends, its address, and where
/// the whole thing ends.
fn link(chars: &[char], at: usize) -> Option<((usize, usize), String, usize)> {
    let mut depth = 0;
    let mut close = at;
    loop {
        match chars.get(close)? {
            '\\' => close += 1,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        close += 1;
    }
    if chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let mut depth = 0;
    let mut end = close + 1;
    loop {
        match chars.get(end)? {
            '\n' => return None,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        end += 1;
    }
    let target: String = chars[close + 2..end].iter().collect();
    let target = target.trim();
    // `address "title"`: the title is not shown.
    let address = match target.strip_prefix('<').and_then(|t| t.split_once('>')) {
        Some((address, _)) => address,
        None => match target.find([' ', '\n']) {
            Some(space) if target[space..].trim_start().starts_with(['"', '\'']) => &target[..space],
            _ => target,
        },
    };
    Some(((at + 1, close), address.to_string(), end + 1))
}

/// How many marks open an emphasis at `at`, and where its closing marks start.
fn emphasis(chars: &[char], at: usize, mark: char, run: usize) -> Option<(usize, usize)> {
    let after = chars.get(at + run)?;
    if after.is_whitespace() || (mark == '~' && run != 2) {
        return None;
    }
    if mark == '_' && at > 0 && chars[at - 1].is_alphanumeric() {
        return None;
    }
    let wanted = run.min(3);
    let mut lengths: Vec<usize> = (1..=wanted).rev().collect();
    if mark == '~' {
        lengths = vec![2];
    }
    for used in lengths {
        let mut end = at + run;
        while end < chars.len() {
            match chars[end] {
                '\\' => end += 2,
                '`' => {
                    let ticks = run_length(chars, end, '`');
                    end = closing_ticks(chars, end + ticks, ticks).unwrap_or(end) + ticks;
                }
                c if c == mark => {
                    let length = run_length(chars, end, mark);
                    let closes = !chars[end - 1].is_whitespace()
                        && (mark != '_' || !chars.get(end + length).is_some_and(|c| c.is_alphanumeric()));
                    if closes && (length == used || length == 3 || length > 3) && length >= used {
                        // `**bold *both***`: the inner marks come first.
                        return Some((used, end + length - used));
                    }
                    end += length;
                }
                _ => end += 1,
            }
        }
    }
    None
}

fn entity(chars: &[char]) -> Option<(char, usize)> {
    let end = chars.iter().take(10).position(|c| *c == ';')?;
    let name: String = chars[1..end].iter().collect();
    let decoded = match name.as_str() {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "euro" => '€',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        name => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)?
        }
    };
    Some((decoded, end + 1))
}

fn address_end(chars: &[char], at: usize) -> usize {
    let mut end = at;
    while end < chars.len() && !chars[end].is_whitespace() && !matches!(chars[end], '<' | '>' | '"' | '|' | '*' | '`') {
        end += 1;
    }
    // Punctuation at the end belongs to the sentence, and so does a bracket
    // that was opened before the address.
    while end > at {
        let last = chars[end - 1];
        let unmatched = last == ')'
            && chars[at..end].iter().filter(|c| **c == ')').count()
                > chars[at..end].iter().filter(|c| **c == '(').count();
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'') || unmatched {
            end -= 1;
        } else {
            break;
        }
    }
    end
}

fn is_web_address(url: &str) -> bool {
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| url.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)))
}

/// Only addresses a reader expects behind a link. A `file:` or script address
/// from untrusted text must not end up in a document people pass on.
fn is_safe_link(url: &str) -> bool {
    is_web_address(url) && !url.chars().any(|c| c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Inline {
        Inline::Text {
            text: text.into(),
            style: Style::default(),
        }
    }

    fn styled(text: &str, change: impl Fn(&mut Style)) -> Inline {
        let mut style = Style::default();
        change(&mut style);
        Inline::Text {
            text: text.into(),
            style,
        }
    }

    #[test]
    fn inline_styles_nest_and_unfinished_ones_stay_text() {
        assert_eq!(
            inline("a **b *c*** `x*y*` ~~d~~"),
            vec![
                text("a "),
                styled("b ", |s| s.bold = true),
                styled("c", |s| {
                    s.bold = true;
                    s.italic = true;
                }),
                text(" "),
                styled("x*y*", |s| s.code = true),
                text(" "),
                styled("d", |s| s.strike = true),
            ]
        );
        assert_eq!(inline("2 * 3 * 4 and snake_case_name"), vec![text("2 * 3 * 4 and snake_case_name")]);
        assert_eq!(inline("**open and `open"), vec![text("**open and `open")]);
        assert_eq!(inline(r"\*not\* &amp; &#8364;"), vec![text("*not* & €")]);
    }

    #[test]
    fn links_keep_only_web_addresses() {
        let link = |url: &str| {
            let url = url.to_string();
            move |s: &mut Style| s.link = Some(url.clone())
        };
        assert_eq!(
            inline("[site](https://a.b/c_(d) \"T\"), see https://x.y/z."),
            vec![
                styled("site", link("https://a.b/c_(d)")),
                text(", see "),
                styled("https://x.y/z", link("https://x.y/z")),
                text("."),
            ]
        );
        assert_eq!(inline("[run](javascript:alert(1))"), vec![text("run")]);
        assert_eq!(inline("[here](file:///etc/passwd)"), vec![text("here")]);
        assert_eq!(
            inline("![A chart](out/chart.png)"),
            vec![Inline::Picture {
                alt: "A chart".into(),
                source: "out/chart.png".into()
            }]
        );
    }

    #[test]
    fn nested_lists_keep_their_depth_and_their_own_numbers() {
        let parsed = parse("1. one\n  - inner\n2. two\n\n   more\n\ntext\n\n1. again");
        let items: Vec<_> = parsed
            .iter()
            .map(|block| match block {
                Block::Item { depth, list, marker, text } => format!("{depth}/{list}/{marker:?}/{}", plain(text)),
                Block::Nested { depth, block } => format!("nested {depth} {}", matches!(**block, Block::Paragraph(_))),
                Block::Paragraph(text) => plain(text),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            items,
            vec!["0/1/Number(1)/one", "1/2/Bullet/inner", "0/1/Number(2)/two", "nested 0 true", "text", "0/3/Number(1)/again"]
        );
    }

    #[test]
    fn tables_read_alignment_escaped_bars_and_short_rows() {
        let parsed = parse("| a | b |\n|:-:|--:|\n| x \\| y | `p|q` |\n| only |\n\nafter");
        let Block::Table { align, header, rows } = &parsed[0] else {
            panic!("{parsed:?}");
        };
        assert_eq!(align, &[Align::Center, Align::Right]);
        assert_eq!(plain(&header[1]), "b");
        assert_eq!(plain(&rows[0][0]), "x | y");
        assert_eq!(plain(&rows[0][1]), "p|q");
        assert_eq!(rows[1].len(), 2);
        assert_eq!(parsed.len(), 2);
    }

    #[test]
    fn code_headings_breaks_and_front_matter() {
        let parsed = parse("---\ntitle: X\n---\n# Head #\n\n```rust\n# not a heading\n```\n\nSub\n---\n\n***\n\n<!-- pagebreak -->\n<!-- a note -->\nend  \nline");
        assert_eq!(parsed[0], Block::Heading { level: 1, text: vec![text("Head")] });
        assert_eq!(parsed[1], Block::Code("# not a heading".into()));
        assert_eq!(parsed[2], Block::Heading { level: 2, text: vec![text("Sub")] });
        assert_eq!(parsed[3..5], [Block::Rule, Block::PageBreak]);
        assert_eq!(parsed[5], Block::Paragraph(vec![text("end"), Inline::Break, text("line")]));
        assert_eq!(title(&parsed).as_deref(), Some("Head"));
    }

    /// The input is whatever a model wrote. None of it may panic or hang.
    #[test]
    fn odd_input_never_panics() {
        let pieces = ["*", "**", "_", "`", "```", "[", "](", ")", "|", "|-|", "\n", "\n\n", "- ", "1. ", "  ", "> ", "#", "# ", "é", "漢", "a", "\\", "&", ";", "<", ">", "!", "~~", "---", "http://", "<!--"];
        let mut seed = 7u64;
        for _ in 0..4_000 {
            let mut source = String::new();
            for _ in 0..30 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                source.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
            }
            let _ = parse(&source);
        }
        let _ = parse(&"> ".repeat(5_000));
        let _ = parse(&"[".repeat(5_000));
        let _ = parse(&"*a ".repeat(2_000));
    }
}
