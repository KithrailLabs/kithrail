//! Exercise the installed App Server's actual stdio protocol, ephemeral
//! threads and output stream. The sole model is a loopback Responses fixture.
//! This module is never linked into production builds.
use super::*;
use tokio::net::TcpListener;

// The installed client chooses its own outbound port. Prefer IPv6 loopback
// so a busy IPv4 port pool cannot strand an otherwise isolated test.
async fn fixture_listener() -> std::io::Result<TcpListener> {
    use std::net::{Ipv4Addr, Ipv6Addr};
    match TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).await {
        Ok(listener) => Ok(listener),
        Err(_) => TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await,
    }
}

const ANSWER: &str = r#"{"destination":"downtown"}"#;

async fn respond(listener: TcpListener) -> Result<()> {
    let (conn, peer) = listener.accept().await?;
    ensure!(peer.ip().is_loopback(), "loopback connections only");
    let mut r = BufReader::new(conn);
    let mut length = None;
    let mut first = true;
    loop {
        let mut s = String::new();
        ensure!(r.read_line(&mut s).await? > 0, "missing HTTP headers");
        let line = s.trim().to_ascii_lowercase();
        if first {
            ensure!(
                line.starts_with("post /v1/responses "),
                "unexpected protocol"
            );
            first = false;
        }
        if line.is_empty() {
            break;
        }
        ensure!(
            !line.starts_with("authorization:") && !line.starts_with("cookie:"),
            "fixture unexpectedly received authentication"
        );
        if let Some(n) = line.strip_prefix("content-length:") {
            length = Some(n.trim().parse::<usize>()?)
        }
    }
    let mut bytes = vec![
        0;
        length
            .filter(|n| *n < 2_097_152)
            .context("invalid HTTP request size")?
    ];
    r.read_exact(&mut bytes).await?;
    let request: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        request["stream"] == true && request["store"] == false,
        "expected private streamed output"
    );
    ensure!(
        request["input"].to_string().contains("express delivery"),
        "missing task input"
    );
    ensure!(
        request["text"]["format"]["schema"]["required"][0] == "destination",
        "missing schema"
    );
    ensure!(
        request["input"]
            .to_string()
            .contains("One final JSON object only")
            && request["input"]
                .to_string()
                .contains("requested structured destination")
            && request["reasoning"]["summary"].is_null(),
        "expected a compact answer with the original prompt and no reasoning summary"
    );
    ensure!(
        request["text"]["verbosity"].is_null() || request["text"]["verbosity"] == "low",
        "unexpected verbosity"
    );
    let tools = request["tools"]
        .as_array()
        .context("tools are missing")?
        .iter()
        .map(|tool| {
            tool["name"]
                .as_str()
                .or_else(|| tool["type"].as_str())
                .unwrap_or("?")
        })
        .collect::<Vec<_>>();
    println!("App Server native tools {tools:?}");
    ensure!(
        tools.iter().all(|name| *name == "message_user"),
        "unexpected native tools in remote request"
    );
    let output = json!({"id":"msg_123","type":"message","role":"assistant","status":"completed",
        "content":[{"type":"output_text","text":ANSWER,"annotations":[]}]});
    let events = [
        json!({"type":"response.created","response":{"id":"resp_123","status":"in_progress"}}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg_123","status":"in_progress","role":"assistant","content":[]}}),
        json!({"type":"response.content_part.added","item_id":"msg_123","output_index":0,"content_index":0,"part":{"type":"output_text","text":"","annotations":[]}}),
        json!({"type":"response.output_text.delta","item_id":"msg_123","output_index":0,"content_index":0,"delta":ANSWER}),
        json!({"type":"response.output_text.done","item_id":"msg_123","output_index":0,"content_index":0,"text":ANSWER}),
        json!({"type":"response.output_item.done","output_index":0,"item":output}),
        json!({"type":"response.completed","response":{"id":"resp_123","status":"completed","output":[output],
            "usage":{"input_tokens":20,"input_tokens_details":{"cached_tokens":0},"output_tokens":6,
                "output_tokens_details":{"reasoning_tokens":0},"total_tokens":26}}}),
    ];
    let mut response = String::new();
    for (i, mut event) in events.into_iter().enumerate() {
        event["sequence_number"] = json!(i + 1);
        response.push_str(&format!(
            "event: {}\ndata: {event}\n\n",
            event["type"].as_str().unwrap()
        ));
    }
    let mut io = r.into_inner();
    io.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",response.len()).as_bytes()).await?;
    io.shutdown().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires installed Codex CLI and loopback sockets, uses no account or remote API"]
async fn installed_server_sends_a_structured_turn_to_loopback() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let exe = std::env::var_os("KITHRAIL_CODEX").context("KITHRAIL_CODEX")?;
    let listener = fixture_listener().await?;
    let server = Server::start(Path::new(&exe), dir.path(), Some(&listener)).await?;
    let prompt = Prompt {
        system: "Return the requested structured destination.".into(),
        prompt: "The express delivery is for downtown.".into(),
        max_tokens: 100,
        schema: Some(json!({
            "type":"object","properties":{"destination":{"type":"string"}},
            "required":["destination"],"additionalProperties":false
        })),
    };
    let deltas = Arc::new(std::sync::Mutex::new(String::new()));
    let trace = deltas.clone();
    let stream: Stream = Arc::new(move |update| {
        if let Update::Text { delta } = update {
            trace.lock().unwrap().push_str(&delta)
        }
    });
    let ((), result) = timeout(Duration::from_secs(30), async {
        tokio::try_join!(
            respond(listener),
            turn(
                server,
                "gpt-5.2",
                &prompt,
                &[],
                Turn::Assigned(Dispatch::fixture(&stream, false))
            )
        )
    })
    .await??;
    assert_eq!(result.text, ANSWER);
    assert_eq!(*deltas.lock().unwrap(), ANSWER);
    assert_eq!((result.input, result.output), (20, 6));
    Ok(())
}

#[tokio::test]
#[ignore = "requires installed Codex CLI and loopback sockets, uses no account or remote API"]
async fn installed_server_acknowledges_interrupted_work() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let exe = std::env::var_os("KITHRAIL_CODEX").context("KITHRAIL_CODEX")?;
    let listener = fixture_listener().await?;
    let mut server = Server::start(Path::new(&exe), dir.path(), Some(&listener)).await?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    server.interrupt_ack = Some(tx);
    let prompt = Prompt {
        system: "Return JSON.".into(),
        prompt: "Where?".into(),
        max_tokens: 100,
        schema: Some(
            json!({"type":"object","properties":{"answer":{"type":"string"}},"required":["answer"],"additionalProperties":false}),
        ),
    };
    let request = tokio::spawn(async move {
        turn(
            server,
            "gpt-5.2",
            &prompt,
            &[],
            Turn::Assigned(Dispatch::fixture(&discard(), false)),
        )
        .await
    });
    let (mut conn, peer) = timeout(Duration::from_secs(15), listener.accept()).await??;
    ensure!(peer.ip().is_loopback(), "loopback connections only");
    let mut data = [0; 32];
    timeout(Duration::from_secs(3), conn.read_exact(&mut data)).await??;
    assert!(data.starts_with(b"POST /v1/responses "));
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    timeout(Duration::from_secs(3), rx).await??;
    drop(conn);
    Ok(())
}
