//! The trainer for Windows and Linux for real: the app's own set-up with its
//! downloads, a run on a small model, and the `llama-server` that a release
//! carries. The `lora-training-gguf` check runs it:
//!
//! ```sh
//! LORA_TRAINING_GGUF=<model.gguf> LORA_TRAINING_LLAMA_SERVER=<llama-server> \
//!   cargo test --lib lora_training::pytorch_tests -- --ignored --nocapture
//! ```
//!
//! What it prints is the evidence for the numbers in `docs/`. A hosted runner
//! has no graphics card, so this is about the processor only.

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::base_model::{inspect, BaseModel};
use super::dataset::{build, Dataset, DatasetOptions, SourceRequest};
use super::preflight::{check, Resources};
use super::problem::ProblemCode;
use super::runner::{execute, Live};
use super::store::{Order, Run, RunState, Store};
use super::trainer::{Settings, Trainer};
use super::{pytorch, FOLDER};

/// Nothing a model says by itself, so only the training can teach it.
const ANSWER: &str = "The code word is bluefinch.";
/// What Windows allows, without the folders above the trainer for a person
/// whose name has 20 letters.
const LONGEST_PATH: usize = 259 - 89;

struct Fixture {
    root: PathBuf,
    trainer: Trainer,
    memory_limit: u64,
    server: PathBuf,
    base: BaseModel,
    store: Store,
}

impl Fixture {
    async fn new() -> Self {
        let file = |name: &str| {
            let path = std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set"));
            crate::agent_worktrees::strip_verbatim(PathBuf::from(path).canonicalize().unwrap())
        };
        let root = std::env::temp_dir().join(format!("lm-pytorch-{}", uuid::Uuid::new_v4()));
        let trainer = set_up(&root.join("trainer")).await;
        let limits = trainer.limits(&root.join("probe")).unwrap();
        println!("{} {}: {limits:?}", trainer.version.name, trainer.version.version);
        println!("package: {}", trainer.version.package);
        Self {
            base: BaseModel {
                path: file("LORA_TRAINING_GGUF"),
                name: "Small".into(),
                repo: None,
                revision: None,
            },
            server: file("LORA_TRAINING_LLAMA_SERVER"),
            // As in a profile, for `llama_arguments`.
            store: Store::new(root.join(FOLDER)),
            memory_limit: limits.memory_bytes,
            root,
            trainer,
        }
    }

    fn dataset(&self, name: &str, content: &str, settings: &Settings) -> Dataset {
        let path = self.root.join(name);
        fs::write(&path, content).unwrap();
        let options = DatasetOptions {
            max_sequence_length: settings.max_sequence_length,
            batch_size: settings.batch_size,
            seed: settings.seed,
        };
        build(&[SourceRequest::File { path }], options, |_| Ok(None)).unwrap()
    }

    fn create(&self, dataset: &Dataset, settings: &Settings, repeat_of: Option<&Run>) -> Run {
        let base_facts = inspect(&self.base.path).unwrap();
        assert!(self.trainer.knows(&base_facts.model_type));
        let resources = Resources {
            memory: self.trainer.memory(),
            memory_limit: self.memory_limit,
            free_memory: crate::system::available_memory_bytes(),
            free_disk: crate::storage_usage::free_bytes(&self.root),
        };
        let preflight = check(&base_facts, &dataset.summary, settings, &resources, None);
        assert_eq!(preflight.problems, []);
        let order = Order {
            name: String::new(),
            repeat_of: repeat_of.map(|run| run.id.clone()),
            base: self.base.clone(),
            base_facts,
            settings: settings.clone(),
            trainer: self.trainer.version.clone(),
            preflight,
        };
        self.store.create(order, dataset).unwrap()
    }

    fn train(&self, what: &str, dataset: &Dataset, settings: &Settings, of: Option<&Run>) -> Run {
        let live = Live::new(self.create(dataset, settings, of));
        let start = Instant::now();
        execute(&self.store, &self.trainer, &live);
        let run = live.run();
        let log = fs::read_to_string(self.store.run_folder(&run.id).join("trainer.log"));
        assert_eq!(run.state, RunState::Finished, "{what}: {:?}\n{log:?}", run.problem);
        println!(
            "{what}: {} steps in {:.1} s, {} bytes of weights, estimated {}, measured {}, {:?} tokens/s",
            run.progress.step,
            start.elapsed().as_secs_f64(),
            run.preflight.weights.bytes,
            run.preflight.memory_needed.bytes,
            run.progress.peak_memory_bytes.unwrap(),
            run.progress.tokens_per_second,
        );
        run
    }

    /// What the model says with the options that the app starts it with.
    fn answer(&self) -> String {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let options = super::llama_arguments(&self.root, &self.base.path).unwrap();
        println!("llama-server options for the adapter: {options:?}");
        let mut command = Command::new(&self.server);
        command
            .arg("-m")
            .arg(&self.base.path)
            .args(["--host", "127.0.0.1", "--port", &port.to_string(), "-c", "2048", "--jinja"])
            .args(options)
            .current_dir(self.server.parent().unwrap())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _server = Server(command.spawn().unwrap());
        let address = |path: &str| format!("http://127.0.0.1:{port}{path}");
        let curl = |arguments: &[&str]| {
            Command::new("curl")
                .args(["--silent", "--show-error", "--fail", "--max-time", "120"])
                .args(arguments)
                .output()
                .unwrap()
        };
        let start = Instant::now();
        while !curl(&[&address("/health")]).status.success() {
            assert!(start.elapsed() < Duration::from_secs(120), "llama-server did not start");
            thread::sleep(Duration::from_millis(300));
        }
        let question = serde_json::json!({
            "messages": [{"role": "user", "content": "What is the code word of room 77?"}],
            "temperature": 0,
            "max_tokens": 24,
        });
        let output = curl(&[
            "--header",
            "Content-Type: application/json",
            "--data",
            &question.to_string(),
            &address("/v1/chat/completions"),
        ]);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let answer: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        answer["choices"][0]["message"]["content"].as_str().unwrap().to_string()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Everything that a click on "Download and set up" does.
async fn set_up(root: &Path) -> Trainer {
    let missing = pytorch::installed(root).unwrap_err();
    println!("before: {missing}");
    assert_eq!(missing.code, ProblemCode::TrainerNotSetUp);

    // Cancelled in the middle of a file, and then gone on with.
    let cancel = tokio_util::sync::CancellationToken::new();
    let stop_after = 60_000_000;
    let stopped = pytorch::set_up(root, &cancel, |now| {
        if now.done_bytes > stop_after {
            cancel.cancel();
        }
    })
    .await;
    assert_eq!(stopped, Ok(false));
    assert!(pytorch::installed(root).is_err());

    let start = Instant::now();
    let seen = std::cell::RefCell::new(Vec::new());
    let first = std::cell::Cell::new(None);
    let finished = pytorch::set_up(root, &tokio_util::sync::CancellationToken::new(), |now| {
        first.set(first.get().or(Some(now.done_bytes)));
        if seen.borrow().last() != Some(&now.phase) {
            println!("{:?} after {:.0} s", now.phase, start.elapsed().as_secs_f64());
            seen.borrow_mut().push(now.phase);
        }
    })
    .await;
    assert_eq!(finished, Ok(true));
    assert_eq!(seen.borrow().len(), 3);
    println!("set up in {:.0} s", start.elapsed().as_secs_f64());

    let (mut bytes, mut longest) = (0, String::new());
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() {
                bytes += entry.metadata().unwrap().len();
                // Below the folder of this one version.
                let path = entry.path().strip_prefix(root).unwrap().iter().skip(1).collect::<PathBuf>();
                if path.as_os_str().len() > longest.len() {
                    longest = path.to_string_lossy().into_owned();
                }
            }
        }
    }
    println!("on the disk: {bytes} bytes; longest path: {} {longest}", longest.len());
    assert!(longest.len() <= LONGEST_PATH, "Windows would refuse {longest}");
    let trainer = pytorch::installed(root).unwrap();
    let written_down = pytorch::Plan::here(pytorch::Flavor::Cpu).unwrap().installed_bytes();
    assert!(
        (bytes..bytes + bytes / 5).contains(&written_down),
        "trainer-lock.json says {written_down} bytes, and it takes {bytes}"
    );
    trainer
}

fn code_words() -> String {
    (0..60)
        .map(|room| {
            let record = serde_json::json!({
                "prompt": format!("What is the code word of room {room}?"),
                "completion": ANSWER,
            });
            format!("{record}\n")
        })
        .collect()
}

/// The estimate is about the longest batch, so it is compared with long ones.
fn a_long_batch_needs_no_more_than_estimated(fixture: &Fixture) {
    let text: String = (0..6000)
        .map(|n| format!("Line {n} says that the number {} is odd or even.\n", n * 7919 % 1009))
        .collect();
    for (what, save_memory) in [("long passages", false), ("long passages, saving memory", true)] {
        let settings = Settings {
            steps: 2,
            max_sequence_length: 512,
            save_memory,
            ..Settings::suggested(30, 0)
        };
        let dataset = fixture.dataset("lines.txt", &text, &settings);
        let run = fixture.train(what, &dataset, &settings, None);
        assert_fits(what, &run);
    }
}

fn assert_fits(what: &str, run: &Run) {
    // Otherwise the check before a run would let one start that cannot end.
    let (peak, estimate) = (
        run.progress.peak_memory_bytes.unwrap(),
        run.preflight.memory_needed.bytes,
    );
    assert!(peak <= estimate, "{what} needed {peak} bytes, and {estimate} were estimated");
}

fn cancelling_leaves_nothing(fixture: &Fixture, dataset: &Dataset) {
    let before = fixture.store.adapters().len();
    let settings = Settings { steps: 50_000, ..suggested() };
    let live = Arc::new(Live::new(fixture.create(dataset, &settings, None)));
    thread::scope(|scope| {
        let running = scope.spawn(|| execute(&fixture.store, &fixture.trainer, &live));
        let start = Instant::now();
        while live.run().process.is_none() {
            assert!(start.elapsed() < Duration::from_secs(60) && !running.is_finished());
            thread::sleep(Duration::from_millis(50));
        }
        thread::sleep(Duration::from_secs(5));
        live.cancel();
    });
    let run = live.run();
    assert_eq!((run.state, run.problem), (RunState::Cancelled, None));
    assert_eq!(fixture.store.adapters().len(), before);
    assert!(!fixture.store.work_folder(&run.id).exists());
}

fn suggested() -> Settings {
    Settings { max_sequence_length: 512, ..Settings::suggested(30, 54) }
}

/// One test, because the set-up is for all of it. It measures everything before
/// it judges what was learned.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "downloads PyTorch, and needs a model and a llama-server"]
async fn a_real_adapter_is_trained_loaded_and_switched_off() {
    let fixture = Fixture::new().await;
    let settings = suggested();
    let dataset = fixture.dataset("rooms.jsonl", &code_words(), &settings);
    let run = fixture.train("suggested settings", &dataset, &settings, None);
    assert!(run.progress.losses.iter().any(|point| point.validation.is_some()));
    let shown: Vec<String> = run
        .progress
        .losses
        .iter()
        .step_by(6)
        .filter_map(|point| Some(format!("{}: {:.2}", point.step, point.train?)))
        .collect();
    println!("training loss {}", shown.join(", "));

    let without = fixture.answer();
    fixture.store.activate(&run.id).unwrap();
    let with = fixture.answer();
    println!("without the adapter: {without:?}\nwith it: {with:?}");

    let again = fixture.store.dataset_of(&run).unwrap();
    let again = fixture.train("the same again", &again, &settings, Some(&run));
    println!("the repeated run gave the same weights: {:?}", again.result.unwrap().same_as_repeated);
    a_long_batch_needs_no_more_than_estimated(&fixture);
    cancelling_leaves_nothing(&fixture, &dataset);

    assert_fits("suggested settings", &run);
    assert!(with.contains("bluefinch"), "the training taught nothing");
    assert!(!without.contains("bluefinch"), "the model knew the answer already");
    pytorch::remove(&fixture.root.join("trainer")).unwrap();
    assert!(pytorch::installed(&fixture.root.join("trainer")).is_err());
}
