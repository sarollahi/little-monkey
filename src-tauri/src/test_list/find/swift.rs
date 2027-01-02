//! Swift tests, of a package or of an Xcode project: XCTest and Swift Testing.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::{
    below, blank, find_from, folders_above, is_word, line_end, read, Code, Found, NoEnd, Tests,
    MAX_NAME,
};
use crate::test_list::{Target, TestCase, Tool, Unit};

/// What is beside or above Swift files.
pub(super) enum SwiftHome {
    Package,
    /// With the targets that the project's schemes test, as far as they say it.
    Project(Vec<String>),
}

/// How an Xcode project is opened, and what of it is tested.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::test_list) struct XcodeProject {
    /// `-workspace` or `-project`.
    pub option: &'static str,
    pub path: PathBuf,
    pub scheme: String,
    pub targets: Vec<String>,
    /// Whether it is an app for a phone, which needs a simulator.
    pub for_phone: bool,
}

/// The entries of `folder` with this ending, by name.
fn with_ending(folder: &Path, ending: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|end| end == ending))
        .collect();
    found.sort();
    found
}

impl XcodeProject {
    pub(in crate::test_list) fn read(folder: &Path) -> Option<Self> {
        static TESTED: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?s)<TestableReference(.*?)</TestableReference>"#).expect("valid pattern")
        });
        static NAME: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"BlueprintName\s*=\s*"([^"]+)""#).expect("valid pattern")
        });
        let project = with_ending(folder, "xcodeproj").into_iter().next()?;
        // With packages from CocoaPods, only the workspace has everything.
        let workspace = with_ending(folder, "xcworkspace").into_iter().next();
        let mut schemes: Vec<(String, Vec<String>)> = workspace
            .iter()
            .chain([&project])
            .flat_map(|path| with_ending(&path.join("xcshareddata/xcschemes"), "xcscheme"))
            .filter_map(|path| {
                let text = read(&path)?;
                let targets = TESTED
                    .captures_iter(&text)
                    .filter(|found| !found[1].contains(r#"skipped = "YES""#))
                    .filter_map(|found| Some(NAME.captures(&found[1])?[1].to_string()))
                    .collect();
                Some((path.file_stem()?.to_str()?.to_string(), targets))
            })
            .collect();
        // The first of those that test the most.
        schemes.sort_by_key(|(_, targets)| std::cmp::Reverse(targets.len()));
        let (scheme, targets) = schemes.into_iter().next().unwrap_or_else(|| {
            // Xcode makes one with this name where a project has none.
            let name = project.file_stem().unwrap_or_default();
            (name.to_string_lossy().into_owned(), Vec::new())
        });
        let settings = read(&project.join("project.pbxproj")).unwrap_or_default();
        let for_phone = settings.contains("SDKROOT = iphoneos")
            || (settings.contains("IPHONEOS_DEPLOYMENT_TARGET")
                && !settings.contains("MACOSX_DEPLOYMENT_TARGET"));
        Some(Self {
            option: if workspace.is_some() {
                "-workspace"
            } else {
                "-project"
            },
            path: workspace.unwrap_or(project),
            scheme,
            targets,
            for_phone,
        })
    }
}

impl SwiftHome {
    fn read(folder: &Path) -> Option<Self> {
        if folder.join("Package.swift").is_file() {
            return Some(Self::Package);
        }
        XcodeProject::read(folder).map(|project| Self::Project(project.targets))
    }
}

impl Found {
    pub(super) fn swift_file(&mut self, root: &Path, path: &Path) {
        static TESTS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)^\s*(?:@testable\s+)?import\s+(?:XCTest|Testing)\b")
                .expect("valid pattern")
        });
        let Some(text) = read(path).filter(|text| TESTS.is_match(text)) else {
            return;
        };
        let Some(folder) = folders_above(root, path).find(|folder| {
            self.swift
                .entry(folder.clone())
                .or_insert_with(|| SwiftHome::read(folder))
                .is_some()
        }) else {
            return;
        };
        let Some(inner) = below(&folder, path) else {
            return;
        };
        let parts: Vec<&str> = inner.split('/').collect();
        let (tool, name) = match &self.swift[&folder] {
            Some(SwiftHome::Project(targets)) => {
                let folders = &parts[..parts.len() - 1];
                let known = folders
                    .iter()
                    .find(|part| targets.iter().any(|target| target == *part))
                    .map(|part| (*part).to_string());
                // By custom, a target and its folder have the same name.
                let usual = || folders.iter().find(|part| part.ends_with("Tests"));
                let name = match targets.as_slice() {
                    [only] => Some(only.clone()),
                    [] => usual().map(|part| (*part).to_string()),
                    _ => known,
                };
                (Tool::Xcode, name.unwrap_or_default())
            }
            // `Tests/<target>/…` is where a package has them if it says nothing else.
            _ => match parts.as_slice() {
                ["Tests", target, _, ..] => (Tool::Swift, (*target).to_string()),
                _ => (Tool::Swift, String::new()),
            },
        };
        let source = swift_source(&text);
        if source.tests.is_empty() {
            return;
        }
        let unit = Unit {
            name,
            package: String::new(),
            classes: source.types,
            by_name: !source.has_functions,
        };
        let target = Some(Target::Unit(unit));
        self.add(root, &folder, tool, path, source.tests, target);
    }
}

fn blank_swift(text: &[u8], bare: &mut [u8]) {
    let mut no_end = NoEnd::default();
    let mut i = 0;
    while i < text.len() {
        let end = match text[i] {
            b'/' if text.get(i + 1) == Some(&b'/') => line_end(text, i),
            b'/' if text.get(i + 1) == Some(&b'*') => {
                find_from(text, i + 2, b"*/").map_or(text.len(), |end| end + 2)
            }
            b'"' if text[i..].starts_with(b"\"\"\"") => {
                find_from(text, i + 3, b"\"\"\"").map_or(text.len(), |end| end + 3)
            }
            b'"' => no_end.string(text, i).unwrap_or(i + 1),
            // A name of any words. Its ends stay.
            b'`' => match no_end.string(text, i) {
                Some(end) => {
                    blank(bare, i + 1, end - 1);
                    i = end;
                    continue;
                }
                None => i + 1,
            },
            _ => {
                i += 1;
                continue;
            }
        };
        blank(bare, i, end);
        i = end;
    }
}

pub(in crate::test_list) struct SwiftSource {
    /// Those that are in no other.
    pub types: Vec<String>,
    pub tests: Vec<TestCase>,
    /// Some are functions of Swift Testing, and not methods of an `XCTestCase`.
    pub has_functions: bool,
}

/// The name that starts at `at`, without the backticks it may be in, and its end.
fn name_at<'a>(code: &Code<'a>, at: usize) -> (&'a str, usize) {
    if code.bare.get(at) != Some(&b'`') {
        let name = code.word(at);
        return (name, at + name.len());
    }
    let end = find_from(&code.bare, at + 1, b"`").unwrap_or(at);
    (code.text.get(at + 1..end).unwrap_or(""), end + 1)
}

pub(in crate::test_list) fn swift_source(text: &str) -> SwiftSource {
    struct Scope {
        name: Option<String>,
        for_xctest: bool,
    }
    let code = Code::new(text, blank_swift);
    let bare = String::from_utf8_lossy(&code.bare);
    let mut source = SwiftSource {
        types: Vec::new(),
        tests: Vec::new(),
        has_functions: false,
    };
    let mut tests = Tests::default();
    // Types that were said to be an `XCTestCase`, for what an extension adds.
    let mut for_xctest: Vec<String> = Vec::new();
    let mut scopes: Vec<Scope> = Vec::new();
    let mut next: Option<Scope> = None;
    let mut marked = None;
    let mut i = 0;
    while i < code.bare.len() {
        match code.bare[i] {
            b'{' => scopes.push(next.take().unwrap_or(Scope {
                name: None,
                for_xctest: false,
            })),
            b'}' => {
                scopes.pop();
                marked = None;
            }
            b'@' => {
                let name = code.word(i + 1);
                let after = i + 1 + name.len();
                if name == "Test" {
                    marked = Some(code.line(i));
                }
                // What is in its brackets can have braces.
                let open = code.skip_space(after);
                i = (code.bare.get(open) == Some(&b'('))
                    .then(|| code.closing(open))
                    .flatten()
                    .map_or(after.max(i + 1), |end| end + 1);
                continue;
            }
            _ => {}
        }
        if !is_word(code.bare[i]) {
            i += 1;
            continue;
        }
        if tests.is_full(scopes.len()) {
            break;
        }
        let word = code.word(i);
        let start = i;
        i += word.len().max(1);
        let is_type = matches!(word, "class" | "struct" | "actor" | "enum" | "extension");
        if !(is_type || word == "func") || code.before(start) == Some(b'.') {
            continue;
        }
        let at = code.skip_space(i);
        let (name, end) = name_at(&code, at);
        // `class func` and `class var` belong to a type and make none.
        if name.is_empty() || name.len() > MAX_NAME || matches!(name, "func" | "var" | "let") {
            continue;
        }
        i = end;
        if is_type {
            let head = code.bare[i..]
                .iter()
                .position(|byte| matches!(byte, b'{' | b'}'))
                .map_or("", |length| bare.get(i..i + length).unwrap_or(""));
            let is_case = head.contains("TestCase")
                || (word == "extension" && for_xctest.iter().any(|known| known == name));
            if is_case {
                for_xctest.push(name.to_string());
            }
            if scopes.is_empty() && !source.types.iter().any(|known| known == name) {
                source.types.push(name.to_string());
            }
            next = Some(Scope {
                name: Some(name.to_string()),
                for_xctest: is_case,
            });
            marked = None;
            continue;
        }
        let line = match marked.take() {
            Some(line) => {
                source.has_functions = true;
                line
            }
            None if name.starts_with("test")
                && scopes.last().is_some_and(|scope| scope.for_xctest)
                // With parameters, or for the type and not for its values, it is none.
                && code.closing(code.skip_space(i)).is_some_and(|end| {
                    bare.get(code.skip_space(i) + 1..end)
                        .is_some_and(|inside| inside.trim().is_empty())
                })
                && !bare
                    .get(..start)
                    .is_some_and(|before| before.trim_end().ends_with("static")) =>
            {
                code.line(start)
            }
            None => continue,
        };
        if scopes.iter().any(|scope| scope.name.is_none()) {
            continue;
        }
        let mut names: Vec<String> = scopes
            .iter()
            .filter_map(|scope| scope.name.clone())
            .collect();
        names.push(name.to_string());
        tests.add(TestCase::new(names, line));
    }
    source.tests = tests.list;
    source
}
