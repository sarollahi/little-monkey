//! Trains a LoRA adapter for an installed language model on this computer.
//!
//! [`dataset`] turns files and chosen chats into examples, [`base_model`] reads
//! the model, [`preflight`] compares what the run needs with what is there,
//! [`runner`] carries it out with the [`trainer`], and [`store`] keeps the runs
//! and the adapters. This file connects them with the app.
//!
//! On Apple Silicon the trainer is `mlx_lm` out of the signed MLX runtime, for
//! MLX models. On Windows and Linux with an x86-64 processor it is [`pytorch`],
//! for GGUF models. Every other computer gets
//! [`ProblemCode::PlatformWithoutTrainer`] and no button.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::mlx_ownership::TrainingLease;
use crate::profiles::ProfileScopedPaths;

mod base_model;
mod chats;
mod dataset;
mod gguf;
#[cfg(all(test, target_os = "macos"))]
mod hardware_tests;
mod preflight;
mod problem;
mod pytorch;
#[cfg(all(test, not(target_os = "macos")))]
mod pytorch_tests;
mod runner;
mod store;
mod trainer;

use base_model::{BaseFacts, BaseModel};
use dataset::{Dataset, DatasetOptions, DatasetSummary, Example, SourceRequest};
use preflight::{Memory, Preflight, Resources};
use problem::{Outcome, Problem, ProblemCode};
use runner::Live;
use store::{Order, Run, RunState};
use trainer::{Kind, Limits, Settings, Trainer, TrainerVersion};

#[cfg(all(test, target_os = "macos"))]
pub(crate) use runner::tests::active_adapter_in_tests;
pub use store::Store;

pub(crate) const FOLDER: &str = "lora-training-v1";
/// PyTorch, once for all profiles. Short, for the limit of Windows on paths.
pub(crate) const TRAINER_FOLDER: &str = "trainer";

/// The option of the runtime's service that loads an adapter.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const ADAPTER_OPTION: &str = "--adapter-path";

/// Where the runs and adapters of a profile are.
pub fn store_in(profile_data_dir: &Path) -> Store {
    Store::new(profile_data_dir.join(FOLDER))
}

/// The options that load the adapter which the GGUF model at `model` is
/// switched to, for every start of `llama-server`.
pub fn llama_arguments(profile_data_dir: &Path, model: &Path) -> Result<Vec<String>, String> {
    let file = store_in(profile_data_dir).file_for(model).map_err(|problem| {
        format!(
            "this model is switched to a trained adapter that cannot be loaded: {problem}. \
             Switch the adapter off in Runtime Hub → Training to use the model without it"
        )
    })?;
    Ok(file.map_or_else(Vec::new, |file| {
        vec!["--lora".to_string(), file.to_string_lossy().into_owned()]
    }))
}

/// PyTorch that is being set up, and why the last attempt failed.
#[derive(Default)]
struct SetUp {
    running: Option<(tokio_util::sync::CancellationToken, pytorch::Progress)>,
    problem: Option<Problem>,
}

#[derive(Default)]
pub struct LoraTrainingState {
    live: Arc<Mutex<Option<Arc<Live>>>>,
    /// Held while a run is prepared, so that two clicks start one run.
    starting: tokio::sync::Mutex<()>,
    recovered: Mutex<HashSet<PathBuf>>,
    /// By the digest of the runtime package, because asking takes a second.
    limits: Mutex<Option<(String, Limits)>>,
    set_up: Mutex<SetUp>,
    closing: std::sync::atomic::AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl LoraTrainingState {
    fn live(&self) -> Option<Arc<Live>> {
        lock(&self.live).clone()
    }

    pub fn is_running(&self) -> bool {
        self.live().is_some()
    }

    fn is_setting_up(&self) -> bool {
        lock(&self.set_up).running.is_some()
    }

    /// Ends a run because the app closes. Waits until its processes are gone.
    pub fn interrupt_and_wait(&self, limit: Duration) {
        self.closing.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(live) = self.live() {
            live.interrupt();
        }
        if let Some((cancel, _)) = &lock(&self.set_up).running {
            cancel.cancel();
        }
        let start = Instant::now();
        while (self.is_running() || self.is_setting_up()) && start.elapsed() < limit {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The store of a profile, after cleaning up what a crash left there.
    fn store(&self, profile_data_dir: &Path) -> Store {
        let store = store_in(profile_data_dir);
        if lock(&self.recovered).insert(store.root().to_path_buf()) {
            let live = self.live().map(|live| live.run().id);
            store.recover(live.as_deref(), |process| {
                let identity = crate::process_tree::ProcessIdentity {
                    pid: process.pid,
                    start_time: process.start_time,
                };
                if identity.is_running() {
                    crate::character_trainer::terminate_tree(process.pid);
                }
            });
        }
        store
    }

    /// Runs in its own thread, which holds the graphics memory until the end.
    fn spawn(&self, store: Store, trainer: Trainer, run: Run, lease: TrainingLease) {
        let live = Arc::new(Live::new(run));
        *lock(&self.live) = Some(live.clone());
        let slot = self.live.clone();
        std::thread::spawn(move || {
            // Also when the thread panics, or nothing could be started again.
            struct Done(Arc<Mutex<Option<Arc<Live>>>>);
            impl Drop for Done {
                fn drop(&mut self) {
                    *lock(&self.0) = None;
                }
            }
            let _lease = lease;
            let _done = Done(slot);
            runner::execute(&store, &trainer, &live);
        });
    }
}

/// The folders of the profile that a command works with.
#[derive(Clone)]
struct Folders {
    data: PathBuf,
    models: PathBuf,
    // The trainer of macOS comes with the MLX package.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pytorch: PathBuf,
}

impl Folders {
    fn of(app: &tauri::AppHandle) -> Outcome<Self> {
        Ok(Self {
            data: app.profile_data_dir().map_err(Problem::storage)?,
            models: crate::models::models_dir(app).map_err(Problem::storage)?,
            pytorch: pytorch_folder(app)?,
        })
    }

    /// The installed models of the kind that the trainer of this system reads.
    fn bases(&self) -> Vec<BaseModel> {
        let bases = if cfg!(target_os = "macos") {
            self.mlx_bases()
        } else {
            self.gguf_bases()
        };
        bases
            .into_iter()
            .map(|base| BaseModel {
                // Python and the window get the path as people write it.
                path: base.path.canonicalize().map_or(base.path, crate::agent_worktrees::strip_verbatim),
                ..base
            })
            .collect()
    }

    fn gguf_bases(&self) -> Vec<BaseModel> {
        crate::models::gguf_chat_models(&self.data, &self.models)
            .into_iter()
            .map(|model| BaseModel {
                path: model.path,
                name: model.name,
                repo: model.repo,
                revision: model.revision,
            })
            .collect()
    }

    /// Every MLX model with a folder of its own: the ones the app downloaded
    /// and the ones the person added.
    fn mlx_bases(&self) -> Vec<BaseModel> {
        use crate::model_sources::ModelRuntimeKind::Mlx;
        let downloaded = crate::model_sources::installed_bundles(&self.models)
            .into_iter()
            .filter(|bundle| bundle.provenance.runtime == Mlx)
            .map(|bundle| BaseModel {
                path: bundle.path,
                name: bundle.provenance.display_name,
                repo: Some(bundle.provenance.repo),
                revision: Some(bundle.provenance.revision),
            });
        let added = crate::models::external_mlx_entries(&self.data)
            .into_iter()
            .map(|entry| BaseModel {
                path: entry.path.into(),
                name: entry.name,
                repo: None,
                revision: None,
            });
        downloaded.chain(added).collect()
    }

    fn base(&self, path: &Path) -> Outcome<BaseModel> {
        self.bases()
            .into_iter()
            .find(|base| base.path == path)
            .ok_or_else(|| Problem::new(ProblemCode::BaseNotInstalled))
    }

    fn dataset(&self, sources: &[SourceRequest], options: DatasetOptions) -> Outcome<Dataset> {
        let database = self.data.join(crate::run_commands::DATABASE_FILE);
        let mut ledger = None;
        dataset::build(sources, options, |id| {
            if ledger.is_none() {
                ledger = Some(chats::open(&database)?);
            }
            match &ledger {
                Some(ledger) => chats::read(ledger.connection(), id),
                None => Ok(None),
            }
        })
    }
}

/// How much of the runtime package is checked before it is used.
#[derive(Clone, Copy, PartialEq)]
enum Check {
    /// For a list: what is there.
    Quick,
    /// Before anything of it runs: every byte.
    Full,
}

#[cfg(target_os = "macos")]
fn installed_runtime(
    data: &Path,
    check: Check,
) -> Outcome<crate::mlx_runtime::VerifiedMlxInstall> {
    use crate::mlx_runtime::{MlxError, MlxHostCapabilities};
    MlxHostCapabilities::current()
        .ensure_available()
        .map_err(|error| Problem::new(ProblemCode::PlatformWithoutTrainer).because(error))?;
    let unreadable =
        |error: String| Problem::new(ProblemCode::RuntimeUnreadable).because(error);
    let installer = crate::m3_production::production_mlx_installer(&data.join("m3"))
        .map_err(|error| unreadable(error.to_string()))?;
    match check {
        Check::Quick => installer.inspect_active(),
        Check::Full => installer.verify_active(),
    }
    .map_err(|error| match error {
        MlxError::NotInstalled => Problem::new(ProblemCode::RuntimeMissing),
        error => unreadable(error.to_string()),
    })
}

#[cfg(target_os = "macos")]
fn installed_trainer(folders: &Folders, check: Check) -> Outcome<Trainer> {
    let install = installed_runtime(&folders.data, check)?;
    if !trainer::confinement_available() {
        return Err(Problem::new(ProblemCode::ConfinementMissing));
    }
    Trainer::in_package(
        install.python_executable,
        &install.version_directory,
        install.package_version,
        install.manifest_sha256,
    )
}

#[cfg(not(target_os = "macos"))]
fn installed_trainer(folders: &Folders, _check: Check) -> Outcome<Trainer> {
    pytorch::installed(&folders.pytorch)
}

/// Whether the installed runtime can load an adapter. Packages from before
/// this feature can train one and not load it.
#[cfg(target_os = "macos")]
fn adapter_loading(data: &Path) -> Outcome<()> {
    let install = installed_runtime(data, Check::Quick)?;
    if service_loads_adapters(&install.service_entry) {
        return Ok(());
    }
    Err(Problem::new(ProblemCode::AdapterLoadingUnsupported)
        .with("package", install.package_version))
}

/// The `llama.cpp` in the app always can.
#[cfg(not(target_os = "macos"))]
fn adapter_loading(_data: &Path) -> Outcome<()> {
    Ok(())
}

/// Asked of the service itself, which is covered by the package's signature.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn service_loads_adapters(service_entry: &Path) -> bool {
    std::fs::read_to_string(service_entry).is_ok_and(|source| source.contains(ADAPTER_OPTION))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseChoice {
    #[serde(flatten)]
    model: BaseModel,
    facts: Option<BaseFacts>,
    /// Why it cannot be chosen.
    problem: Option<Problem>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    trainer: Option<TrainerVersion>,
    /// Why nothing can be trained here.
    trainer_problem: Option<Problem>,
    /// Why an adapter cannot be switched on here.
    loading_problem: Option<Problem>,
    bases: Vec<BaseChoice>,
    runs: Vec<Run>,
    adapters: Vec<Run>,
    active_adapters: Vec<String>,
    /// The run that is going on.
    running: Option<String>,
    /// What is particular to the trainer for Windows and Linux.
    pytorch: Option<PytorchView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PytorchView {
    /// The graphics card it uses. `None` for the processor.
    card: Option<String>,
    disk_bytes: u64,
}

fn overview(folders: &Folders, store: &Store, live: Option<Run>) -> Overview {
    let trainer = installed_trainer(folders, Check::Quick);
    let pytorch = trainer.as_ref().ok().and_then(|trainer| match &trainer.kind {
        Kind::Mlx { .. } => None,
        Kind::Gguf { card, disk_bytes } => Some(PytorchView {
            card: card.as_ref().map(|card| card.name.clone()),
            disk_bytes: *disk_bytes,
        }),
    });
    let bases = folders
        .bases()
        .into_iter()
        .map(|model| {
            let facts = base_model::inspect(&model.path).and_then(|facts| {
                match &trainer {
                    Ok(trainer) if !trainer.knows(&facts.model_type) => {
                        Err(Problem::new(ProblemCode::BaseArchitectureUnsupported)
                            .with("architecture", &facts.model_type))
                    }
                    _ => Ok(facts),
                }
            });
            let (facts, problem) = match facts {
                Ok(facts) => (Some(facts), None),
                Err(problem) => (None, Some(problem)),
            };
            BaseChoice { model, facts, problem }
        })
        .collect();
    let mut runs = store.runs();
    if let Some(live) = &live {
        if let Some(stored) = runs.iter_mut().find(|run| run.id == live.id) {
            *stored = live.clone();
        }
    }
    let (trainer, trainer_problem) = match trainer {
        Ok(trainer) => (Some(trainer.version), None),
        Err(problem) => (None, Some(problem)),
    };
    Overview {
        trainer,
        trainer_problem,
        loading_problem: adapter_loading(&folders.data).err(),
        bases,
        runs,
        adapters: store.adapters(),
        active_adapters: store.active_ids().into_values().collect(),
        running: live.map(|live| live.id),
        pytorch,
    }
}

/// What the person chose for a new run.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    #[serde(default)]
    name: String,
    base: PathBuf,
    sources: Vec<SourceRequest>,
    settings: Settings,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatasetView {
    summary: DatasetSummary,
    preview: Vec<Example>,
    suggested: Settings,
}

/// A run that is ready to be created.
struct Prepared {
    order: Order,
    dataset: Dataset,
    trainer: Trainer,
}

/// Where the examples of a new run come from.
enum Data<'a> {
    Sources(&'a [SourceRequest]),
    /// The very same bytes again.
    Of(&'a Run),
}

/// Everything that is checked before a run, in one place for the check on its
/// own, for a new run and for a repeated one.
fn prepare(
    folders: &Folders,
    store: &Store,
    trainer: Trainer,
    limits: Limits,
    data: Data<'_>,
    (name, base, settings): (String, &Path, Settings),
) -> Outcome<Prepared> {
    let base = folders.base(base)?;
    let facts = base_model::inspect(&base.path)?;
    if !trainer.knows(&facts.model_type) {
        return Err(Problem::new(ProblemCode::BaseArchitectureUnsupported)
            .with("architecture", &facts.model_type));
    }
    // Before the examples are built with them.
    settings.check(facts.layers)?;
    let (dataset, repeat_of) = match data {
        Data::Sources(sources) => {
            let options = DatasetOptions {
                max_sequence_length: settings.max_sequence_length,
                batch_size: settings.batch_size,
                seed: settings.seed,
            };
            (folders.dataset(sources, options)?, None)
        }
        Data::Of(run) => {
            if facts.fingerprint != run.base_facts.fingerprint {
                return Err(Problem::new(ProblemCode::BaseChanged).with("model", &base.name));
            }
            (store.dataset_of(run)?, Some(run.id.clone()))
        }
    };
    std::fs::create_dir_all(store.root()).map_err(Problem::storage)?;
    let resources = Resources {
        memory: trainer.memory(),
        memory_limit: limits.memory_bytes,
        free_memory: match &trainer.kind {
            Kind::Gguf { card: Some(card), .. } => card.free_bytes,
            _ => crate::system::available_memory_bytes(),
        },
        free_disk: crate::storage_usage::free_bytes(store.root()),
    };
    let measured = measured_peak(&store.runs(), resources.memory, &facts, &dataset.summary, &settings);
    let preflight = preflight::check(&facts, &dataset.summary, &settings, &resources, measured);
    Ok(Prepared {
        order: Order {
            name,
            repeat_of,
            base,
            base_facts: facts,
            settings,
            trainer: trainer.version.clone(),
            preflight,
        },
        dataset,
        trainer,
    })
}

/// The highest peak of the finished runs that needed the same memory.
fn measured_peak(
    runs: &[Run],
    memory: Memory,
    base: &BaseFacts,
    dataset: &DatasetSummary,
    settings: &Settings,
) -> Option<u64> {
    let shape = |settings: &Settings| {
        (
            settings.batch_size,
            settings.layers,
            settings.rank,
            settings.max_sequence_length,
            settings.save_memory,
        )
    };
    runs.iter()
        .filter(|run| {
            run.state == RunState::Finished
                && run.preflight.memory == memory
                && run.base_facts.fingerprint == base.fingerprint
                && run.dataset.sha256 == dataset.sha256
                && shape(&run.settings) == shape(settings)
        })
        .filter_map(|run| run.progress.peak_memory_bytes)
        .max()
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Outcome<T> + Send + 'static,
) -> Outcome<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(Problem::storage)?
}

/// Finds the trainer and asks it what it may use, once per package.
fn ready_trainer(
    state: &LoraTrainingState,
    folders: &Folders,
    store: &Store,
) -> Outcome<(Trainer, Limits)> {
    let mut trainer = installed_trainer(folders, Check::Full)?;
    let known = lock(&state.limits)
        .as_ref()
        .filter(|(package, _)| *package == trainer.version.package_sha256)
        .map(|(_, limits)| *limits);
    let limits = match known {
        Some(limits) => limits,
        None => {
            let work = store.root().join("probe");
            let limits = trainer.limits(&work);
            let _ = std::fs::remove_dir_all(&work);
            let limits = limits?;
            *lock(&state.limits) = Some((trainer.version.package_sha256.clone(), limits));
            limits
        }
    };
    if let Kind::Gguf { card, .. } = &mut trainer.kind {
        // A card that worked during the set-up and does not any more.
        card.take_if(|_| !limits.on_card);
    }
    Ok((trainer, limits))
}

type State<'a> = tauri::State<'a, Arc<LoraTrainingState>>;

#[tauri::command]
pub async fn lora_training_overview(
    app: tauri::AppHandle,
    state: State<'_>,
) -> Result<Overview, Problem> {
    let (folders, state) = (Folders::of(&app)?, state.inner().clone());
    blocking(move || {
        let store = state.store(&folders.data);
        Ok(overview(&folders, &store, state.live().map(|live| live.run())))
    })
    .await
}

/// What is in the files and chats, before a model is chosen as well.
#[tauri::command]
pub async fn lora_training_inspect_dataset(
    app: tauri::AppHandle,
    base: Option<PathBuf>,
    sources: Vec<SourceRequest>,
    settings: Option<Settings>,
) -> Result<DatasetView, Problem> {
    let folders = Folders::of(&app)?;
    blocking(move || {
        let layers = base
            .and_then(|base| base_model::inspect(&folders.base(&base).ok()?.path).ok())
            .map_or(16, |facts| facts.layers);
        let settings = settings.unwrap_or_else(|| Settings::suggested(layers, 0));
        settings.check(usize::MAX)?;
        let dataset = folders.dataset(
            &sources,
            DatasetOptions {
                max_sequence_length: settings.max_sequence_length,
                batch_size: settings.batch_size,
                seed: settings.seed,
            },
        )?;
        Ok(DatasetView {
            suggested: Settings::suggested(layers, dataset.summary.train_examples),
            summary: dataset.summary,
            preview: dataset.preview,
        })
    })
    .await
}

#[tauri::command]
pub async fn lora_training_preflight(
    app: tauri::AppHandle,
    state: State<'_>,
    request: Request,
) -> Result<Preflight, Problem> {
    let (folders, state) = (Folders::of(&app)?, state.inner().clone());
    blocking(move || {
        let store = state.store(&folders.data);
        let (trainer, limit) = ready_trainer(&state, &folders, &store)?;
        let chosen = (request.name, request.base.as_path(), request.settings);
        prepare(&folders, &store, trainer, limit, Data::Sources(&request.sources), chosen)
            .map(|prepared| prepared.order.preflight)
    })
    .await
}

#[tauri::command]
pub async fn lora_training_start(
    app: tauri::AppHandle,
    state: State<'_>,
    request: Request,
) -> Result<Run, Problem> {
    start(&app, state.inner(), move |folders, store, trainer, limit| {
        let chosen = (request.name, request.base.as_path(), request.settings);
        prepare(folders, store, trainer, limit, Data::Sources(&request.sources), chosen)
    })
    .await
}

/// The same data, model, settings and seed again, as a run of its own.
#[tauri::command]
pub async fn lora_training_repeat(
    app: tauri::AppHandle,
    state: State<'_>,
    id: String,
) -> Result<Run, Problem> {
    start(&app, state.inner(), move |folders, store, trainer, limit| {
        let run = store.run(&id)?;
        let chosen = (run.name.clone(), run.base.path.as_path(), run.settings.clone());
        prepare(folders, store, trainer, limit, Data::Of(&run), chosen)
    })
    .await
}

async fn start(
    app: &tauri::AppHandle,
    state: &Arc<LoraTrainingState>,
    prepare: impl FnOnce(&Folders, &Store, Trainer, Limits) -> Outcome<Prepared> + Send + 'static,
) -> Outcome<Run> {
    use tauri::Manager;
    let _starting = state.starting.lock().await;
    if state.is_running() || state.is_setting_up() {
        return Err(Problem::new(ProblemCode::AlreadyRunning));
    }
    let folders = Folders::of(app)?;
    let (store, prepared) = {
        let state = state.clone();
        blocking(move || {
            let store = state.store(&folders.data);
            let (trainer, limit) = ready_trainer(&state, &folders, &store)?;
            let prepared = prepare(&folders, &store, trainer, limit)?;
            // The window asked before, but it does not decide.
            match prepared.order.preflight.problems.first() {
                Some(problem) => Err(problem.clone()),
                None => Ok((store, prepared)),
            }
        })
        .await?
    };

    // A chat or a video that is being made keeps the memory until it is done.
    let m3 = app.state::<crate::m3_commands::M3CommandState>();
    let lease = m3
        .mlx_ownership
        .try_acquire_for_training()
        .ok_or_else(|| Problem::new(ProblemCode::MlxBusy))?;
    free_graphics_memory(app).await?;

    let state = state.clone();
    blocking(move || {
        let run = store.create(prepared.order, &prepared.dataset)?;
        state.spawn(store, prepared.trainer, run.clone(), lease);
        Ok(run)
    })
    .await
}

/// Stops the model that a chat uses and the video engine. The caller holds the
/// ownership of the memory.
async fn free_graphics_memory(app: &tauri::AppHandle) -> Outcome<()> {
    use tauri::Manager;
    let busy = |error: String| Problem::new(ProblemCode::MlxBusy).because(error);
    let engines = app.state::<crate::AppState>();
    engines.generation_engine.stop().map_err(busy)?;
    engines.mlx_chat.stop().map_err(busy)?;
    // On a Mac both kinds of models fit next to each other.
    if !cfg!(target_os = "macos") {
        crate::llama::llama_stop(app.clone(), app.state()).await.map_err(busy)?;
    }
    let m3 = app.state::<crate::m3_commands::M3CommandState>();
    crate::m3_commands::unload_mlx_for_studio_locked(&m3)
        .await
        .map_err(busy)
}

/// Asked about once a second while a run is shown.
#[tauri::command]
pub async fn lora_training_status(
    app: tauri::AppHandle,
    state: State<'_>,
    id: String,
) -> Result<Run, Problem> {
    let (folders, state) = (Folders::of(&app)?, state.inner().clone());
    blocking(move || match state.live().map(|live| live.run()) {
        Some(run) if run.id == id => Ok(run),
        _ => state.store(&folders.data).run(&id),
    })
    .await
}

/// Returns at once. The status says when the run has ended.
#[tauri::command]
pub fn lora_training_cancel(state: State<'_>, id: String) {
    if let Some(live) = state.live().filter(|live| live.run().id == id) {
        live.cancel();
    }
}

/// Also deletes the run's copy of the dataset. Its adapter stays.
#[tauri::command]
pub async fn lora_training_delete_run(
    app: tauri::AppHandle,
    state: State<'_>,
    id: String,
) -> Result<(), Problem> {
    let (folders, state) = (Folders::of(&app)?, state.inner().clone());
    blocking(move || {
        if state.live().is_some_and(|live| live.run().id == id) {
            return Err(Problem::new(ProblemCode::AlreadyRunning));
        }
        state.store(&folders.data).delete_run(&id)
    })
    .await
}

#[tauri::command]
pub async fn lora_adapter_delete(
    app: tauri::AppHandle,
    state: State<'_>,
    id: String,
) -> Result<(), Problem> {
    let (folders, state) = (Folders::of(&app)?, state.inner().clone());
    blocking(move || state.store(&folders.data).delete_adapter(&id)).await
}

/// From now on the model is loaded with this adapter, or without one. Unloads
/// it, because an adapter is put on when a model is loaded.
#[tauri::command]
pub async fn lora_adapter_set_active(
    app: tauri::AppHandle,
    state: State<'_>,
    id: String,
    active: bool,
) -> Result<(), Problem> {
    use tauri::Manager;
    let folders = Folders::of(&app)?;
    let m3 = app.state::<crate::m3_commands::M3CommandState>();
    let _owner = m3
        .mlx_ownership
        .acquire()
        .await
        .map_err(|_| Problem::new(ProblemCode::AlreadyRunning))?;
    let state = state.inner().clone();
    if active {
        let data = folders.data.clone();
        blocking(move || adapter_loading(&data)).await?;
    }
    free_graphics_memory(&app).await?;
    blocking(move || {
        let store = state.store(&folders.data);
        if active {
            store.activate(&id).map(drop)
        } else {
            store.deactivate(&store.adapter(&id)?.base.path)
        }
    })
    .await
}

/// The same for every profile, because it holds nothing personal.
fn pytorch_folder(app: &tauri::AppHandle) -> Outcome<PathBuf> {
    use tauri::Manager;
    let data = app.path().app_data_dir().map_err(Problem::storage)?;
    Ok(data.join(TRAINER_FOLDER))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetUpView {
    /// `None` when nothing is being set up.
    progress: Option<pytorch::Progress>,
    /// Why the last attempt failed.
    problem: Option<Problem>,
}

/// Downloads PyTorch in the background. [`lora_training_set_up_status`] follows.
#[tauri::command]
pub async fn lora_training_set_up(
    app: tauri::AppHandle,
    state: State<'_>,
) -> Result<(), Problem> {
    let root = pytorch_folder(&app)?;
    let state = state.inner().clone();
    // A run reads the files that this replaces.
    let _starting = state.starting.lock().await;
    if state.is_running() {
        return Err(Problem::new(ProblemCode::AlreadyRunning));
    }
    let cancel = tokio_util::sync::CancellationToken::new();
    {
        let mut set_up = lock(&state.set_up);
        if set_up.running.is_some() {
            return Ok(());
        }
        *set_up = SetUp {
            running: Some((cancel.clone(), pytorch::Progress::default())),
            problem: None,
        };
    }
    let state = state.clone();
    tauri::async_runtime::spawn(async move {
        let finished = pytorch::set_up(&root, &cancel, |now| {
            if let Some((_, progress)) = &mut lock(&state.set_up).running {
                *progress = now;
            }
        })
        .await;
        let closing = state.closing.load(std::sync::atomic::Ordering::SeqCst);
        let finished = match finished {
            // The person does not want it. After closing the app it goes on.
            Ok(false) if !closing => blocking(move || pytorch::remove(&root)).await,
            other => other.map(drop),
        };
        *lock(&state.limits) = None;
        *lock(&state.set_up) = SetUp { running: None, problem: finished.err() };
    });
    Ok(())
}

#[tauri::command]
pub fn lora_training_set_up_status(state: State<'_>) -> SetUpView {
    let set_up = lock(&state.set_up);
    SetUpView {
        progress: set_up.running.as_ref().map(|(_, progress)| *progress),
        problem: set_up.problem.clone(),
    }
}

/// Also deletes what was downloaded.
#[tauri::command]
pub fn lora_training_cancel_set_up(state: State<'_>) {
    if let Some((cancel, _)) = &lock(&state.set_up).running {
        cancel.cancel();
    }
}

/// Gives the disk space of PyTorch back. Runs and adapters stay.
#[tauri::command]
pub async fn lora_training_remove_trainer(
    app: tauri::AppHandle,
    state: State<'_>,
) -> Result<(), Problem> {
    let root = pytorch_folder(&app)?;
    let state = state.inner().clone();
    let _starting = state.starting.lock().await;
    if state.is_running() || state.is_setting_up() {
        return Err(Problem::new(ProblemCode::AlreadyRunning));
    }
    *lock(&state.limits) = None;
    blocking(move || pytorch::remove(&root)).await
}
