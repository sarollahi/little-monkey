//! Java and Kotlin tests that Gradle runs.
//!
//! Gradle has to be told a task, and which one it is depends on the module. What its
//! build file says is only looked at, since reading it properly means running it.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::{
    below, blank, escaped, find_from, folders_above, is_word, line_end, read, unescaped, Code,
    Found, NoEnd, Tests, ANYTHING, MAX_NAME,
};
use crate::test_list::{id_of, Target, TestCase, Tool, Unit};

/// A module of a Gradle build, as far as its tests need it.
pub(super) struct Module {
    /// The folder of the whole build.
    build: PathBuf,
    /// Such as `:app`, or nothing for the build's own folder.
    path: String,
    kind: Kind,
}

enum Kind {
    Jvm {
        /// What the build file says, for the names of further groups of tests.
        text: String,
    },
    Android {
        /// Each flavor has a task of its own, and only the one for all is known.
        flavors: bool,
    },
    /// For several platforms, with the task of the one that runs here.
    Shared { task: Option<String> },
}

impl Module {
    pub(super) fn read(root: &Path, folder: &Path) -> Option<Self> {
        static ANDROID: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)android\.(?:application|library|dynamic-feature)\b|^\s*android\s*\{")
                .expect("valid pattern")
        });
        static JVM: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"\bjvm\s*(?:\(\s*(?:["'](\w+)["'])?|\{)"#).expect("valid pattern")
        });
        let has = |folder: &Path, name: &str| {
            ["", ".kts"]
                .iter()
                .any(|end| folder.join(format!("{name}.gradle{end}")).is_file())
        };
        let text = read(&folder.join("build.gradle.kts"))
            .or_else(|| read(&folder.join("build.gradle")))?;
        let inside = folder.join("build.gradle");
        let build = folders_above(root, &inside)
            .find(|above| has(above, "settings"))
            .or_else(|| {
                folders_above(root, &inside)
                    .find(|above| above.join("gradle/wrapper/gradle-wrapper.jar").is_file())
            })
            .unwrap_or_else(|| folder.to_path_buf());
        let path: String = below(&build, folder)?
            .split('/')
            .filter(|part| !part.is_empty())
            .map(|part| format!(":{part}"))
            .collect();
        let android =
            ANDROID.is_match(&text) || folder.join("src/main/AndroidManifest.xml").is_file();
        let kind = if text.contains("multiplatform") {
            let task = match JVM.captures(&text) {
                Some(found) => {
                    let name = found.get(1).map_or("jvm", |name| name.as_str());
                    Some(format!("{name}Test"))
                }
                None => android.then(|| "testDebugUnitTest".to_string()),
            };
            Kind::Shared { task }
        } else if android {
            Kind::Android {
                flavors: text.contains("productFlavors") || text.contains("flavorDimensions"),
            }
        } else {
            Kind::Jvm { text }
        };
        Some(Self { build, path, kind })
    }

    /// The task for a folder of tests in `src`, and whether it takes names of tests.
    /// The ones that do not run are for a device, or for a build that is not made here.
    fn task(&self, set: &str) -> Option<(String, bool)> {
        let (task, by_name) = match &self.kind {
            Kind::Jvm { .. } if set == "test" => ("test", true),
            // By custom, its task has the same name.
            Kind::Jvm { text } if set.ends_with("Test") && text.contains(set) => (set, true),
            Kind::Android { flavors: true } if matches!(set, "test" | "testDebug") => {
                ("test", false)
            }
            Kind::Android { flavors: false } if matches!(set, "test" | "testDebug") => {
                ("testDebugUnitTest", true)
            }
            Kind::Shared { .. } if set == "androidUnitTest" => ("testDebugUnitTest", true),
            Kind::Shared { task: Some(task) } if set == "commonTest" || set == task => {
                (task.as_str(), true)
            }
            Kind::Shared { task: None } if set == "commonTest" => ("allTests", false),
            _ => return None,
        };
        Some((format!("{}:{task}", self.path), by_name))
    }
}

/// For `…/app/src/test/java/a/b/CTest.java`, the folder `…/app` and `test`.
fn source_set(path: &Path) -> Option<(PathBuf, String)> {
    path.ancestors().skip(1).find_map(|folder| {
        let name = |path: &Path| Some(path.file_name()?.to_str()?.to_string());
        if !matches!(&*name(folder)?, "java" | "kotlin") {
            return None;
        }
        let set = folder.parent()?;
        let source = set.parent()?;
        (name(source)? == "src").then_some((source.parent()?.to_path_buf(), name(set)?))
    })
}

impl Found {
    pub(super) fn jvm_file(&mut self, root: &Path, path: &Path) {
        let Some((folder, set)) = source_set(path) else {
            return;
        };
        if !folder.starts_with(root) || !(set == "testDebug" || set.ends_with("est")) {
            return;
        }
        let module = self
            .modules
            .entry(folder.clone())
            .or_insert_with(|| Module::read(root, &folder));
        let Some((build, (task, by_name))) = module
            .as_ref()
            .and_then(|module| Some((module.build.clone(), module.task(&set)?)))
        else {
            return;
        };
        let Some(text) = read(path) else { return };
        let source = jvm_source(&text, path.extension().is_some_and(|end| end == "kt"));
        // Those of another class can be inherited, and some tools have their own way
        // to write tests. A run tells.
        let usual = |name: &String| {
            ["Test", "Tests", "TestCase", "Spec"]
                .iter()
                .any(|end| name.ends_with(end))
        };
        if source.tests.is_empty() && !source.classes.iter().any(usual) {
            return;
        }
        let unit = Unit {
            name: task,
            package: source.package,
            classes: source.classes,
            by_name,
        };
        let target = Some(Target::Unit(unit));
        self.add(root, &build, Tool::Gradle, path, source.tests, target);
    }
}

fn blank_jvm(text: &[u8], bare: &mut [u8]) {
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
            // The quotes stay, as for a name in backticks.
            b'"' | b'\'' | b'`' => match no_end.string(text, i) {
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

pub(in crate::test_list) struct JvmSource {
    pub package: String,
    /// Those that are in no other, without the ones that cannot run by themselves.
    pub classes: Vec<String>,
    pub tests: Vec<TestCase>,
}

/// What stands for a test, and how many times it can run.
fn is_test(annotation: &str) -> Option<bool> {
    match annotation {
        "Test" => Some(false),
        "ParameterizedTest" | "RepeatedTest" | "TestFactory" | "TestTemplate" => Some(true),
        _ => None,
    }
}

pub(in crate::test_list) fn jvm_source(text: &str, kotlin: bool) -> JvmSource {
    static PACKAGE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^\s*package\s+([\w.`]+)").expect("valid pattern"));
    struct Scope {
        class: Option<String>,
        /// Nothing inside runs by itself.
        is_abstract: bool,
        /// Names alone make tests, as before there were annotations.
        by_name: bool,
    }
    /// A test that the next name belongs to.
    struct Waiting {
        line: Option<u32>,
        repeats: bool,
        title: Option<String>,
    }
    let code = Code::new(text, blank_jvm);
    let bare = String::from_utf8_lossy(&code.bare);
    let package = PACKAGE
        .captures(&bare)
        .map_or_else(String::new, |found| found[1].replace('`', ""));
    let mut classes = Vec::new();
    let mut tests = Tests::default();
    let mut repeating: Vec<usize> = Vec::new();
    let mut scopes: Vec<Scope> = Vec::new();
    let mut class: Option<Scope> = None;
    let mut waiting: Option<Waiting> = None;
    let mut title: Option<String> = None;
    let mut is_abstract = false;
    let mut is_internal = false;
    // JUnit 4 runs every test of such a class with each of its values.
    let has_values = bare.contains("Parameterized.class") || bare.contains("Parameterized::class");
    let mut i = 0;
    while i < code.bare.len() {
        match code.bare[i] {
            b'{' => scopes.push(class.take().unwrap_or(Scope {
                class: None,
                is_abstract: false,
                by_name: false,
            })),
            b'}' => {
                scopes.pop();
                (waiting, title) = (None, None);
                (is_abstract, is_internal) = (false, false);
            }
            b';' => {
                (waiting, title) = (None, None);
                (is_abstract, is_internal) = (false, false);
            }
            b'@' => {
                let mut at = i + 1;
                // The last part of `org.junit.Test`.
                let mut name = code.word(at);
                at += name.len();
                while code.bare.get(at) == Some(&b'.') {
                    name = code.word(at + 1);
                    at += 1 + name.len();
                }
                let open = code.skip_space(at);
                let end = (code.bare.get(open) == Some(&b'('))
                    .then(|| code.closing(open))
                    .flatten();
                if let Some(repeats) = is_test(name) {
                    waiting = Some(Waiting {
                        line: code.line(i),
                        repeats,
                        title: None,
                    });
                } else if let (true, Some(end)) = (name == "DisplayName", end) {
                    title = code.text[open + 1..end]
                        .split_once('"')
                        .and_then(|(_, rest)| rest.rsplit_once('"'))
                        .map(|(title, _)| unescaped(title))
                        .filter(|title| title.len() <= MAX_NAME);
                }
                i = end.map_or(at, |end| end + 1).max(i + 1);
                continue;
            }
            _ => {}
        }
        let byte = code.bare[i];
        if !is_word(byte) && byte != b'`' {
            i += 1;
            continue;
        }
        if tests.is_full(scopes.len()) {
            break;
        }
        let start = i;
        let word = if byte == b'`' {
            let end = find_from(&code.bare, i + 1, b"`").unwrap_or(i);
            i = end + 1;
            code.text.get(start + 1..end).unwrap_or("")
        } else {
            let word = code.word(i);
            i += word.len().max(1);
            word
        };
        if word.is_empty() || word.len() > MAX_NAME {
            continue;
        }
        if byte != b'`' && matches!(word, "abstract" | "sealed") {
            is_abstract = true;
            continue;
        }
        if kotlin && byte != b'`' && word == "internal" {
            is_internal = true;
            continue;
        }
        if byte != b'`'
            && matches!(word, "class" | "interface" | "object" | "record" | "enum")
            && !matches!(code.before(start), Some(b'.' | b':'))
        {
            let at = code.skip_space(i);
            let name = code.word(at);
            // `enum class`, and an object without a name.
            if name.is_empty() || name == "class" {
                continue;
            }
            i = at + name.len();
            let head = code.bare[i..]
                .iter()
                .position(|byte| matches!(byte, b'{' | b';' | b'}'))
                .map_or("", |length| bare.get(i..i + length).unwrap_or(""));
            let is_abstract = std::mem::take(&mut is_abstract) || word == "interface";
            is_internal = false;
            if scopes.is_empty() && !is_abstract {
                classes.push(name.to_string());
            }
            class = Some(Scope {
                class: Some(name.to_string()),
                is_abstract,
                by_name: head.contains("TestCase"),
            });
            (waiting, title) = (None, None);
            continue;
        }
        let is_call = code.bare.get(code.skip_space(i)) == Some(&b'(');
        if kotlin && word == "fun" {
            // Whatever class came before had no body.
            class = None;
        }
        if !is_call {
            continue;
        }
        let in_class = scopes
            .iter()
            .all(|scope| scope.class.is_some() && !scope.is_abstract)
            && !scopes.is_empty();
        let found = waiting.take().map(|waiting| Waiting {
            title: title.take(),
            ..waiting
        });
        // `void testX()`, or `fun testX()`.
        let by_name = || {
            let before = bare.get(..start)?.trim_end();
            (word.starts_with("test")
                && scopes.last().is_some_and(|scope| scope.by_name)
                && (before.ends_with("void") || before.ends_with("fun")))
            .then(|| Waiting {
                line: code.line(start),
                repeats: false,
                title: None,
            })
        };
        is_abstract = false;
        let is_internal = std::mem::take(&mut is_internal);
        let Some(found) = found.or_else(by_name) else {
            continue;
        };
        if !in_class {
            continue;
        }
        let mut names: Vec<String> = scopes
            .iter()
            .filter_map(|scope| scope.class.clone())
            .collect();
        let mut patterns = vec![None; names.len()];
        names.push(word.to_string());
        // The report has the title, if there is one, and a repeated test with its values.
        // An internal one has the name of its module at the end.
        let mut pattern = escaped(word);
        if let Some(title) = &found.title {
            pattern = format!("(?:{pattern}|{})", escaped(title));
        }
        if is_internal {
            pattern.push_str(r"(?:\$\w+)?");
        }
        if found.repeats {
            repeating.push(tests.list.len());
            pattern.push_str(r"(?:\(.*\))?");
        }
        if found.repeats || has_values {
            pattern.push_str(r"(?:\[.*\])?");
        }
        let is_more = found.repeats || has_values || is_internal || found.title.is_some();
        patterns.push(is_more.then_some(pattern));
        tests.add(TestCase {
            id: id_of(&names),
            name: names,
            line: found.line,
            added: false,
            patterns,
        });
    }
    // Most reports have only the values. That says enough if there is no other.
    for &index in &repeating {
        let class = |test: &TestCase| test.name[..test.name.len() - 1].to_vec();
        let own = class(&tests.list[index]);
        let others = repeating
            .iter()
            .filter(|other| class(&tests.list[**other]) == own);
        if others.count() == 1 {
            if let Some(Some(pattern)) = tests.list[index].patterns.last_mut() {
                pattern.push_str(&format!(r"|\[\d+\]{ANYTHING}|repetition \d+ of \d+"));
            }
        }
    }
    JvmSource {
        package,
        classes,
        tests: tests.list,
    }
}
