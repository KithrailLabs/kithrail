use super::*;
use reqwest::header::HeaderValue;

// Anthropic Messages SSE. A syntactically complete JSON object is still
// provisional until its text block and end_turn receipt have both closed.
#[derive(Default)]
struct Messages {
    input: u64,
    output: u64,
    text: String,
    complete: bool,
    next_block: u64,
    open: bool,
    started: bool,
    summary: bool,
    reason: Option<String>,
}
impl Messages {
    fn append(&mut self, delta: &str, stream: &Stream) -> Result<()> {
        ensure!(
            self.text.len() + delta.len() <= 1_048_576,
            "oversized message"
        );
        if !delta.is_empty() {
            self.text.push_str(delta);
            stream(Update::Text {
                delta: delta.into(),
            });
        }
        Ok(())
    }

    fn event(&mut self, data: &Value, stream: &Stream, model: &str) -> Result<()> {
        let kind = data["type"].as_str().context("missing event type")?;
        if kind == "ping" {
            return Ok(());
        }
        ensure!(!self.complete, "unexpected data after Claude reply");
        if kind == "message_start" {
            let message = &data["message"];
            ensure!(
                !self.started
                    && message["role"] == "assistant"
                    && message["model"] == model
                    && message["content"].as_array().is_some_and(Vec::is_empty),
                "unexpected model, initial content or duplicate Claude stream"
            );
            let usage = &message["usage"];
            self.input = usage["input_tokens"]
                .as_u64()
                .context("missing token usage")?;
            for field in ["cache_creation_input_tokens", "cache_read_input_tokens"] {
                if !usage[field].is_null() {
                    self.input = self
                        .input
                        .checked_add(usage[field].as_u64().context("invalid cache usage")?)
                        .context("invalid token total")?;
                }
            }
            // Preserve the provider's first measurement if the stream is
            // interrupted before the final message_delta.
            stream(Update::Usage {
                input: self.input,
                output: usage["output_tokens"].as_u64().unwrap_or_default(),
            });
            self.started = true;
            return Ok(());
        }
        ensure!(self.started, "missing initial event");
        if kind.starts_with("content_block_") {
            ensure!(
                !self.summary && data["index"].as_u64() == Some(self.next_block),
                "out of order Claude content"
            );
        }
        match kind {
            "content_block_start" => {
                let block = &data["content_block"];
                ensure!(
                    !self.open && block["type"] == "text",
                    "unexpected provider tool request or overlapping block"
                );
                self.open = true;
                self.append(
                    block["text"].as_str().context("missing initial text")?,
                    stream,
                )?;
            }
            "content_block_delta" => {
                ensure!(
                    self.open && data["delta"]["type"] == "text_delta",
                    "unexpected content type or closed block"
                );
                self.append(
                    data["delta"]["text"]
                        .as_str()
                        .context("expected text only")?,
                    stream,
                )?;
            }
            "content_block_stop" => {
                ensure!(self.open, "no open text block");
                self.open = false;
                self.next_block += 1;
            }
            "message_delta" => {
                ensure!(
                    !self.open && self.next_block > 0 && data["delta"].is_object(),
                    "summary outside a completed text response"
                );
                self.summary = true;
                let usage = &data["usage"]["output_tokens"];
                if !usage.is_null() {
                    let n = usage.as_u64().context("invalid output usage")?;
                    ensure!(n >= self.output, "non-cumulative token usage");
                    self.output = n;
                    stream(Update::Usage {
                        input: self.input,
                        output: n,
                    });
                }
                if !data["delta"]["stop_reason"].is_null() {
                    let reason = data["delta"]["stop_reason"]
                        .as_str()
                        .context("invalid stop reason")?;
                    ensure!(
                        self.reason.as_ref().is_none_or(|r| r == reason),
                        "conflicting stop reasons"
                    );
                    self.reason = Some(reason.into());
                }
            }
            "message_stop" => {
                ensure!(
                    self.summary && self.reason.is_some() && self.output > 0,
                    "missing final usage or stop reason"
                );
                self.complete = true;
            }
            _ => bail!("unexpected Anthropic message"),
        }
        Ok(())
    }
}

#[derive(Default)]
struct Event {
    name: Option<String>,
    data: Vec<u8>,
}

impl Event {
    // SSE boundaries may fall anywhere in a JSON string or Unicode scalar.
    // Reassemble bytes first, then check both event names before dispatch.
    fn line(
        &mut self,
        line: &[u8],
        messages: &mut Messages,
        stream: &Stream,
        model: &str,
    ) -> Result<()> {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            if self.name.is_none() && self.data.is_empty() {
                return Ok(());
            }
            let data: Value = serde_json::from_slice(&self.data)?;
            let name = self.name.take().context("missing Claude event name")?;
            ensure!(data["type"] == name, "Claude event names differ");
            self.data.clear();
            return messages.event(&data, stream, model);
        }
        if let Some(name) = line.strip_prefix(b"event:") {
            ensure!(
                self.name.is_none() && name.len() <= 128,
                "invalid event name"
            );
            self.name = Some(std::str::from_utf8(name)?.trim().to_owned());
        } else if let Some(value) = line.strip_prefix(b"data:") {
            ensure!(
                self.data.len() + value.len() < 2_097_152,
                "oversized SSE frame"
            );
            self.data
                .extend_from_slice(value.strip_prefix(b" ").unwrap_or(value));
            self.data.push(b'\n');
        }
        Ok(())
    }
}
fn content(prompt: &str, images: &[Screenshot]) -> Value {
    use base64::{Engine, engine::general_purpose::STANDARD};
    if images.is_empty() {
        return json!(prompt);
    }
    let mut items = vec![];
    for image in images {
        items.push(json!({"type":"text","text":format!("Rendered check {}",image.check)}));
        items.push(json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":STANDARD.encode(&image.png)}}));
    }
    items.push(json!({"type":"text","text":prompt}));
    Value::Array(items)
}
fn advertised(data: &Value) -> Vec<AvailableModel> {
    data["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            if m["capabilities"]["structured_outputs"]["supported"] != true {
                return None;
            }
            AvailableModel::new(
                m["id"].as_str()?,
                m["capabilities"]["image_input"]["supported"] == true,
                m["max_input_tokens"].as_u64().unwrap_or(16384),
            )
        })
        .collect()
}
// Never accept the API origin, credential or redirect policy from project data.
struct Api {
    client: reqwest::Client,
    credential: HeaderValue,
    #[cfg(test)]
    fixture: Option<std::net::SocketAddr>,
}

impl Api {
    fn transport() -> reqwest::ClientBuilder {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
    }

    fn connect(alias: &str, limit: Duration) -> Result<Self> {
        let key = kithrail_identity::vault_get(alias)?;
        let mut credential = HeaderValue::from_str(&key)?;
        credential.set_sensitive(true);
        Ok(Self {
            client: Self::transport().https_only(true).timeout(limit).build()?,
            credential,
            #[cfg(test)]
            fixture: None,
        })
    }

    fn request(&self, method: reqwest::Method, path: &'static str) -> reqwest::RequestBuilder {
        let url = format!("https://api.anthropic.com/v1/{path}");
        #[cfg(test)]
        let url = match self.fixture {
            Some(address) => {
                assert!(address.ip().is_loopback());
                format!("http://{address}/v1/{path}")
            }
            None => url,
        };
        self.client
            .request(method, url)
            .header("anthropic-version", "2023-06-01")
            .header("x-api-key", self.credential.clone())
    }

    async fn send(&self, request: reqwest::Request, expected: &str) -> Result<reqwest::Response> {
        let response = self.client.execute(request).await?;
        // error_for_status alone accepts 3xx. A redirect is neither a catalog
        // nor a completed turn, even if it contains a well-formed body.
        ensure!(
            response.status() == reqwest::StatusCode::OK,
            "Claude request failed ({})",
            response.status()
        );
        ensure!(
            response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|header| header.to_str().ok())
                .and_then(|value| value.split(';').next())
                .is_some_and(|value| value.trim().eq_ignore_ascii_case(expected)),
            "unexpected Claude response format"
        );
        Ok(response)
    }

    async fn models(&self) -> Result<Vec<AvailableModel>> {
        let mut seen = BTreeSet::new();
        let mut next: Option<String> = None;
        let mut models = vec![];
        for _ in 0..10 {
            let mut request = self.request(reqwest::Method::GET, "models?limit=100");
            if let Some(cursor) = next.take() {
                request = request.query(&[("after_id", cursor)]);
            }
            let mut response = self.send(request.build()?, "application/json").await?;
            let mut output = vec![];
            while let Some(chunk) = response.chunk().await? {
                ensure!(
                    output.len() + chunk.len() <= 2_097_152,
                    "model list too large"
                );
                output.extend_from_slice(&chunk);
            }
            let data: Value = serde_json::from_slice(&output)?;
            let page = data["data"]
                .as_array()
                .context("invalid Claude model page")?;
            ensure!(page.len() <= 100, "oversized Claude model page");
            models.extend(advertised(&data));
            if !data["has_more"]
                .as_bool()
                .context("invalid model page flag")?
            {
                return Ok(models);
            }
            let cursor = data["last_id"].as_str().context("missing model cursor")?;
            ensure!(
                !cursor.is_empty()
                    && cursor.len() <= 256
                    && page.last().and_then(|item| item["id"].as_str()) == Some(cursor)
                    && seen.insert(cursor.to_owned()),
                "invalid or repeated Claude model cursor"
            );
            next = Some(cursor.to_owned());
        }
        bail!("Claude model list exceeded page limit")
    }

    async fn messages(
        &self,
        model: &str,
        p: &Prompt,
        images: &[Screenshot],
        dispatch: Dispatch<'_>,
    ) -> Result<Completion> {
        let start = Instant::now();
        let request = self
            .request(reqwest::Method::POST, "messages")
            .json(&body(model, p, images)?)
            .build()?;
        let s = dispatch.start("claude")?;
        parse(
            self.send(request, "text/event-stream").await?,
            s,
            start,
            model,
        )
        .await
    }
}

pub(super) async fn catalog(alias: &str) -> Result<Vec<AvailableModel>> {
    let limit = Duration::from_secs(30);
    timeout(limit, Api::connect(alias, limit)?.models())
        .await
        .context("Claude model discovery timed out")?
}
// Claude's strict decoder accepts a subset of JSON Schema. Mirror the
// official SDK convention for field bounds and validate the original
// schema locally before routing any returned operation.
fn wire_schema(mut schema: Value) -> Value {
    if let Some(object) = schema.as_object_mut() {
        if let Some(fields) = object.get_mut("properties").and_then(Value::as_object_mut) {
            for child in fields.values_mut() {
                *child = wire_schema(child.take());
            }
        }
        if let Some(child) = object.get_mut("items") {
            *child = wire_schema(child.take());
        }
        let mut description = object
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        for (key, label) in [
            ("minLength", "Minimum characters"),
            ("maxLength", "Maximum characters"),
            ("minimum", "Minimum value"),
            ("maximum", "Maximum value"),
            ("maxItems", "Maximum items"),
            ("minItems", "Minimum items"),
        ] {
            if key == "minItems"
                && object
                    .get(key)
                    .and_then(Value::as_u64)
                    .is_some_and(|n| n <= 1)
            {
                continue;
            }
            if let Some(value) = object.remove(key) {
                if !description.is_empty() {
                    description.push(' ')
                }
                description.push_str(&format!("{label} {value}."));
            }
        }
        if !description.is_empty() {
            object.insert("description".into(), Value::String(description));
        }
    }
    schema
}
fn body(model: &str, p: &Prompt, images: &[Screenshot]) -> Result<Value> {
    let shape = wire_schema(
        p.schema
            .clone()
            .context("Claude requests require a closed schema")?,
    );
    Ok(
        json!({"model":model,"stream":true,"max_tokens":p.max_tokens,"system":p.system,
        "messages":[{"role":"user","content":content(&p.prompt,images)}],
        "output_config":{"format":{"type":"json_schema","schema":shape}}}),
    )
}
pub(super) async fn generate(
    b: &Binding,
    p: &Prompt,
    images: &[Screenshot],
    dispatch: Dispatch<'_>,
) -> Result<Completion> {
    Api::connect(&b.alias(), Duration::from_secs(600))?
        .messages(&b.model, p, images, dispatch)
        .await
}

#[cfg(test)]
mod transport;

async fn parse(
    mut response: reqwest::Response,
    s: &Stream,
    start: Instant,
    model: &str,
) -> Result<Completion> {
    let mut result = Messages::default();
    let mut pending = Vec::new();
    let mut event = Event::default();
    let mut remaining = 16 * 1024 * 1024usize;
    while let Some(chunk) = response.chunk().await? {
        remaining = remaining
            .checked_sub(chunk.len())
            .context("Claude response exceeded transport limit")?;
        for bytes in chunk.split_inclusive(|&v| v == b'\n') {
            ensure!(
                pending.len() + bytes.len() <= 2_097_152,
                "oversized SSE line"
            );
            pending.extend_from_slice(bytes);
            if pending.last() == Some(&b'\n') {
                pending.pop();
                event.line(&pending, &mut result, s, model)?;
                pending.clear();
            }
        }
        if result.complete {
            break;
        }
    }
    ensure!(result.complete, "incomplete Anthropic stream");
    if result.reason.as_deref() != Some("end_turn") {
        bail!("Claude did not finish the requested turn")
    }
    Ok(Completion {
        text: result.text,
        input: result.input,
        output: result.output,
        millis: start.elapsed().as_millis() as u64,
        peak_mib: 0,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schema_instructions_keep_the_original_limits() {
        let schema = json!({"type":"object","properties":{"observations":{"type":"array","items":{
            "type":"string","minLength":48,"maxLength":2400,"description":"Explain your finding."}}}});
        let adjusted = wire_schema(schema.clone());
        let text = &adjusted["properties"]["observations"]["items"];
        assert_eq!(
            text["description"],
            "Explain your finding. Minimum characters 48. Maximum characters 2400."
        );
        assert!(text.get("minLength").is_none() && text.get("maxLength").is_none());
        assert_eq!(
            schema["properties"]["observations"]["items"]["minLength"],
            48
        );
    }
    #[test]
    fn no_file_or_url_is_sent_to_vision_review() {
        assert_eq!(content("text", &[]), "text");
        let message = content(
            "check",
            &[Screenshot {
                check: "capture".into(),
                png: b"pixels".to_vec(),
            }],
        );
        assert_eq!(
            message[1],
            json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":"cGl4ZWxz"}})
        );
        assert_eq!(message[2]["text"], "check");
    }
    #[tokio::test]
    async fn messages_stream_handles_chunk_boundaries_and_lost_connections() -> Result<()> {
        let prompt = Prompt {
            system: "Answer succinctly.".into(),
            prompt: "Which station?".into(),
            max_tokens: 48,
            schema: Some(
                json!({"type":"object","additionalProperties":false,"required":["arrival"],
                "properties":{"arrival":{"type":"string","minLength":2}}}),
            ),
        };
        let request = body("claude-fixture", &prompt, &[])?;
        assert!(request.get("tools").is_none());
        assert_eq!(request["stream"], true);
        assert_eq!(request["max_tokens"], 48);
        assert!(
            request["output_config"]["format"]["schema"]["properties"]["arrival"]
                .get("minLength")
                .is_none()
        );

        let events = [
            json!({"type":"message_start","message":{"role":"assistant","content":[],"model":"claude-fixture","usage":{"input_tokens":12,"cache_read_input_tokens":4,"cache_creation_input_tokens":2}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"{\"arrival\":\"東"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"京\"}"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":6}}),
            json!({"type":"message_stop"}),
        ];
        fn response(events: &[Value], width: usize) -> reqwest::Response {
            let bytes = events
                .iter()
                .map(|e| {
                    format!(
                        "event: {}\r\ndata: {e}\r\n\r\n",
                        e["type"].as_str().unwrap()
                    )
                })
                .collect::<String>();
            let chunks = bytes
                .as_bytes()
                .chunks(width)
                .map(|b| Ok::<_, std::io::Error>(b.to_vec()))
                .collect::<Vec<_>>();
            http::Response::new(reqwest::Body::wrap_stream(futures_util::stream::iter(
                chunks,
            )))
            .into()
        }
        for width in [1, 3, 25, 2048] {
            let reply = parse(
                response(&events, width),
                &discard(),
                Instant::now(),
                "claude-fixture",
            )
            .await?;
            assert_eq!(reply.text, "{\"arrival\":\"東京\"}");
            assert_eq!((reply.input, reply.output), (18, 6));
            schema::validate(
                prompt.schema.as_ref().unwrap(),
                &serde_json::from_str(&reply.text)?,
            )?;
        }
        for end in 0..events.len() {
            assert!(
                parse(
                    response(&events[..end], 12),
                    &discard(),
                    Instant::now(),
                    "claude-fixture"
                )
                .await
                .is_err()
            );
        }
        for skip in [0, 1, 4, 5, 6] {
            let mut incomplete = events.to_vec();
            incomplete.remove(skip);
            assert!(
                parse(
                    response(&incomplete, 5),
                    &discard(),
                    Instant::now(),
                    "claude-fixture"
                )
                .await
                .is_err()
            );
        }
        let mut ping = events.to_vec();
        ping.insert(1, json!({"type":"ping"}));
        ping.insert(
            6,
            json!({"type":"message_delta","delta":{},"usage":{"output_tokens":5}}),
        );
        let report = parse(
            response(&ping, 3),
            &discard(),
            Instant::now(),
            "claude-fixture",
        )
        .await?;
        assert_eq!(report.output, 6);
        ping[6]["usage"]["output_tokens"] = json!(7);
        assert!(
            parse(
                response(&ping, 3),
                &discard(),
                Instant::now(),
                "claude-fixture"
            )
            .await
            .is_err()
        );
        for (pos, field, value) in [
            (1, "index", json!(1)),
            (2, "index", json!(1)),
            (4, "index", json!(2)),
            (1, "content_block", json!({"type":"tool_use"})),
            (5, "usage", json!({})),
        ] {
            let mut invalid = events.clone();
            invalid[pos][field] = value;
            assert!(
                parse(
                    response(&invalid, 4),
                    &discard(),
                    Instant::now(),
                    "claude-fixture"
                )
                .await
                .is_err()
            );
        }
        assert!(
            parse(
                response(&events, 3),
                &discard(),
                Instant::now(),
                "another-model"
            )
            .await
            .is_err()
        );
        let mut invalid = events.clone();
        invalid[2]["delta"]["type"] = json!("input_json_delta");
        assert!(
            parse(
                response(&invalid, 5),
                &discard(),
                Instant::now(),
                "claude-fixture"
            )
            .await
            .is_err()
        );
        invalid = events;
        invalid[5]["delta"]["stop_reason"] = json!("refusal");
        assert!(
            parse(
                response(&invalid, 5),
                &discard(),
                Instant::now(),
                "claude-fixture"
            )
            .await
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn require_matching_sse_names_and_complete_frames() -> Result<()> {
        let mut event = Event::default();
        let mut msg = Messages::default();
        let cb = discard();
        for line in [
            b"event: ping".as_slice(),
            b"data: {\"type\":",
            b"data: \"ping\"}",
            b"",
        ] {
            event.line(line, &mut msg, &cb, "claude-fixture")?;
        }
        for line in [
            b"event: message_stop".as_slice(),
            b"data: {\"type\":\"ping\"}",
        ] {
            event.line(line, &mut msg, &cb, "claude-fixture")?;
        }
        assert!(event.line(b"", &mut msg, &cb, "claude-fixture").is_err());
        Ok(())
    }

    #[test]
    fn stream_refuses_tools_and_handles_incomplete_generations() {
        let mut r = Messages::default();
        let cb = discard();
        assert!(
            r.event(
                &json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use"}}),
                &cb,"claude-fixture"
            )
            .is_err()
        );
        for item in [
            json!({"type":"message_start","message":{"role":"assistant","content":[],"model":"claude-fixture","usage":{"input_tokens":123}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"{}"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","usage":{"output_tokens":2},"delta":{"stop_reason":"max_tokens"}}),
            json!({"type":"message_stop"}),
        ] {
            r.event(&item, &cb, "claude-fixture").unwrap();
        }
        assert_eq!((r.text.as_str(), r.input, r.output), ("{}", 123, 2));
        assert!(r.complete && r.reason.as_deref() == Some("max_tokens"));
    }
}
