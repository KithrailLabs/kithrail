//! Local stream protocol version 1. Only assistant content crosses the pipe.
//! The final frame contains usage and the complete text so the parent can
//! detect a missing or repeated fragment. Fragments alone never finish a job.
use crate::{peak_mib, reply};
use anyhow::{Context, Result, bail, ensure};
use mistralrs::{Model, RequestBuilder, Response};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const END: [&str; 2] = ["<|endoftext|>", "<|im_end|>"];

#[derive(Default)]
struct Output {
    text: String,
    sent: usize,
}

impl Output {
    fn push(&mut self, s: &str) -> Result<()> {
        ensure!(
            self.text.len() + s.len() <= 512 * 1024,
            "response too large"
        );
        self.text.push_str(s);
        Ok(())
    }

    // Hold back a possible partial stop marker. Never split a UTF-8 scalar.
    fn flush(&mut self, finished: bool) -> &str {
        let start = self.sent;
        self.sent = if finished {
            let n = self
                .text
                .trim_end_matches(END[0])
                .trim_end_matches(END[1])
                .len();
            self.text.truncate(n.max(start));
            self.text.len()
        } else {
            let pending = &self.text[start..];
            let hold = END
                .iter()
                .flat_map(|marker| {
                    (1..=marker.len())
                        .rev()
                        .find(|&n| pending.ends_with(&marker[..n]))
                })
                .max()
                .unwrap_or(0);
            self.text.len() - hold
        };
        &self.text[start..self.sent]
    }
}

pub async fn run(model: &Model, req: RequestBuilder) -> Result<Value> {
    let started = Instant::now();
    let mut last = started;
    let mut stream = model.stream_chat_request(req).await?;
    let mut output = Output::default();
    while let Some(response) = stream.next().await {
        let Response::Chunk(chunk) = response else {
            bail!("unexpected inference response")
        };
        ensure!(chunk.choices.len() == 1, "expected one completion");
        let choice = &chunk.choices[0];
        ensure!(
            choice.index == 0 && choice.delta.tool_calls.is_none(),
            "unexpected tool or choice"
        );
        if let Some(s) = &choice.delta.content {
            output.push(s)?;
        }
        let done = choice.finish_reason.is_some();
        if done || last.elapsed() >= Duration::from_millis(100) || output.sent == 0 {
            let delta = output.flush(done);
            if !delta.is_empty() {
                reply(json!({"delta":delta}))?;
                last = Instant::now();
            }
        }
        if done {
            let usage = chunk.usage.context("missing completion usage")?;
            ensure!(
                usage.prompt_tokens > 0 && usage.completion_tokens > 0 && !output.text.is_empty(),
                "empty or unmetered completion"
            );
            return Ok(
                json!({"text":output.text,"peak_mib":peak_mib(),"input":usage.prompt_tokens,
                "output":usage.completion_tokens,"millis":started.elapsed().as_millis()}),
            );
        }
    }
    bail!("completion ended without a receipt")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_markers_and_utf8() -> Result<()> {
        for marker in END {
            for n in 0..=marker.len() {
                let mut output = Output::default();
                output.push("列車 α")?;
                output.push(&marker[..n])?;
                assert_eq!(output.flush(false), "列車 α");
                output.push(&marker[n..])?;
                assert_eq!(output.flush(true), "");
                assert_eq!(output.text, "列車 α");
            }
        }
        let mut output = Output::default();
        output.push("a <")?;
        assert_eq!(output.flush(false), "a ");
        output.push(" b 🚉")?;
        assert_eq!(output.flush(true), "< b 🚉");
        assert_eq!(output.text, "a < b 🚉");
        Ok(())
    }
}
