//! Real loopback HTTP transport, synthetic API data. The test-only client
//! cannot look up credentials and the listener binds only on this computer.
use super::*;
use tokio::{net::TcpListener, task::JoinHandle};

const WAIT: Duration = Duration::from_secs(12);
const MODEL: &str = "claude-fixture";

struct Reply {
    status: u16,
    mime: &'static str,
    body: String,
    unfinished: bool,
}

impl Reply {
    fn page(data: Vec<Value>, more: bool) -> Self {
        let last = data.last().map(|item| &item["id"]);
        Self {
            status: 200,
            mime: "application/json; charset=utf-8",
            body: json!({"data": data, "last_id":last, "has_more":more}).to_string(),
            unfinished: false,
        }
    }
    fn stream(unfinished: bool) -> Self {
        let mut events = vec![
            json!({"type":"message_start","message":{"role":"assistant","content":[],"model":MODEL,"usage":{"input_tokens":17,"cache_read_input_tokens":3}}}),
            json!({"type":"ping"}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"{\"arrival\":\"東京\"}"}}),
        ];
        if !unfinished {
            events.extend([
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}),
                json!({"type":"message_stop"}),
            ]);
        }
        Self {
            status: 200,
            mime: "text/event-stream; charset=utf-8",
            body: events
                .iter()
                .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
                .collect(),
            unfinished,
        }
    }
}

struct Received {
    line: String,
    body: Vec<u8>,
}

async fn fixture(replies: Vec<Reply>) -> Result<(Api, JoinHandle<Result<Vec<Received>>>)> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    let mut credential = HeaderValue::from_static("test-only");
    credential.set_sensitive(true);
    let api = Api {
        client: Api::transport().timeout(WAIT).build()?,
        credential,
        fixture: Some(address),
    };
    let server = tokio::spawn(async move {
        let mut received = Vec::new();
        for reply in replies {
            let (socket, peer) = timeout(WAIT, listener.accept()).await??;
            ensure!(peer.ip().is_loopback());
            let mut incoming = BufReader::new(socket);
            let mut header = String::new();
            while !header.ends_with("\r\n\r\n") {
                ensure!(incoming.read_line(&mut header).await? != 0 && header.len() < 8192);
            }
            let normalized = header.to_ascii_lowercase();
            ensure!(normalized.contains("\r\nx-api-key: test-only\r\n"));
            ensure!(normalized.contains("\r\nanthropic-version: 2023-06-01\r\n"));
            ensure!(!normalized.contains("authorization:") && !normalized.contains("cookie:"));
            let len = normalized
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .unwrap_or("0")
                .parse::<usize>()?;
            ensure!(len < 65536);
            let mut body = vec![0; len];
            incoming.read_exact(&mut body).await?;
            received.push(Received {
                line: header.lines().next().unwrap().into(),
                body,
            });
            let redirect = if reply.status == 307 {
                format!("Location: http://{address}/unexpected\r\n")
            } else {
                String::new()
            };
            let head = format!(
                "HTTP/1.1 {} Fixture\r\n{redirect}Content-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                reply.status,
                reply.mime,
                reply.body.len() + usize::from(reply.unfinished)
            );
            incoming.get_mut().write_all(head.as_bytes()).await?;
            incoming.get_mut().write_all(reply.body.as_bytes()).await?;
            if reply.unfinished {
                // The model text already contains a complete JSON object. It
                // must not be accepted while the final usage receipt is absent.
                let mut byte = [0; 1];
                ensure!(
                    timeout(WAIT, incoming.read(&mut byte)).await?? == 0,
                    "cancelled stream left open"
                );
            }
        }
        Ok(received)
    });
    Ok((api, server))
}

fn model(name: &str, enabled: bool) -> Value {
    json!({"id":name,"max_input_tokens":8192,"capabilities":{
        "image_input":{"supported":true},"structured_outputs":{"supported":enabled}}})
}

fn request() -> Prompt {
    Prompt {
        system: "Answer briefly.".into(),
        prompt: "Which station?".into(),
        max_tokens: 48,
        schema: Some(
            json!({"type":"object","additionalProperties":false,"required":["arrival"],
            "properties":{"arrival":{"type":"string","minLength":2}}}),
        ),
    }
}

#[tokio::test]
async fn discovers_multiple_pages_and_sends_one_scoped_structured_turn() -> Result<()> {
    let (api, server) = fixture(vec![
        Reply::page(vec![model("unsupported", false)], true),
        Reply::page(vec![model(MODEL, true)], false),
        Reply::stream(false),
    ])
    .await?;
    let models = api.models().await?;
    assert_eq!(
        models,
        vec![AvailableModel::new(MODEL, true, 8192).unwrap()]
    );
    let prompt = request();
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = events.clone();
    let stream: Stream = Arc::new(move |u| log.lock().unwrap().push(u));
    let reply = complete_request(
        &Endpoint::Claude,
        &prompt,
        &CancellationToken::new(),
        &stream,
        api.messages(MODEL, &prompt, &[], Dispatch::fixture(&stream, true)),
    )
    .await?;
    let wire = server.await??;
    assert_eq!(wire[0].line, "GET /v1/models?limit=100 HTTP/1.1");
    assert_eq!(
        wire[1].line,
        "GET /v1/models?limit=100&after_id=unsupported HTTP/1.1"
    );
    assert!(wire[0].body.is_empty() && wire[1].body.is_empty());
    assert_eq!(wire[2].line, "POST /v1/messages HTTP/1.1");
    let sent: Value = serde_json::from_slice(&wire[2].body)?;
    assert_eq!(sent, body(MODEL, &prompt, &[])?);
    assert_eq!(sent["output_config"]["format"]["type"], "json_schema");
    assert_eq!(sent["messages"][0]["content"], prompt.prompt);
    assert!(sent.get("tools").is_none());
    assert_eq!((reply.input, reply.output), (20, 5));
    assert_eq!(reply.text, r#"{"arrival":"東京"}"#);
    assert!(matches!(
        events.lock().unwrap().as_slice(),
        [
            Update::Dispatched,
            Update::Usage {
                input: 20,
                output: 0
            },
            Update::Text { .. },
            Update::Usage {
                input: 20,
                output: 5
            },
            Update::Available { available: true },
            Update::Usage {
                input: 20,
                output: 5
            }
        ]
    ));
    Ok(())
}

#[tokio::test]
async fn redirects_bad_catalogs_and_impostor_streams_fail_closed() -> Result<()> {
    let mut redirect = Reply::page(vec![model(MODEL, true)], false);
    redirect.status = 307;
    let mut broken = Reply::page(vec![], false);
    broken.body = r#"{"data":[]}"#.into();
    let mut impostor = Reply::stream(false);
    impostor.mime = "text/html";
    let (api, server) = fixture(vec![
        redirect,
        broken,
        Reply::page(vec![model("again", true)], true),
        Reply::page(vec![model("again", true)], true),
        impostor,
    ])
    .await?;
    assert!(api.models().await.unwrap_err().to_string().contains("307"));
    assert!(
        api.models()
            .await
            .unwrap_err()
            .to_string()
            .contains("page flag")
    );
    assert!(
        api.models()
            .await
            .unwrap_err()
            .to_string()
            .contains("repeated")
    );
    assert!(
        api.messages(MODEL, &request(), &[], Dispatch::fixture(&discard(), true))
            .await
            .is_err()
    );
    let wire = server.await??;
    assert_eq!(wire.len(), 5);
    assert!(wire.iter().all(|req| !req.line.contains("unexpected")));
    Ok(())
}

#[tokio::test]
async fn cancellation_before_dispatch_and_during_stream_never_accepts_partial_text() -> Result<()> {
    let (api, server) = fixture(vec![Reply::stream(true)]).await?;
    let token = CancellationToken::new();
    let stop = token.clone();
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = events.clone();
    let stream: Stream = Arc::new(move |u| {
        if matches!(u, Update::Text { .. }) {
            stop.cancel();
        }
        log.lock().unwrap().push(u)
    });
    let prompt = request();
    let early = CancellationToken::new();
    early.cancel();
    for shutdown in [&early, &token] {
        let result = complete_request(
            &Endpoint::Claude,
            &prompt,
            shutdown,
            &stream,
            api.messages(MODEL, &prompt, &[], Dispatch::fixture(&stream, true)),
        )
        .await;
        assert!(result.is_err_and(|e| e.to_string().contains("interrupted")));
    }
    assert_eq!(server.await??.len(), 1);
    assert!(matches!(
        events.lock().unwrap().as_slice(),
        [
            Update::Dispatched,
            Update::Usage {
                input: 20,
                output: 0
            },
            Update::Text { .. }
        ]
    ));
    Ok(())
}

#[tokio::test]
async fn cancellation_during_final_poll_retains_usage_without_forwarding_a_tool() -> Result<()> {
    let token = CancellationToken::new();
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = events.clone();
    let stream: Stream = Arc::new(move |update| observed.lock().unwrap().push(update));
    let mut prompt = request();
    prompt.schema = None;
    let reply = complete_request(&Endpoint::Claude, &prompt, &token, &stream, async {
        token.cancel();
        Ok(Completion {
            text: r#"{"tool":"list","arguments":{}}"#.into(),
            input: 20,
            output: 5,
            millis: 1,
            peak_mib: 0,
        })
    })
    .await;
    assert!(reply.is_err_and(|e| e.to_string().contains("interrupted")));
    assert!(matches!(
        events.lock().unwrap().as_slice(),
        [
            Update::Available { available: true },
            Update::Usage {
                input: 20,
                output: 5
            }
        ]
    ));
    Ok(())
}
