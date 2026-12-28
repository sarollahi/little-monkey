//! What a GGUF file says about itself: the model that `llama.cpp` runs, or an
//! adapter for one. Read from the header; the weights stay on the disk.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read, Take};
use std::path::Path;

use sha2::{Digest, Sha256};

use super::base_model::BaseFacts;
use super::problem::{Outcome, Problem, ProblemCode};

/// The words of a vocabulary and its rules take a few megabytes.
const MAX_HEADER_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: u64 = 1_000_000;
const MAX_NAME_BYTES: u64 = 64 * 1024;
const DEFAULT_ALIGNMENT: u64 = 32;

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Number(u64),
    Text(String),
    /// Only its length is of use here.
    List(u64),
    Other,
}

struct Tensor {
    name: String,
    values: u64,
    kind: u32,
    offset: u64,
}

struct Header {
    values: BTreeMap<String, Value>,
    tensors: Vec<Tensor>,
    /// Where the weights begin.
    data: u64,
    file_bytes: u64,
    digest: String,
}

/// Counts and hashes everything that is read.
struct Source {
    file: Take<BufReader<File>>,
    position: u64,
    digest: Sha256,
}

impl Source {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut bytes = [0_u8; N];
        self.file.read_exact(&mut bytes).map_err(|error| error.to_string())?;
        self.position += N as u64;
        self.digest.update(bytes);
        Ok(bytes)
    }

    fn u32(&mut self) -> Result<u32, String> {
        self.bytes().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, String> {
        self.bytes().map(u64::from_le_bytes)
    }

    fn text(&mut self, limit: u64) -> Result<String, String> {
        let length = self.u64()?;
        if length > limit {
            return Err("a text in the header is too long".into());
        }
        let mut bytes = vec![0_u8; length as usize];
        self.file.read_exact(&mut bytes).map_err(|error| error.to_string())?;
        self.position += length;
        self.digest.update(&bytes);
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn value(&mut self, kind: u32, depth: usize) -> Result<Value, String> {
        Ok(match kind {
            0 => Value::Number(self.bytes::<1>()?[0].into()),
            // A signed number that counts something is not negative.
            1 => u64::try_from(self.bytes::<1>()?[0] as i8).map_or(Value::Other, Value::Number),
            2 => Value::Number(u16::from_le_bytes(self.bytes()?).into()),
            3 => u64::try_from(i16::from_le_bytes(self.bytes()?)).map_or(Value::Other, Value::Number),
            4 => Value::Number(self.u32()?.into()),
            5 => u64::try_from(i32::from_le_bytes(self.bytes()?)).map_or(Value::Other, Value::Number),
            6 => {
                self.bytes::<4>()?;
                Value::Other
            }
            7 => Value::Number(self.bytes::<1>()?[0].into()),
            8 => Value::Text(self.text(MAX_HEADER_BYTES)?),
            9 => {
                let (inner, length) = (self.u32()?, self.u64()?);
                if depth > 2 {
                    return Err("a list in the header lies too deep".into());
                }
                for _ in 0..length {
                    self.value(inner, depth + 1)?;
                }
                Value::List(length)
            }
            10 => Value::Number(self.u64()?),
            11 => u64::try_from(i64::from_le_bytes(self.bytes()?)).map_or(Value::Other, Value::Number),
            12 => {
                self.bytes::<8>()?;
                Value::Other
            }
            other => return Err(format!("the header has a value of the unknown kind {other}")),
        })
    }
}

/// The formats that `gguf_weights.py` computes with as they are: full weights,
/// Q4_0, Q5_0, Q8_0, Q4_K, Q5_K and Q6_K.
const KEPT_PACKED: [u32; 7] = [0, 2, 6, 8, 12, 13, 14];

/// Values in a block and the bytes of one, by the number of the format.
fn block(kind: u32) -> Option<(u64, u64)> {
    Some(match kind {
        0 => (1, 4),
        1 | 30 => (1, 2),
        2 => (32, 18),
        3 => (32, 20),
        6 => (32, 22),
        7 => (32, 24),
        8 => (32, 34),
        10 => (256, 84),
        11 => (256, 110),
        12 => (256, 144),
        13 => (256, 176),
        14 => (256, 210),
        _ => return None,
    })
}

fn read(path: &Path) -> Result<Header, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let file_bytes = file.metadata().map_err(|error| error.to_string())?.len();
    let mut source = Source {
        file: BufReader::new(file).take(MAX_HEADER_BYTES),
        position: 0,
        digest: Sha256::new(),
    };
    if &source.bytes::<4>()? != b"GGUF" {
        return Err("this is no GGUF file".into());
    }
    let version = source.u32()?;
    if !(2..=3).contains(&version) {
        return Err(format!("GGUF version {version} is not known"));
    }
    let (tensor_count, value_count) = (source.u64()?, source.u64()?);
    if tensor_count > MAX_ENTRIES || value_count > MAX_ENTRIES {
        return Err("the header is too long".into());
    }
    let mut values = BTreeMap::new();
    for _ in 0..value_count {
        let key = source.text(MAX_NAME_BYTES)?;
        let kind = source.u32()?;
        values.insert(key, source.value(kind, 0)?);
    }
    let mut tensors = Vec::new();
    for _ in 0..tensor_count {
        let name = source.text(MAX_NAME_BYTES)?;
        let dimensions = source.u32()?;
        if dimensions > 8 {
            return Err(format!("{name} has {dimensions} dimensions"));
        }
        let mut count = 1_u64;
        for _ in 0..dimensions {
            count = count.checked_mul(source.u64()?).ok_or("a matrix is too large")?;
        }
        tensors.push(Tensor { name, values: count, kind: source.u32()?, offset: source.u64()? });
    }
    let alignment = match values.get("general.alignment") {
        Some(Value::Number(alignment)) if alignment.is_power_of_two() => *alignment,
        _ => DEFAULT_ALIGNMENT,
    };
    Ok(Header {
        data: source.position.next_multiple_of(alignment),
        values,
        tensors,
        file_bytes,
        digest: format!("{:x}", source.digest.finalize()),
    })
}

impl Header {
    fn text(&self, key: &str) -> Option<&str> {
        match self.values.get(key) {
            Some(Value::Text(text)) if !text.trim().is_empty() => Some(text),
            _ => None,
        }
    }

    fn number(&self, key: &str) -> Option<u64> {
        match self.values.get(key) {
            Some(Value::Number(number)) => Some(*number),
            _ => None,
        }
    }

    /// Whether the last matrix still lies in the file. `None` for a format
    /// whose size is not known here.
    fn is_complete(&self) -> Option<bool> {
        self.tensors
            .iter()
            .map(|tensor| {
                let (values, bytes) = block(tensor.kind)?;
                let size = tensor.values.checked_div(values)?.checked_mul(bytes)?;
                self.data.checked_add(tensor.offset)?.checked_add(size)
            })
            .try_fold(0, |end: u64, tensor| tensor.map(|tensor| end.max(tensor)))
            .map(|end| end <= self.file_bytes)
    }
}

pub fn is_gguf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("gguf"))
}

fn unreadable(detail: impl ToString) -> Problem {
    Problem::new(ProblemCode::BaseUnreadable).because(detail)
}

/// Reads the facts of a model, or says why it cannot be trained at all.
pub fn inspect(path: &Path) -> Outcome<BaseFacts> {
    let header = read(path).map_err(unreadable)?;
    let kind = header
        .text("general.architecture")
        .ok_or_else(|| unreadable("the file names no architecture"))?;
    if header.number("split.count").is_some_and(|parts| parts > 1) {
        return Err(unreadable("the model is split into several files"));
    }
    if header.is_complete() == Some(false) {
        return Err(unreadable("the file is incomplete"));
    }
    let of_kind = |name: &str| header.number(&format!("{kind}.{name}"));
    if of_kind("expert_count").is_some_and(|experts| experts > 0) {
        return Err(Problem::new(ProblemCode::BaseArchitectureUnsupported)
            .with("architecture", format!("{kind} (mixture of experts)")));
    }
    let required = |name: &str| {
        of_kind(name)
            .filter(|value| (1..=100_000_000).contains(value))
            .map(|value| value as usize)
            .ok_or_else(|| unreadable(format!("the file has no {kind}.{name}")))
    };
    let hidden_size = required("embedding_length")?;
    let vocabulary = match header.values.get("tokenizer.ggml.tokens") {
        Some(Value::List(words)) => *words as usize,
        _ => required("vocab_size")?,
    };
    Ok(BaseFacts {
        model_type: kind.to_string(),
        layers: required("block_count")?,
        hidden_size,
        intermediate_size: required("feed_forward_length").unwrap_or(hidden_size * 4),
        vocabulary,
        quantization_bits: bits(&header),
        weights_bytes: header.file_bytes.saturating_sub(header.data),
        unpacked_weights: header
            .tensors
            .iter()
            .filter(|tensor| !KEPT_PACKED.contains(&tensor.kind))
            .map(|tensor| tensor.values)
            .sum(),
        has_chat_template: header.text("tokenizer.chat_template").is_some(),
        fingerprint: fingerprint_of(&header),
    })
}

/// The bits of the format that most of the weights have. `None` for full ones.
fn bits(header: &Header) -> Option<u32> {
    let mut of_format = BTreeMap::<u32, u64>::new();
    for tensor in &header.tensors {
        *of_format.entry(tensor.kind).or_default() += tensor.values;
    }
    let most = of_format.into_iter().max_by_key(|(_, values)| *values)?.0;
    let (values, bytes) = block(most)?;
    let bits = (bytes * 8 / values) as u32;
    (bits < 16).then_some(bits)
}

/// Everything but the weights themselves, and how large the file is.
fn fingerprint_of(header: &Header) -> String {
    format!("{:x}", Sha256::digest(format!("{} {}", header.file_bytes, header.digest)))
}

pub fn fingerprint(path: &Path) -> Outcome<String> {
    read(path).map(|header| fingerprint_of(&header)).map_err(unreadable)
}

/// The size of a complete file of LoRA matrices, or what is wrong with it.
pub fn check_adapter(path: &Path) -> Result<u64, String> {
    let header = read(path).map_err(|error| format!("no adapter: {error}"))?;
    if header.text("general.type") != Some("adapter") || header.text("adapter.type") != Some("lora") {
        return Err("the file is no adapter".into());
    }
    let matrices = |ending: &str| header.tensors.iter().filter(|tensor| tensor.name.ends_with(ending)).count();
    if matrices(".lora_a") == 0 || matrices(".lora_a") != matrices(".lora_b") {
        return Err("no LoRA matrices in the file".into());
    }
    if header.is_complete() != Some(true) {
        return Err("the file is incomplete".into());
    }
    Ok(header.file_bytes)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn text(text: &str) -> Vec<u8> {
        [&(text.len() as u64).to_le_bytes(), text.as_bytes()].concat()
    }

    /// A file with these values, and one matrix of 32 numbers for each name.
    pub(crate) fn write(path: &Path, values: &[(&str, u32, Vec<u8>)], tensors: &[&str]) {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3_u32.to_le_bytes());
        bytes.extend((tensors.len() as u64).to_le_bytes());
        bytes.extend((values.len() as u64).to_le_bytes());
        for (key, kind, value) in values {
            bytes.extend(text(key));
            bytes.extend(kind.to_le_bytes());
            bytes.extend(value);
        }
        for (place, name) in tensors.iter().enumerate() {
            bytes.extend(text(name));
            bytes.extend(1_u32.to_le_bytes());
            bytes.extend(32_u64.to_le_bytes());
            bytes.extend(8_u32.to_le_bytes());
            bytes.extend((place as u64 * 64).to_le_bytes());
        }
        bytes.resize(bytes.len().next_multiple_of(32), 0);
        bytes.resize(bytes.len() + tensors.len() * 64, 7);
        fs::write(path, bytes).unwrap();
    }

    pub(crate) fn write_model(path: &Path, kind: &str) {
        let number = |value: u32| value.to_le_bytes().to_vec();
        let words = [&8_u32.to_le_bytes()[..], &2_u64.to_le_bytes(), &text("a"), &text("b")].concat();
        let keys: Vec<String> = ["block_count", "embedding_length", "feed_forward_length"]
            .map(|name| format!("{kind}.{name}"))
            .to_vec();
        write(
            path,
            &[
                ("general.architecture", 8, text(kind)),
                (&keys[0], 4, number(2)),
                (&keys[1], 4, number(64)),
                (&keys[2], 4, number(128)),
                ("tokenizer.ggml.tokens", 9, words),
                ("tokenizer.chat_template", 8, text("{{ messages }}")),
            ],
            &["token_embd.weight", "blk.0.attn_q.weight"],
        );
    }

    pub(crate) fn write_adapter(path: &Path) {
        write(
            path,
            &[
                ("general.architecture", 8, text("llama")),
                ("general.type", 8, text("adapter")),
                ("adapter.type", 8, text("lora")),
            ],
            &["blk.0.attn_q.weight.lora_a", "blk.0.attn_q.weight.lora_b"],
        );
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("lm-gguf-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_model_says_what_it_is() {
        let folder = Folder::new();
        let path = folder.0.join("model.gguf");
        write_model(&path, "qwen2");
        let facts = inspect(&path).unwrap();
        assert_eq!((facts.model_type.as_str(), facts.layers, facts.hidden_size), ("qwen2", 2, 64));
        assert_eq!((facts.intermediate_size, facts.vocabulary), (128, 2));
        assert_eq!((facts.quantization_bits, facts.weights_bytes), (Some(8), 128));
        assert_eq!(facts.unpacked_weights, 0);
        assert!(facts.has_chat_template);
        assert_eq!(fingerprint(&path).unwrap(), facts.fingerprint);

        write_model(&path, "llama");
        assert_ne!(fingerprint(&path).unwrap(), facts.fingerprint);
    }

    #[test]
    fn the_trainer_keeps_the_same_formats_packed() {
        let numbers = [("Q4_0", 2), ("Q5_0", 6), ("Q8_0", 8), ("Q4_K", 12), ("Q5_K", 13), ("Q6_K", 14)];
        let (_, source) = super::super::pytorch::SOURCES[1];
        let (_, table) = source.split_once("\nUNPACK = {").unwrap();
        let (table, _) = table.split_once("\n}").unwrap();
        let mut kept: Vec<u32> = table
            .lines()
            .filter_map(|line| line.trim().strip_prefix("Type.")?.split_once(':'))
            .map(|(name, _)| numbers.iter().find(|(known, _)| *known == name).expect("a number").1)
            .collect();
        kept.push(0);
        kept.sort_unstable();
        assert_eq!(kept, KEPT_PACKED);
    }

    #[test]
    fn a_file_that_was_cut_short_is_refused() {
        let folder = Folder::new();
        let (model, adapter) = (folder.0.join("model.gguf"), folder.0.join("adapter.gguf"));
        write_model(&model, "llama");
        write_adapter(&adapter);
        assert_eq!(check_adapter(&adapter), Ok(fs::metadata(&adapter).unwrap().len()));
        assert!(check_adapter(&model).unwrap_err().contains("no adapter"));
        for path in [&model, &adapter] {
            let bytes = fs::read(path).unwrap();
            // The last matrix takes 34 of its 64 bytes.
            for length in [bytes.len() - 31, 40, 3, 0] {
                fs::write(path, &bytes[..length]).unwrap();
                assert!(inspect(path).is_err() && check_adapter(path).is_err(), "{length}");
            }
        }
        fs::write(&model, b"GGUF\x03\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff\0\0\0\0\0\0\0\0").unwrap();
        assert_eq!(inspect(&model).unwrap_err().code, ProblemCode::BaseUnreadable);
    }

    #[test]
    fn a_mixture_of_experts_is_refused_by_name() {
        let folder = Folder::new();
        let path = folder.0.join("model.gguf");
        write(
            &path,
            &[
                ("general.architecture", 8, text("llama")),
                ("llama.expert_count", 4, 8_u32.to_le_bytes().to_vec()),
            ],
            &[],
        );
        assert_eq!(inspect(&path).unwrap_err().code, ProblemCode::BaseArchitectureUnsupported);
    }
}
