fn word(data: &mut Vec<u8>, n: u32) {
    data.extend(n.to_le_bytes());
}
fn long(data: &mut Vec<u8>, n: u64) {
    data.extend(n.to_le_bytes());
}
fn text(data: &mut Vec<u8>, s: &str) {
    long(data, s.len() as u64);
    data.extend(s.as_bytes());
}

// Structurally complete fixture for the header scanner. It cannot generate
// anything. Actual inference is covered by the opt-in isolated worker test.
pub(super) fn gguf(arch: &str, ty: u32, second: u64, template: bool) -> Vec<u8> {
    let mut data = b"GGUF".to_vec();
    word(&mut data, 3);
    long(&mut data, 2);
    long(&mut data, 8 + u64::from(template));
    for (k, v) in [
        ("general.architecture", arch),
        ("general.license", "MIT"),
        ("tokenizer.ggml.model", "gpt2"),
    ] {
        text(&mut data, k);
        word(&mut data, 8);
        text(&mut data, v);
    }
    if template {
        text(&mut data, "tokenizer.chat_template");
        word(&mut data, 8);
        text(&mut data, "{{messages}}");
    }
    for (k, v) in [
        ("block_count", 8),
        ("context_length", 16384),
        ("attention.head_count", 16),
        ("embedding_length", 256),
    ] {
        text(&mut data, &format!("{arch}.{k}"));
        word(&mut data, 4);
        word(&mut data, v);
    }
    text(&mut data, "tokenizer.ggml.tokens");
    word(&mut data, 9);
    word(&mut data, 8);
    long(&mut data, 128);
    for i in 0..128 {
        text(&mut data, &format!("token{i}"));
    }
    for (key, offset) in [("token_embd.weight", 0), ("output_norm.weight", second)] {
        text(&mut data, key);
        word(&mut data, 1);
        long(&mut data, 8);
        word(&mut data, ty);
        long(&mut data, offset);
    }
    data.resize(data.len().next_multiple_of(32) + 64, 0);
    data
}
