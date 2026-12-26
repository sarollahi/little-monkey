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
use crate::mlx_runtime::{MlxGenerationRequest, MlxMessage, MlxStreamEvent};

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
            "{what}: {} steps in {:.1} s, {} bytes of weights, estimated {estimate}, measured {peak}, \
             {:?} tokens/s",
            run.progress.step,
            start.elapsed().as_secs_f64(),
            run.preflight.weights.bytes,
            run.progress.tokens_per_second,
        );
        let points = &run.progress.losses;
        let shown: Vec<String> = points
            .iter()
            .enumerate()
            .filter(|(place, _)| place % 6 == 0 || place + 1 == points.len())
            .filter_map(|(_, point)| Some(format!("{}: {:.2}", point.step, point.train?)))
            .collect();
        println!("{what}: training loss {}", shown.join(", "));
        // Otherwise the check before a run would let one start that cannot end.
        assert!(peak <= estimate, "{what} needed more than was estimated");
        run
    }

    /// The service of this repository with the Python of the package.
    fn service_package(&self) -> PathBuf {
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
        assembled
    }

    /// What the model says when the app has loaded it, with the run's adapter
    /// switched on or without any.
    fn answer(&self, run: Option<&Run>) -> String {
        let adapter = run.map(|run| {
            self.store.activate(&run.id).unwrap();
            self.store.active_for(&self.base.path).unwrap().unwrap()
        });
        if adapter.is_none() {
            self.store.deactivate(&self.base.path).unwrap();
            assert_eq!(self.store.active_for(&self.base.path), Ok(None));
        }
        let assembled = self.service_package();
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
        // The app's own type: the service answers an unknown field as if
        // nothing had been asked.
        let request = MlxGenerationRequest {
            request_id: "1".into(),
            model_id: "small".into(),
            messages: vec![MlxMessage {
                role: "user".into(),
                text: "What is the code word of room 77?".into(),
                images: Vec::new(),
            }],
            tools: Vec::new(),
            max_tokens: 24,
            temperature: Some(0.0),
            structured_output_schema: None,
        };
        let output = Command::new("curl")
            .args(["--silent", "--show-error", "--fail", "--max-time", "60"])
            .args(["--header", "Content-Type: application/json", "--data"])
            .arg(serde_json::to_string(&request).unwrap())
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
            .filter_map(|line| match serde_json::from_str(line).unwrap() {
                MlxStreamEvent::TextDelta { text } => Some(text),
                _ => None,
            })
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

/// What the window suggests for this data, for a model that needs less room.
fn suggested() -> Settings {
    Settings { max_sequence_length: 512, ..Settings::suggested(30, 54) }
}

/// One test, because each part needs the graphics chip for itself. It measures
/// everything before it judges what was learned.
#[test]
#[ignore = "needs Apple Silicon, a runtime package and a model"]
fn a_real_adapter_is_trained_loaded_and_switched_off() {
    let fixture = Fixture::new();
    the_trainer_is_confined(&fixture);

    let settings = suggested();
    let dataset = fixture.dataset("rooms.jsonl", &code_words(), &settings);
    let run = fixture.train("suggested settings", &dataset, &settings, None);
    assert!(run.progress.losses.iter().any(|point| point.validation.is_some()));
    a_question_is_asked_as_it_was_trained(&fixture, &run);
    let with = fixture.answer(Some(&run));
    println!("suggested settings, with the adapter: {with:?}");
    let without = fixture.answer(None);
    println!("without it: {without:?}");

    let again = fixture.store.dataset_of(&run).unwrap();
    let again = fixture.train("the same again", &again, &settings, Some(&run));
    let same = again.result.unwrap().same_as_repeated;
    println!("the repeated run gave the same weights: {same:?}");
    assert!(same.is_some());

    a_long_batch_needs_no_more_than_estimated(&fixture);
    cancelling_leaves_nothing(&fixture, &dataset);
    if fixture.package.ends_with("released-package") {
        compared(&fixture, &dataset);
    }

    assert!(with.contains("bluefinch"), "the training taught nothing");
    assert!(!without.contains("bluefinch"), "the model knew the answer already");
}

/// The trainer and the service each make their own tokens from a conversation.
/// If they differ, a model learns to answer what nobody ever asks it.
fn a_question_is_asked_as_it_was_trained(fixture: &Fixture, run: &Run) {
    const COMPARE: &str = r#"
import json, sys
sys.path.insert(0, sys.argv[1])
import mlx_server
from mlx_lm import load
from mlx_lm.tuner.datasets import ChatDataset
model, tokenizer = load(sys.argv[2])
with open(sys.argv[3]) as records:
    record = json.loads(records.readline())
tokens, start = ChatDataset([record], tokenizer, mask_prompt=True).process(record)
runtime = mlx_server._TextRuntime(model, tokenizer)
asked = runtime.encode(runtime.render(record["messages"][:-1], 0))
print(json.dumps({
    "same": tokens[:start] == asked,
    "asked": tokenizer.decode(asked),
    "learned": [tokenizer.decode([token]) for token in tokens[start:]],
    "ends": tokenizer.eos_token_id in tokens[start:],
}))
"#;
    let output = fixture
        .trainer
        .python_command(&fixture.root.join("compare"))
        .unwrap()
        .args(["-B", "-I", "-c", COMPARE])
        .arg(fixture.service_package().join("service"))
        .arg(&fixture.base.path)
        .arg(fixture.store.run_folder(&run.id).join("data/train.jsonl"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    println!("a question as it is asked and learned: {said}");
    let said: serde_json::Value = said.lines().last().map_or(serde_json::Value::Null, |line| {
        serde_json::from_str(line).unwrap_or_default()
    });
    assert_eq!(said["same"], true, "{output:?}");
    // Without it an answer would never end.
    assert_eq!(said["ends"], true);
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
        // Close to the most that a hosted Mac may use.
        max_sequence_length: 768,
        ..Settings::suggested(30, 0)
    };
    let dataset = fixture.dataset("lines.txt", &text, &settings);
    println!("longest passage, estimated: {} tokens", dataset.summary.longest_example_tokens);
    fixture.train("long passages", &dataset, &settings, None);
    let settings = Settings { save_memory: true, ..settings };
    fixture.train("long passages, saving memory", &dataset, &settings, None);
}

/// TEMPORARY, for one run of the check: what went wrong in the first run on a
/// Mac (60 steps, 8 layers, rate 1e-3), and how memory grows with the length.
fn compared(fixture: &Fixture, dataset: &Dataset) {
    let first = Settings { steps: 60, layers: 8, learning_rate: 1e-3, ..suggested() };
    for (what, settings) in [
        ("the first run again", first.clone()),
        ("four times its steps", Settings { steps: 240, ..first.clone() }),
        ("a tenth of its rate", Settings { learning_rate: 1e-4, ..first }),
        ("suggested with 3e-5", Settings { learning_rate: 3e-5, ..suggested() }),
        ("suggested with 1e-4", Settings { learning_rate: 1e-4, ..suggested() }),
        ("suggested with 200 steps", Settings { steps: 200, ..suggested() }),
    ] {
        let run = fixture.train(what, dataset, &settings, None);
        println!("{what}, with the adapter: {:?}", fixture.answer(Some(&run)));
    }
    let text = "The quick brown fox jumps over the lazy dog near the river bank. ".repeat(3000);
    for (length, layers) in [(256, 16), (512, 16), (512, 4)] {
        let settings =
            Settings { steps: 4, layers, max_sequence_length: length, ..Settings::suggested(30, 0) };
        let dataset = fixture.dataset("foxes.txt", &text, &settings);
        let run = fixture.train(&format!("{length} tokens, {layers} layers"), &dataset, &settings, None);
        let count = "import json, sys\n\
            from transformers import AutoTokenizer\n\
            t = AutoTokenizer.from_pretrained(sys.argv[1])\n\
            print(max(len(t.encode(json.loads(l)['text'])) for l in open(sys.argv[2])))";
        let output = fixture
            .trainer
            .python_command(&fixture.root.join("count"))
            .unwrap()
            .args(["-B", "-I", "-c", count])
            .arg(&fixture.base.path)
            .arg(fixture.store.run_folder(&run.id).join("data/train.jsonl"))
            .output()
            .unwrap();
        println!(
            "longest passage: {} tokens estimated, {:?} counted",
            dataset.summary.longest_example_tokens,
            String::from_utf8_lossy(&output.stdout),
        );
    }
}

fn cancelling_leaves_nothing(fixture: &Fixture, dataset: &Dataset) {
    let before = fixture.store.adapters().len();
    let settings = Settings { steps: 50_000, ..suggested() };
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
