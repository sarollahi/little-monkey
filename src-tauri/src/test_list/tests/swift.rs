//! Swift packages and Xcode. Neither is here, so their output is written after their
//! source and manual, and not recorded.

use serde_json::json;

use super::find::swift::{swift_source, XcodeProject};
use super::*;

#[test]
fn swift_tests_are_found_in_both_ways_to_write_them() {
    let text = r#"import XCTest
import Testing
@testable import Shop

final class ShopTests: XCTestCase {
    override func setUp() async throws { }
    func testPays() throws { XCTAssertEqual(1, 2, "{ func testNo() }") }
    func testWith(value: Int) {}
    static func testStatic() {}
    func helper() { func testInside() {} }
}
extension ShopTests { func testMore() async {} }

struct Plain { func testNothing() {} }

@Suite("All rows") struct Rows {
    @Test("adds a row", .tags(.fast)) func adds() {}
    @Test(arguments: [1, 2]) func takes(value: Int) async throws {}
    struct Empty { @Test func says() {} }
    class func make() {}
}
@Test func onItsOwn() {}
@Suite struct `Any words` {
  @Test
  func `adds "two" {rows} (fast)`() throws { #expect(true) }
}
"#;
    let source = swift_source(text);
    assert!(source.has_functions);
    assert_eq!(source.types, ["ShopTests", "Plain", "Rows", "Any words"]);
    assert_eq!(
        names(&source.tests),
        named(&[
            ("ShopTests > testPays", 7),
            ("ShopTests > testMore", 12),
            ("Rows > adds", 17),
            ("Rows > takes", 18),
            ("Rows > Empty > says", 19),
            ("onItsOwn", 22),
            ("Any words > adds \"two\" {rows} (fast)", 24),
        ])
    );
}

const XCTEST: &str = "import XCTest\nclass ShopTests: XCTestCase {\n  func testPays() {}\n  func testWaits() {}\n  func testLater() {}\n}\n";
const TESTING: &str = "import Testing\n@Suite struct Rows {\n  @Test func adds() {}\n  @Test(arguments: [1]) func takes(value: Int) {}\n}\n@Test func alone() {}\n@Test func `a/b. (c)`() {}\n";

fn package() -> Project {
    Project::new(&[
        ("Package.swift", ""),
        (
            "Sources/Shop/Shop.swift",
            "import Foundation\nfunc testIt() {}\n",
        ),
        ("Tests/ShopTests/ShopTests.swift", XCTEST),
        ("Tests/ShopTests/Rows.swift", TESTING),
    ])
}

#[test]
fn a_package_is_asked_for_its_tests_by_one_pattern() {
    let project = package();
    let group = project.group("swift:");
    let paths: Vec<_> = group.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "Tests/ShopTests/Rows.swift",
            "Tests/ShopTests/ShopTests.swift"
        ]
    );
    let mut group = group;
    let chosen = vec![
        choose(
            "Tests/ShopTests/ShopTests.swift",
            Some(&[&["ShopTests", "testPays"]]),
        ),
        choose(
            "Tests/ShopTests/Rows.swift",
            Some(&[&["Rows", "takes"], &["alone"], &["a/b. (c)"]]),
        ),
    ];
    let selection = Selection::new(&mut group, Some(chosen)).unwrap();
    let pattern = plan::swift_names_of(&group, &selection).unwrap();
    assert_eq!(
        pattern,
        r"^(?:ShopTests\.Rows/takes|ShopTests\.ShopTests/testPays|ShopTests\.`?a/b\. \(c\)`?|ShopTests\.alone)(?:\(|$)"
    );
    let pattern = regex::Regex::new(&pattern).unwrap();
    for (name, wanted) in [
        ("ShopTests.`a/b. (c)`()/Rows.swift:7:2", true),
        ("ShopTests.alone()/Rows.swift:6:2", true),
        ("ShopTests.ShopTests/testPays", true),
        ("ShopTests.ShopTests/testPaysMore", false),
    ] {
        assert_eq!(pattern.is_match(name), wanted, "{name}");
    }
    if plan_needs("swift") {
        return;
    }
    let start = ["test", "--xunit-output", "REPORT/results/report.xml"];
    assert_eq!(args(&project, "swift:", None), start);
}

#[test]
fn what_a_package_prints_and_writes_is_put_together() {
    let project = package();
    let root = project.0.display();
    let out = format!(
        "Test Suite 'ShopTests' started at 2027-01-01 10:00:00.000.
Test Case '-[ShopTests.ShopTests testPays]' started.
{root}/Tests/ShopTests/ShopTests.swift:3: error: -[ShopTests.ShopTests testPays] : XCTAssertEqual failed: (\"1\") is not equal to (\"2\") - sum
Test Case '-[ShopTests.ShopTests testPays]' failed (0.004 seconds).
Test Case 'ShopTests.testWaits' started at 2027-01-01 10:00:00.000
Test Case 'ShopTests.testWaits' passed (0.002 seconds)
"
    );
    let err = "\u{10105b}  Test takes(value:) recorded an issue with 1 argument value → 1 at Rows.swift:4:5: Expectation failed: (value → 1) == 2\n";
    let written = r#"<testsuites><testsuite name="TestResults">
<testcase classname="ShopTests.Rows" name="adds()" time="0.001" />
<testcase classname="ShopTests.Rows" name="takes(value:)" time="0.002"><failure message="Expectation failed: (value → 1) == 2" /></testcase>
<testcase classname="ShopTests" name="alone()" time="0"><skipped /></testcase>
<testcase classname="ShopTests" name="`a/b. (c)`()" time="0.003" />
<testcase classname="ShopTests.ShopTests" name="testPays" time="0" />
</testsuite></testsuites>"#;
    let mut group = project.group("swift:");
    let files = project.report(&mut group, Some(written), &out, err);
    let shop = |name: &str| {
        result(
            &files,
            "Tests/ShopTests/ShopTests.swift",
            &["ShopTests", name],
        )
    };
    let pays = shop("testPays");
    assert_eq!(
        (pays.outcome, pays.duration_ms),
        (Outcome::Failed, Some(4.0))
    );
    let failure = pays.failure.as_ref().unwrap();
    assert!(
        failure.message.starts_with("XCTAssertEqual failed"),
        "{failure:?}"
    );
    assert_eq!(failure.place, place("Tests/ShopTests/ShopTests.swift", 3));
    assert!(files.iter().all(|file| file.failure.is_none()), "{files:?}");
    assert_eq!(shop("testWaits").outcome, Outcome::Passed);
    assert_eq!(shop("testLater").outcome, Outcome::NotRun);
    let rows = |name: &[&str]| result(&files, "Tests/ShopTests/Rows.swift", name);
    assert_eq!(rows(&["Rows", "adds"]).outcome, Outcome::Passed);
    assert_eq!(rows(&["alone"]).outcome, Outcome::Skipped);
    assert_eq!(rows(&["a/b. (c)"]).outcome, Outcome::Passed);
    let takes = rows(&["Rows", "takes"]);
    assert_eq!(takes.outcome, Outcome::Failed);
    let place_of_it = place("Tests/ShopTests/Rows.swift", 4);
    assert_eq!(takes.failure.as_ref().unwrap().place, place_of_it);
}

#[test]
fn a_package_that_does_not_build_says_where() {
    let project = package();
    let root = project.0.display();
    let in_tests =
        format!("{root}/Tests/ShopTests/Rows.swift:3:5: error: cannot find 'x' in scope\n");
    let mut group = project.group("swift:");
    let files = project.report(&mut group, None, &in_tests, "");
    let rows = files
        .iter()
        .find(|file| file.path.ends_with("Rows.swift"))
        .unwrap();
    assert_eq!(
        rows.failure.as_ref().unwrap().message,
        "cannot find 'x' in scope"
    );
    let in_code = format!("{root}/Sources/Shop/Shop.swift:2:1: error: no such thing\n");
    let parsed = parse(&project.0, &group, &all(&group), &[], &in_code, "");
    assert_eq!(
        parsed.problems,
        ["Sources/Shop/Shop.swift:2: no such thing"]
    );
}

const SCHEME: &str = r#"<Scheme><TestAction><Testables>
<TestableReference skipped = "NO"><BuildableReference BlueprintName = "ShopTests"></BuildableReference></TestableReference>
<TestableReference skipped = "NO"><BuildableReference BlueprintName = "RowTests"></BuildableReference></TestableReference>
<TestableReference skipped = "YES"><BuildableReference BlueprintName = "OldTests"></BuildableReference></TestableReference>
</Testables></TestAction></Scheme>"#;

fn app() -> Project {
    Project::new(&[
        ("Shop.xcodeproj/project.pbxproj", "SDKROOT = iphoneos;"),
        (
            "Shop.xcodeproj/xcshareddata/xcschemes/Shop.xcscheme",
            SCHEME,
        ),
        (
            "Shop.xcodeproj/xcshareddata/xcschemes/Another.xcscheme",
            "<Scheme/>",
        ),
        ("ShopTests/ShopTests.swift", XCTEST),
        ("RowTests/Rows.swift", TESTING),
    ])
}

#[test]
fn an_xcode_project_says_what_it_tests_and_on_what() {
    let project = app();
    let read = XcodeProject::read(&project.0).unwrap();
    assert_eq!((read.option, read.scheme.as_str()), ("-project", "Shop"));
    assert_eq!(read.targets, ["ShopTests", "RowTests"]);
    assert!(read.for_phone);
    let bundle = Path::new("/r/result.xcresult");
    let given = plan::xcode_args(&read, "platform=macOS", bundle);
    let given: Vec<_> = given.iter().map(|arg| arg.to_string_lossy()).collect();
    assert_eq!(given[0], "test");
    assert_eq!(given[3..6], ["-scheme", "Shop", "-destination"]);
    assert_eq!(given[7..], ["-resultBundlePath", "/r/result.xcresult"]);
    // With packages from elsewhere, only the workspace has everything.
    project.write("Shop.xcworkspace/contents.xcworkspacedata", "");
    assert_eq!(XcodeProject::read(&project.0).unwrap().option, "-workspace");
}

#[test]
fn a_type_stands_for_functions_that_xcode_cannot_be_asked_for() {
    let project = app();
    let mut group = project.group("xcode:");
    let chosen = vec![
        choose(
            "ShopTests/ShopTests.swift",
            Some(&[&["ShopTests", "testPays"]]),
        ),
        choose("RowTests/Rows.swift", Some(&[&["Rows", "adds"]])),
    ];
    let selection = Selection::new(&mut group, Some(chosen)).unwrap();
    assert_eq!(
        plan::xcode_names_of(&group, &selection),
        [
            "-only-testing:RowTests/Rows",
            "-only-testing:ShopTests/ShopTests/testPays"
        ]
    );
}

#[tokio::test]
async fn elsewhere_the_tests_of_an_app_are_shown_and_say_why_they_do_not_run() {
    if cfg!(target_os = "macos") {
        return;
    }
    let project = app();
    let report = run_real(&project, "xcode:", None).await;
    assert_eq!(report.ended, Ended::OnlyOnMac);
    assert!(report.files.is_empty());
}

#[test]
fn a_result_bundle_is_read_by_target_and_type() {
    let project = app();
    let case = |id: &str, result: &str, children: serde_json::Value| {
        json!({ "nodeType": "Test Case", "name": "a title", "nodeIdentifier": id,
            "result": result, "durationInSeconds": 0.5, "children": children })
    };
    let said = json!([{ "nodeType": "Failure Message",
        "name": "ShopTests.swift:3: XCTAssertEqual failed: (\"1\") is not equal to (\"2\")" }]);
    // The same message, once for each device.
    let twice = json!([
        { "nodeType": "Device", "name": "a", "children": said },
        { "nodeType": "Device", "name": "b", "children": said }
    ]);
    let bundle = |name: &str, kind: &str, cases: serde_json::Value| {
        json!({ "nodeType": kind, "name": name, "children": [
            { "nodeType": "Test Suite", "name": "x", "children": cases }
        ] })
    };
    let written = json!({ "devices": [], "testNodes": [{ "nodeType": "Test Plan", "children": [
        bundle("ShopTests", "Unit test bundle", json!([
            case("ShopTests/testPays()", "Failed", twice),
            case("ShopTests/testWaits()", "Passed", json!([])),
            case("ShopTests/testLater()", "unknown", json!([])),
        ])),
        bundle("RowTests", "Unit test bundle", json!([
            case("Rows/adds()", "Skipped", json!([])),
            case("Rows/takes(value:)", "Expected Failure", json!([])),
        ])),
    ] }] })
    .to_string();
    let mut group = project.group("xcode:");
    let files = project.report(&mut group, Some(&written), "", "");
    let shop = |name: &str| result(&files, "ShopTests/ShopTests.swift", &["ShopTests", name]);
    let pays = shop("testPays");
    assert_eq!(
        (pays.outcome, pays.duration_ms),
        (Outcome::Failed, Some(500.0))
    );
    let failure = pays.failure.as_ref().unwrap();
    assert_eq!(failure.message.matches("XCTAssertEqual").count(), 1);
    assert_eq!(failure.place, place("ShopTests/ShopTests.swift", 3));
    assert_eq!(shop("testWaits").outcome, Outcome::Passed);
    assert_eq!(shop("testLater").outcome, Outcome::NotRun);
    let rows = |name: &str| result(&files, "RowTests/Rows.swift", &["Rows", name]).outcome;
    assert_eq!(
        (rows("adds"), rows("takes")),
        (Outcome::Skipped, Outcome::Passed)
    );

    for written in [
        "",
        "{}",
        "[]",
        "{\"testNodes\":[{\"children\":3}]}",
        &written[..written.len() / 2],
    ] {
        let parsed = parse(&project.0, &group, &all(&group), &[one(written)], "", "");
        assert!(!parsed.problems.is_empty(), "{written}");
    }
}
