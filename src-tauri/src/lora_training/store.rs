//! The runs and the adapters on the disk, below one private folder:
//!
//! ```text
//! runs/<id>/run.json              everything needed to do the run again
//! runs/<id>/data/*.jsonl          what it was trained on
//! runs/<id>/trainer.log
//! runs/<id>/work/                 while it runs, and never afterwards
//! adapters/<id>/origin.json       the finished run, so that the adapter keeps
//!                                 its origin when the run is deleted
//! adapters/<id>/adapter/          what the runtime loads, and nothing private
//! active.json                     which model uses which adapter
//! ```
//!
//! An adapter appears under its name in one step, after it was checked. So
//! whatever is in `adapters/` is complete.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::base_model::{self, BaseFacts, BaseModel};
use super::dataset::{Dataset, DatasetSummary};
use super::gguf;
use super::preflight::Preflight;
use super::problem::{Outcome, Problem, ProblemCode};
use super::trainer::{
    adapter_config, adapter_weights, Settings, TrainerVersion, ADAPTER_CONFIG,
};
use crate::m4_runtime::atomic_write_private;

const SCHEMA: u32 = 1;
const STAGING: &str = ".staging-";
const MAX_NAME_CHARS: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunState {
    Running,
    Finished,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// Reads all of the base model for its digest.
    CheckingModel,
    LoadingModel,
    Training,
    Saving,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LossPoint {
    pub step: usize,
    pub train: Option<f64>,
    pub validation: Option<f64>,
}

/// All of it is what the trainer reported.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub step: usize,
    pub losses: Vec<LossPoint>,
    pub tokens_per_second: Option<f64>,
    pub trained_tokens: u64,
    pub peak_memory_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultFile {
    pub weights_sha256: String,
    pub size_bytes: u64,
    /// For a repeated run: whether it gave the very same weights.
    pub same_as_repeated: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrainerProcess {
    pub pid: u32,
    pub start_time: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub created_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub repeat_of: Option<String>,
    pub app_version: String,

    pub base: BaseModel,
    pub base_facts: BaseFacts,
    /// Over all of the model. Known once the run has read it.
    pub base_sha256: Option<String>,
    pub dataset: DatasetSummary,
    pub settings: Settings,
    pub trainer: TrainerVersion,
    pub preflight: Preflight,

    pub state: RunState,
    pub phase: Option<Phase>,
    pub progress: Progress,
    pub problem: Option<Problem>,
    pub result: Option<ResultFile>,
    pub process: Option<TrainerProcess>,
}

/// Everything a new run is made of.
pub struct Order {
    pub name: String,
    pub repeat_of: Option<String>,
    pub base: BaseModel,
    pub base_facts: BaseFacts,
    pub settings: Settings,
    pub trainer: TrainerVersion,
    pub preflight: Preflight,
}

#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

pub(super) fn write_json(path: &Path, value: &impl Serialize) -> Outcome<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(Problem::storage)?;
    atomic_write_private(path, &bytes, true).map_err(Problem::storage)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub(super) fn remove_folder(path: &Path) -> Outcome<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Problem::storage(error)),
        _ => Ok(()),
    }
}

/// An id is a part of a path, so nothing else than an id may pass.
fn checked(id: &str, missing: ProblemCode) -> Outcome<&str> {
    match uuid::Uuid::parse_str(id) {
        Ok(parsed) if parsed.to_string() == id => Ok(id),
        _ => Err(Problem::new(missing)),
    }
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn run_folder(&self, id: &str) -> PathBuf {
        self.root.join("runs").join(id)
    }

    pub fn data_folder(&self, id: &str) -> PathBuf {
        self.run_folder(id).join("data")
    }

    pub fn work_folder(&self, id: &str) -> PathBuf {
        self.run_folder(id).join("work")
    }

    fn adapter_folder(&self, id: &str) -> PathBuf {
        self.root.join("adapters").join(id)
    }

    pub fn create(&self, order: Order, dataset: &Dataset) -> Outcome<Run> {
        let name: String = order.name.trim().chars().take(MAX_NAME_CHARS).collect();
        let run = Run {
            schema_version: SCHEMA,
            id: uuid::Uuid::new_v4().to_string(),
            name: if name.is_empty() { order.base.name.clone() } else { name },
            created_at_ms: now_ms(),
            finished_at_ms: None,
            repeat_of: order.repeat_of,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            base: order.base,
            base_facts: order.base_facts,
            base_sha256: None,
            dataset: dataset.summary.clone(),
            settings: order.settings,
            trainer: order.trainer,
            preflight: order.preflight,
            state: RunState::Running,
            phase: Some(Phase::CheckingModel),
            progress: Progress::default(),
            problem: None,
            result: None,
            process: None,
        };
        let data = self.data_folder(&run.id);
        let write = |name: &str, bytes: &[u8]| {
            atomic_write_private(&data.join(name), bytes, true).map_err(Problem::storage)
        };
        let written = write("train.jsonl", &dataset.train)
            .and_then(|()| match dataset.validation.is_empty() {
                true => Ok(()),
                false => write("valid.jsonl", &dataset.validation),
            })
            // Last: a folder without it is no run.
            .and_then(|()| self.save(&run));
        if let Err(problem) = written {
            let _ = remove_folder(&self.run_folder(&run.id));
            return Err(problem);
        }
        Ok(run)
    }

    pub fn save(&self, run: &Run) -> Outcome<()> {
        write_json(&self.run_folder(&run.id).join("run.json"), run)
    }

    pub fn run(&self, id: &str) -> Outcome<Run> {
        checked(id, ProblemCode::RunNotFound)?;
        read_json(&self.run_folder(id).join("run.json"))
            .ok_or_else(|| Problem::new(ProblemCode::RunNotFound))
    }

    /// Newest first.
    pub fn runs(&self) -> Vec<Run> {
        self.listed("runs", "run.json")
    }

    /// The finished runs whose adapter is here, newest first.
    pub fn adapters(&self) -> Vec<Run> {
        self.listed("adapters", "origin.json")
    }

    fn listed(&self, folder: &str, file: &str) -> Vec<Run> {
        let mut runs: Vec<Run> = fs::read_dir(self.root.join(folder))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| checked(&entry.file_name().to_string_lossy(), ProblemCode::RunNotFound).is_ok())
            .filter_map(|entry| read_json(&entry.path().join(file)))
            .collect();
        runs.sort_by(|a, b| (b.created_at_ms, &b.id).cmp(&(a.created_at_ms, &a.id)));
        runs
    }

    pub fn adapter(&self, id: &str) -> Outcome<Run> {
        checked(id, ProblemCode::AdapterNotFound)?;
        read_json(&self.adapter_folder(id).join("origin.json"))
            .ok_or_else(|| Problem::new(ProblemCode::AdapterNotFound))
    }

    /// The bytes a run was trained on, if they still are what it recorded.
    pub fn dataset_of(&self, run: &Run) -> Outcome<Dataset> {
        let read = |name: &str, expected: &str| {
            let bytes = fs::read(self.data_folder(&run.id).join(name)).unwrap_or_default();
            if sha256(&bytes) != expected {
                return Err(Problem::new(ProblemCode::DatasetChanged));
            }
            Ok(bytes)
        };
        Ok(Dataset {
            train: read("train.jsonl", &run.dataset.train_sha256)?,
            validation: match &run.dataset.validation_sha256 {
                Some(expected) => read("valid.jsonl", expected)?,
                None => Vec::new(),
            },
            summary: run.dataset.clone(),
            preview: Vec::new(),
        })
    }

    /// Checks what the trainer left in `result` and makes it an adapter. Fills
    /// in `run` as finished, and stores nothing if anything is wrong with it.
    pub fn publish(&self, run: &mut Run, result: &Path) -> Outcome<()> {
        let name = adapter_weights(&run.base.path);
        let weights = result.join(name);
        let size_bytes = check_weights(&weights)
            .map_err(|detail| Problem::new(ProblemCode::ResultInvalid).because(detail))?;
        let weights_sha256 =
            crate::model_sources::sha256_file(&weights).map_err(Problem::storage)?;
        let same_as_repeated = run.repeat_of.as_deref().and_then(|id| {
            let original = self.run(id).ok()?.result?;
            Some(original.weights_sha256 == weights_sha256)
        });
        run.result = Some(ResultFile { weights_sha256, size_bytes, same_as_repeated });
        run.state = RunState::Finished;
        run.phase = None;
        run.process = None;
        run.finished_at_ms = Some(now_ms());

        let staging = self.root.join("adapters").join(format!("{STAGING}{}", run.id));
        let published = (|| {
            let config = staging.join("adapter").join(ADAPTER_CONFIG);
            write_json(&config, &adapter_config(&run.settings))?;
            fs::rename(&weights, config.with_file_name(name))
                .map_err(Problem::storage)?;
            write_json(&staging.join("origin.json"), run)?;
            fs::rename(&staging, self.adapter_folder(&run.id)).map_err(Problem::storage)
        })();
        if published.is_err() {
            let _ = remove_folder(&staging);
        }
        published
    }

    pub fn delete_run(&self, id: &str) -> Outcome<()> {
        checked(id, ProblemCode::RunNotFound)?;
        remove_folder(&self.run_folder(id))
    }

    /// An adapter in use must be switched off first.
    pub fn delete_adapter(&self, id: &str) -> Outcome<()> {
        checked(id, ProblemCode::AdapterNotFound)?;
        if self.active_ids().values().any(|active| active == id) {
            return Err(Problem::new(ProblemCode::AdapterInUse));
        }
        remove_folder(&self.adapter_folder(id))
    }

    /// The folder of a model, and the adapter that it is loaded with.
    pub fn active_ids(&self) -> BTreeMap<String, String> {
        read_json(&self.root.join("active.json")).unwrap_or_default()
    }

    /// Loads `id` with its model from now on.
    pub fn activate(&self, id: &str) -> Outcome<PathBuf> {
        let run = self.adapter(id)?;
        self.verified(&run)?;
        let mut active = self.active_ids();
        active.insert(key(&run.base.path), id.to_string());
        write_json(&self.root.join("active.json"), &active)?;
        Ok(run.base.path)
    }

    /// Loads the model at `base` without an adapter from now on.
    pub fn deactivate(&self, base: &Path) -> Outcome<()> {
        let mut active = self.active_ids();
        if active.remove(&key(base)).is_some() {
            write_json(&self.root.join("active.json"), &active)?;
        }
        Ok(())
    }

    /// The adapter to load with the model at `base`, after checking that it is
    /// what the run made and that the model is the one it was made for. An error
    /// if one is switched on and cannot be used: loading the model without it
    /// would not be what the person asked for. MLX loads the folder, and
    /// `llama.cpp` the file in it, which [`Self::file_for`] gives.
    pub fn active_for(&self, base: &Path) -> Outcome<Option<PathBuf>> {
        match self.active_ids().get(&key(base)) {
            Some(id) => self.verified(&self.adapter(id)?).map(Some),
            None => Ok(None),
        }
    }

    /// The file that `llama-server --lora` loads with the GGUF model at `base`.
    pub fn file_for(&self, base: &Path) -> Outcome<Option<PathBuf>> {
        Ok(self.active_for(base)?.map(|folder| folder.join(adapter_weights(base))))
    }

    fn verified(&self, run: &Run) -> Outcome<PathBuf> {
        let folder = self.adapter_folder(&run.id).join("adapter");
        let damaged = || Problem::new(ProblemCode::AdapterDamaged).with("adapter", &run.name);
        let result = run.result.as_ref().ok_or_else(damaged)?;
        let config: Value = read_json(&folder.join(ADAPTER_CONFIG)).ok_or_else(damaged)?;
        let found = crate::model_sources::sha256_file(&folder.join(adapter_weights(&run.base.path)));
        if config != adapter_config(&run.settings)
            || found.as_deref() != Ok(result.weights_sha256.as_str())
        {
            return Err(damaged());
        }
        if base_model::fingerprint(&run.base.path)? != run.base_facts.fingerprint {
            return Err(Problem::new(ProblemCode::AdapterForOtherBase)
                .with("adapter", &run.name)
                .with("model", &run.base.name));
        }
        Ok(folder)
    }

    /// Cleans up after an app that ended during a run. `live` is the run that
    /// this process is doing.
    pub fn recover(&self, live: Option<&str>, mut stop: impl FnMut(TrainerProcess)) {
        for entry in fs::read_dir(self.root.join("adapters")).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(STAGING) && live.is_none() {
                let _ = remove_folder(&entry.path());
            }
        }
        for mut run in self.runs() {
            if run.state != RunState::Running || live == Some(run.id.as_str()) {
                continue;
            }
            if let Some(process) = run.process.take() {
                stop(process);
            }
            let _ = remove_folder(&self.work_folder(&run.id));
            // Published a moment before the end, but the run never said so.
            let _ = remove_folder(&self.adapter_folder(&run.id));
            run.state = RunState::Failed;
            run.phase = None;
            run.finished_at_ms = Some(now_ms());
            run.problem = Some(Problem::new(ProblemCode::Interrupted));
            let _ = self.save(&run);
        }
    }
}

fn key(base: &Path) -> String {
    base.canonicalize()
        .unwrap_or_else(|_| base.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

/// The size of a complete file of LoRA matrices, or what is wrong with it. The
/// header says where the last matrix ends, so a file cut short is noticed.
fn check_weights(path: &Path) -> Result<u64, String> {
    if gguf::is_gguf(path) {
        return gguf::check_adapter(path);
    }
    const MAX_HEADER: u64 = 64 * 1024 * 1024;
    let mut file = fs::File::open(path).map_err(|error| format!("no adapter: {error}"))?;
    let size = file.metadata().map_err(|error| error.to_string())?.len();
    let mut length = [0_u8; 8];
    file.read_exact(&mut length).map_err(|error| error.to_string())?;
    let length = u64::from_le_bytes(length);
    if length > MAX_HEADER {
        return Err("the header is too long".into());
    }
    let mut header = vec![0_u8; length as usize];
    file.read_exact(&mut header).map_err(|error| error.to_string())?;
    let header: BTreeMap<String, Value> =
        serde_json::from_slice(&header).map_err(|error| error.to_string())?;
    let mut end = 0;
    let mut matrices = 0;
    for (name, entry) in header.iter().filter(|(name, _)| *name != "__metadata__") {
        end = end.max(entry["data_offsets"][1].as_u64().ok_or("a matrix without a place")?);
        matrices += usize::from(name.ends_with("lora_a") || name.ends_with("lora_b"));
    }
    if matrices == 0 {
        return Err("no LoRA matrices in the file".into());
    }
    if 8 + length + end != size {
        return Err("the file is incomplete".into());
    }
    Ok(size)
}
