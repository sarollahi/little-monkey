use super::*;
use crate::m3_production::{
    component_registry_entries, merge_component_registry_entries,
    replace_component_registry_entries, verify_published_component_signature,
};
use crate::m3_runtime_hub::{
    M3ComponentChannel, M3ComponentHub, M3ComponentHubDependencies, M3HubConfig,
    ReqwestM3DownloadTransport, SystemM3Clock,
};
use std::path::PathBuf;
use std::sync::Arc;
use StudioToolOfferState::{Install, Installed, Update};

const FACE_SWAP: &str = "face-swap-ghost-3_256";

/// The two catalogs of Face Swap as they were published, signatures included.
/// Neither says when: both have the date `0`.
fn first_catalog() -> Vec<M3ComponentCatalogEntry> {
    serde_json::from_str(include_str!(
        "../../../fixtures/studio-tools/face-swap-catalog-2026-12-29.json"
    ))
    .unwrap()
}

fn second_catalog() -> Vec<M3ComponentCatalogEntry> {
    serde_json::from_str(include_str!(
        "../../../fixtures/studio-tools/face-swap-catalog-2027-01-01.json"
    ))
    .unwrap()
}

struct Hub(PathBuf, M3ComponentHub);

impl Hub {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("lm-tool-versions-{}", uuid::Uuid::new_v4()));
        let hub = M3ComponentHub::new(
            &root,
            M3HubConfig::default(),
            M3ComponentHubDependencies {
                clock: Arc::new(SystemM3Clock),
                download: Arc::new(ReqwestM3DownloadTransport::new().unwrap()),
                sources: Vec::new(),
            },
        )
        .unwrap();
        Self(root, hub)
    }

    fn receives(&self, catalog: Vec<M3ComponentCatalogEntry>) {
        merge_component_registry_entries(&self.1, catalog).unwrap();
    }

    fn held(&self) -> Vec<M3ComponentCatalogEntry> {
        component_registry_entries(&self.0).unwrap()
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn on_linux(entries: Vec<M3ComponentCatalogEntry>) -> Vec<M3ComponentCatalogEntry> {
    let mut entries = entries;
    entries.retain(|entry| entry.metadata["targetOs"] == "linux");
    entries
}

fn versions(entries: &[M3ComponentCatalogEntry]) -> Vec<String> {
    let mut versions: Vec<_> = entries.iter().map(|entry| entry.version.clone()).collect();
    versions.sort();
    versions
}

/// A tool of somebody else, in a catalog that the user imported.
fn tool(version: &str, url: &str, published_at_ms: u64) -> M3ComponentCatalogEntry {
    M3ComponentCatalogEntry {
        schema_version: 1,
        source_id: "local".to_string(),
        component_id: "upscaler".to_string(),
        kind: M3ComponentKind::StudioTool,
        display_name: "Upscaler".to_string(),
        accelerator: None,
        version: version.to_string(),
        channel: M3ComponentChannel::Stable,
        download_url: url.to_string(),
        sha256: version.chars().next().unwrap().to_string().repeat(64),
        size_bytes: 1024,
        published_at_ms,
        compatibility_note: None,
        metadata: Default::default(),
    }
}

/// Studio's library and the hub's record after `entry` was installed.
fn installed(entry: &M3ComponentCatalogEntry) -> (Vec<StudioTool>, Vec<M3InstalledComponentView>) {
    let path = std::env::temp_dir()
        .join(&entry.component_id)
        .join(&entry.version);
    let library = vec![StudioTool {
        id: entry.component_id.clone(),
        name: entry.display_name.clone(),
        path: path.to_string_lossy().to_string(),
        version: Some(entry.version.clone()),
        managed: true,
    }];
    let key = entry.version_key();
    let hub = vec![M3InstalledComponentView {
        component_id: entry.component_id.clone(),
        kind: entry.kind,
        display_name: entry.display_name.clone(),
        accelerator: None,
        channel: entry.channel,
        active_version_key: key.clone(),
        versions: vec![M3InstalledComponentVersionView {
            version_key: key,
            version: entry.version.clone(),
            channel: entry.channel,
            sha256: entry.sha256.clone(),
            size_bytes: entry.size_bytes,
            source_url: entry.download_url.clone(),
            artifact_path: path,
            installed_at_ms: 1,
            published_at_ms: entry.published_at_ms,
            active: true,
            compatibility_note: None,
        }],
    }];
    (library, hub)
}

/// What the rows say: version, state and, where it is shown, the publisher.
fn rows(
    entries: Vec<M3ComponentCatalogEntry>,
    (library, hub): (Vec<StudioTool>, Vec<M3InstalledComponentView>),
) -> Vec<(String, StudioToolOfferState, Option<String>)> {
    offers(entries, &library, &hub)
        .into_iter()
        .map(|offer| (offer.entry.version, offer.state, offer.publisher))
        .collect()
}

#[test]
fn the_fixtures_are_the_published_catalogs() {
    for entry in first_catalog().iter().chain(&second_catalog()) {
        verify_published_component_signature(entry).unwrap();
        assert_eq!(entry.component_id, FACE_SWAP);
        assert_eq!(entry.published_at_ms, 0);
        entry.validate().unwrap();
    }
}

/// What the hub installs, Studio's library must take. Otherwise a tool is refused
/// after its whole download, as Face Swap was for versions of 65 to 67 characters.
#[test]
fn every_published_version_can_be_added_to_the_library() {
    for entry in first_catalog().into_iter().chain(second_catalog()) {
        crate::studio_tools::validate_tool(&StudioTool {
            id: entry.component_id,
            name: entry.display_name,
            path: std::env::temp_dir().to_string_lossy().into_owned(),
            version: Some(entry.version),
            managed: true,
        })
        .unwrap();
    }
}

/// App 1.14.0 reads the registry while it starts, and a date of `0` ends it.
#[test]
fn a_missing_date_is_stored_so_that_older_apps_can_read_it() {
    let hub = Hub::new();
    hub.receives(second_catalog());
    assert_eq!(hub.held().len(), 3);
    for entry in hub.held() {
        assert!(entry.published_at_ms > 0);
        assert_eq!(entry.published_at(), None);
    }
    for offer in offers(hub.held(), &[], &[]) {
        assert_eq!(offer.published_at_ms, None);
    }
}

#[test]
fn the_second_catalog_replaces_the_first_on_every_system() {
    let hub = Hub::new();
    hub.receives(first_catalog());
    assert_eq!(versions(&hub.held()), versions(&first_catalog()));
    hub.receives(second_catalog());
    assert_eq!(versions(&hub.held()), versions(&second_catalog()));
    // Studio asks for the catalog every time the tools are opened.
    hub.receives(second_catalog());
    assert_eq!(versions(&hub.held()), versions(&second_catalog()));
}

#[test]
fn a_registry_that_holds_both_is_put_right_by_the_next_catalog() {
    let hub = Hub::new();
    let both = [first_catalog(), second_catalog()].concat();
    replace_component_registry_entries(&hub.1, both).unwrap();
    hub.receives(second_catalog());
    assert_eq!(versions(&hub.held()), versions(&second_catalog()));
}

#[test]
fn a_tool_is_installed_then_updated_then_up_to_date() {
    let old = on_linux(first_catalog()).remove(0);
    let new = on_linux(second_catalog()).remove(0);
    let row = |state| vec![(new.version.clone(), state, None)];
    let offered = || vec![new.clone()];
    assert_eq!(rows(offered(), Default::default()), row(Install));
    assert_eq!(rows(offered(), installed(&old)), row(Update));
    assert_eq!(rows(offered(), installed(&new)), row(Installed));

    // Removed from Studio. The hub still has the files, which Install uses.
    let (_, hub) = installed(&new);
    assert_eq!(rows(offered(), (Vec::new(), hub)), row(Install));
}

/// The state is about what Studio starts. Settings can make another version the
/// active one without that changing.
#[test]
fn a_version_that_only_the_hub_activated_is_still_an_update() {
    let old = on_linux(first_catalog()).remove(0);
    let new = on_linux(second_catalog()).remove(0);
    let (library, mut hub) = installed(&old);
    let (_, newer) = installed(&new);
    hub[0].versions[0].active = false;
    hub[0].versions.extend(newer[0].versions.clone());
    hub[0].active_version_key = newer[0].active_version_key.clone();
    assert_eq!(
        rows(vec![new.clone()], (library, hub)),
        vec![(new.version, Update, None)]
    );
}

/// Nothing tells which of the two is newer when one catalog lists both. It must
/// not be the old one that is offered as an update.
#[test]
fn between_versions_without_dates_the_installed_one_is_shown() {
    let both = || on_linux([first_catalog(), second_catalog()].concat());
    for entry in both() {
        let expected = vec![(entry.version.clone(), Installed, None)];
        assert_eq!(rows(both(), installed(&entry)), expected);
        let reversed = both().into_iter().rev().collect();
        assert_eq!(rows(reversed, installed(&entry)), expected);
    }
    assert_eq!(rows(both(), Default::default()).len(), 1);
}

#[test]
fn dates_decide_when_both_versions_have_one() {
    let old = tool("1.0.0", "https://tools.example/1.0.0", 1_000);
    let new = tool("2.0.0", "https://tools.example/2.0.0", 2_000);
    let undated = tool("3.0.0", "https://tools.example/3.0.0", 0);
    let after = |held: &M3ComponentCatalogEntry, arriving: &M3ComponentCatalogEntry| {
        let mut registry = vec![held.clone()];
        drop_superseded(&mut registry, std::slice::from_ref(arriving));
        registry.len()
    };
    assert_eq!(after(&old, &new), 0);
    assert_eq!(after(&new, &old), 1, "an old file takes no update back");
    assert_eq!(after(&undated, &new), 0);
    assert_eq!(after(&new, &undated), 0, "a missing date blocks no update");

    // One catalog may list several versions.
    let listed = vec![new.clone(), old.clone()];
    assert_eq!(
        rows(listed, installed(&old)),
        vec![("2.0.0".to_string(), Update, None)]
    );
}

/// A company's own build of a tool that we publish as well: our catalog arrives
/// every time the tools are opened, and must neither remove that build nor offer
/// ours as its update.
#[test]
fn a_tool_of_another_publisher_keeps_its_own_row() {
    let ours = on_linux(second_catalog()).remove(0);
    let theirs = M3ComponentCatalogEntry {
        version: "company-7".to_string(),
        download_url: "https://tools.company.example/face-swap-7".to_string(),
        sha256: "c".repeat(64),
        ..ours.clone()
    };
    let hub = Hub::new();
    hub.receives(vec![theirs.clone()]);
    hub.receives(first_catalog());
    hub.receives(second_catalog());
    assert_eq!(
        rows(on_linux(hub.held()), installed(&theirs)),
        vec![
            (
                ours.version,
                Install,
                Some("github.com/sarollahi/little-monkey".to_string())
            ),
            (
                theirs.version,
                Installed,
                Some("tools.company.example".to_string())
            ),
        ]
    );
}

#[test]
fn a_catalog_says_nothing_about_tools_it_does_not_list() {
    let hub = Hub::new();
    hub.receives(vec![tool("1.0.0", "https://tools.example/1.0.0", 0)]);
    hub.receives(second_catalog());
    assert_eq!(hub.held().len(), 1 + second_catalog().len());
}

#[test]
fn the_versions_of_a_runtime_stay_in_the_registry() {
    let runtime = |kind, version: &str| M3ComponentCatalogEntry {
        component_id: "runtime".to_string(),
        kind,
        ..tool(version, "https://github.com/sarollahi/little-monkey/x", 0)
    };
    for kind in [M3ComponentKind::LlamaCppServer, M3ComponentKind::MlxRuntime] {
        let hub = Hub::new();
        hub.receives(vec![runtime(kind, "1.0.0")]);
        hub.receives(vec![runtime(kind, "2.0.0")]);
        hub.receives(second_catalog());
        assert_eq!(hub.held().len(), 2 + second_catalog().len());
        assert!(offers(hub.held(), &[], &[])
            .iter()
            .all(|offer| offer.entry.component_id == FACE_SWAP));
    }
}
