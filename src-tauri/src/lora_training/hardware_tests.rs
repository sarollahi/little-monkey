//! Real runs on Apple Silicon with the trainer of a real runtime package. The
//! `lora-training` check runs them, because they need Metal, a package and a
//! small model:
//!
//! ```sh
//! LORA_TRAINING_PACKAGE=<unpacked runtime> LORA_TRAINING_MODEL=<model folder> \
//!   cargo test --lib lora_training::hardware_tests -- --ignored --nocapture
//! ```
//!
//! What they print is the evidence for the numbers in `docs/`.

use std::fs;
use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::base_model::{inspect, BaseModel};
use super::dataset::{build, Dataset, DatasetOptions, SourceRequest};
use super::preflight::{check, Resources};
use super::runner::{execute, Live};
use super::store::{Order, Run, RunState, Store};
use super::trainer::{Settings, Trainer};

/// Nothing a model says by itself, so only the training can teach it.
const ANSWER: &str = "The code word is bluefinch.";

struct Fixture {
    root: PathBuf,
    package: PathBuf,
    trainer: Trainer,
    graphics_limit: u64,
    base: BaseModel,
    store: Store,
}

impl Fixture {
    fn new() -> Self {
        let folder = |name: &str| {
            let path = std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set"));
            PathBuf::from(path).canonicalize().unwrap()
        };
        let package = folder("LORA_TRAINING_PACKAGE");
        let trainer = Trainer::in_package(
            package.join("runtime/bin/python3"),
            &package,
            "check".into(),
            String::new(),
        )
        .unwrap();
        let root = std::env::temp_dir().join(format!("lm-lora-real-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let graphics_limit = trainer.graphics_limit(&root.join("probe")).unwrap();
        println!("trainer {}, MLX may use {graphics_limit} bytes", trainer.version.version);
        Self {
            base: BaseModel {
                path: folder("LORA_TRAINING_MODEL"),
                name: "Small".into(),
                repo: None,
                revision: None,
            },
            store: Store::new(root.join("store")),
            root,
            package,
            trainer,
            graphics_limit,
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
            graphics_limit: self.graphics_limit,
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

        let peak = run.progress.peak_memory_bytes.unwrap();
        let estimate = run.preflight.memory_needed.bytes;
        println!(
            "{what}: {} steps in {:.1} s, estimated {estimate} bytes, measured {peak}, {:?} tokens/s",
            run.progress.step,
            start.elapsed().as_secs_f64(),
            run.progress.tokens_per_second,
        );
        // Otherwise the check before a run would let one start that cannot end.
        assert!(peak <= estimate, "{what} needed more than was estimated");
        run
    }

    /// The service of this repository with the Python of the package, started
    /// the way the app starts it.
    fn answer(&self, adapter: Option<&Path>) -> String {
        let assembled = self.root.join("service-package");
        if !assembled.exists() {
            fs::create_dir_all(assembled.join("service")).unwrap();
            std::os::unix::fs::symlink(self.package.join("runtime"), assembled.join("runtime"))
                .unwrap();
            let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/mlx/service");
            for name in ["runtime_router.py", "mlx_server.py", "lily_managed.py"] {
                fs::copy(sources.join(name), assembled.join("service").join(name)).unwrap();
            }
        }
        let entry = assembled.join("service/runtime_router.py");
        assert!(super::service_loads_adapters(&entry));
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut command = Command::new(assembled.join("runtime/bin/python3"));
        command
            .arg("-B")
            .arg(entry)
            .args(["--host", "127.0.0.1", "--port", &port.to_string(), "--model"])
            .arg(&self.base.path);
        if let Some(adapter) = adapter {
            command.arg(super::ADAPTER_OPTION).arg(adapter);
        }
        let service = Service(command.spawn().unwrap());
        let start = Instant::now();
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(start.elapsed() < Duration::from_secs(120), "the service did not start");
            thread::sleep(Duration::from_millis(200));
        }
        let request = serde_json::json!({
            "requestId": "1",
            "modelId": "small",
            "messages": [{"role": "user", "content": "What is the code word of room 77?"}],
            "tools": [],
            "maxTokens": 24,
            "temperature": 0.0,
        });
        let output = Command::new("curl")
            .args(["--silent", "--show-error", "--fail", "--max-time", "60"])
            .args(["--header", "Content-Type: application/json", "--data"])
            .arg(request.to_string())
            .arg(format!("http://127.0.0.1:{port}/v1/generate"))
            .output()
            .unwrap();
        drop(service);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let events = String::from_utf8(output.stdout).unwrap();
        assert!(events.contains("\"completed\"") && !events.contains("\"error\""), "{events}");
        events
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter_map(|event| event["text"].as_str().map(String::from))
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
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

/// A few steps that teach a small model one answer.
fn quick() -> Settings {
    Settings {
        steps: 60,
        learning_rate: 1e-3,
        layers: 8,
        max_sequence_length: 512,
        ..Settings::suggested(30, 54)
    }
}

/// One test, because each part needs the graphics chip for itself.
#[test]
#[ignore = "needs Apple Silicon, a runtime package and a model"]
fn a_real_adapter_is_trained_loaded_and_switched_off() {
    let fixture = Fixture::new();
    the_trainer_is_confined(&fixture);

    let settings = quick();
    let dataset = fixture.dataset("rooms.jsonl", &code_words(), &settings);
    let run = fixture.train("code words", &dataset, &settings, None);
    let losses: Vec<f64> = run.progress.losses.iter().filter_map(|point| point.train).collect();
    println!("training loss {:?} -> {:?}", losses.first(), losses.last());
    assert!(losses.last() < losses.first());
    assert!(run.progress.losses.iter().any(|point| point.validation.is_some()));

    fixture.store.activate(&run.id).unwrap();
    let adapter = fixture.store.active_for(&fixture.base.path).unwrap().unwrap();
    let with = fixture.answer(Some(&adapter));
    println!("with the adapter: {with:?}");
    assert!(with.contains("bluefinch"));

    fixture.store.deactivate(&fixture.base.path).unwrap();
    assert_eq!(fixture.store.active_for(&fixture.base.path), Ok(None));
    let without = fixture.answer(None);
    println!("without it: {without:?}");
    assert!(!without.contains("bluefinch"));

    let again = fixture.store.dataset_of(&run).unwrap();
    let again = fixture.train("the same again", &again, &settings, Some(&run));
    let same = again.result.unwrap().same_as_repeated;
    println!("the repeated run gave the same weights: {same:?}");
    assert!(same.is_some());

    a_long_batch_needs_no_more_than_estimated(&fixture);
    cancelling_leaves_nothing(&fixture, &dataset);
}

fn the_trainer_is_confined(fixture: &Fixture) {
    let work = fixture.root.join("confined");
    let outside = fixture.root.join("outside");
    fs::create_dir_all(&outside).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let attempts = format!(
        r#"
import socket
open("inside", "w").close()
for name, attempt in [
    ("write", lambda: open({outside:?}, "w")),
    ("connect", lambda: socket.create_connection(("127.0.0.1", {port}), 5)),
]:
    try:
        attempt()
        print(name, "allowed")
    except PermissionError:
        print(name, "refused")
"#,
        outside = outside.join("file").display().to_string(),
    );
    let output = fixture
        .trainer
        .python_command(&work)
        .unwrap()
        .args(["-B", "-I", "-c", &attempts])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    println!("confined: {said:?}");
    assert_eq!(said, "write refused\nconnect refused\n", "{output:?}");
    assert!(work.join("inside").is_file());
    assert!(!outside.join("file").exists());
}

/// The estimate is about the longest batch, so it is compared with long ones.
fn a_long_batch_needs_no_more_than_estimated(fixture: &Fixture) {
    let text: String = (0..6000)
        .map(|n| format!("Line {n} says that the number {} is odd or even.\n", n * 7919 % 1009))
        .collect();
    let settings = Settings {
        steps: 4,
        layers: 16,
        max_sequence_length: 1024,
        ..Settings::suggested(30, 0)
    };
    let dataset = fixture.dataset("lines.txt", &text, &settings);
    println!("longest passage, estimated: {} tokens", dataset.summary.longest_example_tokens);
    fixture.train("long passages", &dataset, &settings, None);
    let settings = Settings { save_memory: true, ..settings };
    fixture.train("long passages, saving memory", &dataset, &settings, None);
}

fn cancelling_leaves_nothing(fixture: &Fixture, dataset: &Dataset) {
    let before = fixture.store.adapters().len();
    let settings = Settings { steps: 50_000, ..quick() };
    let live = Arc::new(Live::new(fixture.create(dataset, &settings, None)));
    thread::scope(|scope| {
        let running = scope.spawn(|| execute(&fixture.store, &fixture.trainer, &live));
        let start = Instant::now();
        // It reports every 500 steps, so this waits for the process only.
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
    let mut processes = String::new();
    let mut list = Command::new("ps").args(["-axo", "args"]).stdout(Stdio::piped()).spawn().unwrap();
    list.stdout.take().unwrap().read_to_string(&mut processes).unwrap();
    list.wait().unwrap();
    assert!(!processes.contains(&run.id), "a process of the run is still there");
    println!("cancelled after 5 seconds, nothing left");
}
