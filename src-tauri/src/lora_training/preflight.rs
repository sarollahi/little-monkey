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
/// What MLX needs besides the parts that are worked out. About 50 MB in the
/// runs that were measured; the rest is for models that nobody has measured.
const TRAINER_OVERHEAD: u64 = GIB / 4;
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

/// What the system says about itself at this moment.
#[derive(Clone, Copy, Debug)]
pub struct Resources {
    /// What MLX may use on this graphics chip, as MLX reports it.
    pub graphics_limit: u64,
    pub free_memory: u64,
    pub free_disk: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preflight {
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
        None => Amount::estimated(estimated_memory(base, dataset, settings)),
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
    if memory_needed.bytes > resources.graphics_limit {
        problems.push(
            Problem::new(ProblemCode::NotEnoughMemory)
                .with("neededBytes", memory_needed.bytes)
                .with("limitBytes", resources.graphics_limit)
                .with("weightsBytes", base.weights_bytes),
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
        weights: Amount::measured(base.weights_bytes),
        memory_needed,
        memory_limit: Amount::measured(resources.graphics_limit),
        memory_free: Amount::measured(resources.free_memory),
        disk_needed: Amount::estimated(disk_needed),
        disk_free: resources.free_disk.map(Amount::measured),
        problems,
        warnings,
    }
}

/// The weights, what backpropagation keeps for the longest batch, the adapter
/// with the two moments of Adam, and the program.
fn estimated_memory(base: &BaseFacts, dataset: &DatasetSummary, settings: &Settings) -> u64 {
    let (hidden, inner) = (base.hidden_size as u64, base.intermediate_size as u64);
    let length = dataset
        .longest_example_tokens
        .next_multiple_of(PADDING)
        .min(settings.max_sequence_length);
    let tokens = (settings.batch_size * length) as u64;

    // Per token and layer: the input of each of the seven linear layers in 32
    // bits for its adapter, and the values between them in 16 bits.
    let kept = 4 * (6 * hidden + inner) + 2 * (8 * hidden + 3 * inner);
    let layers = settings.layers as u64;
    let activations = if settings.save_memory {
        tokens * (kept + layers * 2 * hidden)
    } else {
        tokens * kept * layers
    };
    // A score for every word of the vocabulary, with what its gradient needs.
    // 12 bytes for each is what the measured runs come to.
    let scores = tokens * base.vocabulary as u64 * 12;
    base.weights_bytes + activations + scores + 3 * adapter_bytes(base, settings) + TRAINER_OVERHEAD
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
        graphics_limit: 24 * GIB,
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
            let estimate = estimated_memory(&base, &dataset(length), &settings);
            let measured = megabytes * 1_000_000;
            assert!(
                (measured..measured + GIB / 2).contains(&estimate),
                "{layers} layers, {length} tokens: {estimate} for {measured}"
            );
        }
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
