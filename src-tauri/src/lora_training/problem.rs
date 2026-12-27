//! What can go wrong, as codes that the window puts into the person's language.
//!
//! Every variant has a text under `LoraTraining.problem.<code>`, which
//! `loraTraining.test.ts` checks against this file.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProblemCode {
    // The trainer
    PlatformWithoutTrainer,
    TrainerNotSetUp,
    TrainerSetupFailed,
    RuntimeMissing,
    RuntimeUnreadable,
    TrainerNotVerified,
    ConfinementMissing,
    GraphicsUnavailable,
    // The base model
    BaseNotInstalled,
    BaseUnreadable,
    BaseChanged,
    BaseReadsImages,
    BaseArchitectureUnsupported,
    BaseShipsCode,
    BaseWithoutChatTemplate,
    // The dataset
    DatasetEmpty,
    DatasetTooSmall,
    DatasetTooLarge,
    DatasetMixed,
    DatasetChanged,
    DatasetWithoutValidation,
    ExamplesWillBeCut,
    FileUnreadable,
    FileTypeUnsupported,
    ChatNotFound,
    // Settings and resources
    SettingOutOfRange,
    NotEnoughMemory,
    MemoryBusy,
    NotEnoughDisk,
    DiskUnknown,
    // The run
    AlreadyRunning,
    MlxBusy,
    RunNotFound,
    TrainerDidNotStart,
    TrainerFailed,
    GraphicsMemoryExhausted,
    LossNotANumber,
    StoppedEarly,
    ResultInvalid,
    Interrupted,
    StorageFailed,
    // The adapter
    AdapterNotFound,
    AdapterDamaged,
    AdapterInUse,
    AdapterForOtherBase,
    AdapterLoadingUnsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub code: ProblemCode,
    /// Values for the text. A key that ends in `Bytes` holds a number of bytes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
    /// What the system or the trainer said, untranslated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

pub type Outcome<T> = Result<T, Problem>;

impl Problem {
    pub fn new(code: ProblemCode) -> Self {
        Self {
            code,
            params: BTreeMap::new(),
            detail: None,
        }
    }

    pub fn with(mut self, key: &str, value: impl ToString) -> Self {
        self.params.insert(key.to_string(), value.to_string());
        self
    }

    pub fn because(mut self, detail: impl ToString) -> Self {
        self.detail = Some(detail.to_string());
        self
    }

    pub fn storage(detail: impl ToString) -> Self {
        Self::new(ProblemCode::StorageFailed).because(detail)
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:?}", self.code)?;
        if !self.params.is_empty() {
            write!(formatter, " {:?}", self.params)?;
        }
        match &self.detail {
            Some(detail) => write!(formatter, ": {detail}"),
            None => Ok(()),
        }
    }
}
