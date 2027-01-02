//! Which version of a Studio tool is the current one.
//!
//! The component registry keeps every version it has seen. For a runtime that
//! is the point: going back to the one that worked is a choice. A Studio tool
//! is offered as one row, so somebody has to say which version that row is.
//!
//! The date an entry carries cannot do it alone, because a catalog may have none:
//! the first two of Face Swap do not. What the app does know is which catalog
//! arrived last, and only while it adopts one. So that is when the older versions
//! leave the registry ([`drop_superseded`]), and [`offers`] only has to choose
//! between what is left.

use super::StudioTool;
use crate::m3_runtime_hub::{
    M3ComponentCatalogEntry, M3ComponentHub, M3ComponentKind, M3HubResult,
    M3InstalledComponentVersionView, M3InstalledComponentView, M3InstalledFileState,
    M3OperationContext, M3RemoveComponentVersionRequest,
};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use url::Url;

/// Who publishes an entry, by where its file is: the repository on GitHub, the
/// host anywhere else. `source_id` cannot say it, because the registry writes
/// its own over the publisher's.
fn publisher(download_url: &str) -> String {
    let Ok(url) = Url::parse(download_url) else {
        return download_url.to_string();
    };
    let host = url.host_str().unwrap_or_default();
    if host != "github.com" {
        return host.to_string();
    }
    let repository: Vec<_> = url.path_segments().into_iter().flatten().take(2).collect();
    format!("{host}/{}", repository.join("/")).to_lowercase()
}

/// What two entries share when one can take the other's place: the tool, the
/// computer it was built for, and the publisher. A catalog lists one entry per
/// system, and a company's own build of a tool is not an old version of ours.
fn place(entry: &M3ComponentCatalogEntry) -> [String; 4] {
    let target = |key: &str| entry.metadata.get(key).cloned().unwrap_or_default();
    [
        entry.component_id.clone(),
        target("targetOs"),
        target("targetArch"),
        publisher(&entry.download_url),
    ]
}

/// Removes the versions of Studio tools that an arriving catalog replaces.
///
/// The catalog that arrives is its publisher's latest word. Only an entry with a
/// later date than the arriving one stays, so that importing an old file does
/// not take an update back. Where either has no date, arriving later is all
/// there is to go by. Runtimes are never touched.
pub(crate) fn drop_superseded(
    held: &mut Vec<M3ComponentCatalogEntry>,
    arriving: &[M3ComponentCatalogEntry],
) {
    let mut replaced_up_to: BTreeMap<[String; 4], u64> = BTreeMap::new();
    for entry in arriving.iter().filter(|entry| is_tool(entry)) {
        let date = entry.published_at().unwrap_or(u64::MAX);
        let latest = replaced_up_to.entry(place(entry)).or_default();
        *latest = date.max(*latest);
    }
    held.retain(|entry| {
        !is_tool(entry)
            || replaced_up_to
                .get(&place(entry))
                .is_none_or(|date| entry.published_at() > Some(*date))
    });
}

fn is_tool(entry: &M3ComponentCatalogEntry) -> bool {
    entry.kind == M3ComponentKind::StudioTool
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioToolOfferState {
    Install,
    Update,
    Installed,
    /// This version is installed, but its file is missing or damaged.
    Reinstall,
}

/// One row of Studio's list of available tools.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioToolOffer {
    pub entry: M3ComponentCatalogEntry,
    pub state: StudioToolOfferState,
    /// When this version was published, if its publisher said so.
    pub published_at_ms: Option<u64>,
    /// Only set when several publishers offer this tool, which then are rows
    /// with the same name.
    pub publisher: Option<String>,
}

/// One row per tool and publisher, for the newest version.
///
/// `entries` are the ones that run on this computer. `library` is what Studio
/// starts, and decides what counts as installed: the hub keeps the files of a
/// tool that was removed from it.
pub(crate) fn offers(
    entries: Vec<M3ComponentCatalogEntry>,
    library: &[StudioTool],
    installed: &[M3InstalledComponentView],
) -> Vec<StudioToolOffer> {
    let mut rows: BTreeMap<(String, String), Vec<StudioToolOffer>> = BTreeMap::new();
    for entry in entries.into_iter().filter(is_tool) {
        let row = (entry.component_id.clone(), publisher(&entry.download_url));
        let state = state_of(&entry, library, installed);
        rows.entry(row).or_default().push(StudioToolOffer {
            published_at_ms: entry.published_at(),
            entry,
            state,
            publisher: None,
        });
    }
    let publishers_of = rows.keys().fold(BTreeMap::new(), |mut count, (id, _)| {
        *count.entry(id.clone()).or_insert(0) += 1;
        count
    });
    rows.into_iter()
        .filter_map(|((id, publisher), versions)| {
            // A single catalog can list several versions without dates. The
            // installed one then wins, because the other answer could offer an
            // old version as an update.
            let newest = versions.into_iter().max_by_key(|offer| {
                (
                    offer.published_at_ms,
                    matches!(
                        offer.state,
                        StudioToolOfferState::Installed | StudioToolOfferState::Reinstall
                    ),
                )
            })?;
            Some(StudioToolOffer {
                publisher: (publishers_of[&id] > 1).then_some(publisher),
                ..newest
            })
        })
        .collect()
}

fn state_of(
    entry: &M3ComponentCatalogEntry,
    library: &[StudioTool],
    installed: &[M3InstalledComponentView],
) -> StudioToolOfferState {
    let Some(tool) = library.iter().find(|tool| tool.id == entry.component_id) else {
        return StudioToolOfferState::Install;
    };
    match installed_version(tool, installed) {
        Some(version) if version.version == entry.version && version.sha256 == entry.sha256 => {
            match version.file_state {
                M3InstalledFileState::Ready => StudioToolOfferState::Installed,
                _ => StudioToolOfferState::Reinstall,
            }
        }
        // Another publisher's tool would replace the installed one rather than
        // bring it up to date.
        Some(version) if publisher(&version.source_url) != publisher(&entry.download_url) => {
            StudioToolOfferState::Install
        }
        // The hub does not have the version that Studio starts.
        None if tool.version.as_deref() == Some(entry.version.as_str()) => {
            StudioToolOfferState::Reinstall
        }
        _ => StudioToolOfferState::Update,
    }
}

/// The version Studio starts, which is not always the active one: Settings can
/// activate another without Studio's library following.
fn installed_version<'a>(
    tool: &StudioTool,
    installed: &'a [M3InstalledComponentView],
) -> Option<&'a M3InstalledComponentVersionView> {
    installed
        .iter()
        .filter(|component| component.component_id == tool.id)
        .flat_map(|component| &component.versions)
        .find(|version| version.artifact_path == Path::new(&tool.path))
}

/// Removes the version that Studio starts from the hub, if its file is missing or
/// damaged. Otherwise the hub keeps it.
pub(crate) async fn remove_broken_version(
    hub: &M3ComponentHub,
    tool: &StudioTool,
) -> M3HubResult<()> {
    let installed = hub.list_installed()?;
    let Some(version) = installed_version(tool, &installed)
        .filter(|version| version.file_state != M3InstalledFileState::Ready)
    else {
        return Ok(());
    };
    hub.remove_broken_component_version(
        &M3RemoveComponentVersionRequest {
            component_id: tool.id.clone(),
            version_key: version.version_key.clone(),
        },
        &M3OperationContext::new(10_000),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
