//! Local formats are compiled into Kithrail. The untrusted tokenizer may
//! match a known family or fail, but supplies no template source.
use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    ChatMl,
    Qwen3,
    Llama3,
    Phi3,
}

#[derive(Default)]
pub(in crate::ollama) struct Markers(BTreeMap<&'static str, u64>);

impl Markers {
    pub(in crate::ollama) fn observe(&mut self, index: u64, token: &[u8]) -> Result<()> {
        for marker in [
            "<|im_start|>",
            "<|im_end|>",
            "<|begin_of_text|>",
            "<|start_header_id|>",
            "<|end_header_id|>",
            "<|eot_id|>",
            "<|user|>",
            "<|system|>",
            "<|assistant|>",
            "<|end|>",
        ] {
            if marker.as_bytes() == token {
                ensure!(
                    self.0.insert(marker, index).is_none(),
                    "Ambiguous chat control tokens"
                );
                break;
            }
        }
        Ok(())
    }
    pub(in crate::ollama) fn detect(&self, arch: &str, eos: Option<u64>) -> Option<Format> {
        let is_end = |name: &str| self.0.get(name).is_some_and(|&n| eos == Some(n));
        let has = |names: &[&str]| names.iter().all(|n| self.0.contains_key(n));
        match arch {
            "qwen2" | "qwen3" | "qwen3moe" | "llama" | "starcoder2" | "mistral3"
                if is_end("<|im_end|>") && has(&["<|im_start|>"]) =>
            {
                Some(if arch.starts_with("qwen3") {
                    Format::Qwen3
                } else {
                    Format::ChatMl
                })
            }
            "llama"
                if is_end("<|eot_id|>")
                    && has(&[
                        "<|begin_of_text|>",
                        "<|start_header_id|>",
                        "<|end_header_id|>",
                    ]) =>
            {
                Some(Format::Llama3)
            }
            "phi3" if is_end("<|end|>") && has(&["<|system|>", "<|assistant|>", "<|user|>"]) => {
                Some(Format::Phi3)
            }
            _ => None,
        }
    }
}
impl Format {
    pub(crate) fn local_config(self) -> Vec<u8> {
        let source = match self {
            Self::ChatMl => {
                "{% for m in messages %}<|im_start|>{{ m.role }}{{ '\\n' }}{{ m.content }}<|im_end|>{{ '\\n' }}{% endfor %}<|im_start|>assistant{{ '\\n' }}"
            }
            Self::Qwen3 => {
                "{% for m in messages %}<|im_start|>{{ m.role }}{{ '\\n' }}{{ m.content }}<|im_end|>{{ '\\n' }}{% endfor %}<|im_start|>assistant{{ '\\n<think>\\n\\n</think>\\n\\n' }}"
            }
            Self::Llama3 => {
                "<|begin_of_text|>{% for m in messages %}<|start_header_id|>{{ m.role }}<|end_header_id|>{{ '\\n\\n' }}{{ m.content }}<|eot_id|>{% endfor %}<|start_header_id|>assistant<|end_header_id|>{{ '\\n\\n' }}"
            }
            Self::Phi3 => {
                "{% for m in messages %}<|{{ m.role }}|>{{ '\\n' }}{{ m.content }}<|end|>{{ '\\n' }}{% endfor %}<|assistant|>{{ '\\n' }}"
            }
        };
        serde_json::json!({"chat_template":source})
            .to_string()
            .into_bytes()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokenizer_and_end_token_select_only_local_constants() -> Result<()> {
        let mut tokens = Markers::default();
        tokens.observe(1, b"<|im_start|>")?;
        assert!(tokens.detect("qwen2", Some(2)).is_none());
        tokens.observe(2, b"<|im_end|>")?;
        assert_eq!(tokens.detect("qwen2", Some(2)), Some(Format::ChatMl));
        assert_eq!(tokens.detect("qwen3", Some(2)), Some(Format::Qwen3));
        assert_eq!(tokens.detect("qwen3", Some(1)), None);
        assert_eq!(tokens.detect("phi3", Some(2)), None);
        assert!(tokens.observe(3, b"<|im_end|>").is_err());
        for id in [Format::ChatMl, Format::Qwen3, Format::Llama3, Format::Phi3] {
            let value: Value = serde_json::from_slice(&id.local_config())?;
            assert_eq!(value.as_object().unwrap().len(), 1);
            assert!(
                value["chat_template"]
                    .as_str()
                    .unwrap()
                    .contains("m.content")
            );
        }
        Ok(())
    }
}
