//! Compares what a run needs with what this computer has, before it starts.
//!
//! Nothing here pretends to be measured. Sizes of files, the memory limit and
//! the free disk are read; what training needs on top of the weights is worked
//! out and marked as an estimate, until a run like it has measured the real
//! number.

use serde::{Deserialize, Serialize};

use super::base_model::BaseFacts;
use super::dataset::DatasetSummary;
use super::problem::{Problem, ProblemCode};
use super::trainer::Settings;

const GIB: u64 = 1024 * 1024 * 1024;
/// For so many words at a time `train_gguf_lora.py` keeps the scores.
const SCORED_AT_ONCE: u64 = 256;
/// Left on the disk for the rest of the computer.
const DISK_RESERVE: u64 = GIB;
/// The trainer pads a batch to a multiple of this.
const PADDING: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Amount {
    pub bytes: u64,
    pub measured: bool,
}

impl Amount {
    fn measured(bytes: u64) -> Self {
        Self { bytes, measured: true }
    }
    fn estimated(bytes: u64) -> Self {
        Self { bytes, measured: false }
    }
}

/// What a trainer computes in. The same run needs another amount in each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Memory {
    /// MLX, in the memory that a Mac shares with its graphics.
    #[default]
    Shared,
    /// PyTorch, in a graphics card of its own.
    Card,
    /// PyTorch, on the processor.
    Processor,
}

/// What the system says about itself at this moment.
#[derive(Clone, Copy, Debug)]
pub struct Resources {
    pub memory: Memory,
    /// What the trainer may use: on a Mac as MLX reports it, otherwise the memory
    /// of the graphics card or of the computer.
    pub memory_limit: u64,
    pub free_memory: u64,
    pub free_disk: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preflight {
    /// Runs from before there were several have none.
    #[serde(default)]
    pub memory: Memory,
    pub weights: Amount,
    /// The highest amount at any moment, the weights included.
    pub memory_needed: Amount,
    pub memory_limit: Amount,
    pub memory_free: Amount,
    pub disk_needed: Amount,
    pub disk_free: Option<Amount>,
    /// The run cannot be started.
    pub problems: Vec<Problem>,
    /// The run can be started, and the person should know this.
    pub warnings: Vec<Problem>,
}

/// `measured_peak` is what MLX reported for an earlier run with the same model,
/// data and shape.
pub fn check(
    base: &BaseFacts,
    dataset: &DatasetSummary,
    settings: &Settings,
    resources: &Resources,
    measured_peak: Option<u64>,
) -> Preflight {
    let memory_needed = match measured_peak {
        Some(peak) => Amount::measured(peak),
        None => Amount::estimated(estimated_memory(base, dataset, settings, resources.memory)),
    };
    let disk_needed = dataset.bytes + 2 * adapter_bytes(base, settings) + 256 * 1024 * 1024;

    let mut problems = Vec::new();
    let mut warnings = Vec::new();
    if let Err(problem) = settings.check(base.layers) {
        problems.push(problem);
    }
    if let Err(problem) = base.accepts(dataset.kind) {
        problems.push(problem);
    }
    if memory_needed.bytes > resources.memory_limit {
        problems.push(
            Problem::new(ProblemCode::NotEnoughMemory)
                .with("neededBytes", memory_needed.bytes)
                .with("limitBytes", resources.memory_limit)
                .with("weightsBytes", weights_in(resources.memory, base)),
        );
    } else if memory_needed.bytes > resources.free_memory {
        // Other programs may give memory back, so this one is not final.
        warnings.push(
            Problem::new(ProblemCode::MemoryBusy)
                .with("neededBytes", memory_needed.bytes)
                .with("freeBytes", resources.free_memory),
        );
    }
    match resources.free_disk {
        Some(free) if free < disk_needed + DISK_RESERVE => problems.push(
            Problem::new(ProblemCode::NotEnoughDisk)
                .with("neededBytes", disk_needed + DISK_RESERVE)
                .with("freeBytes", free),
        ),
        Some(_) => {}
        None => warnings.push(Problem::new(ProblemCode::DiskUnknown)),
    }
    if dataset.validation_examples == 0 {
        warnings.push(Problem::new(ProblemCode::DatasetWithoutValidation));
    }
    if dataset.examples_cut > 0 {
        warnings.push(
            Problem::new(ProblemCode::ExamplesWillBeCut)
                .with("examples", dataset.examples_cut)
                .with("tokens", settings.max_sequence_length),
        );
    }
    Preflight {
        memory: resources.memory,
        weights: Amount::measured(weights_in(resources.memory, base)),
        memory_needed,
        memory_limit: Amount::measured(resources.memory_limit),
        memory_free: Amount::measured(resources.free_memory),
        disk_needed: Amount::estimated(disk_needed),
        disk_free: resources.free_disk.map(Amount::measured),
        problems,
        warnings,
    }
}

/// The weights, what backpropagation keeps for the longest batch, the adapter
/// with the two moments of Adam, and the program.
fn estimated_memory(
    base: &BaseFacts,
    dataset: &DatasetSummary,
    settings: &Settings,
    memory: Memory,
) -> u64 {
    let (hidden, inner) = (base.hidden_size as u64, base.intermediate_size as u64);
    let length = dataset
        .longest_example_tokens
        .next_multiple_of(PADDING)
        .min(settings.max_sequence_length);
    let tokens = (settings.batch_size * length) as u64;

    // Per token and layer: the input of each of the seven linear layers in 32
    // bits for its adapter, and the values between them in 16 bits. A processor
    // computes those in 32 bits too.
    let number = number_bytes(memory);
    let kept = 4 * (6 * hidden + inner) + number * (8 * hidden + 3 * inner);
    let layers = settings.layers as u64;
    let activations = if settings.save_memory {
        tokens * (kept + layers * number * hidden)
    } else {
        tokens * kept * layers
    };
    // A score for every word of the vocabulary, with what its gradient needs.
    // 12 bytes for each is what the measured runs come to.
    // PyTorch computes them in portions, and between the blocks of memory that
    // it uses again and again some lies idle.
    let (activations, scored) = match memory {
        Memory::Shared => (activations, tokens),
        Memory::Card | Memory::Processor => {
            (activations / 100 * 115, tokens.min(SCORED_AT_ONCE))
        }
    };
    let scores = scored * base.vocabulary as u64 * 12;
    weights_in(memory, base)
        + activations
        + scores
        + 3 * adapter_bytes(base, settings)
        + overhead(memory, base)
}

fn number_bytes(memory: Memory) -> u64 {
    match memory {
        Memory::Shared | Memory::Card => 2,
        Memory::Processor => 4,
    }
}

fn weights_in(memory: Memory, base: &BaseFacts) -> u64 {
    base.weights_bytes + base.unpacked_weights * number_bytes(memory)
}

/// What a trainer needs besides the parts that are worked out.
fn overhead(memory: Memory, base: &BaseFacts) -> u64 {
    match memory {
        // About 50 MB in the runs that were measured; the rest is for models
        // that nobody has measured.
        Memory::Shared => GIB / 4,
        // Nobody has measured a card yet. The driver alone takes half of this.
        Memory::Card => GIB,
        // Python and its packages, the table of words, which is read twice, and
        // the weights that are unpacked for a moment.
        Memory::Processor => {
            GIB / 4 * 3 + base.vocabulary as u64 * 7000 + base.weights_bytes / 10 * 3
        }
    }
}

/// Two matrices in 32 bits for each of the seven linear layers.
fn adapter_bytes(base: &BaseFacts, settings: &Settings) -> u64 {
    let (hidden, inner) = (base.hidden_size as u64, base.intermediate_size as u64);
    4 * settings.rank as u64 * (11 * hidden + 3 * inner) * settings.layers as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lora_training::dataset::DatasetKind;

    fn base() -> BaseFacts {
        // A model with 7 billion weights in 4 bits.
        BaseFacts {
            model_type: "llama".into(),
            layers: 32,
            hidden_size: 4096,
            intermediate_size: 11008,
            vocabulary: 32000,
            quantization_bits: Some(4),
            weights_bytes: 4 * GIB,
            unpacked_weights: 0,
            has_chat_template: true,
            fingerprint: String::new(),
        }
    }

    fn dataset(longest: usize) -> DatasetSummary {
        DatasetSummary {
            kind: DatasetKind::Conversations,
            sha256: String::new(),
            train_sha256: String::new(),
            validation_sha256: None,
            train_examples: 90,
            validation_examples: 10,
            bytes: 100_000,
            longest_example_tokens: longest,
            examples_cut: 0,
            skipped: Default::default(),
            sources: Vec::new(),
        }
    }

    const ROOMY: Resources = Resources {
        memory: Memory::Shared,
        memory_limit: 24 * GIB,
        free_memory: 20 * GIB,
        free_disk: Some(100 * GIB),
    };

    fn codes(problems: &[Problem]) -> Vec<ProblemCode> {
        problems.iter().map(|problem| problem.code).collect()
    }

    #[test]
    fn a_run_that_fits_has_no_problems_and_says_what_is_estimated() {
        let settings = Settings::suggested(32, 90);
        let result = check(&base(), &dataset(200), &settings, &ROOMY, None);
        assert!(result.problems.is_empty(), "{:?}", result.problems);
        assert!(result.weights.measured && result.memory_limit.measured);
        assert!(!result.memory_needed.measured && !result.disk_needed.measured);
    }

    #[test]
    fn a_run_that_cannot_finish_is_refused_with_the_numbers() {
        let settings = Settings::suggested(32, 90);
        let long = check(&base(), &dataset(2048), &settings, &ROOMY, None);
        assert_eq!(codes(&long.problems), [ProblemCode::NotEnoughMemory]);
        assert_eq!(long.problems[0].params["limitBytes"], (24 * GIB).to_string());

        // The ways out of it that the window offers do help.
        for smaller in [
            Settings { save_memory: true, batch_size: 1, ..settings.clone() },
            Settings { max_sequence_length: 512, batch_size: 1, ..settings.clone() },
        ] {
            let result = check(&base(), &dataset(2048), &smaller, &ROOMY, None);
            assert!(result.problems.is_empty(), "{smaller:?}");
        }

        let full = Resources { free_disk: Some(GIB), ..ROOMY };
        let result = check(&base(), &dataset(200), &settings, &full, None);
        assert_eq!(codes(&result.problems), [ProblemCode::NotEnoughDisk]);
    }

    /// The highest amounts that MLX reported for SmolLM2-135M on a hosted Mac,
    /// in the `lora-training` check on 26 December 2026.
    #[test]
    fn the_estimate_covers_what_was_measured_and_little_more() {
        let base = BaseFacts {
            layers: 30,
            hidden_size: 576,
            intermediate_size: 1536,
            vocabulary: 49152,
            quantization_bits: None,
            weights_bytes: 269_060_381,
            ..base()
        };
        for (layers, length, save_memory, megabytes) in [
            (8, 64, false, 559),
            (16, 64, false, 639),
            (16, 192, false, 1162),
            (16, 768, false, 3861),
            (16, 768, true, 2215),
        ] {
            let settings = Settings { layers, save_memory, ..Settings::suggested(30, 90) };
            let estimate = estimated_memory(&base, &dataset(length), &settings, Memory::Shared);
            let measured = megabytes * 1_000_000;
            assert!(
                (measured..measured + GIB / 2).contains(&estimate),
                "{layers} layers, {length} tokens: {estimate} for {measured}"
            );
        }
    }

    /// The higher of the two peaks on hosted Linux and Windows computers, with
    /// SmolLM2 135M, Qwen 2.5 0.5B, Gemma 3 270M and Llama 3.2 1B as GGUF files.
    /// The estimate is higher than on a Mac on purpose: the two systems were up
    /// to 40 percent apart for the same run.
    #[test]
    fn the_estimate_for_a_processor_covers_what_was_measured() {
        let models = [
            (
                (30, 576, 1536, 49152, 103_668_480),
                vec![
                    (8, 64, 4, false, 1116), (16, 64, 4, false, 1312), (16, 512, 1, false, 1790),
                    (16, 512, 4, false, 2558), (16, 512, 4, true, 1348), (16, 1024, 2, true, 1348),
                ],
            ),
            (
                (24, 896, 4864, 151936, 486_000_000),
                vec![
                    (8, 64, 4, false, 2419), (16, 64, 4, false, 2706), (16, 512, 1, false, 3364),
                    (16, 512, 4, false, 5883), (16, 512, 4, true, 2728), (16, 1024, 2, true, 2737),
                ],
            ),
            (
                (18, 640, 2048, 262144, 286_000_000),
                vec![
                    (8, 64, 4, false, 2589), (16, 64, 4, false, 3130), (16, 512, 1, false, 3643),
                    (16, 512, 4, false, 5478), (16, 512, 4, true, 3549), (16, 1024, 2, true, 3349),
                ],
            ),
            (
                (16, 2048, 8192, 128256, 800_000_000),
                vec![
                    (8, 64, 4, false, 2987), (16, 64, 4, false, 4218), (16, 512, 1, false, 4198),
                    (16, 512, 4, false, 9150), (16, 512, 4, true, 3005),
                ],
            ),
        ];
        for ((layers, hidden_size, intermediate_size, vocabulary, weights_bytes), runs) in models {
            let base = BaseFacts {
                layers,
                hidden_size,
                intermediate_size,
                vocabulary,
                weights_bytes,
                ..base()
            };
            for (trained, length, batch_size, save_memory, megabytes) in runs {
                let settings = Settings {
                    layers: trained,
                    batch_size,
                    save_memory,
                    ..Settings::suggested(layers, 90)
                };
                let estimate =
                    estimated_memory(&base, &dataset(length), &settings, Memory::Processor);
                let measured = megabytes * 1_000_000;
                assert!(
                    (measured..measured / 10 * 16).contains(&estimate),
                    "{hidden_size}: {trained} layers, {batch_size} of {length} tokens: \
                     {estimate} for {measured}"
                );
            }
        }
    }

    #[test]
    fn weights_that_are_kept_unpacked_count_in_full() {
        let packed = base();
        let unpacked = BaseFacts { unpacked_weights: 1_000_000, ..base() };
        let more = |memory| weights_in(memory, &unpacked) - weights_in(memory, &packed);
        assert_eq!((more(Memory::Card), more(Memory::Processor)), (2_000_000, 4_000_000));
    }

    #[test]
    fn a_measured_peak_replaces_the_estimate() {
        let settings = Settings::suggested(32, 90);
        let result = check(&base(), &dataset(2048), &settings, &ROOMY, Some(9 * GIB));
        assert!(result.problems.is_empty());
        assert_eq!(result.memory_needed, Amount::measured(9 * GIB));
    }

    #[test]
    fn what_may_change_or_only_matters_is_a_warning() {
        let settings = Settings::suggested(32, 90);
        let busy = Resources { free_memory: GIB, free_disk: None, ..ROOMY };
        let data = DatasetSummary { validation_examples: 0, examples_cut: 3, ..dataset(200) };
        let result = check(&base(), &data, &settings, &busy, None);
        assert!(result.problems.is_empty());
        assert_eq!(
            codes(&result.warnings),
            [
                ProblemCode::MemoryBusy,
                ProblemCode::DiskUnknown,
                ProblemCode::DatasetWithoutValidation,
                ProblemCode::ExamplesWillBeCut
            ]
        );
    }
}
