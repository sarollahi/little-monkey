//! The trainer for Windows and Linux: `packaging/lora/train_gguf_lora.py`, a
//! part of this app, with PyTorch under it.
//!
//! Python and the packages come from their own projects, because PyTorch for a
//! graphics card alone is larger than everything the app ships. The app
//! downloads exactly the files in `packaging/lora/trainer-lock.json`, compares
//! each with the digest there, and lets pip put them in place without a network.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use super::problem::{Outcome, Problem, ProblemCode};
use super::trainer::{self, Kind, Trainer, TrainerVersion};
use crate::character_trainer::{configure_child, terminate_tree};

const LOCK: &str = include_str!("../../../packaging/lora/trainer-lock.json");
/// The trainer itself. Written next to each run, so that it always is the one
/// of this app.
pub const PROGRAM: &str = "train_gguf_lora.py";
pub const SOURCES: [(&str, &str); 2] = [
    (PROGRAM, include_str!("../../../packaging/lora/train_gguf_lora.py")),
    ("gguf_weights.py", include_str!("../../../packaging/lora/gguf_weights.py")),
];

const READY: &str = "ready.json";
const DOWNLOADS: &str = "downloads";
/// Left on the disk for the rest of the computer.
const DISK_RESERVE: u64 = 1024 * 1024 * 1024;
const DOWNLOAD_ATTEMPTS: usize = 4;
const LOOK_EVERY: Duration = Duration::from_millis(200);

/// A file that is downloaded, as `lock_packages.py` writes it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct LockedFile {
    name: String,
    version: String,
    url: String,
    sha256: String,
    bytes: u64,
}

impl LockedFile {
    /// The name in the address, where `+` is written as `%2B`.
    fn file_name(&self) -> String {
        let name = self.url.rsplit('/').next().unwrap_or_default();
        name.replace("%2B", "+").replace("%2b", "+")
    }
}

#[derive(Debug, Deserialize)]
struct Lock {
    python: BTreeMap<String, LockedFile>,
    /// By system and [`Flavor`], such as `linux-cuda`.
    packages: BTreeMap<String, Packages>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Packages {
    /// What Python and the packages take on the disk, measured on a runner.
    installed_bytes: u64,
    files: Vec<LockedFile>,
}

fn lock() -> &'static Lock {
    static PARSED: OnceLock<Lock> = OnceLock::new();
    PARSED.get_or_init(|| serde_json::from_str(LOCK).expect("trainer-lock.json is checked by a test"))
}

/// Which PyTorch is installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Flavor {
    Cpu,
    Cuda,
}

impl Flavor {
    fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Cuda => "cuda",
        }
    }
}

/// `None` on a computer that this trainer is not made for.
fn system() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux"),
        ("windows", "x86_64") => Some("windows"),
        _ => None,
    }
}

/// Everything that belongs to one PyTorch on one system.
#[derive(Clone, Debug)]
pub struct Plan {
    system: &'static str,
    pub flavor: Flavor,
    python: LockedFile,
    packages: Packages,
}

impl Plan {
    fn new(system: &'static str, flavor: Flavor) -> Option<Self> {
        Some(Self {
            system,
            flavor,
            python: lock().python.get(system)?.clone(),
            packages: lock().packages.get(&format!("{system}-{}", flavor.as_str()))?.clone(),
        })
    }

    /// For this computer, and `None` where nothing can be trained.
    pub fn here(flavor: Flavor) -> Option<Self> {
        Self::new(system()?, flavor)
    }

    fn files(&self) -> impl Iterator<Item = &LockedFile> {
        std::iter::once(&self.python).chain(&self.packages.files)
    }

    pub fn download_bytes(&self) -> u64 {
        self.files().map(|file| file.bytes).sum()
    }

    pub fn installed_bytes(&self) -> u64 {
        self.packages.installed_bytes
    }

    /// Changes with every file, so a new version of the app sets up anew.
    fn digest(&self) -> String {
        let mut digest = Sha256::new();
        for file in self.files() {
            digest.update(&file.sha256);
        }
        format!("{:x}", digest.finalize())
    }

    /// Short, because Windows still limits the length of a path.
    fn folder(&self, root: &Path) -> PathBuf {
        root.join(format!("{}-{}", self.flavor.as_str(), &self.digest()[..8]))
    }

    fn version_of(&self, package: &str) -> &str {
        self.packages
            .files
            .iter()
            .find(|file| file.name == package)
            .map_or("", |file| &file.version)
    }
}

fn python_in(folder: &Path, system: &str) -> PathBuf {
    match system {
        "windows" => folder.join("python").join("python.exe"),
        _ => folder.join("python").join("bin").join("python3"),
    }
}

/// A graphics card that PyTorch can use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub index: u32,
    pub name: String,
    pub memory_bytes: u64,
    pub free_bytes: u64,
}

/// The usable card with the most memory.
pub fn best_card() -> Option<Card> {
    let mut command = Command::new("nvidia-smi");
    configure_child(&mut command);
    let output = command
        .args([
            "--query-gpu=index,memory.total,memory.free,compute_cap,driver_version,name",
            "--format=csv,noheader,nounits",
        ])
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    usable_cards(&String::from_utf8_lossy(&output.stdout))
        .into_iter()
        .max_by_key(|card| card.memory_bytes)
}

/// PyTorch for CUDA 13.2 is built for cards from Turing on, which have the
/// compute capability 7.5, and CUDA 13 needs at least driver 580.
fn usable_cards(listed: &str) -> Vec<Card> {
    let number = |text: &str| text.split('.').next()?.parse::<u64>().ok();
    listed
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(6, ',').map(str::trim);
            let index = parts.next()?.parse().ok()?;
            let (total, free) = (number(parts.next()?)?, number(parts.next()?)?);
            let (major, minor) = parts.next()?.split_once('.')?;
            let capability: (u32, u32) = (major.parse().ok()?, minor.parse().ok()?);
            let driver = number(parts.next()?)?;
            (capability >= (7, 5) && driver >= 580).then(|| Card {
                index,
                name: parts.next().unwrap_or_default().to_string(),
                memory_bytes: total << 20,
                free_bytes: free << 20,
            })
        })
        .collect()
}

/// What the check at the end of the set-up found out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ready {
    lock: String,
    /// Whether PyTorch could use the card then.
    uses_card: bool,
}

fn read_ready(plan: &Plan, root: &Path) -> Option<Ready> {
    let folder = plan.folder(root);
    let ready: Ready = serde_json::from_slice(&fs::read(folder.join(READY)).ok()?).ok()?;
    (ready.lock == plan.digest() && python_in(&folder, plan.system).is_file()).then_some(ready)
}

/// The trainer that is set up here, or what is missing.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn installed(root: &Path) -> Outcome<Trainer> {
    let Some(processor) = Plan::here(Flavor::Cpu) else {
        return Err(Problem::new(ProblemCode::PlatformWithoutTrainer));
    };
    if !trainer::confinement_available() {
        return Err(Problem::new(ProblemCode::ConfinementMissing));
    }
    let card = best_card();
    let wanted = card.as_ref().and_then(|_| Plan::here(Flavor::Cuda));
    // Without its card, PyTorch for a card still computes on the processor.
    let found = [Plan::here(Flavor::Cuda), Some(processor.clone())]
        .into_iter()
        .flatten()
        .find_map(|plan| read_ready(&plan, root).map(|ready| (plan, ready)));
    let Some((plan, ready)) = found else {
        let plan = wanted.unwrap_or(processor);
        return Err(Problem::new(ProblemCode::TrainerNotSetUp)
            .with("downloadBytes", plan.download_bytes())
            .with("diskBytes", plan.installed_bytes()));
    };
    Ok(in_folder(&plan, root, card.filter(|_| ready.uses_card)))
}

fn in_folder(plan: &Plan, root: &Path, card: Option<Card>) -> Trainer {
    Trainer {
        python: python_in(&plan.folder(root), plan.system),
        // `-I` keeps the person's own Python packages and variables out, and the
        // encoding of the system out of the files that are read.
        arguments: ["-B", "-I", "-u", "-X", "utf8"].map(String::from).to_vec(),
        version: TrainerVersion {
            name: "PyTorch".into(),
            version: plan.version_of("torch").to_string(),
            package: format!(
                "{}-{}, Python {}, Transformers {}",
                plan.system,
                plan.flavor.as_str(),
                plan.python.version,
                plan.version_of("transformers"),
            ),
            package_sha256: plan.digest(),
        },
        kind: Kind::Gguf { card, disk_bytes: plan.installed_bytes() },
        confined: cfg!(target_os = "linux"),
    }
}

/// The models that the trainer knows, read from the trainer.
pub fn knows(architecture: &str) -> bool {
    SOURCES[0]
        .1
        .split_once("\nARCHITECTURES = (")
        .and_then(|(_, rest)| rest.split_once(')'))
        .is_some_and(|(names, _)| {
            names
                .split(',')
                .any(|name| name.trim().trim_matches('"') == architecture)
        })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Downloading,
    Installing,
    Checking,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub phase: Phase,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

fn failed(detail: impl ToString) -> Problem {
    Problem::new(ProblemCode::TrainerSetupFailed).because(detail)
}

/// Downloads and installs PyTorch, and tries it. `Ok(false)` if it was
/// cancelled. What is complete of the downloads stays for the next attempt.
pub async fn set_up(
    root: &Path,
    cancel: &CancellationToken,
    report: impl Fn(Progress),
) -> Outcome<bool> {
    let flavor = match tokio::task::spawn_blocking(best_card).await.map_err(failed)? {
        Some(_) => Flavor::Cuda,
        None => Flavor::Cpu,
    };
    let plan =
        Plan::here(flavor).ok_or_else(|| Problem::new(ProblemCode::PlatformWithoutTrainer))?;
    let folder = plan.folder(root);
    if read_ready(&plan, root).is_some() {
        return Ok(true);
    }
    let finished = match place(&plan, &folder, cancel, &report).await {
        Ok(true) => check(&plan, root, cancel, &report).await,
        other => other,
    };
    if finished == Ok(true) {
        // What an older version of the app left.
        remove_all_but(root, Some(&folder))?;
    }
    finished
}

async fn place(
    plan: &Plan,
    folder: &Path,
    cancel: &CancellationToken,
    report: &impl Fn(Progress),
) -> Outcome<bool> {
    let downloads = folder.join(DOWNLOADS);
    fs::create_dir_all(&downloads).map_err(Problem::storage)?;
    let total_bytes = plan.download_bytes();
    let present: u64 = plan
        .files()
        .filter_map(|file| fs::metadata(downloads.join(file.file_name())).ok())
        .map(|metadata| metadata.len())
        .sum();
    let needed = (total_bytes + plan.installed_bytes() + DISK_RESERVE).saturating_sub(present);
    if let Some(free) = crate::storage_usage::free_bytes(&downloads).filter(|free| *free < needed) {
        return Err(Problem::new(ProblemCode::NotEnoughDisk)
            .with("neededBytes", needed)
            .with("freeBytes", free));
    }

    let mut before = 0;
    for file in plan.files() {
        let step = |bytes: u64| {
            report(Progress {
                phase: Phase::Downloading,
                done_bytes: before + bytes,
                total_bytes,
            });
        };
        if !download(file, &downloads.join(file.file_name()), cancel, step).await? {
            return Ok(false);
        }
        before += file.bytes;
    }

    report(Progress { phase: Phase::Installing, done_bytes: total_bytes, total_bytes });
    let python_archive = downloads.join(plan.python.file_name());
    let target = folder.to_path_buf();
    tokio::task::spawn_blocking(move || {
        // What an attempt that was stopped left half done.
        super::store::remove_folder(&target.join("python"))?;
        let archive = fs::File::open(python_archive).map_err(Problem::storage)?;
        tar::Archive::new(flate2::read::GzDecoder::new(archive))
            .unpack(&target)
            .map_err(failed)
    })
    .await
    .map_err(failed)??;

    let mut command = plain_python(&python_in(folder, plan.system), folder)?;
    command.args([
        "-I", "-X", "utf8", "-m", "pip", "install", "--no-index", "--no-deps", "--no-cache-dir",
        "--no-input", "--disable-pip-version-check", "--no-warn-script-location",
    ]);
    command.args(plan.packages.files.iter().map(|file| downloads.join(file.file_name())));
    let installed = finish(command, &folder.join("setup.log"), cancel).await?;
    if installed {
        super::store::remove_folder(&downloads)?;
    }
    Ok(installed)
}

/// Starts PyTorch as a run would, and writes down what it can use.
async fn check(
    plan: &Plan,
    root: &Path,
    cancel: &CancellationToken,
    report: &impl Fn(Progress),
) -> Outcome<bool> {
    let bytes = plan.download_bytes();
    report(Progress { phase: Phase::Checking, done_bytes: bytes, total_bytes: bytes });
    let (plan, root) = (plan.clone(), root.to_path_buf());
    let work = plan.folder(&root).join("check");
    let result = tokio::task::spawn_blocking(move || {
        let card = best_card().filter(|_| plan.flavor == Flavor::Cuda);
        let limits = in_folder(&plan, &root, card).limits(&work);
        let _ = fs::remove_dir_all(&work);
        let ready = Ready { lock: plan.digest(), uses_card: limits?.on_card };
        super::store::write_json(&plan.folder(&root).join(READY), &ready)
    });
    tokio::select! {
        result = result => result.map_err(failed)?.map(|()| true),
        () = cancel.cancelled() => Ok(false),
    }
}

/// Python for pip, without anything from the app's environment.
fn plain_python(python: &Path, folder: &Path) -> Outcome<Command> {
    let mut command = Command::new(python);
    trainer::set_environment(&mut command, &folder.join("home"))?;
    command.current_dir(folder);
    Ok(command)
}

/// Waits for a command and ends it when the person cancels.
async fn finish(mut command: Command, log: &Path, cancel: &CancellationToken) -> Outcome<bool> {
    let output = fs::File::create(log).map_err(Problem::storage)?;
    configure_child(&mut command);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(output.try_clone().map_err(Problem::storage)?)
        .stderr(output)
        .spawn()
        .map_err(failed)?;
    loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            if status.success() {
                return Ok(true);
            }
            let said = fs::read(log).unwrap_or_default();
            let said = String::from_utf8_lossy(&said);
            let lines: Vec<_> = said.lines().rev().filter(|line| !line.trim().is_empty()).take(4).collect();
            return Err(failed(lines.into_iter().rev().collect::<Vec<_>>().join("\n")));
        }
        tokio::select! {
            () = tokio::time::sleep(LOOK_EVERY) => {}
            () = cancel.cancelled() => {
                terminate_tree(child.id());
                let _ = child.wait();
                return Ok(false);
            }
        }
    }
}

/// Brings `path` to exactly the bytes of `file`. Goes on where an attempt that
/// broke off stopped.
async fn download(
    file: &LockedFile,
    path: &Path,
    cancel: &CancellationToken,
    report: impl Fn(u64),
) -> Outcome<bool> {
    if has_digest(path, file).await? {
        report(file.bytes);
        return Ok(true);
    }
    let destinations = crate::egress::PublicDestinations::Only;
    let url = reqwest::Url::parse(&file.url).map_err(failed)?;
    crate::egress::classify_public_download_url(&url, destinations).map_err(failed)?;
    let client = crate::egress::public_download_client(destinations, "lora-training.set-up")
        .build()
        .map_err(failed)?;
    let part = path.with_file_name(format!("{}.part", file.file_name()));
    let mut attempt = 1;
    loop {
        match continue_download(&client, &url, file, &part, cancel, &report).await {
            Ok(true) => break,
            Ok(false) => return Ok(false),
            Err(error) if attempt == DOWNLOAD_ATTEMPTS => {
                return Err(failed(format!("{}: {error}", file.file_name())));
            }
            Err(_) => attempt += 1,
        }
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(2)) => {}
            () = cancel.cancelled() => return Ok(false),
        }
    }
    if !has_digest(&part, file).await? {
        let _ = fs::remove_file(&part);
        return Err(failed(format!("{} is not the file that was expected", file.file_name())));
    }
    fs::rename(&part, path).map_err(Problem::storage)?;
    Ok(true)
}

/// One request for what is missing of `part`.
async fn continue_download(
    client: &reqwest::Client,
    url: &reqwest::Url,
    file: &LockedFile,
    part: &Path,
    cancel: &CancellationToken,
    report: &impl Fn(u64),
) -> Result<bool, String> {
    let text = |error: std::io::Error| error.to_string();
    let mut present = fs::metadata(part).map_or(0, |metadata| metadata.len());
    if present == file.bytes {
        return Ok(true);
    }
    if present > file.bytes {
        present = 0;
    }
    let mut request = client.get(url.clone());
    if present > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={present}-"));
    }
    let response = tokio::select! {
        response = crate::egress::send(request) => response.map_err(|error| error.to_string())?,
        () = cancel.cancelled() => return Ok(false),
    };
    if !response.status().is_success() {
        return Err(format!("the server answered {}", response.status()));
    }
    if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        present = 0;
    }
    let mut output = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(part)
        .await
        .map_err(text)?;
    output.set_len(present).await.map_err(text)?;
    tokio::io::AsyncSeekExt::seek(&mut output, std::io::SeekFrom::End(0)).await.map_err(text)?;
    let mut stream = response.bytes_stream();
    let finished = loop {
        let block = tokio::select! {
            block = stream.next() => block,
            () = cancel.cancelled() => break Ok(false),
        };
        match block {
            Some(Ok(block)) => {
                present += block.len() as u64;
                if present > file.bytes {
                    break Err("the file is longer than expected".to_string());
                }
                if let Err(error) = output.write_all(&block).await {
                    break Err(error.to_string());
                }
                report(present);
            }
            Some(Err(error)) => break Err(error.to_string()),
            None if present == file.bytes => break Ok(true),
            None => break Err("the connection ended early".to_string()),
        }
    };
    output.flush().await.map_err(text)?;
    finished
}

async fn has_digest(path: &Path, file: &LockedFile) -> Outcome<bool> {
    let (path, file) = (path.to_path_buf(), file.clone());
    tokio::task::spawn_blocking(move || {
        let Ok(mut input) = fs::File::open(&path) else {
            return Ok(false);
        };
        if input.metadata().map_err(Problem::storage)?.len() != file.bytes {
            return Ok(false);
        }
        let mut digest = Sha256::new();
        let mut block = vec![0_u8; 1024 * 1024];
        loop {
            match input.read(&mut block).map_err(Problem::storage)? {
                0 => return Ok(format!("{:x}", digest.finalize()) == file.sha256),
                read => digest.update(&block[..read]),
            }
        }
    })
    .await
    .map_err(failed)?
}

/// Runs and adapters are elsewhere and stay.
pub fn remove(root: &Path) -> Outcome<()> {
    remove_all_but(root, None)
}

fn remove_all_but(root: &Path, keep: Option<&Path>) -> Outcome<()> {
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        if Some(entry.path().as_path()) != keep {
            super::store::remove_folder(&entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_system_has_a_complete_list_of_files() {
        for system in ["linux", "windows"] {
            for flavor in [Flavor::Cpu, Flavor::Cuda] {
                let plan = Plan::new(system, flavor).expect("a list for every system");
                for file in plan.files() {
                    let name = file.file_name();
                    assert!(file.url.starts_with("https://"), "{name}");
                    assert!(file.sha256.len() == 64 && file.bytes > 0, "{name}");
                    // Nothing is built here: that would run the code of a package.
                    assert!(name.ends_with(".whl") || name.ends_with(".tar.gz") && file.name == "python", "{name}");
                    assert!(!name.contains(['/', '\\', '%']), "{name}");
                }
                for package in ["torch", "transformers", "gguf", "numpy", "tokenizers"] {
                    assert!(!plan.version_of(package).is_empty(), "{system} {flavor:?} has no {package}");
                }
                let torch = plan.version_of("torch");
                assert!(torch.ends_with(if flavor == Flavor::Cpu { "+cpu" } else { "+cu132" }), "{torch}");
                assert!(plan.installed_bytes() > plan.download_bytes());
            }
        }
    }

    #[test]
    fn the_trainer_says_which_models_it_knows() {
        for known in ["llama", "qwen2", "qwen3", "gemma3"] {
            assert!(knows(known), "{known}");
        }
        assert!(!knows("mamba") && !knows("") && !knows("llama4"));
    }

    #[test]
    fn only_cards_that_pytorch_is_built_for_are_used() {
        let listed = "0, 6144, 5900, 6.1, 580.95, NVIDIA GeForce GTX 1060\n\
            1, 24564, 20000, 8.9, 580.95.05, NVIDIA GeForce RTX 4090\n\
            2, 8192, 8000, 8.6, 570.195, NVIDIA GeForce RTX 3070\n\
            3, [N/A], [N/A], 8.6, 580.95, Broken\n\nno devices";
        let cards = usable_cards(listed);
        assert_eq!(cards.len(), 1);
        assert_eq!((cards[0].index, cards[0].name.as_str()), (1, "NVIDIA GeForce RTX 4090"));
        assert_eq!(cards[0].memory_bytes, 24564 << 20);
    }

    #[test]
    fn an_unfinished_set_up_is_none() {
        let root = std::env::temp_dir().join(format!("lm-pytorch-{}", uuid::Uuid::new_v4()));
        let plan = Plan::new("linux", Flavor::Cpu).unwrap();
        let folder = plan.folder(&root);
        let python = python_in(&folder, "linux");
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        fs::write(&python, "").unwrap();
        assert_eq!(read_ready(&plan, &root), None);
        let ready = Ready { lock: plan.digest(), uses_card: false };
        super::super::store::write_json(&folder.join(READY), &ready).unwrap();
        assert_eq!(read_ready(&plan, &root), Some(ready));
        // Another version of the app has another list.
        fs::write(folder.join(READY), r#"{"lock":"0","usesCard":false}"#).unwrap();
        assert_eq!(read_ready(&plan, &root), None);
        remove(&root).unwrap();
        assert!(!folder.exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
