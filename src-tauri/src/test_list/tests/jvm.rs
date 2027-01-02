//! Gradle. There is no Gradle here, so its reports are written after the source of
//! the class that makes them, and not recorded.

use super::find::jvm::jvm_source;
use super::*;

#[test]
fn java_tests_are_found_in_their_classes() {
    let text = r#"package com.example.shop;
import org.junit.jupiter.api.*;
/* @Test void notThis() {} */
@DisplayName("The shop")
class ShopTest extends Base {
    private static final String BRACE = "{ @Test void norThis() {} }";
    private static final char QUOTE = '"';
    @BeforeEach void setUp() { start(); }
    @Test
    void pays() { assertEquals(1, 2); }
    @Test @DisplayName("waits for an answer (slow)") public void waits() throws Exception {}
    @org.junit.jupiter.api.Test @Timeout(value = 5) void hasItsFullName() {}
    @ParameterizedTest(name = "{0} {index}")
    @ValueSource(strings = {"a", "b"})
    void takes(String value) {}
    void helper() { new Thread() { public void run() {} }.start(); }
    @Nested class WhenEmpty {
        @RepeatedTest(3) void says() {}
    }
    static class Data { }
}
abstract class BaseTest { @Test void inherited() {} }
interface Contract { @Test default void kept() {} }
class OldTest extends junit.framework.TestCase {
    public void testOld() {}
    public void other() {}
    private String testName() { return null; }
}
"#;
    let source = jvm_source(text, false);
    assert_eq!(source.package, "com.example.shop");
    assert_eq!(source.classes, ["ShopTest", "OldTest"]);
    assert_eq!(
        names(&source.tests),
        named(&[
            ("ShopTest > pays", 9),
            ("ShopTest > waits", 11),
            ("ShopTest > hasItsFullName", 12),
            ("ShopTest > takes", 13),
            ("ShopTest > WhenEmpty > says", 18),
            ("OldTest > testOld", 25),
        ])
    );
}

#[test]
fn kotlin_tests_are_found_with_names_of_any_words() {
    let text = r#"package com.example

import kotlin.test.Test

data class Row(val value: Int)
sealed interface State { data object Empty : State }

class RowTest {
    private val rows = listOf("${Row(1)} {")
    @Test fun `adds two rows, and {keeps} them`() = runTest { rows.size }
    @get:Rule val rule = Rule()
    @Test
    internal fun counts() { run { object : Runnable { override fun run() {} } } }
    companion object { const val X = 1 }
}
"#;
    let source = jvm_source(text, true);
    assert_eq!(source.package, "com.example");
    assert_eq!(source.classes, ["Row", "RowTest"]);
    assert_eq!(
        names(&source.tests),
        named(&[
            ("RowTest > adds two rows, and {keeps} them", 10),
            ("RowTest > counts", 12),
        ])
    );
}

#[test]
fn unfinished_java_and_swift_do_not_hang_or_panic() {
    let java =
        "package a; class ATest { @Test void a() { \"{\" } @DisplayName(\"é\") @Test void `b";
    let swift =
        "import XCTest\nclass A: XCTestCase { func testA() { \"é\\( \" } @Test(\"x\") func b(";
    for end in 0..java.len() {
        if java.is_char_boundary(end) {
            jvm_source(&java[..end], end % 2 == 0);
        }
    }
    for end in 0..swift.len() {
        if swift.is_char_boundary(end) {
            find::swift::swift_source(&swift[..end]);
        }
    }
    let deep = "class A {".repeat(20_000);
    jvm_source(&deep, false);
    find::swift::swift_source(&deep);
}

const ANDROID: &str =
    "plugins { id(\"com.android.application\") }\nandroid { namespace = \"a\" }\n";
const TEST: &str =
    "package a.b;\nclass ATest {\n  @Test void adds() {}\n  @Test void keeps() {}\n}\n";

fn build() -> Project {
    Project::new(&[
        ("gradle/wrapper/gradle-wrapper.jar", ""),
        ("settings.gradle.kts", "include(\":app\", \":core:text\")"),
        ("build.gradle.kts", ""),
        ("app/build.gradle.kts", ANDROID),
        ("app/src/test/java/a/b/ATest.java", TEST),
        // For a device.
        (
            "app/src/androidTest/java/a/b/OnDeviceTest.java",
            &TEST.replace("ATest", "OnDeviceTest"),
        ),
        (
            "core/text/build.gradle",
            "plugins { id 'java' }\nsourceSets { integrationTest {} }",
        ),
        ("core/text/src/test/java/a/b/ATest.java", TEST),
        (
            "core/text/src/integrationTest/kotlin/SlowTest.kt",
            "class SlowTest { @Test fun `is slow`() {} }",
        ),
        // Help for tests that is none itself.
        (
            "core/text/src/test/java/a/b/Help.java",
            "package a.b; class Help {}",
        ),
        (
            "core/text/src/main/java/a/b/Text.java",
            "package a.b; class Text {}",
        ),
    ])
}

#[test]
fn modules_of_a_build_have_a_task_each() {
    let project = build();
    let group = project.group("gradle:");
    let tasks: Vec<(&str, &str)> = group
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.unit().unwrap().name.as_str()))
        .collect();
    assert_eq!(
        tasks,
        [
            ("app/src/test/java/a/b/ATest.java", ":app:testDebugUnitTest"),
            (
                "core/text/src/integrationTest/kotlin/SlowTest.kt",
                ":core:text:integrationTest"
            ),
            ("core/text/src/test/java/a/b/ATest.java", ":core:text:test"),
        ]
    );
}

/// Where a build has flavors, there is a task for each, and only the one for all of
/// them is known, which takes no names.
#[test]
fn flavors_and_platforms_get_a_task_that_exists() {
    let project = Project::new(&[
        ("settings.gradle", ""),
        (
            "app/build.gradle",
            &format!("{ANDROID} android {{ productFlavors {{ a {{}} }} }}"),
        ),
        ("app/src/test/java/a/b/ATest.java", TEST),
        (
            "shared/build.gradle.kts",
            "plugins { kotlin(\"multiplatform\") }\nkotlin { jvm(\"desktop\"); iosArm64() }",
        ),
        (
            "shared/src/commonTest/kotlin/CTest.kt",
            "class CTest { @Test fun c() {} }",
        ),
        (
            "shared/src/iosTest/kotlin/ITest.kt",
            "class ITest { @Test fun i() {} }",
        ),
    ]);
    let group = project.group("gradle:");
    let units: Vec<(&str, bool)> = group
        .files
        .iter()
        .map(|file| file.unit().unwrap())
        .map(|unit| (unit.name.as_str(), unit.by_name))
        .collect();
    assert_eq!(units, [(":app:test", false), (":shared:desktopTest", true)]);
}

#[test]
fn gradle_is_called_without_a_shell() {
    if plan_needs("java") {
        return;
    }
    let project = build();
    let fixed = [
        "-classpath",
        "ROOT/gradle/wrapper/gradle-wrapper.jar",
        "org.gradle.wrapper.GradleWrapperMain",
        "--console=plain",
        "--continue",
        "--no-daemon",
        "--init-script",
        "REPORT/results.gradle",
        "-PlittleMonkeyResults=REPORT/results",
    ];
    let with = |more: &[&str]| -> Vec<String> {
        fixed
            .iter()
            .chain(more)
            .map(|arg| (*arg).to_string())
            .collect()
    };
    assert_eq!(
        args(&project, "gradle:", None),
        with(&[
            ":app:testDebugUnitTest",
            ":core:text:integrationTest",
            ":core:text:test"
        ])
    );
    let chosen = vec![
        choose(
            "app/src/test/java/a/b/ATest.java",
            Some(&[&["ATest", "keeps"]]),
        ),
        choose("core/text/src/integrationTest/kotlin/SlowTest.kt", None),
    ];
    assert_eq!(
        args(&project, "gradle:", Some(chosen)),
        with(&[
            ":app:testDebugUnitTest",
            "--tests=a.b.ATest.keeps",
            ":core:text:integrationTest",
            "--tests=SlowTest",
            "--tests=SlowTest$*",
        ])
    );
}

fn read(project: &Project, written: &[(&str, &str)], out: &str) -> RunReport {
    let mut group = project.group("gradle:");
    let all = Selection::new(&mut group, None).unwrap();
    let written: Vec<Written> = written
        .iter()
        .map(|(name, text)| Written {
            name: (*name).to_string(),
            text: (*text).to_string(),
        })
        .collect();
    let printed = Printed {
        code: Some(1),
        stdout: String::new(),
        stderr: out.to_string(),
    };
    RunReport::read(&project.0, group, &all, &written, &printed, 1)
}

const REPORT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="a.b.ATest" tests="2" skipped="0" failures="1" errors="0" time="0.01">
  <properties/>
  <testcase name="adds()" classname="a.b.ATest" time="0.004">
    <failure message="org.opentest4j.AssertionFailedError: expected: &lt;3&gt; but was: &lt;2&gt;" type="org.opentest4j.AssertionFailedError">org.opentest4j.AssertionFailedError: expected: &lt;3&gt; but was: &lt;2&gt;
	at org.junit.jupiter.api.AssertionUtils.fail(AssertionUtils.java:55)
	at a.b.Help.check(Help.java:7)
	at a.b.ATest.adds(ATest.java:3)
	at java.base/java.lang.reflect.Method.invoke(Method.java:580)
</failure>
  </testcase>
  <testcase name="keeps()" classname="a.b.ATest" time="0.001"/>
  <system-out><![CDATA[<testcase name="keeps()" classname="a.b.ATest"><failure message="made up"/></testcase>]]></system-out>
</testsuite>
"#;

#[test]
fn the_same_class_in_two_modules_has_two_results() {
    let project = build();
    let other = REPORT.replace("keeps()", "adds()");
    let written = [
        (".app.testDebugUnitTest/TEST-a.b.ATest.xml", REPORT),
        (".core.text.test/TEST-a.b.ATest.xml", other.as_str()),
        // It says something about a module that is not there.
        (".far.test/TEST-a.b.ATest.xml", REPORT),
    ];
    let report = read(&project, &written, "");
    assert_eq!(report.ended, Ended::Finished, "{report:?}");
    let in_app = |name: &str| {
        result(
            &report.files,
            "app/src/test/java/a/b/ATest.java",
            &["ATest", name],
        )
    };
    let adds = in_app("adds");
    assert_eq!(
        (adds.outcome, adds.duration_ms),
        (Outcome::Failed, Some(4.0))
    );
    let failure = adds.failure.as_ref().unwrap();
    assert_eq!(failure.place, place("app/src/test/java/a/b/ATest.java", 3));
    assert!(!failure.message.contains("org.junit"), "{failure:?}");
    let compared = failure.compared.as_ref().unwrap();
    assert_eq!((&*compared.expected, &*compared.actual), ("3", "2"));
    assert_eq!(in_app("keeps").outcome, Outcome::Passed);
    let in_core = |name: &str| {
        result(
            &report.files,
            "core/text/src/test/java/a/b/ATest.java",
            &["ATest", name],
        )
    };
    assert_eq!(in_core("adds").outcome, Outcome::Failed);
    assert_eq!(in_core("keeps").outcome, Outcome::NotRun);
}

#[test]
fn titles_values_and_inner_classes_find_their_way_back() {
    let text = r#"package a;
class ATest {
  @Test @DisplayName("waits (slow)") void waits() {}
  @ParameterizedTest @ValueSource(ints = {1, 2}) void takes(int value) {}
  @Nested class Inner { @Test void says() {} }
  @Test void added() {}
}
"#;
    let project = Project::new(&[("build.gradle", ""), ("src/test/java/a/ATest.java", text)]);
    let case = |class: &str, name: &str, inside: &str| {
        format!("<testcase name=\"{name}\" classname=\"{class}\" time=\"0\">{inside}</testcase>")
    };
    let written = [
        case("a.ATest", "waits (slow)", ""),
        case("a.ATest", "[1] 1", ""),
        case(
            "a.ATest",
            "[2] 2",
            "<failure message=\"no\">java.lang.Error: no</failure>",
        ),
        case("a.ATest$Inner", "says()", "<skipped/>"),
        case("a.ATest", "only the run shows it", ""),
    ]
    .concat();
    let written = format!("<testsuite>{written}</testsuite>");
    let report = read(&project, &[(".test/TEST-a.ATest.xml", &written)], "");
    let of = |name: &[&str]| result(&report.files, "src/test/java/a/ATest.java", name).outcome;
    assert_eq!(of(&["ATest", "waits"]), Outcome::Passed);
    assert_eq!(of(&["ATest", "takes"]), Outcome::Failed);
    assert_eq!(of(&["ATest", "Inner", "says"]), Outcome::Skipped);
    assert_eq!(of(&["ATest", "added"]), Outcome::NotRun);
    assert_eq!(of(&["ATest", "only the run shows it"]), Outcome::Passed);
}

#[test]
fn a_build_that_does_not_work_is_no_passed_run() {
    let project = build();
    let path = project.0.join("app/src/test/java/a/b/ATest.java");
    let out = format!(
        "{}:4: error: cannot find symbol\n  @Test void keeps() {{ x(); }}\n\nFAILURE: Build failed with an exception.\n",
        path.display()
    );
    let report = read(&project, &[], &out);
    assert_eq!(report.ended, Ended::Finished, "{report:?}");
    let file = report
        .files
        .iter()
        .find(|file| file.path.starts_with("app/"))
        .unwrap();
    assert_eq!(file.failure.as_ref().unwrap().message, "cannot find symbol");
    assert!(report
        .files
        .iter()
        .flat_map(|file| file.tests.values())
        .all(|test| test.outcome == Outcome::NotRun));

    // In the code under test, it is about none of the files.
    let path = project.0.join("core/text/src/main/java/a/b/Text.kt");
    fs::write(&path, "").unwrap();
    let out = format!("e: file://{}:1:5 Unresolved reference: x\n", path.display());
    let report = read(&project, &[], &out);
    assert_eq!(report.ended, Ended::Failed);
    assert!(report.detail.unwrap().contains("Unresolved reference: x"));
}

#[test]
fn a_gradle_report_can_be_cut_or_made_up() {
    let project = build();
    let hostile = [
        String::new(),
        "<testsuite><testcase".to_string(),
        "<testcase name=\"adds()\" classname=\"../../x\"/>".to_string(),
        "<testcase/>".repeat(1_000),
        format!(
            "<!DOCTYPE x [<!ENTITY a \"{}\">]><testsuite>&a;</testsuite>",
            "b".repeat(99)
        ),
    ];
    for written in &hostile {
        let report = read(
            &project,
            &[(".app.testDebugUnitTest/TEST-x.xml", written)],
            "",
        );
        let mut tests = report.files.iter().flat_map(|file| file.tests.values());
        assert!(
            tests.all(|test| test.outcome == Outcome::NotRun),
            "{written}"
        );
        assert_eq!(report.ended, Ended::Failed, "{written}");
    }
    let end = REPORT.find("  <testcase name=\"keeps").unwrap();
    let report = read(
        &project,
        &[(".app.testDebugUnitTest/TEST-x.xml", &REPORT[..end])],
        "",
    );
    let of = |name: &str| {
        result(
            &report.files,
            "app/src/test/java/a/b/ATest.java",
            &["ATest", name],
        )
        .outcome
    };
    assert_eq!(
        (of("adds"), of("keeps")),
        (Outcome::Failed, Outcome::NotRun)
    );
}

/// A wrapper that only looks at what it was called with and writes a report. It shows
/// that Java starts it, and not what Gradle would do.
#[tokio::test]
async fn a_wrapper_gets_its_tasks_and_its_folder() {
    if plan_needs("java") || plan_needs("javac") || plan_needs("jar") {
        return;
    }
    let project = build();
    let made = project.0.join("made");
    project.write(
        "made/org/gradle/wrapper/GradleWrapperMain.java",
        r#"package org.gradle.wrapper;
import java.nio.file.*;
public class GradleWrapperMain {
    public static void main(String[] args) throws Exception {
        String out = null, script = null;
        boolean task = false;
        for (int i = 0; i < args.length; i++) {
            if (args[i].startsWith("-PlittleMonkeyResults=")) out = args[i].substring(22);
            if (args[i].equals("--init-script")) script = Files.readString(Path.of(args[i + 1]));
            task |= args[i].equals(":app:testDebugUnitTest");
        }
        if (!task || !script.contains("littleMonkeyResults")) System.exit(3);
        Path folder = Path.of(out, ".app.testDebugUnitTest", "binary");
        Files.createDirectories(folder);
        Files.writeString(folder.resolve("results.bin"), "no report");
        Files.copy(Path.of("report.xml"), folder.resolveSibling("TEST-a.b.ATest.xml"));
        System.exit(1);
    }
}
"#,
    );
    project.write("report.xml", REPORT);
    let steps: [(&str, &[&str]); 2] = [
        ("javac", &["org/gradle/wrapper/GradleWrapperMain.java"]),
        (
            "jar",
            &["cf", "../gradle/wrapper/gradle-wrapper.jar", "org"],
        ),
    ];
    for (program, args) in steps {
        let made = std::process::Command::new(program)
            .args(args)
            .current_dir(&made)
            .status();
        assert!(made.unwrap().success());
    }
    fs::remove_dir_all(&made).unwrap();
    let report = run_real(&project, "gradle:", None).await;
    assert_eq!(report.ended, Ended::Finished, "{report:?}");
    let adds = result(
        &report.files,
        "app/src/test/java/a/b/ATest.java",
        &["ATest", "adds"],
    );
    assert_eq!(adds.outcome, Outcome::Failed);
}
