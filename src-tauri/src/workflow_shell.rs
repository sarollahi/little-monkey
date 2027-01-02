//! The shell step of a workflow: one command of the user, which ends with everything it
//! started.
//!
//! It runs in whichever program runs the workflow, the app or `monkey workflow`.

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::bounded_execution::BoundedExecution;
use crate::process_table::{self, ProcessExit, ProcessKind, ProcessLimits, ProcessProjector};
use crate::resource_control::{
    run_under_observed, AttachFailure, EffectiveLimits, LimitBreach, LimitLayer, LimitSource,
    ResourceController, Supervised,
};

/// How much of each output stream goes into the run's record.
const OUTPUT_KEPT: u64 = 512 * 1024;

/// How long a program that was told to end waits for its steps to end.
#[cfg(any(unix, test))]
const END_LIMIT: Duration = Duration::from_secs(5);

pub(crate) struct ShellStep<'a> {
    pub run_id: &'a str,
    pub profile: &'a str,
    pub command: &'a str,
    pub directory: &'a Path,
    pub time_limit: Duration,
}

/// How a step ended. Everything that it started has been ended too then.
#[derive(Debug)]
pub(crate) enum StepEnd {
    Exited {
        status: ExitStatus,
        stdout: String,
        stderr: String,
    },
    Cancelled,
    Limit(LimitBreach),
}

/// The steps that run in this program.
struct Host {
    steps: watch::Sender<usize>,
    ends: CancellationToken,
}

static HOST: LazyLock<Host> = LazyLock::new(Host::default);

impl Default for Host {
    fn default() -> Self {
        Self {
            steps: watch::Sender::new(0),
            ends: CancellationToken::new(),
        }
    }
}

impl Host {
    /// Counts a step in, before it starts. Never returns while the program ends, so none
    /// starts then.
    async fn begin(&self) -> RunningStep<'_> {
        self.steps.send_modify(|steps| *steps += 1);
        let step = RunningStep(self);
        if self.ends.is_cancelled() {
            drop(step);
            return std::future::pending().await;
        }
        step
    }

    /// Ends every step, and returns when their processes are gone.
    #[cfg(any(unix, test))]
    async fn end(&self) {
        self.ends.cancel();
        let mut steps = self.steps.subscribe();
        let gone = steps.wait_for(|steps| *steps == 0);
        let _ = tokio::time::timeout(END_LIMIT, gone).await;
    }
}

/// One step, from before its start until its processes are gone.
struct RunningStep<'a>(&'a Host);

impl Drop for RunningStep<'_> {
    fn drop(&mut self) {
        self.0.steps.send_modify(|steps| *steps -= 1);
    }
}

/// Runs a step to its end. Not for a thread that belongs to an async runtime.
pub(crate) fn run(
    step: &ShellStep<'_>,
    projector: Arc<dyn ProcessProjector>,
    cancel: &CancellationToken,
) -> Result<StepEnd, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("start workflow shell: {error}"))?
        .block_on(run_in(&HOST, step, projector, cancel))
}

async fn run_in(
    host: &Host,
    step: &ShellStep<'_>,
    projector: Arc<dyn ProcessProjector>,
    cancel: &CancellationToken,
) -> Result<StepEnd, String> {
    let running = host.begin().await;
    let end = supervise(host, step, projector, cancel).await;
    drop(running);
    if host.ends.is_cancelled() {
        // No answer: the run would save that the step failed, although it was only
        // interrupted. This program is about to end.
        return std::future::pending().await;
    }
    end
}

async fn supervise(
    host: &Host,
    step: &ShellStep<'_>,
    projector: Arc<dyn ProcessProjector>,
    cancel: &CancellationToken,
) -> Result<StepEnd, String> {
    let mut command = shell(step.profile, step.command)?;
    let (stdout, stdout_file) = OutputFile::create(step.directory, "stdout")?;
    let (stderr, stderr_file) = OutputFile::create(step.directory, "stderr")?;
    command
        .current_dir(step.directory)
        .stdin(Stdio::null())
        .stdout(stdout_file)
        .stderr(stderr_file)
        .kill_on_drop(true);
    // Also where a control group holds the step: a later start of the app can still find
    // the process group.
    #[cfg(unix)]
    command.process_group(0);
    crate::os_limits::apply(crate::os_limits::ChildLimits::baseline(), &mut command);

    let mut controller = ResourceController::new(limits(step.time_limit));
    let mut execution = BoundedExecution::admit_child(
        projector,
        ProcessKind::ForegroundShell,
        (ProcessKind::WorkflowRun, step.run_id.to_string()),
        Some(step.directory.to_string_lossy().into_owned()),
        controller.limits().to_process_limits(),
    )
    .map_err(|error| error.to_string())?;
    let mut child = match start(&mut controller, &mut command, &mut execution) {
        Ok(child) => child,
        Err(error) => {
            let _ = controller.terminate_tree();
            execution.exited(ProcessExit::failed(error.clone()), None);
            return Err(error);
        }
    };
    // It holds the files open.
    drop(command);

    let supervised = tokio::select! {
        ended = run_under_observed(&mut controller, child.wait(), |sample| {
            execution.sampled(sample);
        }) => Ok(ended),
        _ = cancel.cancelled() => Err("the workflow run was cancelled"),
        _ = host.ends.cancelled() => Err("the program that ran the workflow was ended"),
    };
    // After an ordinary end too: what the shell left in the background is part of the step.
    if let Err(error) = controller.terminate_tree() {
        eprintln!("workflow shell: could not end everything that a step started: {error}");
    }
    let _ = child.kill().await;

    let (exit, sample, end) = match supervised {
        Err(reason) => (ProcessExit::cancelled(reason), None, Ok(StepEnd::Cancelled)),
        Ok(Ok(Supervised::Breached(breach, sample))) => (
            ProcessExit::limit_exceeded(breach.clone()),
            Some(sample),
            Ok(StepEnd::Limit(breach)),
        ),
        Ok(Ok(Supervised::Completed(Ok(status), sample))) => (
            exit_of(status),
            Some(sample),
            stdout.read().and_then(|stdout| {
                Ok(StepEnd::Exited {
                    status,
                    stdout,
                    stderr: stderr.read()?,
                })
            }),
        ),
        Ok(Ok(Supervised::Completed(Err(error), _)) | Err(error)) => {
            let error = format!("run workflow shell: {error}");
            (ProcessExit::failed(error.clone()), None, Err(error))
        }
    };
    execution.exited(exit, sample);
    end
}

fn shell(profile: &str, command: &str) -> Result<Command, String> {
    let (expected, program, arguments): (_, _, &[&str]) = if cfg!(windows) {
        (
            "powershell",
            "powershell.exe",
            &["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"],
        )
    } else {
        ("posix-sh", "/bin/sh", &["-c"])
    };
    if profile != expected {
        return Err(format!(
            "unsupported shell profile on this platform: {profile}"
        ));
    }
    let mut shell = Command::new(program);
    shell.args(arguments).arg(command);
    Ok(shell)
}

/// The memory and the number of processes that every shell command gets, with the time
/// limit of the step.
fn limits(time_limit: Duration) -> EffectiveLimits {
    EffectiveLimits::resolve(&[
        LimitLayer::new(
            LimitSource::ClassDefault,
            ProcessLimits {
                max_output_bytes: Some(OUTPUT_KEPT),
                ..ProcessKind::ForegroundShell.default_limits()
            },
        ),
        LimitLayer::new(
            LimitSource::Workflow,
            ProcessLimits {
                max_wall_ms: Some(u64::try_from(time_limit.as_millis()).unwrap_or(u64::MAX)),
                ..ProcessLimits::default()
            },
        ),
    ])
}

/// Starts the shell in its containment. After an error the caller ends what there is.
fn start(
    controller: &mut ResourceController,
    command: &mut Command,
    execution: &mut BoundedExecution,
) -> Result<Child, String> {
    controller
        .prepare_tokio(command)
        .map_err(|error| format!("bound workflow shell: {error}"))?;
    let child = controller
        .spawn_contained_tokio(command)
        .map_err(|error| format!("start workflow shell: {error}"))?;
    if let Some(pid) = child.id() {
        match controller.attach(pid) {
            Ok(()) => {}
            Err(AttachFailure::AlreadyExited) => {
                // It may have left programs, and the controller does not know their group.
                // Nobody else has the number: the shell is not collected yet.
                #[cfg(unix)]
                let _ = crate::os_signal::kill_process_group(pid);
            }
            Err(AttachFailure::Containment(error)) => {
                return Err(format!("bound workflow shell: {error}"));
            }
        }
    }
    controller
        .persist_ownership_to(execution.ownership_journal())
        .map_err(|error| format!("record what the workflow shell owns: {error}"))?;
    execution.running(controller);
    Ok(child)
}

fn exit_of(status: ExitStatus) -> ProcessExit {
    if status.success() {
        return ProcessExit::succeeded();
    }
    ProcessExit {
        status: process_table::ExitStatus::Failed,
        code: status.code(),
        signal: None,
        reason: None,
        breach: None,
    }
}

/// One output stream of a step, deleted with this value. A file and not a pipe, because a
/// program in the background would hold a pipe open after the shell has ended.
struct OutputFile(PathBuf);

impl OutputFile {
    fn create(directory: &Path, stream: &str) -> Result<(Self, File), String> {
        let path = directory.join(format!(".{stream}-{}", Uuid::new_v4().simple()));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| error.to_string())?;
        let output = Self(path);
        crate::m4_runtime::protect_file(&output.0)?;
        Ok((output, file))
    }

    fn read(&self) -> Result<String, String> {
        let mut bytes = Vec::new();
        File::open(&self.0)
            .and_then(|file| file.take(OUTPUT_KEPT).read_to_end(&mut bytes))
            .map_err(|error| error.to_string())?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

impl Drop for OutputFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Ends the steps before a signal ends this program. Each has a process group of its own,
/// so Ctrl+C in a terminal, for one, does not reach it.
///
/// On Windows there is nothing to do: a step's job ends with the program that holds it.
pub fn end_steps_on_signals() -> Result<(), String> {
    #[cfg(unix)]
    signals::listen().map_err(|error| format!("listen for signals: {error}"))?;
    Ok(())
}

#[cfg(unix)]
mod signals {
    use std::io;
    use std::sync::mpsc;
    use std::task::Poll;

    use tokio::signal::unix::{signal, Signal, SignalKind};

    /// On a thread of its own, because a workflow can keep every other one busy.
    pub(super) fn listen() -> io::Result<()> {
        let (ready, is_ready) = mpsc::channel();
        std::thread::Builder::new()
            .name("workflow-signals".to_string())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                match runtime {
                    Ok(runtime) => runtime.block_on(wait_for_one(&ready)),
                    Err(error) => drop(ready.send(Err(error))),
                }
            })?;
        is_ready
            .recv()
            .unwrap_or_else(|_| Err(io::Error::other("the listener ended")))
    }

    async fn wait_for_one(ready: &mpsc::Sender<io::Result<()>>) {
        let mut signals = match ending_signals() {
            Ok(signals) => signals,
            Err(error) => return drop(ready.send(Err(error))),
        };
        let _ = ready.send(Ok(()));
        let number = std::future::poll_fn(|context| {
            for (number, signal) in &mut signals {
                if signal.poll_recv(context).is_ready() {
                    return Poll::Ready(*number);
                }
            }
            Poll::Pending
        })
        .await;
        super::HOST.end().await;
        // Safe: the default action of each of these signals ends the program.
        unsafe {
            libc::signal(number, libc::SIG_DFL);
            libc::raise(number);
        }
    }

    fn ending_signals() -> io::Result<Vec<(libc::c_int, Signal)>> {
        [libc::SIGINT, libc::SIGTERM, libc::SIGHUP]
            .into_iter()
            .filter(|number| !is_ignored(*number))
            .map(|number| Ok((number, signal(SignalKind::from_raw(number))?)))
            .collect()
    }

    /// Whoever started this program can have it ignore a signal, as `nohup` does.
    fn is_ignored(number: libc::c_int) -> bool {
        // Safe: it only reads the current action into a value of this function.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            libc::sigaction(number, std::ptr::null(), &mut action) == 0
                && action.sa_sigaction == libc::SIG_IGN
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::process_table::{LedgerProcessProjector, ProcessFilter, ProcessRecord};
    use crate::process_tree::{self, ProcessIdentity};
    use crate::run_ledger::RunLedger;
    use std::time::Instant;

    pub(crate) const PROFILE: &str = if cfg!(windows) {
        "powershell"
    } else {
        "posix-sh"
    };

    /// Starts two long programs, one of them in the background, and writes down which
    /// process the shell is.
    pub(crate) const TWO_PROGRAMS: &str = if cfg!(windows) {
        "Start-Process -NoNewWindow ping -ArgumentList '-n','31','127.0.0.1'; \
         Set-Content started $PID; \
         ping -n 31 127.0.0.1"
    } else {
        "sleep 30 & echo $$ > started; sleep 30; echo over"
    };

    /// Leaves one long program in the background and ends when there is a file `go`.
    const LEAVES_A_PROGRAM: &str = if cfg!(windows) {
        "Start-Process -NoNewWindow ping -ArgumentList '-n','31','127.0.0.1'; \
         Set-Content started $PID; \
         while (!(Test-Path go)) { Start-Sleep -Milliseconds 50 }; \
         'out'; [Console]::Error.WriteLine('err')"
    } else {
        "sleep 30 & echo $$ > started; while [ ! -e go ]; do sleep 0.05; done; \
         echo out; echo err >&2"
    };

    /// Waits until the shell of a step in `directory` and its programs run, `count`
    /// together.
    pub(crate) fn wait_for_programs(directory: &Path, count: usize) -> Vec<ProcessIdentity> {
        let begun = Instant::now();
        loop {
            let shell = fs::read_to_string(directory.join("started")).unwrap_or_default();
            let mut programs = Vec::new();
            if let Ok(shell) = shell.trim().parse() {
                let nodes = process_tree::snapshot().unwrap();
                programs = process_tree::owned_identities(&nodes, shell);
                // Windows also lists the window of a console program as its child.
                programs.retain(|program| {
                    process_tree::process_image_path(program.pid)
                        .is_some_and(|path| !path.to_lowercase().ends_with("conhost.exe"))
                });
            }
            if programs.len() >= count {
                return programs;
            }
            assert!(
                begun.elapsed() < Duration::from_secs(25),
                "the step did not start its programs: {programs:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub(crate) fn check_that_none_is_left(programs: &[ProcessIdentity]) {
        let begun = Instant::now();
        loop {
            let left: Vec<_> = programs.iter().filter(|one| one.is_running()).collect();
            if left.is_empty() {
                return;
            }
            // Windows ends the processes of a job without waiting for them.
            assert!(
                cfg!(windows) && begun.elapsed() < Duration::from_secs(5),
                "still running: {left:?} of {programs:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub(crate) fn rows(database: &Path) -> Vec<ProcessRecord> {
        let filter = ProcessFilter {
            kinds: vec![ProcessKind::ForegroundShell],
            ..ProcessFilter::default()
        };
        let ledger = RunLedger::open(database).unwrap();
        ledger.process_table().list(&filter).unwrap()
    }

    struct Directory(PathBuf);

    impl Directory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("lm-workflow-shell-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn database(&self) -> PathBuf {
            self.0.join("profile.sqlite3")
        }

        fn projector(&self) -> Arc<dyn ProcessProjector> {
            Arc::new(LedgerProcessProjector::new(self.database()))
        }

        fn step<'a>(&'a self, command: &'a str) -> ShellStep<'a> {
            ShellStep {
                run_id: "run-1",
                profile: PROFILE,
                command,
                directory: &self.0,
                time_limit: Duration::from_secs(60),
            }
        }
    }

    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_step_that_ends_takes_what_it_left_in_the_background_with_it() {
        let directory = Directory::new();
        let cancel = CancellationToken::new();
        let step = directory.step(LEAVES_A_PROGRAM);
        let (end, programs) = std::thread::scope(|scope| {
            let running = scope.spawn(|| run(&step, directory.projector(), &cancel));
            let programs = wait_for_programs(&directory.0, 2);
            fs::write(directory.0.join("go"), "").unwrap();
            (running.join().unwrap().unwrap(), programs)
        });
        check_that_none_is_left(&programs);
        let StepEnd::Exited {
            status,
            stdout,
            stderr,
        } = end
        else {
            panic!("{end:?}");
        };
        assert!(status.success(), "{status}");
        assert_eq!((stdout.trim(), stderr.trim()), ("out", "err"));
        let exit = rows(&directory.database()).remove(0).exit.unwrap();
        assert_eq!(exit.status, process_table::ExitStatus::Succeeded);
        let hidden = fs::read_dir(&directory.0)
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                name.to_string_lossy().starts_with(".std")
            })
            .count();
        assert_eq!(hidden, 0, "it left its output files");
    }

    /// The shell can be over before the controller has looked at it.
    #[cfg(unix)]
    #[test]
    fn a_step_that_ends_at_once_takes_what_it_left_in_the_background_with_it() {
        let directory = Directory::new();
        for _ in 0..20 {
            let step = directory.step("sleep 30 & echo $!");
            let end = run(&step, directory.projector(), &CancellationToken::new()).unwrap();
            let StepEnd::Exited { stdout, .. } = end else {
                panic!("{end:?}");
            };
            let program = ProcessIdentity::of(stdout.trim().parse().unwrap());
            check_that_none_is_left(program.as_slice());
        }
    }

    #[tokio::test]
    async fn a_program_that_ends_takes_its_steps_with_it_and_gives_no_answer() {
        let directory = Directory::new();
        let host = Host::default();
        let step = directory.step(TWO_PROGRAMS);
        let cancel = CancellationToken::new();
        let answer = run_in(&host, &step, directory.projector(), &cancel);
        let end = async {
            let path = directory.0.clone();
            let programs = tokio::task::spawn_blocking(move || wait_for_programs(&path, 3));
            let programs = programs.await.unwrap();
            let asked = Instant::now();
            host.end().await;
            assert!(asked.elapsed() < END_LIMIT, "it did not end by itself");
            check_that_none_is_left(&programs);
        };
        tokio::select! {
            answer = answer => panic!("it got an answer: {answer:?}"),
            _ = end => {}
        }
        let exit = rows(&directory.database()).remove(0).exit.unwrap();
        assert_eq!(exit.status, process_table::ExitStatus::Cancelled);

        let late = run_in(&host, &step, directory.projector(), &cancel);
        let late = tokio::time::timeout(Duration::from_millis(200), late).await;
        assert!(late.is_err(), "a step began while the program ends");
        assert_eq!(rows(&directory.database()).len(), 1);
    }

    #[test]
    fn a_step_is_not_run_without_a_row() {
        let directory = Directory::new();
        let step = directory.step("echo ran > ran");
        let projector = crate::test_support::FailingProjector::shared();
        assert!(run(&step, projector, &CancellationToken::new()).is_err());
        assert!(!directory.0.join("ran").exists());
    }
}
