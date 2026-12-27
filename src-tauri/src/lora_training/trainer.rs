//! The one trainer there is: `mlx_lm lora` out of the signed MLX runtime that
//! the app already installs. Nothing else is downloaded for training.
//!
//! This file knows its command line and what it prints. Both belong to a
//! version, so only versions that were tried with a real run are accepted.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::dataset::DatasetKind;
use super::problem::{Outcome, Problem, ProblemCode};

/// Tried with real runs by the `lora-training` check on Apple Silicon, see
/// `lora_training::hardware_tests`. A new version of the runtime package needs
/// that check first; a test below compares this list with the package.
pub const VERIFIED_MLX_LM: [&str; 1] = ["0.31.3"];

pub const ADAPTER_CONFIG: &str = "adapter_config.json";
pub const ADAPTER_WEIGHTS: &str = "adapters.safetensors";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub steps: usize,
    pub learning_rate: f64,
    pub batch_size: usize,
    /// How many of the last layers get an adapter.
    pub layers: usize,
    pub rank: usize,
    pub scale: f64,
    pub dropout: f64,
    pub max_sequence_length: usize,
    /// Learn only the last answer of a conversation, not the questions.
    pub answers_only: bool,
    /// Compute activations twice instead of keeping them.
    pub save_memory: bool,
    pub seed: u32,
}

impl Settings {
    /// The trainer's own defaults, with the steps taken from the dataset: about
    /// three passes over it.
    pub fn suggested(model_layers: usize, train_examples: usize) -> Self {
        let batch_size = 4;
        Self {
            steps: (train_examples * 3).div_ceil(batch_size).clamp(50, 1000),
            learning_rate: 1e-5,
            batch_size,
            layers: model_layers.min(16),
            rank: 8,
            scale: 20.0,
            dropout: 0.0,
            max_sequence_length: 2048,
            answers_only: true,
            save_memory: false,
            seed: 42,
        }
    }

    pub fn check(&self, model_layers: usize) -> Outcome<()> {
        let whole = |name: &str, value: usize, low: usize, high: usize| {
            within(name, value as f64, low as f64, high as f64)
        };
        whole("steps", self.steps, 1, 100_000)?;
        whole("batchSize", self.batch_size, 1, 64)?;
        whole("layers", self.layers, 1, model_layers)?;
        whole("rank", self.rank, 1, 256)?;
        whole("maxSequenceLength", self.max_sequence_length, 64, 32_768)?;
        within("learningRate", self.learning_rate, 1e-8, 0.1)?;
        within("scale", self.scale, 0.01, 1000.0)?;
        within("dropout", self.dropout, 0.0, 0.9)
    }
}

fn within(name: &str, value: f64, low: f64, high: f64) -> Outcome<()> {
    // Written so that it also refuses NaN.
    if value >= low && value <= high {
        return Ok(());
    }
    Err(Problem::new(ProblemCode::SettingOutOfRange)
        .with("setting", name)
        .with("low", low)
        .with("high", high))
}

/// What a run records about the program that did it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrainerVersion {
    pub name: String,
    pub version: String,
    /// Of the whole runtime package, which pins MLX and Python as well.
    pub package: String,
    pub package_sha256: String,
}

#[derive(Clone, Debug)]
pub struct Trainer {
    pub python: PathBuf,
    /// Before the trainer's own arguments.
    pub arguments: Vec<String>,
    pub version: TrainerVersion,
    /// Where `mlx_lm` lies, to read which models it knows.
    pub site_packages: PathBuf,
    /// Without network, and writing only into the folder of the run.
    pub confined: bool,
}

pub struct TrainingFolders<'a> {
    pub base: &'a Path,
    pub data: &'a Path,
    /// The only place the trainer may write to.
    pub work: &'a Path,
}

impl TrainingFolders<'_> {
    pub fn result(&self) -> PathBuf {
        self.work.join("adapter")
    }
}

impl Trainer {
    /// The trainer in an installed runtime package.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn in_package(
        python: PathBuf,
        version_directory: &Path,
        package: String,
        package_sha256: String,
    ) -> Outcome<Self> {
        let site_packages = fs::read_dir(version_directory.join("runtime").join("lib"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path().join("site-packages"))
            .find(|path| path.is_dir())
            .ok_or_else(|| {
                Problem::new(ProblemCode::RuntimeUnreadable).because("no site-packages")
            })?;
        let version = installed_version(&site_packages, "mlx_lm")
            .ok_or_else(|| Problem::new(ProblemCode::RuntimeUnreadable).because("no mlx-lm"))?;
        if !VERIFIED_MLX_LM.contains(&version.as_str()) {
            return Err(Problem::new(ProblemCode::TrainerNotVerified)
                .with("version", version)
                .with("verified", VERIFIED_MLX_LM.join(", ")));
        }
        Ok(Self {
            python,
            // `-I` keeps the person's own Python packages and variables out.
            arguments: ["-B", "-I", "-u", "-m", "mlx_lm", "lora"]
                .map(String::from)
                .to_vec(),
            version: TrainerVersion {
                name: "mlx-lm".into(),
                version,
                package,
                package_sha256,
            },
            site_packages,
            confined: true,
        })
    }

    /// Whether `mlx_lm` has a module for this kind of model. It imports the
    /// module by the name in `config.json`, after a table of other names.
    pub fn knows(&self, model_type: &str) -> bool {
        let package = self.site_packages.join("mlx_lm");
        let other = fs::read_to_string(package.join("utils.py"))
            .ok()
            .and_then(|source| remapped(&source, model_type));
        let module = other.as_deref().unwrap_or(model_type);
        module
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_-".contains(character))
            && package.join("models").join(format!("{module}.py")).is_file()
    }

    pub fn command(
        &self,
        folders: &TrainingFolders<'_>,
        settings: &Settings,
        dataset: DatasetKind,
        validation_examples: usize,
    ) -> Outcome<Command> {
        let config = folders.work.join("config.json");
        // The one group of settings that has no options of its own. The file is
        // read as YAML, and JSON is YAML.
        let parameters = json!({"lora_parameters": lora_parameters(settings)});
        fs::write(&config, parameters.to_string()).map_err(Problem::storage)?;

        let mut command = self.python_command(folders.work)?;
        command.args(&self.arguments).arg("--train");
        let paths = [
            ("--config", config),
            ("--model", folders.base.to_path_buf()),
            ("--data", folders.data.to_path_buf()),
            ("--adapter-path", folders.result()),
        ];
        for (option, path) in paths {
            command.arg(option).arg(path);
        }
        let batches = validation_examples / settings.batch_size;
        let values = [
            ("--fine-tune-type", "lora".to_string()),
            ("--optimizer", "adam".to_string()),
            ("--iters", settings.steps.to_string()),
            ("--batch-size", settings.batch_size.to_string()),
            ("--num-layers", settings.layers.to_string()),
            ("--learning-rate", settings.learning_rate.to_string()),
            ("--max-seq-length", settings.max_sequence_length.to_string()),
            ("--seed", settings.seed.to_string()),
            ("--val-batches", batches.clamp(1, 25).to_string()),
            // At most a hundred points for the curve.
            ("--steps-per-report", settings.steps.div_ceil(100).to_string()),
            ("--steps-per-eval", settings.steps.div_ceil(5).to_string()),
            // Only at the end. A run that stops early leaves nothing.
            ("--save-every", (settings.steps + 1).to_string()),
        ];
        for (option, value) in values {
            command.arg(option).arg(value);
        }
        if settings.save_memory {
            command.arg("--grad-checkpoint");
        }
        if settings.answers_only && dataset == DatasetKind::Conversations {
            command.arg("--mask-prompt");
        }
        Ok(command)
    }

    /// Python with nothing from the app's environment, and with everything that
    /// it wants to keep inside `work`.
    pub(super) fn python_command(&self, work: &Path) -> Outcome<Command> {
        let temporary = work.join("tmp");
        fs::create_dir_all(&temporary).map_err(Problem::storage)?;
        let mut command = if self.confined {
            confined(&self.python, work)?
        } else {
            Command::new(&self.python)
        };
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("LANG", "en_US.UTF-8")
            .env("HOME", work)
            .env("TMPDIR", &temporary)
            .env("HF_HOME", work.join("hf"))
            .env("HF_HUB_OFFLINE", "1")
            .env("HF_DATASETS_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .current_dir(work);
        Ok(command)
    }

    /// Asks MLX for the graphics memory. Starts Python, so it takes a moment.
    pub fn graphics_limit(&self, work: &Path) -> Outcome<u64> {
        const PROBE: &str = "import mlx.core as mx\n\
            info = mx.device_info() if mx.metal.is_available() else {}\n\
            print(int(info.get('max_recommended_working_set_size', 0)))";
        let unavailable =
            |detail: String| Problem::new(ProblemCode::GraphicsUnavailable).because(detail);
        let output = self
            .python_command(work)?
            .args(["-B", "-I", "-c", PROBE])
            .output()
            .map_err(|error| unavailable(error.to_string()))?;
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|bytes| *bytes > 0)
            .ok_or_else(|| {
                let error = String::from_utf8_lossy(&output.stderr);
                unavailable(error.lines().last().unwrap_or("no Metal device").to_string())
            })
    }
}

/// Whether this system can hold the trainer to its folder and off the network.
pub fn confinement_available() -> bool {
    cfg!(target_os = "macos") && Path::new(SANDBOX_EXEC).is_file()
}

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

fn confined(program: &Path, work: &Path) -> Outcome<Command> {
    if !confinement_available() {
        return Err(Problem::new(ProblemCode::ConfinementMissing));
    }
    // The rules compare resolved paths, and `/var` is a link on macOS.
    let work = work.canonicalize().map_err(Problem::storage)?;
    let mut command = Command::new(SANDBOX_EXEC);
    command
        .arg("-D")
        .arg(format!("WORK={}", work.display()))
        .args(["-p", CONFINEMENT])
        .arg(program);
    Ok(command)
}

/// A dataset never leaves the computer: the trainer has no network at all.
const CONFINEMENT: &str = r#"(version 1)
(allow default)
(deny network*)
(deny file-write*)
(allow file-write* (subpath (param "WORK")) (literal "/dev/null") (literal "/dev/dtracehelper"))"#;

pub fn lora_parameters(settings: &Settings) -> serde_json::Value {
    json!({
        "rank": settings.rank,
        "scale": settings.scale,
        "dropout": settings.dropout,
    })
}

/// What `mlx_lm` needs to put an adapter onto its model, and no more: the file
/// that the trainer writes also names folders of this computer.
pub fn adapter_config(settings: &Settings) -> serde_json::Value {
    json!({
        "fine_tune_type": "lora",
        "num_layers": settings.layers,
        "lora_parameters": lora_parameters(settings),
    })
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn installed_version(site_packages: &Path, package: &str) -> Option<String> {
    fs::read_dir(site_packages)
        .ok()?
        .flatten()
        .find_map(|entry| {
            entry
                .file_name()
                .to_str()?
                .strip_prefix(package)?
                .strip_prefix('-')?
                .strip_suffix(".dist-info")
                .map(String::from)
        })
}

/// Looks `model_type` up in `MODEL_REMAPPING = {"mistral": "llama", ...}`.
fn remapped(source: &str, model_type: &str) -> Option<String> {
    let quoted = |text: &str| text.split('"').nth(1).map(String::from);
    let table = source.split_once("MODEL_REMAPPING = {")?.1.split_once('}')?.0;
    table
        .split(',')
        .filter_map(|pair| pair.split_once(':'))
        .find(|(from, _)| quoted(from).as_deref() == Some(model_type))
        .and_then(|(_, to)| quoted(to))
}

/// One line of what the trainer prints, if it says how far it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Report {
    /// The model is loaded and the first step begins.
    Started,
    Train {
        step: usize,
        loss: f64,
        tokens_per_second: f64,
        trained_tokens: u64,
        /// Measured by MLX.
        peak_memory_bytes: u64,
    },
    Validation {
        step: usize,
        loss: f64,
    },
    Saved,
}

pub fn read_line(line: &str) -> Option<Report> {
    // A progress bar shares its line with what is printed after it.
    let line = line.rsplit('\r').next()?.trim();
    if line.starts_with("Starting training") {
        return Some(Report::Started);
    }
    if line.starts_with("Saved final weights") {
        return Some(Report::Saved);
    }
    let (step, rest) = line[line.find("Iter ")? + 5..].split_once(": ")?;
    let step = step.trim().parse().ok()?;
    let value = |label: &str| -> Option<f64> {
        let text = rest.split_once(label)?.1.trim_start();
        text.split([',', ' ']).next()?.parse().ok()
    };
    if let Some(loss) = value("Val loss ") {
        return Some(Report::Validation { step, loss });
    }
    Some(Report::Train {
        step,
        loss: value("Train loss ")?,
        tokens_per_second: value("Tokens/sec ")?,
        trained_tokens: value("Trained Tokens ")? as u64,
        // MLX divides by 1e9.
        peak_memory_bytes: (value("Peak mem ")? * 1e9) as u64,
    })
}

/// What stopped a trainer that ended with an error.
pub fn read_failure(log: &str, exit: &str) -> Problem {
    let memory = ["Insufficient Memory", "OutOfMemory", "[metal::malloc]", "Unable to allocate"];
    let code = if memory.iter().any(|sign| log.contains(sign)) {
        ProblemCode::GraphicsMemoryExhausted
    } else {
        ProblemCode::TrainerFailed
    };
    // The last line of a Python error names it.
    let last = log
        .split(['\n', '\r'])
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or_default();
    let last: String = last.chars().take(600).collect();
    Problem::new(code).because(format!("{exit}: {last}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_package_holds_a_trainer_that_was_tried() {
        let script = include_str!("../../../scripts/build-mlx-package.mjs");
        let pinned = script
            .split_once("MLX_LM_VERSION = \"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .expect("the package script pins mlx-lm")
            .0;
        assert!(
            VERIFIED_MLX_LM.contains(&pinned),
            "mlx-lm {pinned} is in the runtime package, but training was not tried with it"
        );
    }

    #[test]
    fn progress_is_read_from_what_the_trainer_prints() {
        assert_eq!(read_line("Starting training..., iters: 100"), Some(Report::Started));
        assert_eq!(
            read_line("Iter 10: Train loss 2.345, Learning Rate 1.000e-05, It/sec 3.210, Tokens/sec 456.700, Trained Tokens 1423, Peak mem 1.250 GB"),
            Some(Report::Train {
                step: 10,
                loss: 2.345,
                tokens_per_second: 456.7,
                trained_tokens: 1423,
                peak_memory_bytes: 1_250_000_000,
            })
        );
        assert_eq!(
            read_line("Calculating loss...: 100%|###| 2/2 [00:00<00:00]\rIter 1: Val loss 3.100, Val took 0.412s"),
            Some(Report::Validation { step: 1, loss: 3.1 })
        );
        let Some(Report::Train { loss, .. }) = read_line("Iter 3: Train loss nan, Learning Rate 1.000e-01, It/sec 1.0, Tokens/sec 9.0, Trained Tokens 9, Peak mem 0.1 GB") else {
            panic!("a loss that is not a number was not read")
        };
        assert!(loss.is_nan());
        for other in ["", "Loading datasets", "Iter", "Iter x: Train loss 1", "Trainable parameters: 0.1% (1M/9M)"] {
            assert_eq!(read_line(other), None, "{other}");
        }
    }

    #[test]
    fn a_failure_is_named_by_its_last_line() {
        let memory = "libc++abi: [METAL] Command buffer execution failed: Insufficient Memory (00000008:kIOGPUCommandBufferCallbackErrorOutOfMemory)\n";
        assert_eq!(read_failure(memory, "signal 6").code, ProblemCode::GraphicsMemoryExhausted);
        let other = read_failure("Traceback\n  File x\nValueError: bad row\n\n", "exit code 1");
        assert_eq!(other.code, ProblemCode::TrainerFailed);
        assert_eq!(other.detail.as_deref(), Some("exit code 1: ValueError: bad row"));
    }

    #[test]
    fn models_are_looked_up_under_the_name_the_trainer_uses() {
        let source = "x = 1\nMODEL_REMAPPING = {\n    \"mistral\": \"llama\",\n    \"kimi_k2\": \"deepseek_v3\",\n}\ny = {\"a\": \"b\"}";
        assert_eq!(remapped(source, "mistral").as_deref(), Some("llama"));
        assert_eq!(remapped(source, "llama"), None);
        assert_eq!(remapped(source, "a"), None);
    }

    #[test]
    fn settings_outside_their_range_are_refused_by_name() {
        let good = Settings::suggested(30, 100);
        assert_eq!((good.steps, good.layers), (75, 16));
        good.check(30).unwrap();
        for (name, bad) in [
            ("steps", Settings { steps: 0, ..good.clone() }),
            ("layers", Settings { layers: 31, ..good.clone() }),
            ("learningRate", Settings { learning_rate: f64::NAN, ..good.clone() }),
            ("dropout", Settings { dropout: 1.0, ..good.clone() }),
        ] {
            let problem = bad.check(30).unwrap_err();
            assert_eq!(problem.code, ProblemCode::SettingOutOfRange);
            assert_eq!(problem.params["setting"], name);
        }
    }
}
