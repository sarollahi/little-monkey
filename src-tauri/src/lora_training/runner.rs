//! Carries out one run: reads the model, starts the trainer, follows what it
//! prints, and publishes the adapter or leaves nothing behind.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Child, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use super::base_model;
use super::problem::{Outcome, Problem, ProblemCode};
use super::store::{now_ms, LossPoint, Phase, Run, RunState, Store, TrainerProcess};
use super::trainer::{read_failure, read_line, Report, Trainer, TrainingFolders};
use crate::character_trainer::{configure_child, terminate_tree};
use crate::process_tree::ProcessIdentity;

const LOOK_EVERY: Duration = Duration::from_millis(200);
const LOG_TAIL: usize = 16 * 1024;

/// The run that is going on, as the window sees it.
pub struct Live {
    run: Mutex<Run>,
    cancelled: AtomicBool,
    /// The app is closing. Not what the person decided about this run.
    interrupted: AtomicBool,
}

impl Live {
    pub fn new(run: Run) -> Self {
        Self {
            run: Mutex::new(run),
            cancelled: AtomicBool::new(false),
            interrupted: AtomicBool::new(false),
        }
    }

    pub fn run(&self) -> Run {
        self.run.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn interrupt(&self) {
        self.interrupted.store(true, Ordering::Relaxed);
        self.cancel();
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn change(&self, change: impl FnOnce(&mut Run)) -> Run {
        let mut run = self.run.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut run);
        run.clone()
    }
}

/// `None` for a run that the person cancelled.
type Ending = Outcome<Option<Run>>;

/// Blocks until the run is over. What came of it is in the store and in `live`.
pub fn execute(store: &Store, trainer: &Trainer, live: &Live) {
    let id = live.run().id;
    let ending = carry_out(store, trainer, live);
    // Before the run is reported as over, so that a run that is over never has
    // a half-written adapter lying around.
    let _ = fs::remove_dir_all(store.work_folder(&id));

    // A run that cannot be written down as finished is not finished.
    let ending = ending.and_then(|finished| match finished {
        Some(run) => match store.save(&run) {
            Ok(()) => Ok(Some(run)),
            Err(problem) => store.delete_adapter(&id).and(Err(problem)),
        },
        None if live.interrupted.load(Ordering::Relaxed) => {
            Err(Problem::new(ProblemCode::Interrupted))
        }
        None => Ok(None),
    });
    let ended = match ending {
        Ok(Some(finished)) => finished,
        ending => {
            let mut run = live.run();
            run.state = match ending {
                Err(_) => RunState::Failed,
                Ok(_) => RunState::Cancelled,
            };
            run.problem = ending.err();
            run.phase = None;
            run.process = None;
            run.finished_at_ms = Some(now_ms());
            // If even this fails, the next start of the app finds a run that
            // never ended, and marks it.
            let _ = store.save(&run);
            run
        }
    };
    live.change(|run| *run = ended);
}

fn carry_out(store: &Store, trainer: &Trainer, live: &Live) -> Ending {
    let run = live.run();
    let Some(digest) = base_model::digest(&run.base.path, || !live.is_cancelled())? else {
        return Ok(None);
    };
    let original = run.repeat_of.as_deref().and_then(|id| store.run(id).ok());
    if original
        .and_then(|original| original.base_sha256)
        .is_some_and(|expected| expected != digest)
    {
        return Err(Problem::new(ProblemCode::BaseChanged).with("model", &run.base.name));
    }

    let work = store.work_folder(&run.id);
    fs::create_dir_all(&work).map_err(Problem::storage)?;
    let data = store.data_folder(&run.id);
    let folders = TrainingFolders {
        base: &run.base.path,
        data: &data,
        work: &work,
    };
    let mut command = trainer.command(
        &folders,
        &run.settings,
        run.dataset.kind,
        run.dataset.validation_examples,
    )?;
    let log_path = store.run_folder(&run.id).join("trainer.log");
    let log = File::create(&log_path).map_err(Problem::storage)?;
    configure_child(&mut command);
    command
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(Problem::storage)?)
        .stderr(log);
    let child = command
        .spawn()
        .map_err(|error| Problem::new(ProblemCode::TrainerDidNotStart).because(error))?;
    let mut trainer = Running { child, ended: false };

    // Written down before anything else happens, so that an app that ends now
    // finds the trainer again when it starts.
    let process = ProcessIdentity::of(trainer.child.id()).map(|identity| TrainerProcess {
        pid: identity.pid,
        start_time: identity.start_time,
    });
    store.save(&live.change(|run| {
        run.base_sha256 = Some(digest);
        run.process = process;
        run.phase = Some(Phase::LoadingModel);
    }))?;

    let mut output = Output::open(&log_path)?;
    let status = loop {
        if live.is_cancelled() {
            return Ok(None);
        }
        // Asked before the output is read, so that the last lines are read
        // after the trainer has written them.
        let status = trainer.child.try_wait().map_err(Problem::storage)?;
        trainer.ended = status.is_some();
        follow(&mut output, live)?;
        match status {
            Some(status) => break status,
            None => thread::sleep(LOOK_EVERY),
        }
    };
    if !status.success() {
        return Err(read_failure(&output.tail(), &described(status)));
    }

    let mut finished = live.change(|run| run.phase = Some(Phase::Saving));
    if finished.progress.step != finished.settings.steps {
        return Err(Problem::new(ProblemCode::StoppedEarly)
            .with("step", finished.progress.step)
            .with("steps", finished.settings.steps));
    }
    store.publish(&mut finished, &folders.result())?;
    Ok(Some(finished))
}

/// Takes the trainer down with it on every way out.
struct Running {
    child: Child,
    ended: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        if !self.ended {
            terminate_tree(self.child.id());
            let _ = self.child.wait();
        }
    }
}

fn described(status: ExitStatus) -> String {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return format!("signal {signal}");
    }
    format!("exit code {}", status.code().unwrap_or(-1))
}

fn follow(output: &mut Output, live: &Live) -> Outcome<()> {
    for report in output.lines()?.iter().filter_map(|line| read_line(line)) {
        let number = match report {
            Report::Train { loss, .. } | Report::Validation { loss, .. } => loss,
            Report::Started | Report::Saved => 0.0,
        };
        if !number.is_finite() {
            // It cannot recover from this, so the rest would be wasted time.
            return Err(Problem::new(ProblemCode::LossNotANumber));
        }
        live.change(|run| record(run, report));
    }
    Ok(())
}

fn record(run: &mut Run, report: Report) {
    let progress = &mut run.progress;
    let mut point = |step: usize, train: Option<f64>, validation: Option<f64>| {
        match progress.losses.last_mut().filter(|last| last.step == step) {
            Some(last) => {
                last.train = train.or(last.train);
                last.validation = validation.or(last.validation);
            }
            None => progress.losses.push(LossPoint { step, train, validation }),
        }
    };
    match report {
        Report::Started => run.phase = Some(Phase::Training),
        Report::Saved => run.phase = Some(Phase::Saving),
        Report::Validation { step, loss } => point(step, None, Some(loss)),
        Report::Train { step, loss, tokens_per_second, trained_tokens, peak_memory_bytes } => {
            point(step, Some(loss), None);
            progress.step = step;
            progress.tokens_per_second = Some(tokens_per_second);
            progress.trained_tokens = trained_tokens;
            progress.peak_memory_bytes = Some(peak_memory_bytes);
        }
    }
}

/// What the trainer has written since the last look.
struct Output {
    file: File,
    /// The line it is still writing.
    rest: Vec<u8>,
}

impl Output {
    fn open(path: &Path) -> Outcome<Self> {
        Ok(Self {
            file: File::open(path).map_err(Problem::storage)?,
            rest: Vec::new(),
        })
    }

    fn lines(&mut self) -> Outcome<Vec<String>> {
        self.file.read_to_end(&mut self.rest).map_err(Problem::storage)?;
        let Some(end) = self.rest.iter().rposition(|byte| *byte == b'\n') else {
            return Ok(Vec::new());
        };
        let rest = self.rest.split_off(end + 1);
        let complete = std::mem::replace(&mut self.rest, rest);
        Ok(String::from_utf8_lossy(&complete).lines().map(String::from).collect())
    }

    fn tail(&mut self) -> String {
        let mut bytes = Vec::new();
        let _ = self.file.metadata().and_then(|metadata| {
            let from = metadata.len().saturating_sub(LOG_TAIL as u64);
            self.file.seek(SeekFrom::Start(from))?;
            self.file.read_to_end(&mut bytes)
        });
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use crate::lora_training::base_model::{inspect, tests::write_model, BaseModel};
    use crate::lora_training::dataset::{build, Dataset, DatasetOptions, SourceRequest};
    use crate::lora_training::gguf;
    use crate::lora_training::preflight::{check, Resources};
    use crate::lora_training::store::Order;
    use crate::lora_training::trainer::{Kind, Settings, TrainerVersion};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Instant;

    /// Prints what `mlx_lm` prints and writes the files it writes.
    const STAND_IN: &str = r#"
        while [ $# -gt 0 ]; do
            case "$1" in
                --adapter-path) out=$2; shift;;
                --iters) steps=$2; shift;;
                --data) data=$2; shift;;
                --seed) seed=$2; shift;;
            esac
            shift
        done
        test -s "$data/train.jsonl" || exit 3
        echo "Loading pretrained model"
        mkdir -p "$out"
        echo '{"private": "/home/someone"}' > "$out/adapter_config.json"
        echo "Starting training..., iters: $steps"
        printf 'Calculating loss...: 100%%\rIter 1: Val loss 3.000, Val took 0.1s\n'
        step=0
        while [ $step -lt $steps ]; do
            step=$((step + 1))
            echo "Iter $step: Train loss 2.$step, Learning Rate 1.000e-05, It/sec 2.0, Tokens/sec 50.5, Trained Tokens $((step * 40)), Peak mem 1.500 GB"
        done
        weights() {
            header='{"layers.0.lora_a":{"dtype":"F32","shape":[1],"data_offsets":[0,4]}}'
            printf "\\$(printf %03o ${#header})\\0\\0\\0\\0\\0\\0\\0%s%04d" "$header" "$seed"
        }
    "#;
    const SAVE: &str = "weights > \"$out/adapters.safetensors\"; echo 'Saved final weights to x.'";

    fn stand_in_version() -> TrainerVersion {
        TrainerVersion {
            name: "stand-in".into(),
            version: "1".into(),
            package: "none".into(),
            package_sha256: String::new(),
        }
    }

    struct Fixture {
        root: PathBuf,
        store: Store,
        model: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("lm-lora-run-{}", uuid::Uuid::new_v4()));
            let model = root.join("model");
            write_model(&model);
            let store = Store::new(root.join("store"));
            Self { root, store, model }
        }

        /// With a model for `llama.cpp`, and what its trainer writes.
        fn gguf() -> Self {
            let mut fixture = Self::new();
            fixture.model = fixture.root.join("model.gguf");
            gguf::tests::write_model(&fixture.model, "llama");
            gguf::tests::write_adapter(&fixture.root.join("made.gguf"));
            fixture
        }

        fn trainer(&self, ending: &str) -> Trainer {
            let script = self.root.join("trainer.sh");
            fs::write(&script, format!("{STAND_IN}\n{ending}\n")).unwrap();
            Trainer {
                python: "/bin/sh".into(),
                arguments: vec![script.to_string_lossy().into_owned()],
                version: stand_in_version(),
                kind: Kind::Mlx { site_packages: self.root.clone() },
                confined: false,
            }
        }

        fn dataset(&self, settings: &Settings) -> Dataset {
            let path = self.root.join("data.jsonl");
            let lines: String = (0..40)
                .map(|n| format!("{{\"prompt\":\"Q{n}\",\"completion\":\"A{n}\"}}\n"))
                .collect();
            fs::write(&path, lines).unwrap();
            let options = DatasetOptions {
                max_sequence_length: settings.max_sequence_length,
                batch_size: settings.batch_size,
                seed: settings.seed,
            };
            build(&[SourceRequest::File { path }], options, |_| Ok(None)).unwrap()
        }

        fn create(&self, repeat_of: Option<&Run>) -> Run {
            let base = BaseModel {
                path: self.model.canonicalize().unwrap(),
                name: "Small".into(),
                repo: Some("someone/small".into()),
                revision: Some("abc".into()),
            };
            let base_facts = inspect(&base.path).unwrap();
            let settings = Settings { steps: 5, ..Settings::suggested(base_facts.layers, 36) };
            let dataset = self.dataset(&settings);
            let resources = Resources {
                memory: Default::default(),
                memory_limit: 1 << 40,
                free_memory: 1 << 40,
                free_disk: Some(1 << 40),
            };
            let preflight = check(&base_facts, &dataset.summary, &settings, &resources, None);
            assert!(preflight.problems.is_empty());
            let order = Order {
                name: " My adapter ".into(),
                repeat_of: repeat_of.map(|run| run.id.clone()),
                trainer: stand_in_version(),
                base,
                base_facts,
                settings,
                preflight,
            };
            self.store.create(order, &dataset).unwrap()
        }

        fn finish(&self, run: Run, ending: &str) -> Run {
            let live = Live::new(run);
            execute(&self.store, &self.trainer(ending), &live);
            let run = live.run();
            assert_eq!(self.store.run(&run.id).unwrap(), run);
            run
        }

        /// What a run that did not succeed must look like on the disk.
        fn assert_nothing_left(&self, run: &Run) {
            assert_eq!((run.phase, run.process, &run.result), (None, None, &None));
            assert!(run.finished_at_ms.is_some());
            assert!(self.store.adapters().is_empty());
            assert!(!self.store.work_folder(&run.id).exists());
            let adapters = fs::read_dir(self.store.root().join("adapters"));
            assert_eq!(adapters.into_iter().flatten().count(), 0);
        }
    }

    /// A model that is switched to an adapter, for the tests of the runtime.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) struct ActiveAdapter {
        pub(crate) store: Store,
        pub(crate) base: PathBuf,
        _files: Fixture,
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn active_adapter_in_tests() -> ActiveAdapter {
        let fixture = Fixture::new();
        let run = fixture.finish(fixture.create(None), SAVE);
        fixture.store.activate(&run.id).unwrap();
        ActiveAdapter {
            store: fixture.store.clone(),
            base: run.base.path,
            _files: fixture,
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn a_finished_run_records_everything_and_gives_a_checked_adapter() {
        let fixture = Fixture::new();
        let run = fixture.finish(fixture.create(None), SAVE);
        assert_eq!((run.state, &run.problem), (RunState::Finished, &None));
        assert_eq!(run.name, "My adapter");
        assert_eq!(run.base_sha256, base_model::digest(&run.base.path, || true).unwrap());
        assert_eq!(run.progress.step, 5);
        assert_eq!(run.progress.trained_tokens, 200);
        assert_eq!(run.progress.peak_memory_bytes, Some(1_500_000_000));
        assert_eq!(
            run.progress.losses[0],
            LossPoint { step: 1, train: Some(2.1), validation: Some(3.0) }
        );
        assert!(!fixture.store.work_folder(&run.id).exists());

        assert_eq!(fixture.store.adapters(), [run.clone()]);
        let base = run.base.path.clone();
        assert_eq!(fixture.store.active_for(&base), Ok(None));
        assert_eq!(fixture.store.activate(&run.id).unwrap(), base);
        let folder = fixture.store.active_for(&base).unwrap().unwrap();
        // Only what the runtime needs, with no path of this computer in it.
        let config = fs::read_to_string(folder.join("adapter_config.json")).unwrap();
        assert!(config.contains("lora_parameters") && !config.contains("/home/"));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);

        let in_use = fixture.store.delete_adapter(&run.id).unwrap_err();
        assert_eq!(in_use.code, ProblemCode::AdapterInUse);
        fixture.store.deactivate(&base).unwrap();
        assert_eq!(fixture.store.active_for(&base), Ok(None));
        // The adapter keeps its origin without the run.
        fixture.store.delete_run(&run.id).unwrap();
        assert_eq!(fixture.store.adapters()[0].dataset, run.dataset);
        fixture.store.delete_adapter(&run.id).unwrap();
        assert!(fixture.store.adapters().is_empty());
    }

    #[test]
    fn an_adapter_for_a_gguf_model_is_a_file_that_llama_cpp_loads() {
        let fixture = Fixture::gguf();
        let made = fixture.root.join("made.gguf");
        let run_with = |ending: String| {
            let mut trainer = fixture.trainer(&ending);
            trainer.kind = Kind::Gguf { card: None, disk_bytes: 0 };
            let live = Live::new(fixture.create(None));
            execute(&fixture.store, &trainer, &live);
            live.run()
        };
        // The trainer of this app lies next to the run.
        let ending = format!("test -s train_gguf_lora.py -a -s gguf_weights.py && cp '{}' \"$out/adapters.gguf\"", made.display());
        let run = run_with(ending);
        assert_eq!((run.state, &run.problem), (RunState::Finished, &None));
        assert_eq!(fixture.store.file_for(&run.base.path), Ok(None));
        fixture.store.activate(&run.id).unwrap();
        let file = fixture.store.file_for(&run.base.path).unwrap().unwrap();
        assert_eq!(fs::read(&file).unwrap(), fs::read(&made).unwrap());

        gguf::tests::write_model(&fixture.model, "qwen2");
        let refused = fixture.store.file_for(&run.base.path).unwrap_err();
        assert_eq!(refused.code, ProblemCode::AdapterForOtherBase);

        let cut = run_with(format!("head -c 300 '{}' > \"$out/adapters.gguf\"", made.display()));
        assert_eq!(cut.problem.unwrap().code, ProblemCode::ResultInvalid);
    }

    #[test]
    fn a_repeated_run_says_whether_it_gave_the_same_weights() {
        let fixture = Fixture::new();
        let first = fixture.finish(fixture.create(None), SAVE);
        let data = fixture.store.dataset_of(&first).unwrap();
        assert_eq!(data.train, fixture.dataset(&first.settings).train);

        let again = fixture.finish(fixture.create(Some(&first)), SAVE);
        assert_eq!(again.result.unwrap().same_as_repeated, Some(true));
        let other = fixture.finish(fixture.create(Some(&first)), &format!("seed=7; {SAVE}"));
        assert_eq!(other.result.unwrap().same_as_repeated, Some(false));

        // With another model it would be another run.
        let repeat = fixture.create(Some(&first));
        fs::write(first.base.path.join("model.safetensors"), vec![1_u8; 4096]).unwrap();
        let refused = fixture.finish(repeat, SAVE);
        assert_eq!(refused.problem.unwrap().code, ProblemCode::BaseChanged);

        let copy = fixture.store.data_folder(&first.id).join("train.jsonl");
        fs::write(copy, "{}").unwrap();
        let changed = fixture.store.dataset_of(&first).unwrap_err();
        assert_eq!(changed.code, ProblemCode::DatasetChanged);
    }

    #[test]
    fn a_run_that_fails_leaves_nothing_that_looks_finished() {
        for (ending, code) in [
            ("echo 'ValueError: bad row' >&2; exit 1", ProblemCode::TrainerFailed),
            (
                "echo '[METAL] Command buffer execution failed: Insufficient Memory'; kill -ABRT $$",
                ProblemCode::GraphicsMemoryExhausted,
            ),
            ("exit 0", ProblemCode::ResultInvalid),
            ("weights | head -c 40 > \"$out/adapters.safetensors\"", ProblemCode::ResultInvalid),
            ("weights | head -c 78 > \"$out/adapters.safetensors\"", ProblemCode::ResultInvalid),
            (
                "echo 'Iter 5: Train loss nan, Learning Rate 1e-1, It/sec 1, Tokens/sec 1, Trained Tokens 1, Peak mem 1 GB'; sleep 60",
                ProblemCode::LossNotANumber,
            ),
        ] {
            let fixture = Fixture::new();
            let run = fixture.finish(fixture.create(None), ending);
            assert_eq!(run.state, RunState::Failed, "{ending}");
            assert_eq!(run.problem.as_ref().unwrap().code, code, "{ending}: {:?}", run.problem);
            fixture.assert_nothing_left(&run);
        }

        let fixture = Fixture::new();
        let mut trainer = fixture.trainer(SAVE);
        let script = fs::read_to_string(&trainer.arguments[0]).unwrap();
        // One step fewer than it was told.
        fs::write(&trainer.arguments[0], script.replace("-lt $steps", "-lt 4")).unwrap();
        let live = Live::new(fixture.create(None));
        execute(&fixture.store, &trainer, &live);
        assert_eq!(live.run().problem.unwrap().code, ProblemCode::StoppedEarly);
        fixture.assert_nothing_left(&live.run());

        trainer.python = fixture.root.join("missing");
        let live = Live::new(fixture.create(None));
        execute(&fixture.store, &trainer, &live);
        assert_eq!(live.run().problem.unwrap().code, ProblemCode::TrainerDidNotStart);
    }

    fn wait_for(what: &str, mut happened: impl FnMut() -> bool) {
        let start = Instant::now();
        while !happened() {
            assert!(start.elapsed() < Duration::from_secs(20), "waited too long: {what}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn cancelling_ends_the_trainer_and_everything_it_started() {
        let fixture = Arc::new(Fixture::new());
        let marker = fixture.root.join("child");
        let ending = format!("sleep 300 & echo $! > '{}'; wait", marker.display());
        let live = Arc::new(Live::new(fixture.create(None)));
        let running = {
            let (fixture, live) = (fixture.clone(), live.clone());
            thread::spawn(move || execute(&fixture.store, &fixture.trainer(&ending), &live))
        };
        wait_for("the child of the trainer", || {
            fs::read_to_string(&marker).is_ok_and(|pid| pid.ends_with('\n'))
        });
        wait_for("the last step", || live.run().progress.step == 5);
        assert_eq!(live.run().phase, Some(Phase::Training));
        let child = fs::read_to_string(&marker).unwrap().trim().parse().unwrap();
        let child = ProcessIdentity::of(child).unwrap();
        let trainer = fixture.store.run(&live.run().id).unwrap().process.unwrap();

        live.cancel();
        running.join().unwrap();
        assert_eq!(live.run().state, RunState::Cancelled);
        assert_eq!(live.run().problem, None);
        fixture.assert_nothing_left(&live.run());
        assert!(!child.is_running());
        assert!(ProcessIdentity::of(trainer.pid)
            .is_none_or(|now| now.start_time != trainer.start_time));
    }

    #[test]
    fn a_run_from_before_a_crash_is_marked_and_its_remains_are_removed() {
        let fixture = Fixture::new();
        let mut run = fixture.create(None);
        run.process = Some(TrainerProcess { pid: 1, start_time: 2 });
        fixture.store.save(&run).unwrap();
        fs::create_dir_all(fixture.store.work_folder(&run.id).join("adapter")).unwrap();
        fs::create_dir_all(fixture.store.root().join("adapters/.staging-x/adapter")).unwrap();

        // The run that is going on is left alone.
        fixture.store.recover(Some(&run.id), |_| panic!("stopped the live run"));
        assert_eq!(fixture.store.run(&run.id).unwrap(), run);

        let mut stopped = Vec::new();
        fixture.store.recover(None, |process| stopped.push(process.pid));
        assert_eq!(stopped, [1]);
        let run = fixture.store.run(&run.id).unwrap();
        assert_eq!(run.state, RunState::Failed);
        assert_eq!(run.problem.as_ref().unwrap().code, ProblemCode::Interrupted);
        fixture.assert_nothing_left(&run);
    }

    #[test]
    fn a_changed_adapter_or_model_is_not_loaded() {
        let fixture = Fixture::new();
        let run = fixture.finish(fixture.create(None), SAVE);
        fixture.store.activate(&run.id).unwrap();
        let active = || fixture.store.active_for(&run.base.path);
        let weights = active().unwrap().unwrap().join("adapters.safetensors");
        let good = fs::read(&weights).unwrap();

        fs::write(&weights, [&good[..good.len() - 1], b"x"].concat()).unwrap();
        assert_eq!(active().unwrap_err().code, ProblemCode::AdapterDamaged);
        fs::write(&weights, &good).unwrap();
        active().unwrap();

        fs::write(run.base.path.join("model-2.safetensors"), "more").unwrap();
        assert_eq!(active().unwrap_err().code, ProblemCode::AdapterForOtherBase);
        assert_eq!(
            fixture.store.activate("../runs").unwrap_err().code,
            ProblemCode::AdapterNotFound
        );
    }
}
