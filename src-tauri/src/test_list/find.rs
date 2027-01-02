//! Finds the tests of a folder by reading its files.
//!
//! None of this is a parser. It reads what test files usually look like and may miss
//! a test or see one that is not there; a run puts that right.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;

use super::{
    below, id_of, CargoTarget, Target, TargetKind, TestCase, TestFile, TestGroup, TestList, Tool,
};

pub(super) mod jvm;
pub(super) mod swift;

const MAX_FILES: usize = 5_000;
/// Files and folders looked at, for a home folder that was opened by mistake.
const MAX_ENTRIES: usize = 300_000;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
// Nobody has looked at the files of a project that was just cloned. These keep a
// strange one from taking all the time or memory there is.
const MAX_TIME: Duration = Duration::from_secs(20);
/// Groups, modules or brackets inside of each other. The rest of such a file is not read.
const MAX_DEPTH: usize = 100;
/// Bytes of one name, and about what the tests of a file and all tests may take.
const MAX_NAME: usize = 500;
const MAX_SIZE_OF_FILE: usize = 4 * 1024 * 1024;
const MAX_SIZE: usize = 64 * 1024 * 1024;
/// Besides the ones that the search for file names leaves out.
const SKIPPED_FOLDERS: [&str; 3] = ["vendor", "coverage", "out"];
const SCRIPT_ENDINGS: [&str; 8] = ["js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts"];

pub(super) fn find(root: &Path) -> TestList {
    let mut found = Found {
        groups: BTreeMap::new(),
        count: 0,
        size: 0,
        until: Instant::now() + MAX_TIME,
        packages: BTreeMap::new(),
        settings: BTreeMap::new(),
        modules: BTreeMap::new(),
        swift: BTreeMap::new(),
    };
    let mut cut = false;
    let entries = walkdir::WalkDir::new(root)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            entry.depth() == 0
                || !entry.file_type().is_dir()
                || !(name.starts_with('.')
                    || crate::tools::MENTION_SKIP_DIRS.contains(&&*name)
                    || SKIPPED_FOLDERS.contains(&&*name))
        })
        .flatten();
    for (count, entry) in entries.enumerate() {
        if count >= MAX_ENTRIES || found.is_full() {
            cut = true;
            break;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy();
        if name == "Cargo.toml" {
            found.rust_package(root, path);
        } else if name.ends_with("_test.go") {
            found.go_file(root, path);
        } else if name.ends_with(".py") && (name.starts_with("test_") || name.ends_with("_test.py"))
        {
            found.python_file(root, path);
        } else if name.ends_with(".java") || name.ends_with(".kt") {
            found.jvm_file(root, path);
        } else if name.ends_with(".swift") && name != "Package.swift" {
            found.swift_file(root, path);
        } else if is_script(path) {
            found.script(root, path, &name);
        }
    }
    cut |= found.is_full();
    let mut groups: Vec<TestGroup> = found
        .groups
        .into_iter()
        .map(|((folder, tool), files)| TestGroup {
            id: format!("{}:{folder}", tool.key()),
            tool,
            folder,
            files: files.into_values().collect(),
        })
        .collect();
    groups.retain(|group| !group.files.is_empty());
    TestList {
        folder: root.to_string_lossy().into_owned(),
        groups,
        cut,
    }
}

struct Found {
    groups: BTreeMap<(String, Tool), BTreeMap<String, TestFile>>,
    count: usize,
    /// Of all tests, as [`size_of_tests`] counts it.
    size: usize,
    until: Instant,
    /// What `package.json` of a folder says, since many files ask for the same one.
    packages: BTreeMap<PathBuf, Option<Package>>,
    /// The same for the settings of Playwright and Cypress, the modules of Gradle
    /// builds, and what Swift files belong to.
    settings: BTreeMap<PathBuf, Settings>,
    modules: BTreeMap<PathBuf, Option<jvm::Module>>,
    swift: BTreeMap<PathBuf, Option<swift::SwiftHome>>,
}

impl Found {
    fn is_full(&self) -> bool {
        self.count >= MAX_FILES || self.size >= MAX_SIZE || Instant::now() > self.until
    }

    fn add(
        &mut self,
        root: &Path,
        folder: &Path,
        tool: Tool,
        file: &Path,
        tests: Vec<TestCase>,
        target: Option<Target>,
    ) {
        let (Some(folder), Some(path)) = (below(root, folder), below(root, file)) else {
            return;
        };
        let files = self.groups.entry((folder, tool)).or_default();
        // A Rust file can belong to several programs. The first one is the library.
        if !files.contains_key(&path) {
            self.count += 1;
            self.size += size_of_tests(&tests);
            files.insert(
                path.clone(),
                TestFile {
                    path,
                    tests,
                    target,
                },
            );
        }
    }

    // ------------------------------------------------- JavaScript and TypeScript

    fn script(&mut self, root: &Path, path: &Path, name: &str) {
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        let in_folder = |wanted: &[&str]| {
            path.strip_prefix(root)
                .ok()
                .and_then(Path::parent)
                .is_some_and(|folder| {
                    folder
                        .components()
                        .any(|part| wanted.contains(&&*part.as_os_str().to_string_lossy()))
                })
        };
        let usual = stem.ends_with(".test") || stem.ends_with(".spec") || in_folder(&["__tests__"]);
        let for_cypress = stem.ends_with(".cy");
        let for_node = usual
            || for_cypress
            || ["-test", "_test"].iter().any(|end| stem.ends_with(end))
            || stem.starts_with("test-")
            || stem == "test"
            || in_folder(&["test", "tests"]);
        if !for_node {
            return;
        }
        let Some(text) = read(path) else { return };
        static OTHERS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?:from|require\(|import)\s*['"](@playwright/experimental-ct-[^'"]*|bun:test|cypress[^'"]*|jsr:@std/testing[^'"]*)['"]"#)
                .expect("valid pattern")
        });
        static NODE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?:from|require\(|import)\s*['"]node:test['"]"#).expect("valid pattern")
        });
        static CYPRESS: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\bcy\s*\.\s*[a-z]\w*\s*\(").expect("valid pattern"));
        if for_cypress || (in_folder(&["cypress"]) && CYPRESS.is_match(&text)) {
            // Without its settings it is still none of the others.
            if let Some(folder) = self.settings_above(root, path, |found| found.cypress) {
                self.add(
                    root,
                    &folder,
                    Tool::Cypress,
                    path,
                    script_tests(&text),
                    None,
                );
            }
            return;
        }
        if OTHERS.is_match(&text) {
            return;
        }
        let (folder, tool) = if NODE.is_match(&text) {
            (self.nearest_package(root, path), Tool::Node)
        } else if let Some(folder) = usual.then(|| self.playwright(root, path, &text)).flatten() {
            (folder, Tool::Playwright)
        } else if usual {
            match self.script_tool(root, path) {
                Some(found) => found,
                None => return,
            }
        } else {
            return;
        };
        self.add(root, &folder, tool, path, script_tests(&text), None);
    }

    /// The folder that Playwright runs this file from, if it is one of its tests.
    fn playwright(&mut self, root: &Path, file: &Path, text: &str) -> Option<PathBuf> {
        static ITS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?:from|require\(|import)\s*['"]@playwright/test['"]"#)
                .expect("valid pattern")
        });
        static OTHERS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?:from|require\(|import)\s*['"](?:vitest|@jest/globals)['"]"#)
                .expect("valid pattern")
        });
        // Projects often have a `test` of their own, which extends the one of Playwright.
        static OWN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r#"(?:import\s*\{[^}]*\b(?:test|it)\b[^}]*\}\s*from\s*|\{[^}]*\b(?:test|it)\b[^}]*\}\s*=\s*require\(\s*)['"]\."#,
            )
            .expect("valid pattern")
        });
        let settings = self.settings_above(root, file, |found| found.playwright.is_some());
        if ITS.is_match(text) {
            return Some(settings.unwrap_or_else(|| self.nearest_package(root, file)));
        }
        let folder = settings?;
        let folders = self.settings.get(&folder)?.playwright.as_ref()?;
        let is_its = folders.iter().any(|tests| file.starts_with(tests)) || OWN.is_match(text);
        (is_its && !OTHERS.is_match(text)).then_some(folder)
    }

    /// The nearest folder with settings that are wanted.
    fn settings_above(
        &mut self,
        root: &Path,
        file: &Path,
        wanted: fn(&Settings) -> bool,
    ) -> Option<PathBuf> {
        folders_above(root, file).find(|folder| {
            let found = self
                .settings
                .entry(folder.clone())
                .or_insert_with(|| Settings::read(folder));
            wanted(found)
        })
    }

    fn package(&mut self, folder: &Path) -> Option<&Package> {
        self.packages
            .entry(folder.to_path_buf())
            .or_insert_with(|| Package::read(folder))
            .as_ref()
    }

    fn nearest_package(&mut self, root: &Path, file: &Path) -> PathBuf {
        folders_above(root, file)
            .find(|folder| self.package(folder).is_some())
            .unwrap_or_else(|| root.to_path_buf())
    }

    /// The nearest folder whose package says that it has tests for Vitest or Jest.
    fn script_tool(&mut self, root: &Path, file: &Path) -> Option<(PathBuf, Tool)> {
        folders_above(root, file).find_map(|folder| {
            let tool = self.package(&folder)?.tool?;
            Some((folder, tool))
        })
    }

    // --------------------------------------------------------------------- Python

    fn python_file(&mut self, root: &Path, path: &Path) {
        let Some(text) = read(path) else { return };
        let tests = python_tests(&text);
        if tests.is_empty() {
            return;
        }
        let folder = folders_above(root, path)
            .find(|folder| {
                [
                    "pytest.ini",
                    "pyproject.toml",
                    "tox.ini",
                    "setup.cfg",
                    "setup.py",
                ]
                .iter()
                .any(|name| folder.join(name).is_file())
            })
            .unwrap_or_else(|| root.to_path_buf());
        self.add(root, &folder, Tool::Pytest, path, tests, None);
    }

    // ------------------------------------------------------------------------- Go

    fn go_file(&mut self, root: &Path, path: &Path) {
        let Some(text) = read(path) else { return };
        // Without a module there is nothing that Go could run.
        let Some(folder) = folders_above(root, path).find(|folder| folder.join("go.mod").is_file())
        else {
            return;
        };
        let tests = go_tests(&text);
        if !tests.is_empty() {
            self.add(root, &folder, Tool::Go, path, tests, None);
        }
    }

    // ----------------------------------------------------------------------- Rust

    fn rust_package(&mut self, root: &Path, manifest: &Path) {
        static PACKAGE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?m)^\s*\[package\]").expect("valid pattern"));
        let (Some(folder), Some(text)) = (manifest.parent(), read(manifest)) else {
            return;
        };
        if !PACKAGE.is_match(&text) {
            return;
        }
        for (kind, start) in rust_targets(folder) {
            let Some(start_path) = below(folder, &start) else {
                continue;
            };
            for (file, module, tests) in rust_files(folder, &start, self.until) {
                if tests.is_empty() {
                    continue;
                }
                if self.is_full() {
                    return;
                }
                let target = Target::Cargo(CargoTarget {
                    kind: kind.clone(),
                    root: start_path.clone(),
                    module,
                });
                self.add(root, folder, Tool::Cargo, &file, tests, Some(target));
            }
        }
    }
}

/// The settings of tools that run tests in a browser.
struct Settings {
    /// The folders that Playwright's settings name for tests, as far as that is
    /// plain to read. Nothing where it has no settings.
    playwright: Option<Vec<PathBuf>>,
    cypress: bool,
}

impl Settings {
    fn read(folder: &Path) -> Self {
        static TESTS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"\btestDir\s*:\s*['"`]([^'"`$]+)['"`]"#).expect("valid pattern")
        });
        let file = |name: &str| {
            SCRIPT_ENDINGS
                .iter()
                .map(|end| folder.join(format!("{name}.config.{end}")))
                .find(|path| path.is_file())
        };
        Self {
            playwright: file("playwright").map(|path| {
                let text = read(&path).unwrap_or_default();
                TESTS
                    .captures_iter(&text)
                    .map(|found| plain_path(&folder.join(&found[1])))
                    // Everything of the project is there, and not only these tests.
                    .filter(|tests| tests != folder && tests.starts_with(folder))
                    .collect()
            }),
            cypress: file("cypress").is_some(),
        }
    }
}

struct Package {
    tool: Option<Tool>,
}

impl Package {
    fn read(folder: &Path) -> Option<Self> {
        let json: serde_json::Value =
            serde_json::from_str(&read(&folder.join("package.json"))?).ok()?;
        let has = |name: &str| {
            ["dependencies", "devDependencies", "peerDependencies"]
                .iter()
                .any(|kind| json[*kind].get(name).is_some())
        };
        let script = |name: &str| {
            json["scripts"].as_object().is_some_and(|scripts| {
                scripts
                    .values()
                    .filter_map(|script| script.as_str())
                    .any(|script| script.split_whitespace().any(|word| word == name))
            })
        };
        let settings = |name: &str| {
            SCRIPT_ENDINGS
                .iter()
                .any(|end| folder.join(format!("{name}.config.{end}")).is_file())
        };
        let uses = |name: &str| script(name) || settings(name);
        // Some projects keep both while they move from one to the other.
        let tool = if uses("vitest") {
            Some(Tool::Vitest)
        } else if uses("jest") || json.get("jest").is_some() {
            Some(Tool::Jest)
        } else if has("vitest") {
            Some(Tool::Vitest)
        } else if has("jest") {
            Some(Tool::Jest)
        } else {
            None
        };
        Some(Self { tool })
    }
}

pub(super) fn read(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    fs::read(path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

fn is_script(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ending| SCRIPT_ENDINGS.contains(&&*ending.to_string_lossy()))
}

/// The folders from the one of `file` up to `root`.
pub(super) fn folders_above<'a>(
    root: &'a Path,
    file: &'a Path,
) -> impl Iterator<Item = PathBuf> + 'a {
    file.ancestors()
        .skip(1)
        .take_while(move |folder| folder.starts_with(root))
        .map(Path::to_path_buf)
}

// --------------------------------------------------------------- reading the text

/// The text with its strings and comments blanked out, byte for byte in the same
/// place, so that what is left can be searched.
struct Code<'a> {
    text: &'a str,
    bare: Vec<u8>,
    lines: Vec<usize>,
    /// Where the bracket ends that opens at a place.
    closes: HashMap<usize, usize>,
}

impl<'a> Code<'a> {
    fn new(text: &'a str, blank: impl FnOnce(&[u8], &mut [u8])) -> Self {
        let mut bare = text.as_bytes().to_vec();
        blank(text.as_bytes(), &mut bare);
        let lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at + 1))
            .collect();
        let mut closes = HashMap::new();
        let mut open: [Vec<usize>; 3] = Default::default();
        for (at, byte) in bare.iter().enumerate() {
            match byte {
                b'(' => open[0].push(at),
                b'[' => open[1].push(at),
                b'<' => open[2].push(at),
                b')' | b']' | b'>' => {
                    let kind = [b')', b']', b'>'].iter().position(|end| end == byte);
                    if let Some(start) = kind.and_then(|kind| open[kind].pop()) {
                        closes.insert(start, at);
                    }
                }
                _ => {}
            }
        }
        Self {
            text,
            bare,
            lines,
            closes,
        }
    }

    fn line(&self, at: usize) -> Option<u32> {
        u32::try_from(self.lines.partition_point(|start| *start <= at)).ok()
    }

    fn skip_space(&self, mut at: usize) -> usize {
        while self.bare.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        at
    }

    /// The word that starts at `at`, or an empty one.
    fn word(&self, at: usize) -> &'a str {
        let length = self.bare[at.min(self.bare.len())..]
            .iter()
            .take_while(|byte| is_word(**byte))
            .count();
        self.text.get(at..at + length).unwrap_or("")
    }

    /// The last byte before `at` that is no space.
    fn before(&self, at: usize) -> Option<u8> {
        self.bare[..at]
            .iter()
            .rev()
            .find(|byte| !byte.is_ascii_whitespace())
            .copied()
    }

    /// The end of the round, square or angle bracket that opens at `at`.
    fn closing(&self, at: usize) -> Option<usize> {
        self.closes.get(&at).copied()
    }
}

/// About how many bytes these take.
fn size_of_tests(tests: &[TestCase]) -> usize {
    tests
        .iter()
        .map(|test| size_of::<TestCase>() + test.id.len())
        .sum()
}

/// The tests of one file, as far as they fit.
#[derive(Default)]
struct Tests {
    list: Vec<TestCase>,
    size: usize,
}

impl Tests {
    fn add(&mut self, test: TestCase) {
        self.size += size_of_tests(std::slice::from_ref(&test));
        self.list.push(test);
    }

    /// There is no room for more, or the groups around them are too many.
    fn is_full(&self, depth: usize) -> bool {
        self.size >= MAX_SIZE_OF_FILE || depth > MAX_DEPTH
    }
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

/// Blanks `from..to`, except for line ends.
fn blank(bare: &mut [u8], from: usize, to: usize) {
    let to = to.min(bare.len());
    for byte in bare.get_mut(from..to).into_iter().flatten() {
        if *byte != b'\n' {
            *byte = b' ';
        }
    }
}

/// Up to where there is no end for what starts with one of these characters. Without
/// this, each of many quotes in a long line would be looked for to its end.
#[derive(Default)]
struct NoEnd([usize; 3]);

impl NoEnd {
    fn look(
        &mut self,
        text: &[u8],
        at: usize,
        end: fn(&[u8], usize) -> Result<usize, usize>,
    ) -> Option<usize> {
        let kind = match text[at] {
            b'\'' => 0,
            b'"' => 1,
            _ => 2,
        };
        if at < self.0[kind] {
            return None;
        }
        end(text, at).map_err(|until| self.0[kind] = until).ok()
    }

    /// The end of a string on one line that starts at `at`, after its closing quote.
    fn string(&mut self, text: &[u8], at: usize) -> Option<usize> {
        self.look(text, at, string_end)
    }
}

/// Where the string ends, or up to where it was looked for.
fn string_end(text: &[u8], at: usize) -> Result<usize, usize> {
    let quote = text[at];
    let mut i = at + 1;
    while i < text.len() {
        match text[i] {
            b'\\' => i += 2,
            b'\n' => return Err(i),
            byte if byte == quote => return Ok(i + 1),
            _ => i += 1,
        }
    }
    Err(text.len())
}

fn line_end(text: &[u8], at: usize) -> usize {
    text[at..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(text.len(), |length| at + length)
}

fn find_from(text: &[u8], from: usize, wanted: &[u8]) -> Option<usize> {
    text.get(from..)?
        .windows(wanted.len())
        .position(|part| part == wanted)
        .map(|offset| from + offset)
}

// ------------------------------------------------------ JavaScript and TypeScript

const SUITES: [&str; 5] = ["describe", "suite", "context", "fdescribe", "xdescribe"];
const TESTS: [&str; 6] = ["it", "test", "specify", "fit", "xit", "xtest"];
const PLAIN_MODIFIERS: [&str; 12] = [
    "only",
    "skip",
    "todo",
    "concurrent",
    "sequential",
    "shuffle",
    "fails",
    "failing",
    // Playwright's.
    "fixme",
    "fail",
    "parallel",
    "serial",
];
/// These take something in brackets before the brackets with the name.
const MODIFIERS_WITH_VALUE: [&str; 4] = ["each", "for", "skipIf", "runIf"];

fn blank_script(text: &[u8], bare: &mut [u8]) {
    let mut no_end = NoEnd::default();
    let mut i = 0;
    while i < text.len() {
        let end = match text[i] {
            b'/' if text.get(i + 1) == Some(&b'/') => line_end(text, i),
            b'/' if text.get(i + 1) == Some(&b'*') => {
                find_from(text, i + 2, b"*/").map_or(text.len(), |end| end + 2)
            }
            b'/' => match starts_pattern(bare, i)
                .then(|| no_end.look(text, i, pattern_end))
                .flatten()
            {
                // The ends stay, as for a string.
                Some(end) => {
                    blank(bare, i + 1, end - 1);
                    i = end;
                    continue;
                }
                None => {
                    i += 1;
                    continue;
                }
            },
            b'\'' | b'"' => match no_end.string(text, i) {
                // The quotes stay, to tell a name from other code.
                Some(end) => {
                    blank(bare, i + 1, end - 1);
                    i = end;
                    continue;
                }
                // An apostrophe in the text of a page.
                None => i + 1,
            },
            b'`' => {
                let end = template_end(text, i, 0, &mut no_end);
                blank(bare, i + 1, end.saturating_sub(1));
                i = end;
                continue;
            }
            _ => {
                i += 1;
                continue;
            }
        };
        blank(bare, i, end);
        i = end;
    }
}

/// Whether the `/` at `at` starts a pattern, and does not divide.
fn starts_pattern(bare: &[u8], at: usize) -> bool {
    let before = bare[..at].trim_ascii_end();
    match before.last() {
        None => true,
        Some(b'>') => before.ends_with(b"=>"),
        Some(byte) if is_word(*byte) => {
            let word = before
                .iter()
                .rev()
                .take_while(|byte| is_word(**byte))
                .count();
            matches!(
                &before[before.len() - word..],
                b"return" | b"typeof" | b"case" | b"of" | b"in" | b"await" | b"yield"
            )
        }
        Some(byte) => b"(,=:[!&|?{;+-*%~^".contains(byte),
    }
}

fn pattern_end(text: &[u8], at: usize) -> Result<usize, usize> {
    let mut i = at + 1;
    let mut in_class = false;
    while i < text.len() {
        match text[i] {
            b'\\' => i += 1,
            b'\n' => return Err(i),
            b'[' => in_class = true,
            b']' => in_class = false,
            b'/' if !in_class => return Ok(i + 1),
            _ => {}
        }
        i += 1;
    }
    Err(text.len())
}

/// The end of the template that starts at `at`. Its `${}` can hold others.
fn template_end(text: &[u8], at: usize, depth: usize, no_end: &mut NoEnd) -> usize {
    let mut i = at + 1;
    while i < text.len() {
        match text[i] {
            b'\\' => i += 2,
            b'`' => return i + 1,
            b'$' if text.get(i + 1) == Some(&b'{') && depth < 20 => {
                i += 2;
                let mut open = 1;
                while i < text.len() && open > 0 {
                    i = match text[i] {
                        b'{' => {
                            open += 1;
                            i + 1
                        }
                        b'}' => {
                            open -= 1;
                            i + 1
                        }
                        b'\'' | b'"' => no_end.string(text, i).unwrap_or(i + 1),
                        b'`' => template_end(text, i, depth + 1, no_end),
                        _ => i + 1,
                    };
                }
            }
            _ => i += 1,
        }
    }
    text.len()
}

struct Part {
    text: String,
    pattern: Option<String>,
}

pub(super) fn script_tests(text: &str) -> Vec<TestCase> {
    let code = Code::new(text, blank_script);
    let mut tests = Tests::default();
    // The groups that are open at this point, with where each ends. Playwright has
    // some without a name.
    let mut open: Vec<(usize, Option<Part>)> = Vec::new();
    let mut i = 0;
    while i < code.bare.len() {
        if !is_word(code.bare[i]) {
            i += 1;
            continue;
        }
        let word = code.word(i);
        let start = i;
        i += word.len().max(1);
        let is_suite = SUITES.contains(&word);
        if !(is_suite || TESTS.contains(&word)) || code.before(start) == Some(b'.') {
            continue;
        }
        let Some(Call {
            bracket,
            looped,
            has_suite,
        }) = call_bracket(&code, i)
        else {
            continue;
        };
        let is_suite = is_suite || has_suite;
        open.retain(|(end, _)| *end > start);
        if tests.is_full(open.len()) {
            break;
        }
        let name = name_of_call(&code, bracket + 1, looped);
        if is_suite {
            let end = code.closing(bracket).unwrap_or(code.bare.len());
            let has_name = name.pattern.as_deref() != Some(ANYTHING)
                || !["…", "async", "function"].contains(&name.text.as_str());
            open.push((end, has_name.then_some(name)));
            i = bracket + 1;
        } else if name.pattern.as_deref() != Some(ANYTHING) {
            let groups = open.iter().filter_map(|(_, part)| part.as_ref());
            let parts: Vec<&Part> = groups.chain([&name]).collect();
            let names: Vec<String> = parts.iter().map(|part| part.text.clone()).collect();
            tests.add(TestCase {
                id: id_of(&names),
                name: names,
                line: code.line(start),
                added: false,
                patterns: parts.iter().map(|part| part.pattern.clone()).collect(),
            });
            i = bracket + 1;
        }
    }
    tests.list
}

struct Call {
    /// Where the brackets with the name open.
    bracket: usize,
    /// It stands for several tests.
    looped: bool,
    /// It is a group, as `test.describe` is.
    has_suite: bool,
}

/// Looks past modifiers such as `.skip` or `.each([…])`.
fn call_bracket(code: &Code, mut at: usize) -> Option<Call> {
    let mut looped = false;
    let mut has_suite = false;
    loop {
        at = code.skip_space(at);
        match code.bare.get(at)? {
            b'(' => {
                return Some(Call {
                    bracket: at,
                    looped,
                    has_suite,
                })
            }
            b'.' => {
                at = code.skip_space(at + 1);
                let word = code.word(at);
                at += word.len();
                if matches!(word, "describe" | "suite") {
                    has_suite = true;
                    continue;
                }
                if PLAIN_MODIFIERS.contains(&word) {
                    continue;
                }
                if !MODIFIERS_WITH_VALUE.contains(&word) {
                    return None;
                }
                looped |= matches!(word, "each" | "for");
                at = code.skip_space(at);
                if code.bare.get(at) == Some(&b'<') {
                    at = code.skip_space(code.closing(at)? + 1);
                }
                at = match code.bare.get(at)? {
                    b'(' => code.closing(at)? + 1,
                    // What a table in a template holds is blanked out.
                    b'`' => find_from(&code.bare, at + 1, b"`")? + 1,
                    _ => return None,
                };
            }
            _ => return None,
        }
    }
}

const ANYTHING: &str = ".*";

/// The name that a call gives as its first value, which starts at `at`.
fn name_of_call(code: &Code, at: usize, looped: bool) -> Part {
    let at = code.skip_space(at);
    if let Some(quote @ (b'\'' | b'"' | b'`')) = code.bare.get(at).copied() {
        // Nothing of the inside is left that could be a quote.
        if let Some(end) = find_from(&code.bare, at + 1, &[quote]) {
            let after = code.skip_space(end + 1);
            let raw = &code.text[at + 1..end];
            if raw.len() <= MAX_NAME && matches!(code.bare.get(after), None | Some(b',' | b')')) {
                let template = quote == b'`';
                return Part {
                    text: unescaped(raw),
                    pattern: pattern_of(raw, looped, template),
                };
            }
        }
    }
    // A class, a function or a value. What it is called is only known later.
    let end = code.bare[at..]
        .iter()
        .position(|byte| matches!(byte, b',' | b')' | b'(' | b'\n'))
        .map_or(code.bare.len(), |length| at + length);
    let text: String = code
        .text
        .get(at..end)
        .unwrap_or("")
        .trim()
        .chars()
        .take(60)
        .collect();
    Part {
        text: if text.is_empty() {
            "…".to_string()
        } else {
            text
        },
        pattern: Some(ANYTHING.to_string()),
    }
}

/// What the name can look like in a report, if it holds places for values.
fn pattern_of(raw: &str, looped: bool, template: bool) -> Option<String> {
    static VALUE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:%[-+ 0-9.]*[a-zA-Z#%$]|\$[A-Za-z_#][\w.]*)").expect("valid pattern")
    });
    let mut pattern = String::new();
    let mut plain = String::new();
    let mut has_value = false;
    let mut rest = raw;
    while let Some(next) = rest.chars().next() {
        let length = if template && rest.starts_with("${") {
            value_length(rest)
        } else if looped {
            VALUE.find(rest).map_or(0, |found| found.end())
        } else {
            0
        };
        if length > 0 {
            pattern.push_str(&escaped(&unescaped(&plain)));
            plain.clear();
            pattern.push_str(ANYTHING);
            has_value = true;
            rest = &rest[length..];
            continue;
        }
        // An escape is two characters that belong together.
        let length = if next == '\\' {
            1 + rest[1..].chars().next().map_or(0, char::len_utf8)
        } else {
            next.len_utf8()
        };
        plain.push_str(&rest[..length]);
        rest = &rest[length..];
    }
    pattern.push_str(&escaped(&unescaped(&plain)));
    has_value.then_some(pattern)
}

/// How long the `${…}` at the start of `text` is.
fn value_length(text: &str) -> usize {
    let mut depth = 0usize;
    for (at, character) in text.char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    text.len()
}

/// For a pattern that Rust, JavaScript and Go read the same way.
pub(super) fn escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if r"\^$.|?*+()[]{}".contains(character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

fn unescaped(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut characters = raw.chars().peekable();
    while let Some(character) = characters.next() {
        if character != '\\' {
            text.push(character);
            continue;
        }
        let code = |digits: String| {
            u32::from_str_radix(&digits, 16)
                .ok()
                .and_then(char::from_u32)
        };
        match characters.next() {
            Some('n') => text.push('\n'),
            Some('t') => text.push('\t'),
            Some('r') => text.push('\r'),
            Some('\n') | None => {}
            Some('x') => text.extend(code(characters.by_ref().take(2).collect())),
            Some('u') if characters.peek() == Some(&'{') => {
                characters.next();
                text.extend(code(
                    characters
                        .by_ref()
                        .take_while(|next| *next != '}')
                        .collect(),
                ));
            }
            Some('u') => text.extend(code(characters.by_ref().take(4).collect())),
            Some(other) => text.push(other),
        }
    }
    text
}

// ------------------------------------------------------------------------- Python

fn blank_python(text: &[u8], bare: &mut [u8]) {
    let mut no_end = NoEnd::default();
    let mut i = 0;
    while i < text.len() {
        let end = match text[i] {
            b'#' => line_end(text, i),
            quote @ (b'\'' | b'"') => {
                let triple = [quote; 3];
                if text[i..].starts_with(&triple) {
                    let mut at = i + 3;
                    loop {
                        match text.get(at) {
                            None => break text.len(),
                            Some(b'\\') => at += 2,
                            Some(_) if text[at..].starts_with(&triple) => break at + 3,
                            Some(_) => at += 1,
                        }
                    }
                } else {
                    no_end.string(text, i).unwrap_or(i + 1)
                }
            }
            _ => {
                i += 1;
                continue;
            }
        };
        blank(bare, i, end);
        i = end;
    }
}

pub(super) fn python_tests(text: &str) -> Vec<TestCase> {
    static DEFINITION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([ \t]*)(?:(class)|(?:async[ \t]+)?def)[ \t]+(\w+)[ \t]*(?:\(([^)\n]*))?")
            .expect("valid pattern")
    });
    let code = Code::new(text, blank_python);
    let bare = String::from_utf8_lossy(&code.bare);
    let mut tests = Tests::default();
    /// A definition that the next lines can be inside of, and whether tests can be.
    struct Scope {
        indent: usize,
        name: String,
        holds_tests: bool,
    }
    let mut scopes: Vec<Scope> = Vec::new();
    for (number, line) in (1u32..).zip(bare.lines()) {
        let Some(found) = DEFINITION.captures(line) else {
            continue;
        };
        let indent = found[1]
            .bytes()
            .map(|byte| if byte == b'\t' { 8 } else { 1 })
            .sum();
        scopes.retain(|scope| scope.indent < indent);
        if tests.is_full(scopes.len()) {
            break;
        }
        let name = found[3].to_string();
        let reachable = scopes.iter().all(|scope| scope.holds_tests);
        let is_class = found.get(2).is_some();
        if !is_class && name.starts_with("test") && reachable {
            let mut names: Vec<String> = scopes.iter().map(|scope| scope.name.clone()).collect();
            names.push(name.clone());
            tests.add(TestCase::new(names, Some(number)));
        }
        let holds_tests = is_class
            && (name.starts_with("Test")
                || found
                    .get(4)
                    .is_some_and(|bases| bases.as_str().contains("Test")));
        scopes.push(Scope {
            indent,
            name,
            holds_tests,
        });
    }
    tests.list
}

// ----------------------------------------------------------------------------- Go

fn blank_go(text: &[u8], bare: &mut [u8]) {
    let mut no_end = NoEnd::default();
    let mut i = 0;
    while i < text.len() {
        let end = match text[i] {
            b'/' if text.get(i + 1) == Some(&b'/') => line_end(text, i),
            b'/' if text.get(i + 1) == Some(&b'*') => {
                find_from(text, i + 2, b"*/").map_or(text.len(), |end| end + 2)
            }
            b'`' => find_from(text, i + 1, b"`").map_or(text.len(), |end| end + 1),
            b'"' | b'\'' => no_end.string(text, i).unwrap_or(i + 1),
            _ => {
                i += 1;
                continue;
            }
        };
        blank(bare, i, end);
        i = end;
    }
}

pub(super) fn go_tests(text: &str) -> Vec<TestCase> {
    static TEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^func[ \t]+((?:Test|Fuzz)(?:[^a-z(\s][^(\s]*)?)[ \t]*\(")
            .expect("valid pattern")
    });
    let code = Code::new(text, blank_go);
    let bare = String::from_utf8_lossy(&code.bare);
    (1u32..)
        .zip(bare.lines())
        .filter_map(|(number, line)| {
            let name = TEST.captures(line)?[1].to_string();
            (name != "TestMain").then(|| TestCase::new(vec![name], Some(number)))
        })
        .collect()
}

// --------------------------------------------------------------------------- Rust

/// The programs that Cargo makes of a package without being told, each with the
/// file that it starts from.
fn rust_targets(folder: &Path) -> Vec<(TargetKind, PathBuf)> {
    let mut targets = Vec::new();
    let lib = folder.join("src/lib.rs");
    if lib.is_file() {
        targets.push((TargetKind::Lib, lib));
    }
    let main = folder.join("src/main.rs");
    if main.is_file() {
        // Cargo calls it like the package, whose name this does not read.
        targets.push((TargetKind::Bin(String::new()), main));
    }
    for (place, kind) in [
        ("src/bin", TargetKind::Bin as fn(String) -> TargetKind),
        ("tests", TargetKind::Test),
    ] {
        let mut inside: Vec<PathBuf> = fs::read_dir(folder.join(place))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        inside.sort();
        for path in inside {
            let Some(name) = path
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
            else {
                continue;
            };
            if path.extension().is_some_and(|ending| ending == "rs") {
                targets.push((kind(name), path));
            } else if path.join("main.rs").is_file() {
                targets.push((kind(name), path.join("main.rs")));
            }
        }
    }
    targets
}

/// The files of a program, from `start` on along its `mod` lines, each with its
/// module and its tests.
fn rust_files(
    package: &Path,
    start: &Path,
    until: Instant,
) -> Vec<(PathBuf, Vec<String>, Vec<TestCase>)> {
    let mut files = Vec::new();
    let mut size = 0;
    let mut seen = BTreeSet::from([start.to_path_buf()]);
    // With whether the modules of a file are beside it, as for `mod.rs`.
    let mut waiting = VecDeque::from([(start.to_path_buf(), Vec::<String>::new(), true)]);
    while let Some((path, module, modules_beside)) = waiting.pop_front() {
        if size >= MAX_SIZE || Instant::now() > until {
            break;
        }
        let (Some(text), Some(folder)) = (read(&path), path.parent()) else {
            continue;
        };
        let source = rust_source(&text);
        let inner = if modules_beside {
            folder.to_path_buf()
        } else {
            path.with_extension("")
        };
        for declared in source.modules {
            let mut base = inner.clone();
            base.extend(&declared.inside);
            let candidates = match &declared.path {
                Some(given) if declared.inside.is_empty() => vec![(folder.join(given), true)],
                Some(given) => vec![(base.join(given), true)],
                None => vec![
                    (base.join(format!("{}.rs", declared.name)), false),
                    (base.join(&declared.name).join("mod.rs"), true),
                ],
            };
            let Some((file, beside)) = candidates.into_iter().find_map(|(file, beside)| {
                // `#[path]` can go up and down again.
                let file = plain_path(&file);
                (file.is_file() && file.starts_with(package)).then_some((file, beside))
            }) else {
                continue;
            };
            if module.len() < MAX_DEPTH && seen.len() < MAX_FILES && seen.insert(file.clone()) {
                let mut name = module.clone();
                name.extend(declared.inside);
                name.push(declared.name);
                waiting.push_back((file, name, beside));
            }
        }
        size += size_of_tests(&source.tests);
        files.push((path, module, source.tests));
    }
    files
}

/// `path` without its `..`, which [`Path::starts_with`] does not see through.
fn plain_path(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                plain.pop();
            }
            std::path::Component::CurDir => {}
            other => plain.push(other),
        }
    }
    plain
}

fn blank_rust(text: &[u8], bare: &mut [u8]) {
    let mut no_end = NoEnd::default();
    let mut i = 0;
    while i < text.len() {
        let end = match text[i] {
            b'/' if text.get(i + 1) == Some(&b'/') => line_end(text, i),
            b'/' if text.get(i + 1) == Some(&b'*') => {
                let mut depth = 1;
                let mut at = i + 2;
                while at < text.len() && depth > 0 {
                    if text[at..].starts_with(b"/*") {
                        depth += 1;
                        at += 2;
                    } else if text[at..].starts_with(b"*/") {
                        depth -= 1;
                        at += 2;
                    } else {
                        at += 1;
                    }
                }
                at
            }
            b'r' if (i == 0
                || !is_word(text[i - 1])
                || text[i - 1] == b'b'
                || text[i - 1] == b'c')
                && matches!(text.get(i + 1), Some(b'"' | b'#')) =>
            {
                let hashes = text[i + 1..]
                    .iter()
                    .take_while(|byte| **byte == b'#')
                    .count();
                if text.get(i + 1 + hashes) != Some(&b'"') {
                    i += 1;
                    continue;
                }
                let mut close = vec![b'"'];
                close.resize(1 + hashes, b'#');
                find_from(text, i + 2 + hashes, &close).map_or(text.len(), |end| end + close.len())
            }
            b'"' => {
                let mut at = i + 1;
                while at < text.len() && text[at] != b'"' {
                    at += if text[at] == b'\\' { 2 } else { 1 };
                }
                at + 1
            }
            // A character, and not a lifetime.
            b'\'' => {
                let length = match text.get(i + 1) {
                    Some(b'\\') => no_end.string(text, i).map(|end| end - i),
                    Some(byte) => {
                        let width = match byte {
                            0xF0.. => 4,
                            0xE0.. => 3,
                            0xC0.. => 2,
                            _ => 1,
                        };
                        (text.get(i + 1 + width) == Some(&b'\'')).then_some(width + 2)
                    }
                    None => None,
                };
                match length {
                    Some(length) => i + length,
                    None => {
                        i += 1;
                        continue;
                    }
                }
            }
            _ => {
                i += 1;
                continue;
            }
        };
        blank(bare, i, end);
        i = end;
    }
}

struct RustSource {
    tests: Vec<TestCase>,
    modules: Vec<Declared>,
}

/// A module that is in a file of its own.
struct Declared {
    name: String,
    /// The modules in this file that the line is inside of.
    inside: Vec<String>,
    path: Option<String>,
}

fn rust_source(text: &str) -> RustSource {
    let code = Code::new(text, blank_rust);
    let mut tests = Tests::default();
    let mut modules = Vec::new();
    // What each open brace belongs to: a module, or anything else.
    let mut scopes: Vec<Option<String>> = Vec::new();
    let mut is_test = false;
    let mut path = None;
    let mut i = 0;
    while i < code.bare.len() {
        let byte = code.bare[i];
        match byte {
            b'{' => scopes.push(None),
            b'}' => {
                scopes.pop();
            }
            b'#' if code.bare.get(i + 1) == Some(&b'[') => {
                let Some(end) = code.closing(i + 1) else {
                    break;
                };
                let inside = code.skip_space(i + 2);
                let length = code.bare[inside..end]
                    .iter()
                    .take_while(|byte| is_word(**byte) || **byte == b':')
                    .count();
                let attribute = &code.text[inside..inside + length];
                match attribute.rsplit("::").next() {
                    Some("test" | "rstest" | "test_case" | "quickcheck") => is_test = true,
                    Some("path") => {
                        path = code.text[inside..end].split('"').nth(1).map(str::to_string);
                    }
                    _ => {}
                }
                i = end + 1;
                continue;
            }
            _ => {}
        }
        if matches!(byte, b'{' | b'}' | b';') {
            is_test = false;
            path = None;
        }
        if !is_word(byte) {
            i += 1;
            continue;
        }
        if tests.is_full(scopes.len()) || modules.len() >= MAX_FILES {
            break;
        }
        let word = code.word(i);
        let start = i;
        i += word.len().max(1);
        if !matches!(word, "mod" | "fn") {
            continue;
        }
        let at = code.skip_space(i);
        let name = code.word(at);
        if name.is_empty() {
            continue;
        }
        if name.len() > MAX_NAME {
            break;
        }
        i = at + name.len();
        let inside = || scopes.iter().flatten().cloned().collect::<Vec<_>>();
        if word == "fn" {
            if std::mem::take(&mut is_test) && !name.starts_with('$') {
                let mut names = inside();
                names.push(name.to_string());
                tests.add(TestCase::new(names, code.line(start)));
            }
            continue;
        }
        let next = code.skip_space(i);
        match code.bare.get(next) {
            Some(b'{') => {
                scopes.push(Some(name.to_string()));
                i = next + 1;
            }
            Some(b';') => modules.push(Declared {
                name: name.to_string(),
                inside: inside(),
                path: path.take(),
            }),
            _ => {}
        }
        is_test = false;
        path = None;
    }
    RustSource {
        tests: tests.list,
        modules,
    }
}

#[cfg(test)]
pub(super) fn rust_tests(text: &str) -> Vec<TestCase> {
    rust_source(text).tests
}
