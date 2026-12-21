//! A model process owns one verified local GGUF and exchanges JSON lines.
//! There is no repository, tool registry, provider login or model downloader here.
mod stream;
use anyhow::{Context, Result, ensure};
use mistralrs::{Constraint, GgufModelBuilder, RequestBuilder, TextMessageRole, TokenSource};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
    time::Instant,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Prompt {
    system: String,
    prompt: String,
    max_tokens: usize,
    schema: Option<Value>,
    #[serde(default)]
    stream: bool,
}
fn peak_mib() -> u64 {
    // SAFETY: getrusage initializes this buffer without retaining a reference.
    let mut stats = std::mem::MaybeUninit::<libc::rusage>::uninit();
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, stats.as_mut_ptr()) } != 0 {
        return 0;
    }
    let used = unsafe { stats.assume_init() }.ru_maxrss.max(0) as u64;
    if cfg!(target_os = "macos") {
        used / 1048576
    } else {
        used / 1024
    }
}
fn reply(data: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &data)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next().context("supply one local model path")?;
    let backend = if cfg!(feature = "metal") {
        "metal"
    } else if cfg!(feature = "cuda") {
        "cuda"
    } else {
        "cpu"
    };
    if first == "--backend" {
        println!("{backend}");
        return Ok(());
    }
    kithrail_supervision::watch_controller()?;
    // This must be the first argument. An older worker treats it as an
    // invalid weights path and fails closed before opening the GGUF.
    let local_format = first == "--local-format";
    let (template, weights) = if local_format {
        let template = PathBuf::from(args.next().context("missing trusted formatter")?);
        ensure!(
            template.is_absolute()
                && template
                    .file_name()
                    .is_some_and(|f| f == "kithrail-format.json")
                && template.symlink_metadata()?.is_file(),
            "invalid formatter path"
        );
        (Some(template), args.next().context("missing model path")?)
    } else {
        (None, first)
    };
    let path = PathBuf::from(weights).canonicalize()?;
    ensure!(
        path.is_file() && path.extension().is_some_and(|s| s == "gguf"),
        "expected a regular GGUF"
    );
    let cpu = args.next().is_some_and(|a| a == "--cpu");
    let start = Instant::now();
    let mut builder = GgufModelBuilder::new(
        path.parent().unwrap().display(),
        vec![path.file_name().unwrap().to_string_lossy()],
    )
    .with_token_source(TokenSource::None)
    .with_max_num_seqs(1)
    .with_prefix_cache_n(None);
    if let Some(template) = template {
        // In mistral.rs 0.8.1 an explicit .json config suppresses the
        // embedded GGUF template. No remote configuration is in scope.
        builder = builder.with_chat_template(template.to_str().context("invalid format path")?);
    }
    if cpu {
        builder = builder.with_force_cpu();
        // Metal and CPU have different placement requirements. For an
        // explicitly CPU-only process with a freshly checked host budget
        // there is no device split to estimate. The older memory counter
        // in the automatic mapper subtracts compressed pages twice on Macs.
        #[cfg(target_os = "macos")]
        if args.next().is_some_and(|a| a == "--host-cpu-checked") {
            builder = builder.with_device_mapping(mistralrs::DeviceMapSetting::dummy());
        }
    } else if backend != "cpu" {
        ensure!(
            !mistralrs::best_device(false)?.is_cpu(),
            "accelerator unavailable"
        );
    }
    let model = match builder.build().await {
        Ok(model) => model,
        Err(e) => {
            let error = if e.to_string().contains("does not fit on the devices") {
                "resources"
            } else {
                "load"
            };
            reply(json!({"ready":false,"error":error}))?;
            return Err(e);
        }
    };
    reply(
        json!({"ready":true,"local_format":local_format,"stream_version":1,"backend":if cpu{"cpu"}else{backend},"load_ms":start.elapsed().as_millis()}),
    )?;
    for line in io::stdin().lock().lines() {
        let line = line?;
        ensure!(line.len() <= 1_048_576, "request too large");
        let mut p: Prompt = serde_json::from_str(&line)?;
        ensure!((1..=8192).contains(&p.max_tokens), "invalid token budget");
        if let Some(schema) = p.schema.as_mut() {
            // Show the expected shape to the model as well as the decoder.
            // Unbounded whitespace lets a small model spend its entire budget
            // between two otherwise valid object members.
            p.system.push_str(&format!(
                "\nRespond with compact JSON matching this schema: {schema}"
            ));
            ensure!(schema.is_object(), "schema must be an object");
            schema["x-guidance"] = json!({"whitespace_flexible":false});
        }
        let mut req = RequestBuilder::new()
            .add_message(TextMessageRole::System, p.system)
            .add_message(TextMessageRole::User, p.prompt)
            .enable_thinking(false)
            .set_deterministic_sampler()
            .set_sampler_max_len(p.max_tokens)
            .set_sampler_stop_toks(mistralrs::StopTokens::Seqs(vec![
                "<|endoftext|>".into(),
                "<|im_end|>".into(),
            ]));
        if let Some(schema) = p.schema {
            req = req.set_constraint(Constraint::JsonSchema(schema));
        }
        let start = Instant::now();
        if p.stream {
            match stream::run(&model, req).await {
                Ok(receipt) => reply(receipt)?,
                Err(_) => reply(json!({"error":"stream failed"}))?,
            }
            continue;
        }
        match model.send_chat_request(req).await {
            Ok(res) => {
                let text = res
                    .choices
                    .first()
                    .and_then(|c| c.message.content.as_ref())
                    .context("empty response")?;
                let text = text
                    .trim_end_matches("<|endoftext|>")
                    .trim_end_matches("<|im_end|>");
                reply(
                    json!({"text":text,"peak_mib":peak_mib(),"input":res.usage.prompt_tokens,"output":res.usage.completion_tokens,"millis":start.elapsed().as_millis()}),
                )?;
            }
            Err(e) => reply(json!({"error":e.to_string()}))?,
        }
    }
    Ok(())
}
