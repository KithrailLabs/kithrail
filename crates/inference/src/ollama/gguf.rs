//! Parse only bounded GGUF metadata and tensor descriptors. The runtime never
//! interprets a model's chat template or evaluates model-supplied instructions.
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{BufReader, Read, Seek},
};

const HEADER_LIMIT: u64 = 64 << 20;
const MIB: u64 = 1 << 20;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Info {
    pub tensor_kinds: BTreeSet<u32>,
    pub architecture: String,
    pub family: &'static str,
    pub license: Option<String>,
    pub format: Option<super::hub::Format>,
    pub context: u32,
    pub ram_mib: u32,
}

// Text architectures handled by the normal GGUF loader in the pinned
// mistral.rs worker. Extra assets and executable model code are never imported.
fn family(arch: &str) -> Result<&'static str> {
    Ok(match arch {
        "qwen2" => "Qwen2",
        "qwen3" | "qwen3moe" => "Qwen3",
        "llama" => "Llama",
        "mistral3" => "Mistral",
        "phi2" | "phi3" => "Phi",
        "starcoder2" => "StarCoder2",
        _ => bail!(
            "The installed Rust worker does not support the GGUF architecture {arch}. Choose a supported text model."
        ),
    })
}

struct Header<'a> {
    reader: BufReader<&'a File>,
    position: u64,
    limit: u64,
}

impl Header<'_> {
    fn advance(&mut self, len: u64) -> Result<()> {
        ensure!(
            len <= self.limit - self.position,
            "GGUF header is truncated or exceeds 64 MiB"
        );
        self.position += len;
        Ok(())
    }
    fn read<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.advance(N as u64)?;
        let mut b = [0u8; N];
        self.reader
            .read_exact(&mut b)
            .context("Truncated GGUF header")?;
        Ok(b)
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.read()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.read()?))
    }
    fn skip(&mut self, len: u64) -> Result<()> {
        self.advance(len)?;
        self.reader.seek_relative(len as i64)?;
        Ok(())
    }
    fn text(&mut self, max: u64) -> Result<String> {
        let len = self.u64()?;
        ensure!(
            len > 0 && len <= max,
            "Invalid length in a GGUF metadata field"
        );
        self.advance(len)?;
        let mut bytes = vec![0; len as usize];
        self.reader.read_exact(&mut bytes)?;
        String::from_utf8(bytes).context("Invalid UTF-8 in a GGUF field")
    }
    fn array(&mut self, kind: u32, count: u64) -> Result<()> {
        ensure!(count <= 1_000_000, "Oversized GGUF array");
        let size = match kind {
            0 | 1 | 7 => 1,
            2 | 3 => 2,
            4..=6 => 4,
            10..=12 => 8,
            8 => {
                for _ in 0..count {
                    let len = self.u64()?;
                    self.skip(len)?;
                }
                return Ok(());
            }
            _ => bail!("Unsupported GGUF metadata type {kind}"),
        };
        self.skip(count * size)
    }
}

// GGML tensor format IDs and (values, bytes) per block supported by Candle.
// Check all offsets, sizes and alignment before an inference worker sees them.
fn tensor_bytes(kind: u32, elements: u64) -> Result<u64> {
    let (block, bytes) = match kind {
        0 => (1, 4),
        1 | 30 => (1, 2),
        2 => (32, 18),
        3 => (32, 20),
        6 => (32, 22),
        7 => (32, 24),
        8 => (32, 34),
        9 => (32, 36),
        10 => (256, 84),
        11 => (256, 110),
        12 => (256, 144),
        13 => (256, 176),
        14 => (256, 210),
        15 => (256, 292),
        _ => bail!(
            "Unsupported GGUF tensor type {kind}. Choose a supported quantization such as Q4_K_M or Q8_0."
        ),
    };
    ensure!(
        elements.is_multiple_of(block),
        "Misaligned quantized tensor"
    );
    (elements / block)
        .checked_mul(bytes)
        .context("GGUF tensor size overflow")
}

fn tensors(h: &mut Header<'_>, count: u64, alignment: u64, bytes: u64) -> Result<BTreeSet<u32>> {
    ensure!(
        (1..=4096).contains(&alignment) && alignment.is_power_of_two(),
        "Invalid GGUF alignment"
    );
    let mut spans = Vec::new();
    let mut kinds = BTreeSet::new();
    let mut names = BTreeSet::new();
    for _ in 0..count {
        ensure!(names.insert(h.text(256)?), "Duplicate tensor in GGUF file");
        let dims = h.u32()?;
        ensure!((1..=4).contains(&dims), "Unsupported GGUF tensor rank");
        let mut elements = 1u64;
        for _ in 0..dims {
            let dim = h.u64()?;
            ensure!(
                (1..=1 << 30).contains(&dim),
                "Invalid GGUF tensor dimension"
            );
            elements = elements
                .checked_mul(dim)
                .context("GGUF dimensions overflow")?;
        }
        let kind = h.u32()?;
        let len = tensor_bytes(kind, elements)?;
        kinds.insert(kind);
        let offset = h.u64()?;
        ensure!(
            offset.is_multiple_of(alignment),
            "Invalid GGUF tensor offset"
        );
        spans.push((
            offset,
            offset
                .checked_add(len)
                .context("GGUF tensor offset overflow")?,
        ));
    }
    ensure!(
        names.contains("token_embd.weight") && names.contains("output_norm.weight"),
        "Missing language model tensors. Choose a complete text generation model."
    );
    let start = h.position.next_multiple_of(alignment);
    spans.sort_unstable();
    let mut previous = 0;
    for (offset, end) in spans {
        ensure!(
            offset >= previous && end <= bytes.saturating_sub(start),
            "Overlapping or truncated GGUF tensor data"
        );
        previous = end;
    }
    Ok(kinds)
}

pub(super) fn inspect(file: &File, bytes: u64) -> Result<Info> {
    parse(file, bytes, false)
}
pub(super) fn inspect_trial(file: &File, bytes: u64) -> Result<Info> {
    parse(file, bytes, true)
}
fn parse(file: &File, bytes: u64, local_format: bool) -> Result<Info> {
    let mut h = Header {
        reader: BufReader::with_capacity(128 * 1024, file),
        position: 0,
        limit: bytes.min(HEADER_LIMIT),
    };
    h.reader.rewind()?;
    ensure!(
        h.read::<4>()? == *b"GGUF",
        "This Ollama model is not GGUF. Choose a single-file GGUF text model."
    );
    let version = h.u32()?;
    ensure!(
        matches!(version, 2 | 3),
        "GGUF version {version} is unsupported. Use version 2 or 3."
    );
    let count = h.u64()?;
    let pairs = h.u64()?;
    ensure!(
        (1..=100_000).contains(&count) && (1..=4096).contains(&pairs),
        "Invalid GGUF tensor or metadata count"
    );
    let mut arch = None;
    let mut license = None;
    let mut numbers = BTreeMap::new();
    let mut keys = BTreeSet::new();
    let (mut vocabulary, mut template, mut tokenizer) = (false, false, false);
    let mut markers = super::hub::Markers::default();
    for _ in 0..pairs {
        let key = h.text(512)?;
        ensure!(keys.insert(key.clone()), "Duplicate GGUF metadata field");
        let kind = h.u32()?;
        ensure!(
            !key.starts_with("tokenizer.chat_template")
                || (key == "tokenizer.chat_template" && kind == 8),
            "Multiple or unsupported embedded chat templates"
        );
        match (key.as_str(), kind) {
            ("general.architecture", 8) => {
                let value = h.text(64)?.to_ascii_lowercase();
                ensure!(
                    kithrail_core::valid_name(&value),
                    "Invalid GGUF architecture"
                );
                family(&value)?;
                arch = Some(value);
            }
            ("general.type", 8) => ensure!(
                h.text(64)? == "model",
                "An adapter or projector needs its base model. Select a standalone text model."
            ),
            ("general.license", 8) => {
                let name = h.text(4096)?;
                license = Some(kithrail_core::ModelLicense::parse(&name)?.to_string());
            }
            ("general.license", _) => {
                bail!("The GGUF license declaration is not a single identifier")
            }
            ("tokenizer.ggml.model", 8) => {
                let name = h.text(64)?;
                ensure!(
                    matches!(name.as_str(), "llama" | "gpt2" | "replit"),
                    "The embedded GGUF tokenizer is unsupported by this worker"
                );
                tokenizer = true;
            }
            ("tokenizer.chat_template", 8) => {
                let n = h.u64()?;
                ensure!(n <= 1_048_576, "Oversized GGUF chat template");
                h.skip(n)?;
                template = n > 0;
            }
            (_, 9) => {
                let item = h.u32()?;
                let n = h.u64()?;
                if key == "tokenizer.ggml.tokens" {
                    vocabulary = item == 8 && n >= 128;
                    if vocabulary && local_format {
                        ensure!(n <= 1_000_000, "Oversized vocabulary");
                        let mut bytes = [0u8; 32];
                        for index in 0..n {
                            let len = h.u64()?;
                            if (6..=32).contains(&len) {
                                h.advance(len)?;
                                let token = &mut bytes[..len as usize];
                                h.reader.read_exact(token)?;
                                markers.observe(index, token)?;
                            } else {
                                h.skip(len)?;
                            }
                        }
                        continue;
                    }
                }
                h.array(item, n)?;
            }
            (_, 0 | 2 | 4 | 10) => {
                let v = match kind {
                    0 => u64::from(h.read::<1>()?[0]),
                    2 => u64::from(u16::from_le_bytes(h.read()?)),
                    4 => u64::from(h.u32()?),
                    _ => h.u64()?,
                };
                numbers.insert(key, v);
            }
            _ => h.array(kind, 1)?,
        }
    }
    let architecture = arch.context("Missing general.architecture in GGUF metadata")?;
    let family = family(&architecture)?;
    ensure!(
        numbers.get("split.count").copied().unwrap_or(1) == 1,
        "Split GGUF models need all shards. Choose a single-file model."
    );
    ensure!(
        tokenizer && vocabulary,
        "This GGUF has no self-contained tokenizer. Select a model with an embedded tokenizer."
    );
    ensure!(
        template || local_format,
        "Missing chat template in the weights. Select a chat GGUF with an embedded template. Ollama prompt layers are not executed."
    );
    let get = |key: &str| numbers.get(&format!("{architecture}.{key}")).copied();
    let bounded = |name: &str, v: Option<u64>, max: u64| -> Result<u64> {
        v.filter(|n| (1..=max).contains(n))
            .with_context(|| format!("Missing or invalid {architecture}.{name} in GGUF metadata"))
    };
    let layers = bounded("block_count", get("block_count"), 512)?;
    let embedding = bounded("embedding_length", get("embedding_length"), 131072)?;
    let heads = bounded("attention.head_count", get("attention.head_count"), 2048)?;
    let kv = bounded(
        "attention.head_count_kv",
        get("attention.head_count_kv").or(Some(heads)),
        heads,
    )?;
    let key = bounded(
        "attention.key_length",
        get("attention.key_length").or(Some(embedding / heads)),
        4096,
    )?;
    let value = bounded(
        "attention.value_length",
        get("attention.value_length").or(Some(key)),
        4096,
    )?;
    let max = bounded("context_length", get("context_length"), 16_777_216)?;
    ensure!(
        max >= 2048,
        "The model has less than 2,048 tokens of context. Choose a larger context for agent work."
    );
    let context = max.min(8192);
    let tensor_kinds = tensors(
        &mut h,
        count,
        numbers.get("general.alignment").copied().unwrap_or(32),
        bytes,
    )?;
    // Budget for the weights, an FP32 KV cache at the admitted context, and
    // worker overhead. The host reserve and guest memory apply separately.
    let cache = 4 * layers * kv * (key + value) * context;
    let ram = bytes.div_ceil(MIB) + cache.div_ceil(MIB) + 1024 + bytes.div_ceil(4 * MIB);
    let ram_mib = u32::try_from(ram).context("Model exceeds the runtime memory range")?;
    let format = markers.detect(
        &architecture,
        numbers.get("tokenizer.ggml.eos_token_id").copied(),
    );
    Ok(Info {
        tensor_kinds,
        architecture,
        family,
        license,
        format,
        context: context as u32,
        ram_mib,
    })
}
