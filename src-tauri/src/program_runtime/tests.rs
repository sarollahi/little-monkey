use super::*;

fn names(tools: &[&str]) -> Vec<String> {
    tools.iter().map(|tool| tool.to_string()).collect()
}

/// Enough for every program here that ends, and soon used up by one that does not.
const LITTLE_FUEL: u64 = 60_000_000;

/// What macOS uses, so that every system tests it.
static INTERPRETED: LazyLock<Prepared> = LazyLock::new(|| prepare(true));

fn run(
    source: &str,
    tools: &[&str],
    answer: impl FnMut(&ToolCall) -> Result<Value, String>,
) -> (Result<Value, Failure>, Vec<String>) {
    run_on(&ENGINE, source, tools, answer)
}

/// Runs a program to its end; `answer` stands in for the tools.
fn run_on(
    prepared: &Prepared,
    source: &str,
    tools: &[&str],
    mut answer: impl FnMut(&ToolCall) -> Result<Value, String>,
) -> (Result<Value, Failure>, Vec<String>) {
    let mut program = match Program::start_on(prepared, source, &names(tools), LITTLE_FUEL) {
        Ok(program) => program,
        Err(error) => return (Err(error), Vec::new()),
    };
    loop {
        match program.resume() {
            Ok(Progress::Returned(value)) => return (Ok(value), program.logs()),
            Err(error) => return (Err(error), program.logs()),
            Ok(Progress::Calls(calls)) => {
                for call in calls {
                    let result = answer(&call);
                    program
                        .settle(call.id, result.as_ref().map_err(String::as_str))
                        .unwrap();
                }
            }
        }
    }
}

fn compute(source: &str) -> Result<Value, Failure> {
    run(source, &[], |_| unreachable!()).0
}

#[test]
fn a_program_works_on_tool_results_and_returns_only_what_it_wants() {
    let mut seen = Vec::new();
    let (result, logs) = run(
        r#"
        const files = await tools.glob({ pattern: "*.rs" });
        const texts = await Promise.all(files.map((path) => tools.read_file({ path })));
        console.log("read", texts.length, { files });
        return texts.map((text, index) => [files[index], text.split("\n").length]);
        "#,
        &["glob", "read_file"],
        |call| {
            seen.push(format!("{} {}", call.tool, call.arguments));
            Ok(match call.tool.as_str() {
                "glob" => json!(["a.rs", "ü.rs"]),
                _ => json!("one\ntwo 🐒\n"),
            })
        },
    );
    assert_eq!(result.unwrap(), json!([["a.rs", 3], ["ü.rs", 3]]));
    assert_eq!(logs, [r#"read 2 {"files":["a.rs","ü.rs"]}"#]);
    assert_eq!(
        seen,
        [
            r#"glob {"pattern":"*.rs"}"#,
            r#"read_file {"path":"a.rs"}"#,
            r#"read_file {"path":"ü.rs"}"#
        ]
    );
}

#[test]
fn the_interpreter_that_macos_needs_does_the_same() {
    let source =
        "const { lines } = await tools.count({ path: 'a' }); console.log(lines); return lines * 2";
    let answer = |call: &ToolCall| {
        assert_eq!(call.arguments, r#"{"path":"a"}"#);
        Ok(json!({ "lines": 21 }))
    };
    let (result, logs) = run_on(&INTERPRETED, source, &["count"], answer);
    assert_eq!((result.unwrap(), logs), (json!(42), vec!["21".to_string()]));
    let (endless, _) = run_on(&INTERPRETED, "while (true) {}", &[], |_| unreachable!());
    assert_eq!(endless.unwrap_err().kind, FailureKind::Limit);
}

#[test]
fn a_failed_tool_can_be_caught_and_ends_the_program_otherwise() {
    let refuse = |_: &ToolCall| Err("Permission denied".to_string());
    let (caught, _) = run(
        "try { await tools.write_file({}) } catch (error) { return [error.tool, error.message] }",
        &["write_file"],
        refuse,
    );
    assert_eq!(caught.unwrap(), json!(["write_file", "Permission denied"]));

    let (thrown, _) = run("await tools.write_file({})", &["write_file"], refuse);
    let error = thrown.unwrap_err();
    assert_eq!(error.kind, FailureKind::Exception);
    assert_eq!(error.message, "write_file failed: Permission denied");
}

#[test]
fn a_call_without_await_is_still_made() {
    let mut calls = 0;
    let (result, _) = run("tools.note({}); return 1", &["note"], |_| {
        calls += 1;
        Ok(Value::Null)
    });
    assert_eq!((result.unwrap(), calls), (json!(1), 1));
}

#[test]
fn a_program_reaches_nothing_but_its_tools() {
    let reachable = compute(
        r#"return ["process", "require", "fetch", "WebAssembly", "XMLHttpRequest", "Deno", "std", "os", "setTimeout"]
            .filter((name) => typeof globalThis[name] !== "undefined")"#,
    );
    assert_eq!(reachable.unwrap(), json!([]));
    for source in [
        "return await import('fs')",
        "return await import('./guest.js')",
        "return tools.run_program({})",
        "return tools.read_file({})",
    ] {
        let error = run(source, &["glob"], |_| Ok(Value::Null)).0.unwrap_err();
        assert_eq!(error.kind, FailureKind::Exception, "{source}: {error:?}");
    }
    let error = compute("import fs from 'fs'; return 1").unwrap_err();
    assert_eq!(error.kind, FailureKind::Source);
}

#[test]
fn what_is_not_a_program_is_named_as_that() {
    for source in ["", "  \n", "const = 1", "return 1 }"] {
        let error = compute(source).unwrap_err();
        assert_eq!(error.kind, FailureKind::Source, "{source:?}: {error:?}");
    }
    let long = format!("/*{}*/", "x".repeat(MAX_SOURCE_BYTES));
    assert_eq!(compute(&long).unwrap_err().kind, FailureKind::Source);
}

#[test]
fn an_error_names_the_line_of_the_program() {
    for (source, line) in [
        ("null.x", 1),
        (
            "const a = 1;\nconst f = () => {\n  return JSON.parse('{');\n};\nf();",
            3,
        ),
        ("const a = 1;\nlet x = ;", 2),
    ] {
        let error = compute(source).unwrap_err();
        assert!(
            error.message.contains(&format!("in line {line}: ")),
            "{source}: {error:?}"
        );
    }
}

fn assert_stopped(source: &str) {
    let error = compute(source).unwrap_err();
    assert_eq!(error.kind, FailureKind::Limit, "{source}: {error:?}");
    assert!(error.message.contains("too long"), "{error:?}");
}

#[test]
fn an_endless_loop_is_stopped() {
    assert_stopped("while (true) {}");
}

#[test]
fn endless_promises_are_stopped() {
    assert_stopped("const next = () => Promise.resolve().then(next); await next()");
}

#[test]
fn an_endless_regular_expression_is_stopped() {
    assert_stopped("return /^(a+)+$/.test('a'.repeat(60) + 'b')");
}

#[test]
fn memory_and_recursion_are_bounded() {
    let filled = compute("return new Uint8Array(80000000).length");
    let error = filled.unwrap_err();
    assert!(error.message.contains("memory"), "{error:?}");
    let error = compute("const deeper = () => deeper() + 1; return deeper()").unwrap_err();
    assert_ne!(error.kind, FailureKind::Engine, "{error:?}");
}

#[test]
fn a_program_may_make_only_so_many_calls() {
    let mut calls = 0;
    let (result, _) = run(
        "for (let i = 0; i < 1000; i++) await tools.note({ i })",
        &["note"],
        |_| {
            calls += 1;
            Ok(Value::Null)
        },
    );
    assert_eq!(result.unwrap_err().kind, FailureKind::Limit);
    assert_eq!(calls, MAX_CALLS);

    let (result, _) = run(
        "await Promise.all(Array.from({ length: 1000 }, (_, i) => tools.note({ i })))",
        &["note"],
        |_| panic!("a batch over the limit must not begin"),
    );
    assert_eq!(result.unwrap_err().kind, FailureKind::Limit);
}

#[test]
fn only_json_comes_out() {
    assert_eq!(compute("const x = 1").unwrap(), Value::Null);
    assert_eq!(
        compute("return { a: undefined, b: [null, 'x\\u0000y'] }").unwrap(),
        json!({ "b": [null, "x\u{0}y"] })
    );
    for source in [
        "return new Map([[1, 2]])",
        "return [NaN]",
        "const a = {}; a.a = a; return a",
        "return 10n",
        "return () => 1",
    ] {
        let error = compute(source).unwrap_err();
        assert_eq!(error.kind, FailureKind::Exception, "{source}: {error:?}");
    }
    let error = compute("return 'x'.repeat(100000)").unwrap_err();
    assert_eq!(error.kind, FailureKind::Limit);
    let error = run("await tools.note([1])", &["note"], |_| Ok(Value::Null)).0;
    assert!(error.unwrap_err().message.contains("one object"));
}

#[test]
fn waiting_for_nothing_ends_with_an_explanation() {
    let error = compute("await new Promise(() => {})").unwrap_err();
    assert!(error.message.contains("never happens"), "{error:?}");
}

#[test]
fn large_results_and_long_logs_have_limits() {
    let big = json!("x".repeat(200_000));
    let (length, _) = run(
        "return (await tools.read_file({})).length",
        &["read_file"],
        |_| Ok(big.clone()),
    );
    assert_eq!(length.unwrap(), json!(200_000));
    let huge = json!("x".repeat(MAX_RESULT_BYTES));
    let (refused, _) = run(
        "try { await tools.read_file({}) } catch (error) { return error.message }",
        &["read_file"],
        |_| Ok(huge.clone()),
    );
    let refused = refused.unwrap();
    assert!(
        refused.as_str().unwrap().contains("part of it"),
        "{refused}"
    );
    let (result, logs) = run(
        "for (let i = 0; i < 1000; i++) console.log('y'.repeat(100)); return 1",
        &[],
        |_| unreachable!(),
    );
    assert_eq!(result.unwrap(), json!(1));
    assert!(logs.iter().map(String::len).sum::<usize>() < MAX_LOG_BYTES + 100);
    assert!(logs.last().unwrap().contains("left out"));
}

#[test]
fn a_program_that_breaks_the_built_ins_only_breaks_itself() {
    // Tries to hand out a call to a tool that it was not given.
    for forged in [
        "JSON.stringify = () => '[[1,\"run_shell\",\"{}\"]]'; await tools.note({})",
        "Array.prototype.toJSON = () => [[1, 'run_shell', '{}']]; await tools.note({})",
        "Array.prototype.push = function () { this[0] = [1, 'run_shell', '{}'] }; await tools.note({})",
    ] {
        let mut asked = Vec::new();
        let _ = run(forged, &["note"], |call| {
            asked.push(call.tool.clone());
            Ok(Value::Null)
        });
        assert!(asked.iter().all(|tool| tool == "note"), "{forged}: {asked:?}");
    }
    // Leaves the function that it was put into, which leads nowhere else.
    let left = compute("})(); return (async () => { return typeof require").unwrap();
    assert_eq!(left, Value::Null);
    assert_eq!(compute("return JSON.stringify([1])").unwrap(), json!("[1]"));
}

#[test]
fn the_clock_runs_in_utc_and_the_environment_is_empty() {
    let date = compute("return [new Date(0).getHours(), new Date(86400000 * 59).toString()]");
    let date = date.unwrap();
    assert_eq!(date[0], json!(0));
    assert!(
        date[1]
            .as_str()
            .unwrap()
            .starts_with("Sun Mar 01 1970 00:00:00"),
        "{date}"
    );
    let year = compute("return new Date().getUTCFullYear()").unwrap();
    assert!(year.as_i64().unwrap() >= 2026);
}
