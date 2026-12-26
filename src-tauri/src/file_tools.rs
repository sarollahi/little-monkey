//! The text logic behind the agent's `read_file` and `edit_file` tools, with no
//! I/O policy of its own: which path may be touched, and who approved it, stays
//! with the callers.
//!
//! The desktop commands (`tools.rs`) and the CLI/daemon agent
//! (`monkey-cli/tools_cli.rs`) both call this module, so a file reads the same
//! and an edit lands the same whichever loop is driving. Before it existed each
//! kept its own copy.
//!
//! Two rules shape the edit half:
//!
//! * **Tolerance is about whitespace, never about words.** An `old_string` may
//!   match despite different line endings, trailing spaces, a uniform shift in
//!   indentation, or line numbers copied from `read_file` output. Text that
//!   differs in any other way is refused, with the closest region quoted so the
//!   model can correct itself.
//! * **What was approved is what gets written.** The permission prompt shows the
//!   text a plan would really remove and add, and [`confirm_plan`] refuses a
//!   plan that no longer makes exactly those changes.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::Deserialize;

/// Most lines one `read_file` call returns.
pub const READ_MAX_LINES: usize = 2_000;

/// Most bytes one `read_file` call returns — about ten thousand tokens. The
/// managed runtime's automatic context tops out at 32,768 tokens, so an
/// uncapped read of one large file used to be able to end a turn by itself.
pub const READ_MAX_BYTES: usize = 40 * 1024;

/// Longest single line shown before it is cut. Minified bundles and data files
/// put megabytes on one line.
pub const READ_MAX_LINE_CHARS: usize = 2_000;

/// Largest file `read_file` loads for an agent. Anything bigger is a job for
/// `grep` or a shell command, not for a model's context.
pub const READ_MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Most replacements one `edit_file` call may carry, so the permission prompt
/// that has to describe every one of them stays readable.
pub const MAX_EDITS_PER_CALL: usize = 25;

/// Files larger than this skip the closest-match search on a failed edit.
const HINT_MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
const HINT_MAX_LINES: usize = 12;
const HINT_MAX_LINE_CHARS: usize = 200;

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// A 1-based, inclusive range of lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineRange {
    start: usize,
    end: Option<usize>,
}

impl LineRange {
    /// Builds a range from a tool call's optional arguments. A start below 1 is
    /// read as 1; an end before the start is an error rather than an empty
    /// result, because an empty result looks like an empty file.
    pub fn from_args(start_line: Option<i64>, end_line: Option<i64>) -> Result<Self, String> {
        let start = start_line.unwrap_or(1).max(1);
        if let Some(end) = end_line {
            if end < start {
                return Err(format!(
                    "end_line ({end}) must not be before start_line ({start})"
                ));
            }
        }
        let to_usize = |value: i64| usize::try_from(value).unwrap_or(usize::MAX);
        Ok(Self {
            start: to_usize(start),
            end: end_line.map(to_usize),
        })
    }

    fn is_whole_file(&self) -> bool {
        self.start == 1 && self.end.is_none()
    }
}

/// Reads a file the way an agent sees it: numbered lines, bounded in size, and
/// followed by an unnumbered note whenever something was left out.
pub fn read_for_agent(resolved: &Path, path: &str, range: LineRange) -> Result<String, String> {
    if crate::document_preview::is_office_file(resolved) {
        let content = crate::document_preview::as_text(resolved, path)?;
        return Ok(format!(
            "[The text of this Office file. Pictures, layout and comments are not shown, and writing the file again would lose them.]\n{}",
            render_numbered(path, &content, range)?
        ));
    }
    let size = std::fs::metadata(resolved)
        .map_err(|e| format!("Failed to read '{path}': {e}"))?
        .len();
    if size > READ_MAX_FILE_BYTES {
        return Err(format!(
            "'{path}' is too large to read ({size} bytes; the limit is {READ_MAX_FILE_BYTES}). Use grep to find the part you need, or a shell command to extract it."
        ));
    }
    let content =
        std::fs::read_to_string(resolved).map_err(|e| format!("Failed to read '{path}': {e}"))?;
    render_numbered(path, &content, range)
}

/// Reads a file, or a range of its lines, byte for byte. This is what the app's
/// own UI and scripted (`run_program`) reads use: neither wants line numbers in
/// the text, and neither feeds it straight into a model's context.
pub fn read_raw(resolved: &Path, path: &str, range: LineRange) -> Result<String, String> {
    let content =
        std::fs::read_to_string(resolved).map_err(|e| format!("Failed to read '{path}': {e}"))?;
    if range.is_whole_file() {
        return Ok(content);
    }
    let count = range
        .end
        .map_or(usize::MAX, |end| end.saturating_sub(range.start) + 1);
    Ok(content
        .split_inclusive('\n')
        .skip(range.start - 1)
        .take(count)
        .collect())
}

fn render_numbered(path: &str, content: &str, range: LineRange) -> Result<String, String> {
    let total = content.lines().count();
    if total == 0 {
        return Ok("[The file is empty.]".to_string());
    }
    if range.start > total {
        return Err(format!(
            "start_line {} is past the end of '{path}', which has {total} lines",
            range.start
        ));
    }

    let wanted_end = range.end.unwrap_or(total).min(total);
    let mut output = String::new();
    let mut last_shown = range.start;
    let mut hit_limit = false;
    for (index, line) in content
        .lines()
        .enumerate()
        .skip(range.start - 1)
        .take(wanted_end - range.start + 1)
    {
        let number = index + 1;
        let rendered = format!("{number}\t{}\n", shorten_line(line, READ_MAX_LINE_CHARS));
        let shown = number - range.start;
        if shown > 0 && (shown >= READ_MAX_LINES || output.len() + rendered.len() > READ_MAX_BYTES)
        {
            hit_limit = true;
            break;
        }
        output.push_str(&rendered);
        last_shown = number;
    }

    // Every line of the file is numbered above, so text inside the file can
    // never pass itself off as this note.
    if hit_limit {
        output.push_str(&format!(
            "[Showing lines {}-{last_shown} of {total}; the size limit for one read was reached. Continue with start_line={}.]",
            range.start,
            last_shown + 1
        ));
    } else if range.start > 1 || last_shown < total {
        output.push_str(&format!(
            "[Showing lines {}-{last_shown} of {total}.]",
            range.start
        ));
    }
    Ok(output)
}

fn shorten_line(line: &str, max_chars: usize) -> String {
    match line.char_indices().nth(max_chars) {
        None => line.to_string(),
        Some((cut, _)) => format!(
            "{}… [line cut; {} characters in total]",
            &line[..cut],
            line.chars().count()
        ),
    }
}

// ---------------------------------------------------------------------------
// Editing
// ---------------------------------------------------------------------------

/// One requested replacement.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EditRequest {
    pub old_string: String,
    pub new_string: String,
    #[serde(default)]
    pub replace_all: bool,
}

/// How an `old_string` was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchKind {
    Exact,
    /// Only the line endings (`\r\n` against `\n`) differed.
    LineEndings,
    /// Line numbers copied from `read_file` output were removed first.
    LineNumbers,
    /// Only spaces at the ends of lines differed.
    TrailingSpace,
    /// Every line was indented by the same extra or missing amount; the
    /// replacement was shifted by that amount too.
    Indentation,
}

impl MatchKind {
    fn note(self) -> Option<&'static str> {
        match self {
            Self::Exact => None,
            Self::LineEndings => Some("line endings adjusted"),
            Self::LineNumbers => Some("copied line numbers removed"),
            Self::TrailingSpace => Some("matched ignoring trailing spaces"),
            Self::Indentation => Some("matched ignoring indentation; new text re-indented to fit"),
        }
    }
}

/// One replacement as it will really happen: the file's own text, not the
/// model's copy of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedEdit {
    pub removed: String,
    pub added: String,
    pub occurrences: usize,
    /// 1-based line of the first occurrence when this edit was planned.
    pub line: usize,
    pub kind: MatchKind,
}

/// Every replacement of one call, and the file they produce together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPlan {
    pub updated: String,
    pub edits: Vec<PlannedEdit>,
}

impl EditPlan {
    /// Whether two plans remove and add exactly the same text. Line numbers are
    /// left out on purpose: another edit higher up the file moves them without
    /// changing what was approved.
    fn makes_same_changes_as(&self, other: &Self) -> bool {
        self.edits.len() == other.edits.len()
            && self.edits.iter().zip(&other.edits).all(|(a, b)| {
                a.removed == b.removed && a.added == b.added && a.occurrences == b.occurrences
            })
    }
}

/// Collects a tool call's first replacement and any `additional_edits`.
pub fn collect_edits(
    old_string: String,
    new_string: String,
    replace_all: bool,
    additional: Vec<EditRequest>,
) -> Result<Vec<EditRequest>, String> {
    let mut edits = vec![EditRequest {
        old_string,
        new_string,
        replace_all,
    }];
    edits.extend(additional);
    if edits.len() > MAX_EDITS_PER_CALL {
        return Err(format!(
            "Too many replacements in one call ({}; the limit is {MAX_EDITS_PER_CALL}). Split them across several edit_file calls.",
            edits.len()
        ));
    }
    Ok(edits)
}

/// Works out what `edits` would do to `content`, applying them in order. It is
/// all or nothing: one replacement that cannot be placed fails the whole call,
/// and nothing has been written yet when it does.
pub fn plan_edits(path: &str, content: &str, edits: &[EditRequest]) -> Result<EditPlan, String> {
    let mut updated = content.to_string();
    let mut planned = Vec::with_capacity(edits.len());
    for (index, edit) in edits.iter().enumerate() {
        let (next, applied) = plan_one(path, &updated, edit).map_err(|error| {
            if edits.len() == 1 {
                error
            } else {
                format!(
                    "Replacement {} of {} failed, so nothing was changed: {error}",
                    index + 1,
                    edits.len()
                )
            }
        })?;
        updated = next;
        planned.push(applied);
    }
    Ok(EditPlan {
        updated,
        edits: planned,
    })
}

/// Re-plans against what is on disk now, once permission has been given and the
/// caller holds whatever lock it uses. The result is only returned if it makes
/// the very changes that were approved.
pub fn confirm_plan(
    path: &str,
    fresh: &str,
    edits: &[EditRequest],
    approved: &EditPlan,
) -> Result<EditPlan, String> {
    const CHANGED: &str =
        "the file changed since this edit was prepared (likely a concurrent edit). Read it again before retrying.";
    let plan = plan_edits(path, fresh, edits).map_err(|error| {
        let summary = error.lines().next().unwrap_or_default();
        format!("{summary} — {CHANGED}")
    })?;
    if !plan.makes_same_changes_as(approved) {
        return Err(format!(
            "'{path}' was not edited — what this edit would now change is different from what was approved: {CHANGED}"
        ));
    }
    Ok(plan)
}

/// The success text for a call. A single exact replacement keeps the plain
/// `Edited <path>` it always had.
pub fn describe_result(path: &str, plan: &EditPlan) -> String {
    let mut notes = Vec::new();
    let replacements: usize = plan.edits.iter().map(|edit| edit.occurrences).sum();
    if replacements > 1 {
        notes.push(format!("{replacements} replacements"));
    }
    for edit in &plan.edits {
        if let Some(note) = edit.kind.note() {
            notes.push(format!("line {}: {note}", edit.line));
        }
    }
    if notes.is_empty() {
        format!("Edited {path}")
    } else {
        format!("Edited {path} ({})", notes.join("; "))
    }
}

/// The permission prompt's description of a call. It is built from the plan, so
/// it shows the text that will really change, and it lists every replacement.
pub fn describe_for_permission(path: &str, plan: &EditPlan) -> String {
    let total = plan.edits.len();
    let mut detail = if total > 1 {
        format!("Edit {path} ({total} changes)")
    } else {
        format!("Edit {path}")
    };
    for (index, edit) in plan.edits.iter().enumerate() {
        let mut heading = Vec::new();
        if total > 1 {
            heading.push(format!("change {} of {total}", index + 1));
        }
        if edit.occurrences > 1 {
            heading.push(format!("all {} occurrences", edit.occurrences));
        }
        if let Some(note) = edit.kind.note() {
            heading.push(note.to_string());
        }
        if !heading.is_empty() {
            detail.push_str(&format!("\n@@ {}", heading.join(", ")));
        }
        detail.push('\n');
        detail.push_str(&build_diff_preview(&edit.removed, &edit.added));
    }
    detail
}

/// Build a short, human-readable diff-style preview (no external diff crate)
/// for the permission prompt shown before an edit is applied.
pub fn build_diff_preview(old_string: &str, new_string: &str) -> String {
    const MAX_PREVIEW_LINES: usize = 6;
    const MAX_LINE_CHARS: usize = 120;

    fn truncate(line: &str) -> String {
        if line.chars().count() > MAX_LINE_CHARS {
            let mut truncated: String = line.chars().take(MAX_LINE_CHARS).collect();
            truncated.push('…');
            truncated
        } else {
            line.to_string()
        }
    }

    let mut preview = Vec::new();

    let old_lines: Vec<&str> = old_string.lines().collect();
    for line in old_lines.iter().take(MAX_PREVIEW_LINES) {
        preview.push(format!("- {}", truncate(line)));
    }
    if old_lines.len() > MAX_PREVIEW_LINES {
        preview.push(format!(
            "  … ({} more removed lines)",
            old_lines.len() - MAX_PREVIEW_LINES
        ));
    }

    let new_lines: Vec<&str> = new_string.lines().collect();
    for line in new_lines.iter().take(MAX_PREVIEW_LINES) {
        preview.push(format!("+ {}", truncate(line)));
    }
    if new_lines.len() > MAX_PREVIEW_LINES {
        preview.push(format!(
            "  … ({} more added lines)",
            new_lines.len() - MAX_PREVIEW_LINES
        ));
    }

    preview.join("\n")
}

/// Where one attempt at matching ended up.
enum Search {
    Found(String, PlannedEdit),
    /// Matched in several places, at these lines.
    Ambiguous(usize, Vec<usize>),
    Missing,
}

fn plan_one(
    path: &str,
    content: &str,
    edit: &EditRequest,
) -> Result<(String, PlannedEdit), String> {
    if edit.old_string.is_empty() {
        return Err("old_string must not be empty".to_string());
    }
    if edit.old_string == edit.new_string {
        return Err(
            "old_string and new_string are identical, so there is nothing to change".into(),
        );
    }

    let mut attempts = vec![(edit.old_string.clone(), edit.new_string.clone(), None)];
    if let Some((old, new)) = without_line_numbers(&edit.old_string, &edit.new_string) {
        attempts.push((old, new, Some(MatchKind::LineNumbers)));
    }

    for (old, new, forced_kind) in &attempts {
        let searches: [&dyn Fn() -> Search; 3] = [
            &|| find_verbatim(content, old, new, edit.replace_all),
            &|| find_by_line(content, old, new, LineRule::TrailingSpace),
            &|| find_by_line(content, old, new, LineRule::Indentation),
        ];
        for search in searches {
            match search() {
                Search::Found(updated, mut planned) => {
                    if let Some(kind) = forced_kind {
                        planned.kind = *kind;
                    }
                    if planned.removed == planned.added {
                        return Err(
                            "old_string and new_string differ only in whitespace that the file already has, so there is nothing to change"
                                .into(),
                        );
                    }
                    return Ok((updated, planned));
                }
                Search::Ambiguous(count, lines) => {
                    let shown = lines
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join(", ");
                    let more = if count > lines.len() { ", …" } else { "" };
                    return Err(format!(
                        "old_string appears {count} times in '{path}' (at lines {shown}{more}); it must be unique. Include more surrounding context, or set replace_all to change every occurrence."
                    ));
                }
                Search::Missing => {}
            }
        }
    }
    Err(not_found_message(path, content, &edit.old_string))
}

/// Substring search: the text exactly as given, then with its line endings
/// converted to the file's.
fn find_verbatim(content: &str, old: &str, new: &str, replace_all: bool) -> Search {
    let file_is_crlf = uses_only_crlf(content);
    let added = if file_is_crlf {
        to_crlf(new)
    } else {
        new.to_string()
    };
    let mut candidates = vec![(old.to_string(), MatchKind::Exact)];
    let converted = if file_is_crlf {
        to_crlf(old)
    } else {
        old.replace("\r\n", "\n")
    };
    if converted != old {
        candidates.push((converted, MatchKind::LineEndings));
    }

    for (needle, kind) in candidates {
        let occurrences = content.matches(needle.as_str()).count();
        if occurrences == 0 {
            continue;
        }
        if occurrences > 1 && !replace_all {
            return Search::Ambiguous(
                occurrences,
                content
                    .match_indices(needle.as_str())
                    .take(5)
                    .map(|(at, _)| line_number_at(content, at))
                    .collect(),
            );
        }
        let at = content.find(needle.as_str()).unwrap_or(0);
        let updated = content.replace(needle.as_str(), &added);
        return Search::Found(
            updated,
            PlannedEdit {
                line: line_number_at(content, at),
                removed: needle,
                added,
                occurrences,
                kind,
            },
        );
    }
    Search::Missing
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LineRule {
    TrailingSpace,
    Indentation,
}

/// A uniform indentation difference between `old_string` and the file.
#[derive(Debug, PartialEq, Eq)]
enum Shift<'a> {
    /// The file has this much more at the start of every line.
    Add(&'a str),
    /// `old_string` has this much more at the start of every line.
    Remove(&'a str),
}

struct LineSpan<'a> {
    text: &'a str,
    start: usize,
    /// Where the line's text ends, before its line ending.
    text_end: usize,
    /// Where the next line starts.
    next: usize,
}

fn line_spans(content: &str) -> Vec<LineSpan<'_>> {
    let mut spans = Vec::new();
    let mut start = 0;
    for raw in content.split_inclusive('\n') {
        let next = start + raw.len();
        let text = raw.strip_suffix('\n').unwrap_or(raw);
        let text = text.strip_suffix('\r').unwrap_or(text);
        spans.push(LineSpan {
            text,
            start,
            text_end: start + text.len(),
            next,
        });
        start = next;
    }
    spans
}

/// Whole-line search under one of the whitespace rules. It always requires a
/// single match: with the wording only approximately right, replacing several
/// places at once is not something to infer.
fn find_by_line(content: &str, old: &str, new: &str, rule: LineRule) -> Search {
    let ends_with_newline = old.ends_with('\n');
    let old_lines: Vec<&str> = old.lines().collect();
    if old_lines.iter().all(|line| line.trim().is_empty()) {
        return Search::Missing;
    }
    let spans = line_spans(content);
    if spans.len() < old_lines.len() {
        return Search::Missing;
    }

    let mut found: Vec<(usize, Option<Shift<'_>>)> = Vec::new();
    for (index, window) in spans.windows(old_lines.len()).enumerate() {
        match rule {
            LineRule::TrailingSpace => {
                let matches = window
                    .iter()
                    .zip(&old_lines)
                    .all(|(span, line)| span.text.trim_end() == line.trim_end());
                if matches {
                    found.push((index, None));
                }
            }
            LineRule::Indentation => {
                if let Some(shift) = uniform_shift(window, &old_lines) {
                    found.push((index, Some(shift)));
                }
            }
        }
    }
    if found.len() > 1 {
        return Search::Ambiguous(
            found.len(),
            found.iter().take(5).map(|(index, _)| index + 1).collect(),
        );
    }
    let Some((index, shift)) = found.pop() else {
        return Search::Missing;
    };

    let mut added = match &shift {
        None => new.to_string(),
        Some(shift) => match shift_lines(new, shift) {
            Some(shifted) => shifted,
            // The replacement is not indented the way `old_string` was, so
            // there is no single right place to put it.
            None => return Search::Missing,
        },
    };
    let last = &spans[index + old_lines.len() - 1];
    let end = if ends_with_newline {
        last.next
    } else {
        last.text_end
    };
    // `old_string` ended in a newline the file's last line does not have.
    if ends_with_newline && last.next == last.text_end {
        if let Some(trimmed) = added.strip_suffix('\n') {
            added = trimmed.to_string();
        }
    }
    if uses_only_crlf(content) {
        added = to_crlf(&added);
    }

    let start = spans[index].start;
    let updated = format!("{}{added}{}", &content[..start], &content[end..]);
    Search::Found(
        updated,
        PlannedEdit {
            removed: content[start..end].to_string(),
            added,
            occurrences: 1,
            line: index + 1,
            kind: match rule {
                LineRule::TrailingSpace => MatchKind::TrailingSpace,
                LineRule::Indentation => MatchKind::Indentation,
            },
        },
    )
}

fn indentation(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// The one indentation difference that explains every non-blank line of the
/// window, or `None` if the text differs or the difference is not uniform.
fn uniform_shift<'a>(window: &[LineSpan<'a>], old_lines: &[&'a str]) -> Option<Shift<'a>> {
    let mut shift: Option<Shift<'a>> = None;
    for (span, old_line) in window.iter().zip(old_lines) {
        if span.text.trim() != old_line.trim() {
            return None;
        }
        if old_line.trim().is_empty() {
            continue;
        }
        let (in_file, in_old) = (indentation(span.text), indentation(old_line));
        let this = if let Some(extra) = in_file.strip_suffix(in_old) {
            Shift::Add(extra)
        } else {
            Shift::Remove(in_old.strip_suffix(in_file)?)
        };
        match &shift {
            None => shift = Some(this),
            Some(first) if *first != this => return None,
            Some(_) => {}
        }
    }
    shift
}

fn shift_lines(text: &str, shift: &Shift<'_>) -> Option<String> {
    let mut shifted = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if line.trim().is_empty() {
            shifted.push_str(line);
            continue;
        }
        match shift {
            Shift::Add(extra) => {
                shifted.push_str(extra);
                shifted.push_str(line);
            }
            Shift::Remove(extra) => shifted.push_str(line.strip_prefix(extra)?),
        }
    }
    Some(shifted)
}

fn uses_only_crlf(content: &str) -> bool {
    let newlines = content.matches('\n').count();
    newlines > 0 && content.matches("\r\n").count() == newlines
}

fn to_crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

fn line_number_at(content: &str, at: usize) -> usize {
    content[..at].matches('\n').count() + 1
}

/// Splits `12<tab>text`, the shape `read_file` gives every line.
fn split_line_number(line: &str) -> Option<(usize, &str)> {
    let (number, text) = line.split_once('\t')?;
    Some((number.trim_start().parse().ok()?, text))
}

/// Removes line numbers a model copied out of `read_file` output. `old_string`
/// must be numbered on every line, in sequence, or this is ordinary text that
/// happens to start with digits. The replacement may be numbered or not, but
/// not half and half.
fn without_line_numbers(old: &str, new: &str) -> Option<(String, String)> {
    let mut previous: Option<usize> = None;
    let mut stripped_old = String::with_capacity(old.len());
    for line in old.split_inclusive('\n') {
        let (number, text) = split_line_number(line)?;
        if previous.is_some_and(|previous| number != previous + 1) {
            return None;
        }
        previous = Some(number);
        stripped_old.push_str(text);
    }
    if stripped_old.is_empty() {
        return None;
    }

    let has_text = |line: &&str| !line.trim().is_empty();
    let numbered = new
        .split_inclusive('\n')
        .filter(has_text)
        .filter(|line| split_line_number(line).is_some())
        .count();
    if numbered == 0 {
        return Some((stripped_old, new.to_string()));
    }
    if numbered != new.split_inclusive('\n').filter(has_text).count() {
        return None;
    }
    let stripped_new = new
        .split_inclusive('\n')
        .map(|line| split_line_number(line).map_or(line, |(_, text)| text))
        .collect();
    Some((stripped_old, stripped_new))
}

/// The error for an `old_string` that is nowhere in the file. Its first line
/// never quotes the file, so callers can log that line alone; the closest
/// region, when there is one, follows on the lines after it.
fn not_found_message(path: &str, content: &str, old: &str) -> String {
    let base = format!("old_string not found in '{path}'");
    let old_lines: Vec<&str> = old.lines().collect();
    let lines: Vec<&str> = content.lines().collect();
    let Some(start) = closest_region(content, &lines, &old_lines) else {
        return format!(
            "{base}, and nothing in the file closely resembles it. Read the file again before retrying."
        );
    };
    let end = (start + old_lines.len().clamp(1, HINT_MAX_LINES)).min(lines.len());
    let mut message = format!(
        "{base}. The closest text is at lines {}-{end}; copy it exactly, without the line numbers:",
        start + 1
    );
    for (offset, line) in lines[start..end].iter().enumerate() {
        message.push_str(&format!(
            "\n{}\t{}",
            start + offset + 1,
            shorten_line(line, HINT_MAX_LINE_CHARS)
        ));
    }
    message
}

/// The 0-based line where the text most like `old_lines` starts. Each line of
/// the file that equals a line of `old_lines` votes for the position that would
/// line the two up; the most distinctive old line adds a vote for its most
/// similar counterpart, so a region can win on a single changed line.
fn closest_region(content: &str, lines: &[&str], old_lines: &[&str]) -> Option<usize> {
    if content.len() > HINT_MAX_FILE_BYTES || lines.is_empty() {
        return None;
    }
    // Lines this short (`}`, `);`) are everywhere and say nothing about where.
    const MIN_TELLING_CHARS: usize = 4;

    let mut positions: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, line) in old_lines.iter().enumerate().take(200) {
        let text = line.trim();
        if text.chars().count() >= MIN_TELLING_CHARS {
            positions.entry(text).or_default().push(index);
        }
    }
    let mut votes: HashMap<usize, f64> = HashMap::new();
    for (index, line) in lines.iter().enumerate() {
        if let Some(offsets) = positions.get(line.trim()) {
            for offset in offsets {
                *votes.entry(index.saturating_sub(*offset)).or_default() += 1.0;
            }
        }
    }

    let anchor = old_lines
        .iter()
        .enumerate()
        .max_by_key(|(_, line)| line.trim().len());
    if let Some((offset, line)) = anchor {
        let wanted: HashSet<&str> = words(line).collect();
        let best = lines
            .iter()
            .enumerate()
            .map(|(index, line)| (index, similarity(&wanted, line)))
            .fold(
                (0, 0.0),
                |best: (usize, f64), next| {
                    if next.1 > best.1 {
                        next
                    } else {
                        best
                    }
                },
            );
        if best.1 >= 0.5 {
            *votes.entry(best.0.saturating_sub(offset)).or_default() += best.1;
        }
    }

    votes
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
        .map(|(start, _)| start.min(lines.len() - 1))
}

fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|word| !word.is_empty())
}

/// How many words two lines share, from 0 to 1.
fn similarity(wanted: &HashSet<&str>, line: &str) -> f64 {
    let present: HashSet<&str> = words(line).collect();
    if wanted.is_empty() || present.is_empty() {
        return 0.0;
    }
    let shared = wanted.intersection(&present).count();
    2.0 * shared as f64 / (wanted.len() + present.len()) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole_file() -> LineRange {
        LineRange::from_args(None, None).unwrap()
    }

    fn range(start: i64, end: i64) -> LineRange {
        LineRange::from_args(Some(start), Some(end)).unwrap()
    }

    fn edit(old: &str, new: &str) -> Vec<EditRequest> {
        collect_edits(old.to_string(), new.to_string(), false, Vec::new()).unwrap()
    }

    fn plan(content: &str, old: &str, new: &str) -> EditPlan {
        plan_edits("f.txt", content, &edit(old, new)).unwrap()
    }

    fn plan_error(content: &str, old: &str, new: &str) -> String {
        plan_edits("f.txt", content, &edit(old, new)).unwrap_err()
    }

    // -- reading ----------------------------------------------------------

    #[test]
    fn a_small_file_is_numbered_and_carries_no_note() {
        assert_eq!(
            render_numbered("f.txt", "one\n\ntwo\n", whole_file()).unwrap(),
            "1\tone\n2\t\n3\ttwo\n"
        );
    }

    #[test]
    fn a_range_keeps_the_files_own_line_numbers_and_says_what_it_left_out() {
        assert_eq!(
            render_numbered("f.txt", "a\nb\nc\nd\n", range(2, 3)).unwrap(),
            "2\tb\n3\tc\n[Showing lines 2-3 of 4.]"
        );
        // An end past the last line is not an error: the model is guessing at
        // a length it has not seen yet.
        assert_eq!(
            render_numbered("f.txt", "a\nb\n", range(2, 900)).unwrap(),
            "2\tb\n[Showing lines 2-2 of 2.]"
        );
    }

    #[test]
    fn a_long_file_stops_at_the_line_limit_and_names_the_next_line() {
        let content = "x\n".repeat(READ_MAX_LINES + 10);
        let output = render_numbered("f.txt", &content, whole_file()).unwrap();
        assert_eq!(output.lines().count(), READ_MAX_LINES + 1);
        assert!(output.ends_with(&format!(
            "[Showing lines 1-{READ_MAX_LINES} of {}; the size limit for one read was reached. Continue with start_line={}.]",
            READ_MAX_LINES + 10,
            READ_MAX_LINES + 1
        )));
    }

    #[test]
    fn a_heavy_file_stops_at_the_byte_limit_and_can_be_read_to_the_end() {
        let line = "y".repeat(400);
        let content = format!("{line}\n").repeat(500);
        let mut next = 1;
        let mut seen = 0;
        loop {
            let window = LineRange::from_args(Some(next), None).unwrap();
            let output = render_numbered("f.txt", &content, window).unwrap();
            assert!(output.len() <= READ_MAX_BYTES + 200, "{}", output.len());
            seen += output.lines().filter(|l| l.contains('\t')).count();
            let Some((_, rest)) = output.rsplit_once("start_line=") else {
                break;
            };
            next = rest.trim_end_matches(".]").parse().unwrap();
        }
        assert_eq!(seen, 500);
    }

    #[test]
    fn one_enormous_line_is_cut_instead_of_filling_the_window() {
        let output = render_numbered("f.txt", &"é".repeat(1_000_000), whole_file()).unwrap();
        assert!(output.len() < 5_000, "{}", output.len());
        assert!(output.contains("[line cut; 1000000 characters in total]"));
    }

    #[test]
    fn an_empty_file_and_a_range_past_the_end_do_not_look_alike() {
        assert_eq!(
            render_numbered("f.txt", "", whole_file()).unwrap(),
            "[The file is empty.]"
        );
        let error = render_numbered("f.txt", "a\nb\n", range(3, 4)).unwrap_err();
        assert!(error.contains("which has 2 lines"), "{error}");
        assert!(LineRange::from_args(Some(5), Some(4)).is_err());
        assert_eq!(LineRange::from_args(Some(-3), None).unwrap(), whole_file());
    }

    // -- editing ----------------------------------------------------------

    #[test]
    fn an_exact_edit_behaves_and_reports_as_it_always_did() {
        let plan = plan("hello old world", "old", "new");
        assert_eq!(plan.updated, "hello new world");
        assert_eq!(plan.edits[0].kind, MatchKind::Exact);
        assert_eq!(describe_result("f.txt", &plan), "Edited f.txt");
        assert_eq!(
            describe_for_permission("f.txt", &plan),
            "Edit f.txt\n- old\n+ new"
        );
    }

    #[test]
    fn an_exact_match_wins_over_a_looser_one_elsewhere() {
        let content = "    a();\n    b();\n\na();\nb();\n";
        let plan = plan(content, "\na();\nb();\n", "\nc();\n");
        assert_eq!(plan.updated, "    a();\n    b();\n\nc();\n");
        assert_eq!(plan.edits[0].kind, MatchKind::Exact);
    }

    #[test]
    fn a_repeated_match_is_refused_with_its_lines_unless_replace_all_is_set() {
        let content = "x = 1\ny = 2\nx = 1\n";
        let error = plan_error(content, "x = 1", "x = 9");
        assert!(error.contains("appears 2 times"), "{error}");
        assert!(error.contains("lines 1, 3"), "{error}");

        let all = collect_edits("x = 1".into(), "x = 9".into(), true, Vec::new()).unwrap();
        let plan = plan_edits("f.txt", content, &all).unwrap();
        assert_eq!(plan.updated, "x = 9\ny = 2\nx = 9\n");
        assert_eq!(
            describe_result("f.txt", &plan),
            "Edited f.txt (2 replacements)"
        );
        assert!(describe_for_permission("f.txt", &plan).contains("all 2 occurrences"));
    }

    #[test]
    fn a_crlf_file_matches_unix_text_and_stays_crlf() {
        let plan = plan("a\r\nb\r\nc\r\n", "a\nb", "a\nB\nB2");
        assert_eq!(plan.updated, "a\r\nB\r\nB2\r\nc\r\n");
        assert_eq!(plan.edits[0].kind, MatchKind::LineEndings);
        // A one-line match must not smuggle in a bare newline either.
        assert_eq!(
            super::plan_edits("f.txt", "a\r\nb\r\n", &edit("b", "b\nc"))
                .unwrap()
                .updated,
            "a\r\nb\r\nc\r\n"
        );
    }

    #[test]
    fn copied_line_numbers_are_removed_from_both_sides() {
        let content = "fn a() {\n    one();\n}\n";
        let plan = plan(
            content,
            "1\tfn a() {\n2\t    one();",
            "1\tfn a() {\n2\t    two();",
        );
        assert_eq!(plan.updated, "fn a() {\n    two();\n}\n");
        assert_eq!(plan.edits[0].kind, MatchKind::LineNumbers);

        // The replacement may also come back clean.
        assert_eq!(
            super::plan_edits("f.txt", content, &edit("2\t    one();", "    two();"))
                .unwrap()
                .updated,
            "fn a() {\n    two();\n}\n"
        );
    }

    #[test]
    fn numbered_data_is_not_mistaken_for_copied_line_numbers() {
        // Not in sequence, so this is a table, and it is not in the file.
        let error = plan_error("alpha\nbeta\n", "7\talpha\n3\tbeta", "x");
        assert!(error.starts_with("old_string not found"), "{error}");
        // A half-numbered replacement is ambiguous; it must not be written.
        let error = plan_error("alpha\nbeta\n", "1\talpha\n2\tbeta", "1\tALPHA\nbeta");
        assert!(error.starts_with("old_string not found"), "{error}");
        // A file that really contains the numbers matches them exactly.
        let plan = plan("1\talpha\n2\tbeta\n", "1\talpha", "1\tgamma");
        assert_eq!(plan.updated, "1\tgamma\n2\tbeta\n");
        assert_eq!(plan.edits[0].kind, MatchKind::Exact);
    }

    #[test]
    fn trailing_spaces_are_ignored_and_the_rest_of_the_file_is_untouched() {
        let content = "keep  \na();   \nb();\nkeep\t\n";
        let plan = plan(content, "a();\nb();", "c();");
        assert_eq!(plan.updated, "keep  \nc();\nkeep\t\n");
        assert_eq!(plan.edits[0].kind, MatchKind::TrailingSpace);
        assert_eq!(plan.edits[0].removed, "a();   \nb();");
    }

    #[test]
    fn a_uniform_indentation_difference_shifts_the_replacement_with_it() {
        let content = "class A:\n    def f(self):\n        return 1\n";
        let added = plan(
            content,
            "def f(self):\n    return 1",
            "def f(self):\n    x = 2\n\n    return x",
        );
        assert_eq!(
            added.updated,
            "class A:\n    def f(self):\n        x = 2\n\n        return x\n"
        );
        assert_eq!(added.edits[0].kind, MatchKind::Indentation);
        assert!(describe_for_permission("f.txt", &added).contains("+         x = 2"));

        // And the other way round, when the model indented too much.
        let removed = plan(
            "if x:\n    y()\n",
            "  if x:\n      y()",
            "  if z:\n      y()",
        );
        assert_eq!(removed.updated, "if z:\n    y()\n");
    }

    #[test]
    fn indentation_that_is_not_uniformly_off_is_refused() {
        // Shifting by the first line's difference would change the nesting.
        let error = plan_error(
            "    if x:\n        y()\n",
            "if x:\n        y()\n        z()",
            "if x:\n    pass",
        );
        assert!(error.starts_with("old_string not found"), "{error}");
        // Tabs against spaces is not a shift, whatever width they look like.
        let error = plan_error("\tif x:\n\t\ty()\n", "    if x:\n        y()", "    if z:");
        assert!(error.starts_with("old_string not found"), "{error}");
    }

    #[test]
    fn a_loose_match_must_still_be_unique() {
        let content = "    a();\n    b();\n\n        a();\n        b();\n";
        let error = plan_error(content, "a();\nb();", "c();");
        assert!(error.contains("appears 2 times"), "{error}");
        assert!(error.contains("lines 1, 4"), "{error}");
        // replace_all does not turn an approximate match into a bulk edit.
        let all = collect_edits("a();\nb();".into(), "c();".into(), true, Vec::new()).unwrap();
        assert!(plan_edits("f.txt", content, &all).is_err());
    }

    #[test]
    fn different_words_never_match_however_close_they_are() {
        let content = "fn a() {\n    let total = sum(items);\n}\n";
        let error = plan_error(content, "    let total = sum(item);", "    let total = 0;");
        assert!(
            error.starts_with("old_string not found in 'f.txt'"),
            "{error}"
        );
        assert!(error.contains("lines 2-2"), "{error}");
        assert!(
            error.contains("\n2\t    let total = sum(items);"),
            "{error}"
        );
    }

    #[test]
    fn the_first_line_of_a_failure_never_quotes_the_file() {
        let secret = "api_token = \"hunter2-hunter2\"";
        let error = plan_error(
            &format!("a\n{secret}\n"),
            "api_token = \"hunter2-other\"",
            "x",
        );
        assert!(error.contains(secret), "{error}");
        assert!(
            !error.lines().next().unwrap().contains("hunter2"),
            "{error}"
        );
    }

    #[test]
    fn the_hint_points_at_the_region_with_most_lines_in_common() {
        let content = "start();\nshared();\nother();\n\nstart();\nshared();\nfinish();\nend();\n";
        let error = plan_error(content, "start();\nshared();\nfinish();\nended();", "x");
        assert!(error.contains("lines 5-8"), "{error}");
    }

    #[test]
    fn a_failure_with_nothing_similar_says_so() {
        let error = plan_error("alpha\nbeta\n", "completely unrelated words", "x");
        assert!(
            error.contains("nothing in the file closely resembles it"),
            "{error}"
        );
        assert!(!error.contains("lines"), "{error}");
    }

    #[test]
    fn a_missing_final_newline_does_not_grow_one() {
        let plan = plan("a();\nb();  ", "b();\n", "c();\n");
        assert_eq!(plan.updated, "a();\nc();");
    }

    #[test]
    fn additional_edits_apply_in_order_and_all_or_nothing() {
        let more = |old: &str, new: &str| EditRequest {
            old_string: old.into(),
            new_string: new.into(),
            replace_all: false,
        };
        let content = "one\ntwo\nthree\n";
        let edits = collect_edits(
            "one".into(),
            "1".into(),
            false,
            vec![more("two", "2"), more("2\nthree", "2\n3")],
        )
        .unwrap();
        let plan = plan_edits("f.txt", content, &edits).unwrap();
        assert_eq!(plan.updated, "1\n2\n3\n");
        let detail = describe_for_permission("f.txt", &plan);
        assert!(detail.starts_with("Edit f.txt (3 changes)\n"), "{detail}");
        for expected in ["change 1 of 3", "change 2 of 3", "change 3 of 3", "+ 3"] {
            assert!(
                detail.contains(expected),
                "{expected} missing from {detail}"
            );
        }

        let edits = collect_edits(
            "one".into(),
            "1".into(),
            false,
            vec![more("absent text", "2")],
        )
        .unwrap();
        let error = plan_edits("f.txt", content, &edits).unwrap_err();
        assert!(
            error.starts_with("Replacement 2 of 2 failed, so nothing was changed"),
            "{error}"
        );
    }

    #[test]
    fn edits_that_would_change_nothing_or_ask_for_too_much_are_refused() {
        assert!(plan_error("a", "", "b").contains("must not be empty"));
        assert!(plan_error("a", "a", "a").contains("identical"));
        // Found only by ignoring trailing spaces, and then nothing is left to do.
        assert!(plan_error("a();\n", "a();  ", "a();").contains("nothing to change"));
        let extra = EditRequest {
            old_string: "a".into(),
            new_string: "b".into(),
            replace_all: false,
        };
        let too_many = vec![extra; MAX_EDITS_PER_CALL];
        assert!(collect_edits("a".into(), "b".into(), false, too_many).is_err());
    }

    #[test]
    fn only_the_approved_change_is_ever_written() {
        let edits = edit("b();", "c();");
        let approved = plan_edits("f.txt", "a();\nb();\n", &edits).unwrap();

        // A line added above moves the match but not its meaning.
        let moved = confirm_plan("f.txt", "new\na();\nb();\n", &edits, &approved).unwrap();
        assert_eq!(moved.updated, "new\na();\nc();\n");

        // Gone, or now in two places.
        for fresh in ["a();\n", "b();\nb();\n"] {
            let error = confirm_plan("f.txt", fresh, &edits, &approved).unwrap_err();
            assert!(error.contains("the file changed"), "{error}");
        }

        // Still one match, but only a looser one: different text would be
        // removed than the prompt showed.
        let edits = edit("a();\nb();", "c();");
        let approved = plan_edits("f.txt", "a();\nb();\n", &edits).unwrap();
        let error = confirm_plan("f.txt", "    a();\n    b();\n", &edits, &approved).unwrap_err();
        assert!(
            error.contains("different from what was approved"),
            "{error}"
        );

        // Every occurrence was approved as "all 2", so three is a new question.
        let all = collect_edits("x".into(), "y".into(), true, Vec::new()).unwrap();
        let approved = plan_edits("f.txt", "x x", &all).unwrap();
        assert!(confirm_plan("f.txt", "x x x", &all, &approved).is_err());
    }
}
