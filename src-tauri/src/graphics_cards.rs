//! Which graphics cards a local model may use.
//!
//! The engine itself says which cards it can reach: `llama-server
//! --list-devices` prints one line per card, with the name `--device` takes and
//! the card's own memory. Asking it, rather than `nvidia-smi`, is what makes the
//! names, their order and AMD and Intel cards right — the position in
//! `--tensor-split` is the position in `--device`, not a number another tool
//! gave the same card.
//!
//! Nothing changes until someone chooses. The standard engine for Linux and
//! Windows runs on the processor; a choice switches to
//! [`managed_runtime::LLAMA_GPU`], the same llama.cpp release built for Vulkan.
//! It is a tree of its own so that a graphics driver that fails cannot take the
//! standard engine down with it.

use crate::managed_runtime;
use crate::runtime_adapter::{AcceleratorCapability, AcceleratorDevice, AcceleratorKind};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::Manager;

const CHOICE_FILE: &str = "graphics-cards.json";
/// llama.cpp is built for at most 16 devices and refuses a `--tensor-split`
/// with that many entries.
const MAX_CARDS: usize = 15;
const MAX_SHARE: u32 = 100;
/// Enough for a cold graphics driver; an engine that needs longer is stuck.
const LIST_TIMEOUT: Duration = Duration::from_secs(20);
/// The hardware snapshot is read often and in bursts, and a list costs a
/// process. Free memory older than this is not worth planning with.
const LIST_KEPT_FOR: Duration = Duration::from_secs(10);
const MAX_LIST_BYTES: u64 = 64 * 1024;

/// One card as the engine reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphicsCard {
    /// The engine's own name for it (`Vulkan0`, `CUDA1`): what `--device` takes.
    pub name: String,
    pub description: String,
    pub total_memory_bytes: u64,
    pub free_memory_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChosenCard {
    pub name: String,
    /// Kept beside the name because the engine numbers cards anew when one is
    /// added or removed: `Vulkan1` alone may be another card tomorrow.
    pub description: String,
    /// Part of the model this card gets, relative to the other cards. `None`
    /// on every card leaves it to the engine, which goes by free memory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share: Option<u32>,
}

/// The stored choice. No cards means no choice: the standard engine, as before.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardChoice {
    pub cards: Vec<ChosenCard>,
}

impl CardChoice {
    fn validate(&self) -> Result<(), String> {
        if self.cards.len() > MAX_CARDS {
            return Err(format!("At most {MAX_CARDS} graphics cards can be used"));
        }
        let mut names = HashSet::new();
        for card in &self.cards {
            // The names end up in one comma-separated argument.
            if card.name.is_empty()
                || !card
                    .name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                return Err(format!(
                    "\"{}\" is not the name of a graphics card",
                    card.name
                ));
            }
            if !names.insert(card.name.as_str()) {
                return Err(format!("The graphics card {} was chosen twice", card.name));
            }
            if card
                .share
                .is_some_and(|share| share == 0 || share > MAX_SHARE)
            {
                return Err(format!("A share must be between 1 and {MAX_SHARE}"));
            }
        }
        let with_share = self
            .cards
            .iter()
            .filter(|card| card.share.is_some())
            .count();
        if with_share != 0 && with_share != self.cards.len() {
            return Err("Either every chosen graphics card has a share or none has".to_string());
        }
        Ok(())
    }
}

/// How the next model is started: which engine, and on which cards.
#[derive(Clone, Debug)]
pub struct CardPlacement {
    pub binary: PathBuf,
    pub cards: Vec<GraphicsCard>,
    shares: Option<Vec<u32>>,
}

impl CardPlacement {
    /// `--device` keeps every other card out of it, and its order is the order
    /// `--tensor-split` counts in. Without shares the split is left out on
    /// purpose: the engine then goes by the memory that is free at that moment
    /// and moves layers to the processor when the cards are too small, which it
    /// refuses to do once a split is given.
    pub fn args(&self) -> Vec<String> {
        let names: Vec<&str> = self.cards.iter().map(|card| card.name.as_str()).collect();
        let mut args = vec!["--device".to_string(), names.join(",")];
        if let Some(shares) = self.shares.as_ref().filter(|shares| shares.len() > 1) {
            args.push("--tensor-split".to_string());
            args.push(
                shares
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            );
        }
        args
    }

    #[cfg(test)]
    pub(crate) fn for_test(names: &[&str]) -> Self {
        Self {
            binary: PathBuf::from("/engine"),
            cards: names
                .iter()
                .map(|name| GraphicsCard {
                    name: (*name).to_string(),
                    description: (*name).to_string(),
                    total_memory_bytes: 1,
                    free_memory_bytes: 1,
                })
                .collect(),
            shares: None,
        }
    }

    /// The card pictures are read on. The engine's image part does not follow
    /// `--device`; it takes this from the environment.
    pub fn picture_card(&self) -> &str {
        &self.cards[0].name
    }

    /// The chosen cards as the planner sees hardware, so that context, layers
    /// and reservations are worked out for them and no others. The index of a
    /// device is its position in `--device`.
    fn capability(&self) -> Option<AcceleratorCapability> {
        let kind = kind_of(&self.cards[0].name)?;
        let free_mib = |card: &GraphicsCard| {
            u32::try_from(card.free_memory_bytes / (1024 * 1024))
                .unwrap_or(u32::MAX)
                .max(1)
        };
        Some(AcceleratorCapability {
            kind,
            available: true,
            device_names: self
                .cards
                .iter()
                .map(|card| card.description.clone())
                .collect(),
            total_memory_bytes: Some(self.cards.iter().map(|card| card.total_memory_bytes).sum()),
            available_memory_bytes: Some(
                self.cards.iter().map(|card| card.free_memory_bytes).sum(),
            ),
            devices: self
                .cards
                .iter()
                .enumerate()
                .map(|(index, card)| AcceleratorDevice {
                    index: index as u32,
                    name: card.description.clone(),
                    total_memory_bytes: Some(card.total_memory_bytes),
                    available_memory_bytes: Some(card.free_memory_bytes),
                })
                .collect(),
            chosen_shares: self
                .shares
                .clone()
                .unwrap_or_else(|| self.cards.iter().map(free_mib).collect()),
        })
    }
}

/// The backend a card's name stands for. `None` for Apple's own graphics, whose
/// memory is the computer's and is already in the snapshot, and for backends
/// the planner does not know.
fn kind_of(name: &str) -> Option<AcceleratorKind> {
    if name.starts_with("Vulkan") {
        Some(AcceleratorKind::Vulkan)
    } else if name.starts_with("CUDA") {
        Some(AcceleratorKind::Cuda)
    } else if name.starts_with("ROCm") || name.starts_with("HIP") {
        Some(AcceleratorKind::Rocm)
    } else {
        None
    }
}

/// Reads the lines `  Vulkan0: AMD Radeon RX 7900 XT (20464 MiB, 19800 MiB free)`.
/// Everything else is skipped: drivers print notices of their own. So are
/// devices without memory, which are helpers for the processor and no cards.
fn parse_card_list(output: &str) -> Vec<GraphicsCard> {
    const MIB: u64 = 1024 * 1024;
    let parse = |line: &str| -> Option<GraphicsCard> {
        let (name, rest) = line.trim().split_once(": ")?;
        let (description, memory) = rest.rsplit_once(" (")?;
        let (total, free) = memory.strip_suffix(" MiB free)")?.split_once(" MiB, ")?;
        let total: u64 = total.parse().ok()?;
        let free: u64 = free.parse().ok()?;
        (total > 0 && !name.contains(' ')).then(|| GraphicsCard {
            name: name.to_string(),
            description: description.trim().to_string(),
            total_memory_bytes: total.saturating_mul(MIB),
            free_memory_bytes: free.min(total).saturating_mul(MIB),
        })
    };
    output.lines().filter_map(parse).collect()
}

/// Finds the chosen cards among those that are there. A card that moved to
/// another number is followed by its description; one that is gone is an error,
/// because starting on fewer cards than were chosen would only fail later, and
/// for a reason nobody could read.
fn match_cards(choice: &CardChoice, present: &[GraphicsCard]) -> Result<Vec<GraphicsCard>, String> {
    let same = |card: &GraphicsCard, chosen: &ChosenCard| {
        card.name == chosen.name && card.description == chosen.description
    };
    let mut free: Vec<&GraphicsCard> = present
        .iter()
        .filter(|card| !choice.cards.iter().any(|chosen| same(card, chosen)))
        .collect();
    choice
        .cards
        .iter()
        .map(|chosen| {
            if let Some(card) = present.iter().find(|card| same(card, chosen)) {
                return Ok(card.clone());
            }
            let position = free
                .iter()
                .position(|card| card.description == chosen.description)
                .ok_or_else(|| {
                    format!(
                        "The graphics card \"{}\" that was chosen for models is not available. \
                         Choose again in Settings > Local models.",
                        chosen.description
                    )
                })?;
            Ok(free.remove(position).clone())
        })
        .collect()
}

/// The choice under the names its cards have now, for the panel to tick them.
fn followed(mut choice: CardChoice, found: &[GraphicsCard]) -> CardChoice {
    for (chosen, card) in choice.cards.iter_mut().zip(found) {
        chosen.name.clone_from(&card.name);
    }
    choice
}

fn choice_path() -> Result<PathBuf, String> {
    crate::app_paths::data_dir()
        .map(|directory| directory.join(CHOICE_FILE))
        .ok_or_else(|| "The app's data folder could not be found".to_string())
}

fn read_choice(path: &Path) -> Result<CardChoice, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CardChoice::default())
        }
        Err(error) => return Err(format!("read the chosen graphics cards: {error}")),
    };
    let choice: CardChoice = serde_json::from_slice(&bytes)
        .map_err(|error| format!("read the chosen graphics cards: {error}"))?;
    choice.validate()?;
    Ok(choice)
}

fn write_choice(path: &Path, choice: &CardChoice) -> Result<(), String> {
    choice.validate()?;
    let bytes = serde_json::to_vec_pretty(choice)
        .map_err(|error| format!("store the chosen graphics cards: {error}"))?;
    crate::m4_runtime::atomic_write_private(path, &bytes, true)
}

/// Whether cards were chosen on a system that ships an engine for them.
pub fn engine_wanted() -> bool {
    managed_runtime::runtime_supported_here(&managed_runtime::LLAMA_GPU)
        && choice_path()
            .and_then(|path| read_choice(&path))
            .is_ok_and(|choice| !choice.cards.is_empty())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Engine {
    binary: PathBuf,
    /// Whether this is an engine of its own, so that without a choice the
    /// standard one runs, which uses no card.
    separate: bool,
}

/// The engine that can use cards, with every file of it checked. The standard
/// one where no other is shipped: on a Mac it uses the graphics chip anyway, and
/// a developer's own `llama-server` may be built for any card.
fn find_engine(resource_dir: Option<&Path>) -> Result<Engine, String> {
    crate::self_integrity::ensure_loadable()?;
    let spec = &managed_runtime::LLAMA_GPU;
    if managed_runtime::runtime_supported_here(spec) {
        if let Some(data) = crate::app_paths::data_dir() {
            let bundled =
                managed_runtime::materialize_bundled_runtime_for(spec, resource_dir, &data)
                    .ok()
                    .flatten();
            if let Some(binary) =
                bundled.or_else(|| managed_runtime::find_managed_server(spec, Some(&data)))
            {
                return Ok(Engine {
                    binary,
                    separate: true,
                });
            }
        }
    }
    crate::llama::find_llama_server_binary().map(|binary| Engine {
        binary: PathBuf::from(binary),
        separate: false,
    })
}

struct Listed {
    engine: Engine,
    cards: Vec<GraphicsCard>,
    at: Instant,
}

static LISTED: Mutex<Option<Listed>> = Mutex::new(None);

/// The engine and its cards. `fresh` checks the engine's files and asks it
/// again, which every start of a model does; the panels and the planner can do
/// with an answer that is a few seconds old.
fn list(resource_dir: Option<&Path>, fresh: bool) -> Result<(Engine, Vec<GraphicsCard>), String> {
    if !fresh {
        if let Ok(listed) = LISTED.lock() {
            if let Some(listed) = listed.as_ref().filter(|l| l.at.elapsed() < LIST_KEPT_FOR) {
                return Ok((listed.engine.clone(), listed.cards.clone()));
            }
        }
    }
    let engine = find_engine(resource_dir)?;
    let cards = parse_card_list(&run_list(&engine.binary)?);
    if let Ok(mut listed) = LISTED.lock() {
        *listed = Some(Listed {
            engine: engine.clone(),
            cards: cards.clone(),
            at: Instant::now(),
        });
    }
    Ok((engine, cards))
}

fn run_list(binary: &Path) -> Result<String, String> {
    let mut command = Command::new(binary);
    command
        .arg("--list-devices")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("The engine could not list the graphics cards: {error}"))?;
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        if let Some(stdout) = stdout {
            let _ = stdout.take(MAX_LIST_BYTES).read_to_end(&mut text);
        }
        String::from_utf8_lossy(&text).into_owned()
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < LIST_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(20));
            }
            outcome => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match outcome {
                    Err(error) => format!("The engine could not list the graphics cards: {error}"),
                    _ => "The engine did not answer when asked for the graphics cards".to_string(),
                });
            }
        }
    };
    if !status.success() {
        return Err(format!(
            "The engine could not list the graphics cards ({status}). The graphics driver may need an update."
        ));
    }
    Ok(reader.join().unwrap_or_default())
}

fn placement(resource_dir: Option<&Path>, fresh: bool) -> Result<Option<CardPlacement>, String> {
    let choice = read_choice(&choice_path()?)?;
    if choice.cards.is_empty() {
        return Ok(None);
    }
    let (engine, present) = list(resource_dir, fresh)?;
    let cards = match_cards(&choice, &present)?;
    Ok(Some(CardPlacement {
        binary: engine.binary,
        cards,
        shares: choice.cards.iter().map(|card| card.share).collect(),
    }))
}

/// What a start of a model has to use. `None` without a choice.
pub async fn placement_for_start(
    resource_dir: Option<PathBuf>,
) -> Result<Option<CardPlacement>, String> {
    tokio::task::spawn_blocking(move || placement(resource_dir.as_deref(), true))
        .await
        .map_err(|error| format!("looking for the graphics cards failed: {error}"))?
}

/// The chosen cards for the hardware snapshot. `None` when nothing was chosen or
/// the choice cannot be met; the start itself says why.
pub fn chosen_capability() -> Option<AcceleratorCapability> {
    placement(None, false).ok().flatten()?.capability()
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphicsCardsStatus {
    pub cards: Vec<GraphicsCard>,
    pub choice: CardChoice,
    /// Whether models run on a card already when none is chosen.
    pub used_without_choice: bool,
    /// Why the cards could not be listed or the choice cannot be met.
    pub problem: Option<String>,
}

/// The cards and the choice, for the settings page.
pub fn status(resource_dir: Option<&Path>, fresh: bool) -> Result<GraphicsCardsStatus, String> {
    let path = choice_path()?;
    let (choice, unreadable) = match read_choice(&path) {
        Ok(choice) => (choice, None),
        Err(error) => (CardChoice::default(), Some(error)),
    };
    Ok(match list(resource_dir, fresh) {
        Ok((engine, cards)) => {
            let found = match_cards(&choice, &cards);
            GraphicsCardsStatus {
                choice: followed(choice, found.as_deref().unwrap_or_default()),
                problem: unreadable.or(found.err()),
                used_without_choice: !engine.separate,
                cards,
            }
        }
        Err(error) => GraphicsCardsStatus {
            cards: Vec::new(),
            choice,
            used_without_choice: !managed_runtime::runtime_supported_here(
                &managed_runtime::LLAMA_GPU,
            ),
            problem: Some(unreadable.unwrap_or(error)),
        },
    })
}

#[tauri::command]
pub async fn graphics_cards_status(
    app: tauri::AppHandle,
    refresh: bool,
) -> Result<GraphicsCardsStatus, String> {
    let resource_dir = app.path().resource_dir().ok();
    tokio::task::spawn_blocking(move || status(resource_dir.as_deref(), refresh))
        .await
        .map_err(|error| format!("looking for the graphics cards failed: {error}"))?
}

/// Stores the choice; it counts from the next start of a model on. An empty one
/// goes back to the standard engine, and is always accepted, so that a card that
/// is gone can be given up.
pub fn choose(
    resource_dir: Option<&Path>,
    choice: &CardChoice,
) -> Result<GraphicsCardsStatus, String> {
    choice.validate()?;
    if !choice.cards.is_empty() {
        match_cards(choice, &list(resource_dir, false)?.1)?;
    }
    write_choice(&choice_path()?, choice)?;
    status(resource_dir, false)
}

#[tauri::command]
pub async fn graphics_cards_choose(
    app: tauri::AppHandle,
    choice: CardChoice,
) -> Result<GraphicsCardsStatus, String> {
    let resource_dir = app.path().resource_dir().ok();
    tokio::task::spawn_blocking(move || choose(resource_dir.as_deref(), &choice))
        .await
        .map_err(|error| format!("choosing the graphics cards failed: {error}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two cards of one make and one of another, in the engine's own format,
    /// with the notices drivers print around it.
    const LIST: &str = "WARNING: radv is not a conformant Vulkan implementation\n\
        Available devices:\n\
        \x20 Vulkan0: NVIDIA GeForce RTX 3090 (24576 MiB, 24000 MiB free)\n\
        \x20 Vulkan1: AMD Radeon RX 7600 (RADV NAVI33) (8176 MiB, 8000 MiB free)\n\
        \x20 Vulkan2: NVIDIA GeForce RTX 3090 (24576 MiB, 12000 MiB free)\n\
        \x20 BLAS: Accelerate (0 MiB, 0 MiB free)\n";

    fn chosen(name: &str, description: &str, share: Option<u32>) -> ChosenCard {
        ChosenCard {
            name: name.to_string(),
            description: description.to_string(),
            share,
        }
    }

    fn place(choice: &CardChoice, list: &str) -> Result<CardPlacement, String> {
        Ok(CardPlacement {
            binary: PathBuf::from("/engine"),
            cards: match_cards(choice, &parse_card_list(list))?,
            shares: choice.cards.iter().map(|card| card.share).collect(),
        })
    }

    #[test]
    fn the_engines_list_is_read_with_its_own_names_and_order() {
        let cards = parse_card_list(LIST);
        assert_eq!(
            cards
                .iter()
                .map(|card| card.name.as_str())
                .collect::<Vec<_>>(),
            ["Vulkan0", "Vulkan1", "Vulkan2"],
            "a helper without memory is no card"
        );
        assert_eq!(cards[1].description, "AMD Radeon RX 7600 (RADV NAVI33)");
        assert_eq!(cards[1].total_memory_bytes, 8176 * 1024 * 1024);
        assert_eq!(cards[2].free_memory_bytes, 12000 * 1024 * 1024);
        assert!(parse_card_list("Available devices:\n").is_empty());
        assert!(parse_card_list("  Vulkan0: broken (x MiB, 1 MiB free)").is_empty());
    }

    #[test]
    fn one_card_keeps_the_others_out_and_several_take_the_shares_in_the_same_order() {
        let one = CardChoice {
            cards: vec![chosen("Vulkan2", "NVIDIA GeForce RTX 3090", None)],
        };
        assert_eq!(place(&one, LIST).unwrap().args(), ["--device", "Vulkan2"]);

        let mut several = CardChoice {
            cards: vec![
                chosen("Vulkan2", "NVIDIA GeForce RTX 3090", Some(3)),
                chosen("Vulkan1", "AMD Radeon RX 7600 (RADV NAVI33)", Some(1)),
            ],
        };
        let placement = place(&several, LIST).unwrap();
        assert_eq!(
            placement.args(),
            ["--device", "Vulkan2,Vulkan1", "--tensor-split", "3,1"]
        );
        assert_eq!(placement.picture_card(), "Vulkan2");

        for card in &mut several.cards {
            card.share = None;
        }
        assert_eq!(
            place(&several, LIST).unwrap().args(),
            ["--device", "Vulkan2,Vulkan1"],
            "a split would switch off the engine's own fitting"
        );
    }

    #[test]
    fn a_card_that_moved_is_followed_and_one_that_is_gone_is_named() {
        let choice = CardChoice {
            cards: vec![
                chosen("Vulkan0", "NVIDIA GeForce RTX 3090", None),
                chosen("Vulkan1", "AMD Radeon RX 7600 (RADV NAVI33)", None),
            ],
        };
        let swapped = "  Vulkan0: AMD Radeon RX 7600 (RADV NAVI33) (8176 MiB, 8000 MiB free)\n\
             \x20 Vulkan1: NVIDIA GeForce RTX 3090 (24576 MiB, 24000 MiB free)\n";
        assert_eq!(
            place(&choice, swapped).unwrap().args(),
            ["--device", "Vulkan1,Vulkan0"]
        );
        let found = match_cards(&choice, &parse_card_list(swapped)).unwrap();
        let shown = followed(choice, &found);
        assert_eq!(
            shown.cards[0].name, "Vulkan1",
            "the panel ticks the same card"
        );

        let twins = CardChoice {
            cards: vec![
                chosen("Vulkan0", "NVIDIA GeForce RTX 3090", None),
                chosen("Vulkan2", "NVIDIA GeForce RTX 3090", None),
            ],
        };
        let one_left = "  Vulkan0: NVIDIA GeForce RTX 3090 (24576 MiB, 24000 MiB free)\n";
        let error = place(&twins, one_left).unwrap_err();
        assert!(error.contains("NVIDIA GeForce RTX 3090"), "{error}");
    }

    #[test]
    fn a_choice_that_makes_no_sense_is_refused() {
        let refuse = |cards: Vec<ChosenCard>| CardChoice { cards }.validate().unwrap_err();
        refuse(vec![
            chosen("Vulkan0", "A", None),
            chosen("Vulkan0", "A", None),
        ]);
        refuse(vec![
            chosen("Vulkan0", "A", Some(1)),
            chosen("Vulkan1", "B", None),
        ]);
        refuse(vec![chosen("Vulkan0", "A", Some(0))]);
        refuse(vec![chosen("Vulkan0", "A", Some(101))]);
        refuse(vec![chosen("Vulkan0,--host", "A", None)]);
        refuse(
            (0..16)
                .map(|n| chosen(&format!("Vulkan{n}"), "A", None))
                .collect(),
        );
        assert!(CardChoice::default().validate().is_ok());
    }

    #[test]
    fn the_choice_is_kept_and_a_missing_file_means_none() {
        let directory = std::env::temp_dir().join(format!("lm-cards-{}", uuid::Uuid::new_v4()));
        let path = directory.join(CHOICE_FILE);
        assert_eq!(read_choice(&path).unwrap(), CardChoice::default());
        let choice = CardChoice {
            cards: vec![
                chosen("Vulkan0", "A", Some(2)),
                chosen("Vulkan1", "B", Some(1)),
            ],
        };
        write_choice(&path, &choice).unwrap();
        assert_eq!(read_choice(&path).unwrap(), choice);
        std::fs::write(&path, b"{").unwrap();
        assert!(
            read_choice(&path).is_err(),
            "a damaged file is not \"none\""
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn the_planner_sees_only_the_chosen_cards_and_their_shares() {
        let mut choice = CardChoice {
            cards: vec![
                chosen("Vulkan2", "NVIDIA GeForce RTX 3090", None),
                chosen("Vulkan1", "AMD Radeon RX 7600 (RADV NAVI33)", None),
            ],
        };
        let capability = place(&choice, LIST).unwrap().capability().unwrap();
        assert_eq!(capability.kind, AcceleratorKind::Vulkan);
        assert_eq!(capability.devices.len(), 2);
        assert_eq!(capability.devices[0].index, 0, "the position in --device");
        assert_eq!(capability.chosen_shares, [12000, 8000], "by free memory");

        choice.cards[0].share = Some(1);
        choice.cards[1].share = Some(1);
        let capability = place(&choice, LIST).unwrap().capability().unwrap();
        assert_eq!(capability.chosen_shares, [1, 1]);

        assert_eq!(
            kind_of("MTL0"),
            None,
            "a Mac's memory is in the snapshot already"
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_engine_that_fails_is_reported_and_one_that_answers_is_read() {
        use std::os::unix::fs::PermissionsExt;
        let directory = std::env::temp_dir().join(format!("lm-cards-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let engine = directory.join("engine");
        let write = |body: &str| {
            std::fs::write(&engine, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o700)).unwrap();
        };
        write("[ \"$1\" = --list-devices ] && echo '  CUDA0: Card (10 MiB, 9 MiB free)'");
        assert_eq!(
            parse_card_list(&run_list(&engine).unwrap())[0].name,
            "CUDA0"
        );
        write("exit 3");
        assert!(run_list(&engine).unwrap_err().contains("driver"));
        let _ = std::fs::remove_dir_all(directory);
    }
}
