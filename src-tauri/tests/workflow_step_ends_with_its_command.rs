//! The shell step of a workflow under the real `monkey-cli`: a start of the app leaves it
//! alone, and a signal that ends the command ends everything the step started.
//!
//! One test in a file of its own: it points this whole process at an isolated home, which
//! other tests in the same process would share.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use little_monkey_lib::process_table::{ProcessFilter, ProcessKind};
use little_monkey_lib::process_tree::{self, ProcessIdentity};
use little_monkey_lib::run_ledger::RunLedger;
use little_monkey_lib::workflow_core::{
    workflow_core_fixtures, InputBinding, WorkflowDefinition, WorkflowNodeKind, WorkflowRunRequest,
    WorkflowRunStatus, WorkflowTrigger, WorkflowValue,
};
use little_monkey_lib::{app_paths, m4_runtime, orphan_reclaim};

/// Ends at once, until there is a file `again`.
const COMMAND: &str = "[ -e again ] || exit 0; sleep 30 & echo $$ > started; sleep 30";

fn wait_for<T>(what: &str, mut ask: impl FnMut() -> Option<T>) -> T {
    let begun = Instant::now();
    loop {
        if let Some(answer) = ask() {
            return answer;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(20),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The example workflow with an approval, with a shell step as the approved one.
fn workflow() -> WorkflowDefinition {
    let mut workflow = workflow_core_fixtures()
        .into_iter()
        .find(|fixture| fixture.fixture_id == "approval-tool")
        .unwrap()
        .workflow;
    let step = workflow
        .nodes
        .iter_mut()
        .find(|node| node.node_id == "tool")
        .unwrap();
    step.kind = WorkflowNodeKind::Shell {
        shell_profile: "posix-sh".to_string(),
    };
    step.inputs.remove("arguments");
    step.inputs.insert(
        "command".to_string(),
        InputBinding::Literal {
            value: WorkflowValue::String(COMMAND.to_string()),
        },
    );
    step.timeout_ms = 60_000;
    workflow
}

/// Only the app can give the approval. So this command gets to the step when it replays a
/// run that has it.
fn replay(workflow_id: &str) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_monkey-cli"));
    command
        .args([
            "workflow",
            "replay",
            workflow_id,
            "first",
            "tool",
            "--approval",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    // Whoever runs the tests may have them ignore a signal.
    unsafe {
        command.pre_exec(|| {
            for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                libc::signal(signal, libc::SIG_DFL);
            }
            Ok(())
        });
    }
    command.spawn().unwrap()
}

fn signal(monkey: &mut Child, number: libc::c_int) {
    unsafe { libc::kill(libc::pid_t::try_from(monkey.id()).unwrap(), number) };
    let status = wait_for("the command to end", || monkey.try_wait().unwrap());
    assert_eq!(status.signal(), Some(number), "{status}");
}

fn running(programs: &[ProcessIdentity]) -> usize {
    programs.iter().filter(|one| one.is_running()).count()
}

fn open_ledger(data: &Path) -> RunLedger {
    RunLedger::open(data.join("profile-v1.sqlite3")).unwrap()
}

/// What a start of the app does with the commands that an earlier one left.
fn start_the_app(data: &Path) {
    let ledger = open_ledger(data);
    let uncertain =
        orphan_reclaim::reclaim_orphaned_native_trees(&ledger.process_table(), "restart", 1);
    assert!(uncertain.unwrap().is_empty());
}

#[test]
fn a_shell_step_ends_with_the_command_that_runs_it() {
    let home = std::env::temp_dir().join(format!("lm-workflow-step-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("HOME", &home);
    std::env::set_var("XDG_DATA_HOME", home.join("data"));
    std::env::set_var(app_paths::AGENT_HOME_ENV, home.join("agent-home"));
    let data = app_paths::data_dir().unwrap();
    assert!(data.starts_with(&home));

    let workflow = workflow();
    let id = workflow.workflow_id.as_str();
    let service = m4_runtime::production_workflow_service(&data, Default::default()).unwrap();
    service.create(workflow.clone()).unwrap();
    let approval = service
        .prepare_human_approval(id, "first", "approve", "Allow fixture mutation?")
        .unwrap();
    service
        .decide_human_approval(&approval.challenge_id, true)
        .unwrap();
    let request = WorkflowRunRequest {
        run_id: "first".to_string(),
        inputs: BTreeMap::new(),
        secret_bindings: BTreeMap::new(),
        trigger: WorkflowTrigger::Manual,
    };
    let first = service.run_workflow(id, request).unwrap();
    assert_eq!(first.status, WorkflowRunStatus::Succeeded, "{first:?}");

    let files = data.join("m4/workflow-files-v1");
    std::fs::write(files.join("again"), "").unwrap();
    let live_steps = ProcessFilter {
        kinds: vec![ProcessKind::ForegroundShell],
        live_only: true,
        ..ProcessFilter::default()
    };
    let start = || {
        let monkey = replay(id);
        let programs = wait_for("the shell and its two programs", || {
            let shell = std::fs::read_to_string(files.join("started")).ok()?;
            let nodes = process_tree::snapshot().unwrap();
            let programs = process_tree::owned_identities(&nodes, shell.trim().parse().ok()?);
            (programs.len() == 3).then_some(programs)
        });
        wait_for("the row to say what the step owns", || {
            let rows = open_ledger(&data)
                .process_table()
                .list(&live_steps)
                .unwrap();
            rows.iter()
                .any(|row| row.containment.is_some())
                .then_some(())
        });
        std::fs::remove_file(files.join("started")).unwrap();
        (monkey, programs)
    };

    for number in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        let (mut monkey, programs) = start();
        start_the_app(&data);
        assert_eq!(running(&programs), 3, "the start of the app ended the step");
        signal(&mut monkey, number);
        assert_eq!(running(&programs), 0, "left after signal {number}");
    }

    // Nothing can be done in the command that is killed. The next start of the app does it.
    let (mut monkey, programs) = start();
    signal(&mut monkey, libc::SIGKILL);
    start_the_app(&data);
    assert_eq!(
        running(&programs),
        0,
        "left after the next start of the app"
    );
    let _ = std::fs::remove_dir_all(home);
}
