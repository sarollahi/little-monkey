//! What an installed model says about itself, and whether it can be trained
//! here: the folder of an MLX model, or the one file of a GGUF model.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::dataset::DatasetKind;
use super::gguf;
use super::problem::{Outcome, Problem, ProblemCode};

const MAX_CONFIG_BYTES: u64 = 16 * 1024 * 1024;
/// Everything in a model folder that decides what the model computes. A changed
/// README is not a changed model.
const MODEL_FILE_EXTENSIONS: [&str; 6] =
    ["safetensors", "json", "jinja", "model", "txt", "tiktoken"];

/// An installed model that may be trained, as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseModel {
    /// The canonical path of its folder or file, which is also its id.
    pub path: PathBuf,
    pub name: String,
    /// Where the app downloaded it from. `None` for the person's own folder.
    pub repo: Option<String>,
    pub revision: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseFacts {
    pub model_type: String,
    pub layers: usize,
    pub hidden_size: usize,
    pub intermediate_size: usize,
    pub vocabulary: usize,
    /// `None` for full weights. Training on quantized ones is QLoRA.
    pub quantization_bits: Option<u32>,
    /// Added up from the files.
    pub weights_bytes: u64,
    /// How many of them the trainer keeps unpacked, because it cannot compute
    /// with their format. Counted for GGUF files only.
    #[serde(default)]
    pub unpacked_weights: u64,
    pub has_chat_template: bool,
    /// Over the names and sizes of the files and the content of `config.json`.
    /// Quick to compare. The digest of a run is over all of the content.
    pub fingerprint: String,
}

fn unreadable(detail: impl ToString) -> Problem {
    Problem::new(ProblemCode::BaseUnreadable).because(detail)
}

/// Reads the facts, or says why this model cannot be trained at all.
pub fn inspect(folder: &Path) -> Outcome<BaseFacts> {
    if folder.is_file() && gguf::is_gguf(folder) {
        return gguf::inspect(folder);
    }
    if !folder.is_dir() {
        return Err(Problem::new(ProblemCode::BaseNotInstalled));
    }
    let config = read_json(&folder.join("config.json"))?;
    if config.get("vision_config").is_some_and(Value::is_object) {
        return Err(Problem::new(ProblemCode::BaseReadsImages));
    }
    let tokenizer = match folder.join("tokenizer_config.json") {
        path if path.exists() => read_json(&path)?,
        _ => Value::Null,
    };
    if runs_its_own_code(&config, &tokenizer) {
        return Err(Problem::new(ProblemCode::BaseShipsCode));
    }

    let files = model_files(folder)?;
    let weights_bytes = files
        .iter()
        // The files that `mlx_lm` loads.
        .filter(|(name, _)| name.starts_with("model") && name.ends_with(".safetensors"))
        .map(|(_, bytes)| bytes)
        .sum::<u64>();
    if weights_bytes == 0 {
        return Err(unreadable("no model*.safetensors in the folder"));
    }

    let size = |names: &[&str]| {
        [&config, &config["text_config"]]
            .iter()
            .find_map(|part| names.iter().find_map(|name| part.get(name)?.as_u64()))
            .filter(|value| (1..=100_000_000).contains(value))
            .map(|value| value as usize)
    };
    let required = |names: &[&str]| {
        size(names).ok_or_else(|| unreadable(format!("config.json has no {}", names[0])))
    };
    let hidden_size = required(&["hidden_size", "n_embd", "d_model", "dim"])?;
    let quantization_bits = ["quantization", "quantization_config"]
        .iter()
        .find_map(|key| config.get(key)?.get("bits")?.as_u64())
        .and_then(|bits| u32::try_from(bits).ok());
    Ok(BaseFacts {
        model_type: config
            .get("model_type")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| unreadable("config.json has no model_type"))?
            .to_string(),
        layers: required(&["num_hidden_layers", "n_layers", "n_layer", "num_layers"])?,
        hidden_size,
        intermediate_size: size(&["intermediate_size", "n_inner", "ffn_dim"])
            .unwrap_or(hidden_size * 4),
        vocabulary: required(&["vocab_size"])?,
        quantization_bits,
        weights_bytes,
        unpacked_weights: 0,
        has_chat_template: has_chat_template(folder, &tokenizer),
        fingerprint: fingerprint_of(folder, &files)?,
    })
}

impl BaseFacts {
    /// Conversations need the model's own form for them.
    pub fn accepts(&self, kind: DatasetKind) -> Outcome<()> {
        if kind == DatasetKind::Conversations && !self.has_chat_template {
            return Err(Problem::new(ProblemCode::BaseWithoutChatTemplate));
        }
        Ok(())
    }
}

/// The quick comparison on its own, for a model that an adapter belongs to.
pub fn fingerprint(folder: &Path) -> Outcome<String> {
    if folder.is_file() && gguf::is_gguf(folder) {
        return gguf::fingerprint(folder);
    }
    if !folder.is_dir() {
        return Err(Problem::new(ProblemCode::BaseNotInstalled));
    }
    fingerprint_of(folder, &model_files(folder)?)
}

fn fingerprint_of(folder: &Path, files: &BTreeMap<String, u64>) -> Outcome<String> {
    let mut hasher = Sha256::new();
    for (name, bytes) in files {
        hasher.update(format!("{bytes} {name}\n"));
    }
    hasher.update(read_bounded(&folder.join("config.json"))?);
    Ok(format!("{:x}", hasher.finalize()))
}

/// Reads all of the model. `keep_going` is asked between two blocks.
pub fn digest(model: &Path, mut keep_going: impl FnMut() -> bool) -> Outcome<Option<String>> {
    if model.is_file() {
        return digest_of_file(model, &mut keep_going);
    }
    let mut whole = Sha256::new();
    for name in model_files(model)?.keys() {
        match digest_of_file(&model.join(name), &mut keep_going)? {
            Some(digest) => whole.update(format!("{digest} {name}\n")),
            None => return Ok(None),
        }
    }
    Ok(Some(format!("{:x}", whole.finalize())))
}

fn digest_of_file(path: &Path, keep_going: &mut impl FnMut() -> bool) -> Outcome<Option<String>> {
    let mut file = fs::File::open(path).map_err(unreadable)?;
    let mut hasher = Sha256::new();
    let mut block = vec![0_u8; 1024 * 1024];
    loop {
        if !keep_going() {
            return Ok(None);
        }
        match file.read(&mut block).map_err(unreadable)? {
            0 => return Ok(Some(format!("{:x}", hasher.finalize()))),
            read => hasher.update(&block[..read]),
        }
    }
}

/// Name and size of each file that belongs to the model, in the order of names.
/// Follows links, because the folders of the Hugging Face cache consist of them.
fn model_files(folder: &Path) -> Outcome<BTreeMap<String, u64>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(folder).map_err(unreadable)? {
        let path = entry.map_err(unreadable)?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let belongs = !name.starts_with('.')
            && path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| MODEL_FILE_EXTENSIONS.contains(&extension));
        if !belongs {
            continue;
        }
        let metadata = fs::metadata(&path).map_err(unreadable)?;
        if metadata.is_file() {
            files.insert(name.to_string(), metadata.len());
        }
    }
    Ok(files)
}

/// The trainer loads a model's tokenizer with permission to run the code that
/// comes with it. This app gives no model that permission.
fn runs_its_own_code(config: &Value, tokenizer: &Value) -> bool {
    let set = |value: &Value, key: &str| value.get(key).is_some_and(|value| !value.is_null());
    set(config, "model_file")
        || set(tokenizer, "auto_map")
        || (set(config, "auto_map") && !set(tokenizer, "tokenizer_class"))
}

fn has_chat_template(folder: &Path, tokenizer: &Value) -> bool {
    let stated = |key: &str| match tokenizer.get(key) {
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Array(templates)) => !templates.is_empty(),
        _ => false,
    };
    stated("chat_template")
        || stated("chat_template_type")
        || ["chat_template.jinja", "chat_template.json"]
            .iter()
            .any(|name| folder.join(name).is_file())
}

fn read_bounded(path: &Path) -> Outcome<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            unreadable(format!("{name}: {error}"))
        })?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(unreadable("a configuration file is too large"));
    }
    Ok(bytes)
}

fn read_json(path: &Path) -> Outcome<Value> {
    serde_json::from_slice(&read_bounded(path)?).map_err(|error| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        unreadable(format!("{name}: {error}"))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// A folder that looks like a small quantized model.
    pub(crate) fn write_model(folder: &Path) {
        fs::create_dir_all(folder).unwrap();
        let config = json!({
            "model_type": "llama", "num_hidden_layers": 30, "hidden_size": 576,
            "intermediate_size": 1536, "vocab_size": 49152,
            "quantization": {"bits": 4, "group_size": 64}
        });
        fs::write(folder.join("config.json"), config.to_string()).unwrap();
        fs::write(
            folder.join("tokenizer_config.json"),
            json!({"tokenizer_class": "GPT2Tokenizer", "chat_template": "{{ messages }}"}).to_string(),
        )
        .unwrap();
        fs::write(folder.join("model.safetensors"), vec![7_u8; 4096]).unwrap();
    }

    struct Model(PathBuf);
    impl Model {
        fn new() -> Self {
            let folder = std::env::temp_dir().join(format!("lm-lora-base-{}", uuid::Uuid::new_v4()));
            write_model(&folder);
            Self(folder)
        }
        fn change(&self, file: &str, change: impl FnOnce(&mut Value)) {
            let path = self.0.join(file);
            let mut value = read_json(&path).unwrap();
            change(&mut value);
            fs::write(path, value.to_string()).unwrap();
        }
        fn refusal(&self) -> ProblemCode {
            inspect(&self.0).unwrap_err().code
        }
    }
    impl Drop for Model {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_facts_come_from_the_files() {
        let model = Model::new();
        let facts = inspect(&model.0).unwrap();
        assert_eq!((facts.layers, facts.hidden_size, facts.vocabulary), (30, 576, 49152));
        assert_eq!(facts.quantization_bits, Some(4));
        assert_eq!(facts.weights_bytes, 4096);
        assert!(facts.accepts(DatasetKind::Conversations).is_ok());

        model.change("tokenizer_config.json", |value| value["chat_template"] = Value::Null);
        let facts = inspect(&model.0).unwrap();
        assert_eq!(
            facts.accepts(DatasetKind::Conversations).unwrap_err().code,
            ProblemCode::BaseWithoutChatTemplate
        );
        assert!(facts.accepts(DatasetKind::Text).is_ok());
        fs::write(model.0.join("chat_template.jinja"), "{{ messages }}").unwrap();
        assert!(inspect(&model.0).unwrap().has_chat_template);
    }

    #[test]
    fn a_model_that_cannot_be_trained_is_refused_with_the_reason() {
        let model = Model::new();
        model.change("config.json", |value| value["vision_config"] = json!({"depth": 2}));
        assert_eq!(model.refusal(), ProblemCode::BaseReadsImages);

        let model = Model::new();
        fs::remove_file(model.0.join("model.safetensors")).unwrap();
        assert_eq!(model.refusal(), ProblemCode::BaseUnreadable);

        let model = Model::new();
        model.change("config.json", |value| value["num_hidden_layers"] = Value::Null);
        assert_eq!(model.refusal(), ProblemCode::BaseUnreadable);
        assert_eq!(
            inspect(&model.0.join("missing")).unwrap_err().code,
            ProblemCode::BaseNotInstalled
        );
    }

    #[test]
    fn a_model_that_would_run_its_own_code_is_refused() {
        let model = Model::new();
        // Its own code for the model, which `mlx_lm` replaces with its own.
        model.change("config.json", |value| value["auto_map"] = json!({"AutoConfig": "a.B"}));
        assert!(inspect(&model.0).is_ok());
        model.change("tokenizer_config.json", |value| value["auto_map"] = json!({"AutoTokenizer": "a.B"}));
        assert_eq!(model.refusal(), ProblemCode::BaseShipsCode);

        let model = Model::new();
        model.change("config.json", |value| value["model_file"] = json!("model.py"));
        assert_eq!(model.refusal(), ProblemCode::BaseShipsCode);
    }

    #[test]
    fn a_digest_changes_with_the_content_and_not_with_a_readme() {
        let model = Model::new();
        let of = || digest(&model.0, || true).unwrap().unwrap();
        let (before, quick) = (of(), fingerprint(&model.0).unwrap());
        assert_eq!(quick, inspect(&model.0).unwrap().fingerprint);
        fs::write(model.0.join("README.md"), "new").unwrap();
        fs::write(model.0.join(".hidden.json"), "{}").unwrap();
        assert_eq!((before.clone(), quick.clone()), (of(), fingerprint(&model.0).unwrap()));

        // One other byte at the same size: only the full digest can tell.
        fs::write(model.0.join("model.safetensors"), vec![8_u8; 4096]).unwrap();
        assert_ne!(before, of());
        assert_eq!(quick, fingerprint(&model.0).unwrap());
        fs::write(model.0.join("model.safetensors"), vec![8_u8; 4097]).unwrap();
        assert_ne!(quick, fingerprint(&model.0).unwrap());

        assert_eq!(digest(&model.0, || false).unwrap(), None);
    }
}
