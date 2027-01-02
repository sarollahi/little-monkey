//! Contract tests for the Runtime Component Update Channels system
//! (`M3ComponentHub` in `m3_runtime_hub.rs`). These mirror the model
//! manifest/blob/digest store's own contract tests
//! (`m3_runtime_hub_contract.rs`) since components deliberately reuse that
//! system's shape: resumable/verified downloads, activate-to-roll-back, and
//! bounded version retention — but exercised against the independent
//! component storage root and state.

use little_monkey_lib::m3_runtime_hub::*;
use little_monkey_lib::runtime_adapter::AcceleratorKind;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "m3-component-hub-{label}-{}-{}",
            std::process::id(),
            next_test_id()
        ));
        fs::create_dir_all(&path).expect("create test directory");
        Self(path)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn next_test_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

struct FixedClock(AtomicU64);

impl FixedClock {
    fn new(start: u64) -> Self {
        Self(AtomicU64::new(start))
    }
}

impl M3Clock for FixedClock {
    fn now_ms(&self) -> M3HubResult<u64> {
        Ok(self.0.fetch_add(1, Ordering::SeqCst))
    }
}

struct DownloadState {
    bytes: Vec<u8>,
    etag: String,
    fail_once_at: Option<u64>,
    offsets: Vec<u64>,
}

struct MutableDownload {
    state: Mutex<DownloadState>,
}

impl MutableDownload {
    fn new(bytes: Vec<u8>, etag: &str) -> Self {
        Self {
            state: Mutex::new(DownloadState {
                bytes,
                etag: etag.to_string(),
                fail_once_at: None,
                offsets: Vec::new(),
            }),
        }
    }

    fn set_payload(&self, bytes: Vec<u8>, etag: &str) {
        let mut state = self.state.lock().expect("download state");
        state.bytes = bytes;
        state.etag = etag.to_string();
        state.fail_once_at = None;
    }

    fn fail_once_at(&self, offset: u64) {
        self.state.lock().expect("download state").fail_once_at = Some(offset);
    }

    fn offsets(&self) -> Vec<u64> {
        self.state.lock().expect("download state").offsets.clone()
    }
}

impl M3DownloadTransport for MutableDownload {
    fn probe<'a>(
        &'a self,
        _url: &'a str,
        _context: &'a M3OperationContext,
    ) -> M3HubFuture<'a, M3DownloadProbe> {
        Box::pin(async move {
            let state = self.state.lock().map_err(|_| M3HubError::LockPoisoned)?;
            Ok(M3DownloadProbe {
                total_bytes: state.bytes.len() as u64,
                etag: Some(state.etag.clone()),
                accepts_ranges: true,
            })
        })
    }

    fn read_range<'a>(
        &'a self,
        _url: &'a str,
        offset: u64,
        max_bytes: usize,
        _expected_etag: Option<&'a str>,
        _context: &'a M3OperationContext,
    ) -> M3HubFuture<'a, M3DownloadChunk> {
        Box::pin(async move {
            let mut state = self.state.lock().map_err(|_| M3HubError::LockPoisoned)?;
            state.offsets.push(offset);
            if state.fail_once_at == Some(offset) {
                state.fail_once_at = None;
                return Err(M3HubError::Transport(
                    "injected one-shot range failure".to_string(),
                ));
            }
            let start = usize::try_from(offset)
                .map_err(|_| M3HubError::Transport("offset overflow".to_string()))?;
            if start >= state.bytes.len() {
                return Err(M3HubError::Transport("range starts past EOF".to_string()));
            }
            let end = start.saturating_add(max_bytes).min(state.bytes.len());
            Ok(M3DownloadChunk {
                offset,
                total_bytes: state.bytes.len() as u64,
                etag: Some(state.etag.clone()),
                bytes: state.bytes[start..end].to_vec(),
            })
        })
    }
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn payload(size: usize, seed: u8) -> Vec<u8> {
    (0..size)
        .map(|index| seed.wrapping_add((index % 251) as u8))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn entry(
    bytes: &[u8],
    component_id: &str,
    version: &str,
    channel: M3ComponentChannel,
    published_at_ms: u64,
    compatibility_note: Option<&str>,
) -> M3ComponentCatalogEntry {
    M3ComponentCatalogEntry {
        schema_version: M3_COMPONENT_CATALOG_SCHEMA_VERSION,
        source_id: "test-registry".to_string(),
        component_id: component_id.to_string(),
        kind: M3ComponentKind::LlamaCppServer,
        display_name: "llama.cpp server".to_string(),
        accelerator: Some(AcceleratorKind::Metal),
        version: version.to_string(),
        channel,
        download_url: "https://components.example.test/llama-server".to_string(),
        sha256: sha256(bytes),
        size_bytes: bytes.len() as u64,
        published_at_ms,
        compatibility_note: compatibility_note.map(|note| note.to_string()),
        metadata: BTreeMap::from([("target".to_string(), "aarch64-apple-darwin".to_string())]),
    }
}

fn test_config() -> M3HubConfig {
    M3HubConfig {
        schema_version: M3_HUB_SCHEMA_VERSION,
        storage_quota_bytes: 16 * 1024 * 1024,
        storage_reserve_bytes: 1024 * 1024,
        download_chunk_bytes: 64 * 1024,
        operation_timeout_ms: 10_000,
        max_catalog_results: 100,
    }
}

fn make_hub(root: &std::path::Path, download: Arc<dyn M3DownloadTransport>) -> M3ComponentHub {
    M3ComponentHub::new(
        root,
        test_config(),
        M3ComponentHubDependencies {
            clock: Arc::new(FixedClock::new(10_000)),
            download,
            sources: Vec::new(),
        },
    )
    .expect("M3 component hub")
}

#[tokio::test]
async fn install_resumes_verifies_activates_and_rolls_back() {
    let directory = TestDirectory::new("install");
    let first_bytes = payload(160_000, 7);
    let download = Arc::new(MutableDownload::new(first_bytes.clone(), "etag-v1"));
    download.fail_once_at(64 * 1024);
    let hub = make_hub(&directory.0, download.clone());
    let context = M3OperationContext::new(10_000);
    let first_entry = entry(
        &first_bytes,
        "llama-cpp-server-metal",
        "b4100",
        M3ComponentChannel::Stable,
        1_000,
        Some("requires macOS 14 or newer"),
    );

    // First attempt hits the injected one-shot failure after the first chunk.
    assert!(matches!(
        hub.install_component(
            &M3InstallComponentRequest {
                entry: first_entry.clone(),
            },
            &context,
        )
        .await,
        Err(M3HubError::Transport(_))
    ));
    assert_eq!(download.offsets(), vec![0, 64 * 1024]);
    let partial = fs::read_dir(directory.0.join("downloads"))
        .expect("downloads")
        .filter_map(Result::ok)
        .find(|entry| entry.file_name().to_string_lossy().ends_with(".partial"))
        .expect("partial file");
    assert_eq!(
        partial.metadata().expect("partial metadata").len(),
        64 * 1024
    );

    // Retrying resumes from the partial offset rather than restarting.
    let installed = hub
        .install_component(
            &M3InstallComponentRequest {
                entry: first_entry.clone(),
            },
            &context,
        )
        .await
        .expect("resume verified install");
    assert_eq!(installed.versions.len(), 1);
    assert_eq!(installed.component_id, "llama-cpp-server-metal");
    assert_eq!(installed.channel, M3ComponentChannel::Stable);
    assert_eq!(installed.accelerator, Some(AcceleratorKind::Metal));
    let active = installed.versions.iter().find(|v| v.active).unwrap();
    assert_eq!(active.version, "b4100");
    assert_eq!(
        active.compatibility_note.as_deref(),
        Some("requires macOS 14 or newer")
    );
    assert_eq!(fs::read(&active.artifact_path).unwrap(), first_bytes);
    assert!(download.offsets()[2..].starts_with(&[64 * 1024]));
    let first_version_key = installed.active_version_key.clone();

    // Repeating the exact same already-active install is a verified no-op:
    // no additional network reads happen beyond the initial probe/resume.
    let offsets_before = download.offsets().len();
    hub.install_component(
        &M3InstallComponentRequest {
            entry: first_entry.clone(),
        },
        &context,
    )
    .await
    .expect("idempotent reinstall of the active version");
    assert_eq!(download.offsets().len(), offsets_before);

    // Installing a new version activates it and keeps the prior version on
    // disk for rollback.
    let second_bytes = payload(175_000, 19);
    download.set_payload(second_bytes.clone(), "etag-v2");
    let second_entry = entry(
        &second_bytes,
        "llama-cpp-server-metal",
        "b4200",
        M3ComponentChannel::Stable,
        2_000,
        None,
    );
    let updated = hub
        .install_component(
            &M3InstallComponentRequest {
                entry: second_entry.clone(),
            },
            &context,
        )
        .await
        .expect("verified second install");
    assert_eq!(updated.versions.len(), 2);
    let active = updated.versions.iter().find(|v| v.active).unwrap();
    assert_eq!(active.version, "b4200");
    assert!(active.compatibility_note.is_none());
    assert_eq!(fs::read(&active.artifact_path).unwrap(), second_bytes);

    // Rollback: activate the previous, still-verified version.
    let rolled_back = hub
        .activate_component_version(
            &M3ActivateComponentVersionRequest {
                component_id: "llama-cpp-server-metal".to_string(),
                version_key: first_version_key.clone(),
            },
            &context,
        )
        .await
        .expect("activate the previous verified version");
    assert_eq!(rolled_back.active_version_key, first_version_key);
    assert_eq!(
        rolled_back
            .versions
            .iter()
            .find(|v| v.active)
            .unwrap()
            .version,
        "b4100"
    );

    // Activating an unknown version key is rejected.
    assert!(matches!(
        hub.activate_component_version(
            &M3ActivateComponentVersionRequest {
                component_id: "llama-cpp-server-metal".to_string(),
                version_key: "0".repeat(64),
            },
            &context,
        )
        .await,
        Err(M3HubError::NotFound(_))
    ));
}

#[tokio::test]
async fn install_rejects_a_digest_mismatch_before_it_is_ever_trusted() {
    let directory = TestDirectory::new("digest-mismatch");
    let bytes = payload(96_000, 31);
    let download = Arc::new(MutableDownload::new(bytes.clone(), "etag-corrupt"));
    let hub = make_hub(&directory.0, download);
    let context = M3OperationContext::new(10_000);

    let mut corrupt_entry = entry(
        &bytes,
        "tokenizer-bpe",
        "1.0.0",
        M3ComponentChannel::Beta,
        1_000,
        None,
    );
    corrupt_entry.sha256 = "f".repeat(64);

    assert!(matches!(
        hub.install_component(
            &M3InstallComponentRequest {
                entry: corrupt_entry,
            },
            &context,
        )
        .await,
        Err(M3HubError::Integrity { .. })
    ));
    assert!(hub.list_installed().unwrap().is_empty());
    // No partial or resume file survives an integrity rejection.
    let leftovers: Vec<_> = fs::read_dir(directory.0.join("downloads"))
        .expect("downloads")
        .filter_map(Result::ok)
        .collect();
    assert!(leftovers.is_empty());
}

#[tokio::test]
async fn bounded_retention_keeps_only_the_most_recent_versions() {
    let directory = TestDirectory::new("retention");
    let download = Arc::new(MutableDownload::new(payload(1_000, 0), "etag-0"));
    let hub = make_hub(&directory.0, download.clone());
    let context = M3OperationContext::new(10_000);

    // Install five distinct versions of the same component in sequence. The
    // hub must never keep more than `MAX_COMPONENT_VERSIONS_KEPT` (3) of
    // them, while always keeping the currently active one.
    let mut last_view = None;
    for index in 0..5u8 {
        let bytes = payload(1_000 + index as usize, index);
        download.set_payload(bytes.clone(), &format!("etag-{index}"));
        let version_entry = entry(
            &bytes,
            "cuda-support",
            &format!("12.{index}"),
            M3ComponentChannel::Stable,
            1_000 + index as u64,
            None,
        );
        last_view = Some(
            hub.install_component(
                &M3InstallComponentRequest {
                    entry: version_entry,
                },
                &context,
            )
            .await
            .expect("verified sequential install"),
        );
    }
    let view = last_view.expect("at least one install");
    assert_eq!(view.versions.len(), 3);
    assert!(view
        .versions
        .iter()
        .any(|v| v.active && v.version == "12.4"));
    let kept_versions: Vec<&str> = view.versions.iter().map(|v| v.version.as_str()).collect();
    assert!(kept_versions.contains(&"12.4"));
    assert!(kept_versions.contains(&"12.3"));
    assert!(kept_versions.contains(&"12.2"));
    assert!(!kept_versions.contains(&"12.0"));
    assert!(!kept_versions.contains(&"12.1"));

    // Pruned version directories are actually removed from disk, not just
    // dropped from the state view.
    let asset_root = view.versions[0]
        .artifact_path
        .parent()
        .and_then(std::path::Path::parent)
        .expect("asset root")
        .to_path_buf();
    let on_disk_versions = fs::read_dir(&asset_root)
        .expect("asset root")
        .filter_map(Result::ok)
        .filter(|dirent| !dirent.file_name().to_string_lossy().starts_with('.'))
        .count();
    assert_eq!(on_disk_versions, 3);
}

#[tokio::test]
async fn pinned_channel_never_reports_an_update_while_stable_does() {
    let directory = TestDirectory::new("channels");
    let stable_bytes = payload(2_000, 1);
    let download = Arc::new(MutableDownload::new(stable_bytes.clone(), "etag-stable"));
    let hub = make_hub(&directory.0, download.clone());
    let context = M3OperationContext::new(10_000);

    let installed_stable = entry(
        &stable_bytes,
        "mlx-runtime",
        "0.5.0",
        M3ComponentChannel::Stable,
        1_000,
        None,
    );
    hub.install_component(
        &M3InstallComponentRequest {
            entry: installed_stable.clone(),
        },
        &context,
    )
    .await
    .expect("install stable mlx-runtime");

    let pinned_bytes = payload(2_100, 2);
    download.set_payload(pinned_bytes.clone(), "etag-pinned");
    let installed_pinned = entry(
        &pinned_bytes,
        "vulkan-support",
        "1.0.0",
        M3ComponentChannel::Pinned,
        1_000,
        Some("known issue with pre-2020 AMD drivers"),
    );
    hub.install_component(
        &M3InstallComponentRequest {
            entry: installed_pinned.clone(),
        },
        &context,
    )
    .await
    .expect("install pinned vulkan-support");

    // A newer stable mlx-runtime and a newer *pinned* vulkan-support both
    // exist in the registry.
    let newer_stable_bytes = payload(2_200, 3);
    let newer_stable = entry(
        &newer_stable_bytes,
        "mlx-runtime",
        "0.6.0",
        M3ComponentChannel::Stable,
        2_000,
        None,
    );
    let newer_pinned_bytes = payload(2_300, 4);
    let newer_pinned = entry(
        &newer_pinned_bytes,
        "vulkan-support",
        "2.0.0",
        M3ComponentChannel::Pinned,
        2_000,
        None,
    );
    let registry = Arc::new(
        StaticM3ComponentSource::new(
            "test-registry",
            vec![
                installed_stable,
                newer_stable,
                installed_pinned,
                newer_pinned,
            ],
        )
        .expect("static component registry"),
    );
    hub.replace_sources(vec![registry])
        .expect("replace sources");

    let checks = hub.check_updates(&context).await.expect("check updates");
    let mlx_check = checks
        .iter()
        .find(|check| check.component_id == "mlx-runtime")
        .expect("mlx-runtime check");
    assert!(mlx_check.update_available);
    assert_eq!(
        mlx_check
            .latest_available
            .as_ref()
            .expect("latest stable entry")
            .version,
        "0.6.0"
    );

    let vulkan_check = checks
        .iter()
        .find(|check| check.component_id == "vulkan-support")
        .expect("vulkan-support check");
    assert!(!vulkan_check.update_available);
    assert!(vulkan_check.latest_available.is_none());
}

#[test]
fn component_catalog_entries_reject_blank_compatibility_notes() {
    let bytes = payload(100, 5);
    let mut bad_entry = entry(
        &bytes,
        "projector-clip",
        "1.0.0",
        M3ComponentChannel::Beta,
        1_000,
        None,
    );
    bad_entry.compatibility_note = Some("   ".to_string());
    assert!(matches!(
        bad_entry.validate(),
        Err(M3HubError::Invalid { .. })
    ));

    assert!(matches!(
        StaticM3ComponentSource::new("test-registry", vec![bad_entry]),
        Err(M3HubError::Invalid { .. })
    ));
}

// An installed component whose file is missing or damaged.

/// Downloads `bytes` as a version of `component_id`, and returns where its file is.
async fn install(
    hub: &M3ComponentHub,
    download: &MutableDownload,
    component_id: &str,
    version: &str,
    bytes: &[u8],
) -> PathBuf {
    download.set_payload(bytes.to_vec(), &format!("etag-{component_id}-{version}"));
    let view = hub
        .install_component(
            &M3InstallComponentRequest {
                entry: entry(
                    bytes,
                    component_id,
                    version,
                    M3ComponentChannel::Stable,
                    1_000,
                    None,
                ),
            },
            &M3OperationContext::default(),
        )
        .await
        .expect("install");
    view.versions
        .into_iter()
        .find(|version| version.active)
        .expect("active version")
        .artifact_path
}

/// Version and state of the file, for every version of every component.
fn file_states(hub: &M3ComponentHub) -> Vec<(String, String, M3InstalledFileState)> {
    hub.list_installed()
        .expect("list the components")
        .into_iter()
        .flat_map(|component| {
            let id = component.component_id;
            component
                .versions
                .into_iter()
                .map(move |version| (id.clone(), version.version, version.file_state))
        })
        .collect()
}

fn state_of(
    id: &str,
    version: &str,
    state: M3InstalledFileState,
) -> (String, String, M3InstalledFileState) {
    (id.to_string(), version.to_string(), state)
}

/// Every file of the hub's own record with its content.
fn record(root: &std::path::Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fs::read_dir(root.join("state"))
        .expect("state")
        .map(|entry| entry.expect("state entry").path())
        .map(|path| (path.clone(), fs::read(path).expect("state file")))
        .collect()
}

fn version_key(hub: &M3ComponentHub, component_id: &str, version: &str) -> String {
    hub.list_installed()
        .expect("list the components")
        .into_iter()
        .filter(|component| component.component_id == component_id)
        .flat_map(|component| component.versions)
        .find(|candidate| candidate.version == version)
        .expect("installed version")
        .version_key
}

async fn remove(hub: &M3ComponentHub, component_id: &str, version: &str) -> M3HubResult<PathBuf> {
    hub.remove_broken_component_version(
        &M3RemoveComponentVersionRequest {
            component_id: component_id.to_string(),
            version_key: version_key(hub, component_id, version),
        },
        &M3OperationContext::default(),
    )
    .await
}

/// One byte of a file changed, as a failing disk does it.
fn flip_a_byte(path: &std::path::Path) {
    let mut bytes = fs::read(path).expect("read the file");
    bytes[10] ^= 0xFF;
    fs::write(path, bytes).expect("write the file");
}

/// The app builds this hub while it starts and ends if that fails.
#[tokio::test]
async fn the_hub_opens_and_says_which_files_are_missing_or_damaged() {
    use M3InstalledFileState::{Damaged, Missing, Ready};
    let directory = TestDirectory::new("broken-files");
    let download = Arc::new(MutableDownload::new(Vec::new(), "none"));
    let hub = make_hub(&directory.0, download.clone());
    let no_file = install(&hub, &download, "a-no-file", "1", &payload(2_000, 1)).await;
    let no_folder = install(&hub, &download, "b-no-folder", "1", &payload(2_000, 2)).await;
    let short = install(&hub, &download, "c-short", "1", &payload(2_000, 3)).await;
    let a_folder = install(&hub, &download, "d-a-folder", "1", &payload(2_000, 4)).await;
    let good = install(&hub, &download, "e-good", "1", &payload(2_000, 5)).await;
    drop(hub);
    fs::remove_file(&no_file).unwrap();
    fs::remove_dir_all(no_folder.ancestors().nth(2).unwrap()).unwrap();
    fs::write(&short, b"cut off").unwrap();
    fs::remove_file(&a_folder).unwrap();
    fs::create_dir(&a_folder).unwrap();
    let before = record(&directory.0);

    let hub = make_hub(&directory.0, download.clone());
    assert_eq!(
        file_states(&hub),
        [
            state_of("a-no-file", "1", Missing),
            state_of("b-no-folder", "1", Missing),
            state_of("c-short", "1", Damaged),
            state_of("d-a-folder", "1", Damaged),
            state_of("e-good", "1", Ready),
        ]
    );
    assert_eq!(record(&directory.0), before, "opening changes no record");
    assert_eq!(
        hub.check_component_file("a-no-file", &no_file).unwrap(),
        Missing
    );
    assert_eq!(
        hub.check_component_file("c-short", &short).unwrap(),
        Damaged
    );
    assert_eq!(hub.check_component_file("e-good", &good).unwrap(), Ready);
    assert!(hub
        .check_updates(&M3OperationContext::default())
        .await
        .is_ok());

    // Only what is broken says how to get it back.
    for component in hub.list_installed().unwrap() {
        let version = &component.versions[0];
        assert_eq!(version.reinstall.is_none(), version.file_state == Ready);
    }
}

#[tokio::test]
async fn a_broken_version_is_downloaded_and_installed_again() {
    let directory = TestDirectory::new("install-again");
    let download = Arc::new(MutableDownload::new(Vec::new(), "none"));
    let hub = make_hub(&directory.0, download.clone());
    let other = install(&hub, &download, "other", "1", &payload(3_000, 9)).await;
    let bytes = payload(100_000, 1);
    let file = install(&hub, &download, "tool", "1", &bytes).await;
    let folder = file.parent().unwrap().to_path_buf();
    drop(hub);

    let breakages: [&dyn Fn(); 4] = [
        &|| fs::remove_file(&file).unwrap(),
        &|| fs::remove_dir_all(folder.parent().unwrap()).unwrap(),
        &|| fs::write(&file, b"cut off").unwrap(),
        &|| flip_a_byte(&file),
    ];
    for break_it in breakages {
        break_it();
        let hub = make_hub(&directory.0, download.clone());
        let downloads = download.offsets().len();
        let installed = install(&hub, &download, "tool", "1", &bytes).await;
        assert!(
            download.offsets().len() > downloads,
            "nothing was downloaded"
        );
        assert_eq!(
            installed, file,
            "what started the old file finds the new one"
        );
        assert_eq!(fs::read(&file).unwrap(), bytes);
        assert_eq!(
            hub.check_component_file("tool", &file).unwrap(),
            M3InstalledFileState::Ready
        );
        assert_eq!(fs::read(&other).unwrap(), payload(3_000, 9));
        assert_eq!(file_states(&hub).len(), 2);
    }
}

/// What a broken version says about itself is enough to install it, also when no
/// catalog lists it any more.
#[tokio::test]
async fn a_broken_version_brings_what_is_needed_to_install_it() {
    let directory = TestDirectory::new("reinstall-entry");
    let download = Arc::new(MutableDownload::new(Vec::new(), "none"));
    let hub = make_hub(&directory.0, download.clone());
    let file = install(&hub, &download, "tool", "1", &payload(5_000, 1)).await;
    fs::remove_file(&file).unwrap();
    let broken = hub.list_installed().unwrap().remove(0).versions.remove(0);
    let repaired = hub
        .install_component(
            &M3InstallComponentRequest {
                entry: broken.reinstall.expect("the entry of the broken version"),
            },
            &M3OperationContext::default(),
        )
        .await
        .expect("install again");
    assert_eq!(repaired.versions.len(), 1);
    assert_eq!(repaired.versions[0].version_key, broken.version_key);
    assert_eq!(repaired.versions[0].file_state, M3InstalledFileState::Ready);
}

/// The size is right, so only reading the file tells.
#[tokio::test]
async fn a_file_with_another_digest_is_not_started_and_shown_as_damaged_from_then_on() {
    use M3InstalledFileState::{Damaged, Ready};
    let directory = TestDirectory::new("digest");
    let download = Arc::new(MutableDownload::new(Vec::new(), "none"));
    let hub = make_hub(&directory.0, download.clone());
    let old = install(&hub, &download, "tool", "1", &payload(4_000, 1)).await;
    let new = install(&hub, &download, "tool", "2", &payload(4_000, 2)).await;
    flip_a_byte(&old);
    flip_a_byte(&new);

    assert_eq!(hub.check_component_file("tool", &new).unwrap(), Damaged);
    assert!(file_states(&hub).contains(&state_of("tool", "2", Damaged)));
    assert!(hub
        .activate_component_version(
            &M3ActivateComponentVersionRequest {
                component_id: "tool".to_string(),
                version_key: version_key(&hub, "tool", "1"),
            },
            &M3OperationContext::default(),
        )
        .await
        .is_err());

    install(&hub, &download, "tool", "2", &payload(4_000, 2)).await;
    assert!(file_states(&hub).contains(&state_of("tool", "2", Ready)));
    assert_eq!(hub.check_component_file("tool", &new).unwrap(), Ready);

    // A file that no record knows cannot be checked.
    let stray = directory.0.join("stray");
    fs::write(&stray, b"program").unwrap();
    assert_eq!(hub.check_component_file("tool", &stray).unwrap(), Damaged);
}

#[tokio::test]
async fn only_a_broken_version_is_removed_and_the_others_stay() {
    use M3InstalledFileState::Ready;
    let directory = TestDirectory::new("remove-broken");
    let download = Arc::new(MutableDownload::new(Vec::new(), "none"));
    let hub = make_hub(&directory.0, download.clone());
    install(&hub, &download, "other", "1", &payload(3_000, 9)).await;
    let first = install(&hub, &download, "tool", "1", &payload(3_000, 1)).await;
    let second = install(&hub, &download, "tool", "2", &payload(3_000, 2)).await;
    let third = install(&hub, &download, "tool", "3", &payload(3_000, 3)).await;
    fs::remove_file(&second).unwrap();
    fs::write(&third, b"cut off").unwrap();

    assert!(matches!(
        remove(&hub, "tool", "1").await,
        Err(M3HubError::Conflict(_))
    ));
    assert!(first.is_file());

    // The active one goes. Version 2 is newer than 1, and broken too.
    assert_eq!(remove(&hub, "tool", "3").await.unwrap(), third);
    let active = |hub: &M3ComponentHub| {
        let installed = hub.list_installed().unwrap();
        let tool = installed.iter().find(|one| one.component_id == "tool")?;
        let active = tool.versions.iter().find(|version| version.active)?;
        Some(active.version.clone())
    };
    assert_eq!(active(&hub).as_deref(), Some("1"));
    assert!(!third.parent().unwrap().exists());

    remove(&hub, "tool", "2").await.unwrap();
    fs::remove_file(&first).unwrap();
    remove(&hub, "tool", "1").await.unwrap();
    assert!(!first.ancestors().nth(2).unwrap().exists());

    let hub = make_hub(&directory.0, download.clone());
    assert_eq!(file_states(&hub), [state_of("other", "1", Ready)]);
    install(&hub, &download, "tool", "1", &payload(3_000, 1)).await;
    assert_eq!(active(&hub).as_deref(), Some("1"));
}

/// Somebody who moved a large file to another disk and left a link keeps the file.
#[cfg(unix)]
#[tokio::test]
async fn a_link_in_place_of_the_file_is_replaced_and_not_followed() {
    let directory = TestDirectory::new("link");
    let download = Arc::new(MutableDownload::new(Vec::new(), "none"));
    let hub = make_hub(&directory.0, download.clone());
    let bytes = payload(3_000, 1);
    let file = install(&hub, &download, "tool", "1", &bytes).await;
    let moved = directory.0.join("moved.bin");
    fs::rename(&file, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &file).unwrap();
    assert_eq!(
        file_states(&hub),
        [state_of("tool", "1", M3InstalledFileState::Damaged)]
    );
    install(&hub, &download, "other", "1", &payload(3_000, 2)).await;
    install(&hub, &download, "tool", "1", &bytes).await;
    assert!(fs::symlink_metadata(&file).unwrap().is_file());
    assert_eq!(fs::read(&moved).unwrap(), bytes);
}

/// Three versions are kept to go back to. One without its file is none of them.
#[tokio::test]
async fn a_broken_version_does_not_push_out_a_good_one() {
    let directory = TestDirectory::new("retention-broken");
    let download = Arc::new(MutableDownload::new(Vec::new(), "none"));
    let hub = make_hub(&directory.0, download.clone());
    for version in 1..=2u8 {
        let bytes = payload(3_000, version);
        install(&hub, &download, "tool", &version.to_string(), &bytes).await;
    }
    let third = install(&hub, &download, "tool", "3", &payload(3_000, 3)).await;
    fs::remove_dir_all(third.parent().unwrap()).unwrap();
    install(&hub, &download, "tool", "4", &payload(3_000, 4)).await;
    let mut kept: Vec<_> = file_states(&hub)
        .into_iter()
        .map(|(_, version, state)| (version, state))
        .collect();
    kept.sort_by(|left, right| left.0.cmp(&right.0));
    let ready = |version: &str| (version.to_string(), M3InstalledFileState::Ready);
    assert_eq!(kept, [ready("1"), ready("2"), ready("4")]);
}

/// A missing file is not a damaged record. The record is as strict as it was, and
/// an older one never takes the place of one that cannot be read.
#[tokio::test]
async fn a_damaged_record_is_still_an_error() {
    let directory = TestDirectory::new("damaged-record");
    let download = Arc::new(MutableDownload::new(Vec::new(), "none"));
    let hub = make_hub(&directory.0, download.clone());
    install(&hub, &download, "first", "1", &payload(3_000, 1)).await;
    install(&hub, &download, "second", "1", &payload(3_000, 2)).await;
    drop(hub);
    let open = || {
        M3ComponentHub::new(
            &directory.0,
            test_config(),
            M3ComponentHubDependencies {
                clock: Arc::new(FixedClock::new(10_000)),
                download: download.clone(),
                sources: Vec::new(),
            },
        )
        .map(|_| ())
    };
    let (latest, bytes) = record(&directory.0).pop_last().expect("latest record");
    assert!(record(&directory.0).len() > 1, "there is an older record");

    flip_a_byte(&latest);
    assert!(matches!(open(), Err(M3HubError::State(_))));
    fs::write(&latest, &bytes[..bytes.len() / 2]).unwrap();
    assert!(matches!(open(), Err(M3HubError::State(_))));
    fs::remove_file(&latest).unwrap();

    // A record that is whole, but names a file outside the hub.
    let text = String::from_utf8(bytes.clone()).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let path = &mut value["components"][0]["versions"][0]["artifactRelativePath"];
    *path = serde_json::json!("../../../etc/passwd");
    let forged = serde_json::to_vec(&value).unwrap();
    let forged_path = latest.with_file_name(format!(
        "hub-state-{:020}-{}.json",
        value["generation"].as_u64().unwrap(),
        &sha256(&forged)[..16]
    ));
    fs::write(&forged_path, forged).unwrap();
    assert!(matches!(open(), Err(M3HubError::State(_))));
    fs::remove_file(&forged_path).unwrap();

    fs::write(&latest, bytes).unwrap();
    open().expect("the untouched record");
}

/// App 1.14.0 refuses a record with a field it does not know, and ends.
#[tokio::test]
async fn the_record_has_the_fields_that_older_apps_know() {
    let directory = TestDirectory::new("record-fields");
    let download = Arc::new(MutableDownload::new(Vec::new(), "none"));
    let hub = make_hub(&directory.0, download.clone());
    let file = install(&hub, &download, "tool", "1", &payload(3_000, 1)).await;
    install(&hub, &download, "tool", "2", &payload(3_000, 2)).await;
    fs::remove_file(&file).unwrap();
    remove(&hub, "tool", "1").await.unwrap();
    let (_, bytes) = record(&directory.0).pop_last().expect("latest record");
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let keys = |value: &serde_json::Value| {
        let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    };
    assert_eq!(value["stateVersion"], 1);
    assert_eq!(
        keys(&value),
        ["components", "generation", "stateVersion", "updatedAtMs"]
    );
    let component = &value["components"][0];
    assert_eq!(
        keys(component),
        ["activeVersionKey", "assetKey", "componentId", "versions"]
    );
    assert_eq!(
        keys(&component["versions"][0]),
        [
            "artifactRelativePath",
            "entry",
            "installedAtMs",
            "versionKey"
        ]
    );
}
