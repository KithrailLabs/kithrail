//! Framed local IPC and single-use authenticated virtual socket sessions.
pub mod prop;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::Read;
#[cfg(unix)]
use std::io::Write;
#[cfg(windows)]
pub mod pipe;

/// Guest and broker agree on a small fixed set of interactive methods.
pub fn studio_read(name: &str, arguments: &serde_json::Map<String, serde_json::Value>) -> bool {
    match name {
        "list_assets" => arguments.is_empty(),
        "capture_screenshot" => arguments
            .iter()
            .all(|(k, v)| matches!(k.as_str(), "include_ui" | "branded") && v.is_boolean()),
        "select_asset" => {
            arguments.len() == 1
                && arguments
                    .get("asset_id")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| {
                        s.len() <= 1024
                            && !s.contains(['\\', ':'])
                            && !s.chars().any(char::is_control)
                            && s.split('/').all(|p| !p.is_empty() && !p.starts_with('.'))
                    })
        }
        _ => false,
    }
}
pub const PORT: u32 = 20970;
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
pub const CHUNK: usize = 1024 * 1024;
pub const SOURCE_BLOCK: usize = 512 * 1024;
pub const SOURCE_BATCH: usize = 512;
pub const SOURCE_FILES: usize = 100_000;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceFile {
    pub path: String,
    pub size: u64,
    pub executable: bool,
}
pub const MAX_IPC: usize = 16 * 1024 * 1024;
pub fn b64(v: &[u8]) -> String {
    STANDARD.encode(v)
}
pub fn unb64(v: &str) -> Result<Vec<u8>> {
    Ok(STANDARD.decode(v)?)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Hello,
    Sources {
        start: u32,
        files: Vec<SourceFile>,
        last: bool,
    },
    SourceBlock {
        data: String,
    },
    Protect {
        paths: Vec<String>,
    },
    CompileProp {
        recipe: prop::Prop,
    },
    Write {
        path: String,
        offset: u64,
        data: String,
        executable: bool,
    },
    Remove {
        path: String,
    },
    Read {
        path: String,
        offset: u64,
        limit: usize,
    },
    List {
        path: String,
    },
    Check {
        cwd: String,
        argv: Vec<String>,
    },
    Visual {
        cwd: String,
        argv: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capture_after_stdout: Option<String>,
    },
    Mcp {
        name: String,
        arguments: serde_json::Map<String, serde_json::Value>,
    },
    Finish,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    Hello {
        os: String,
        arch: String,
        uid: u32,
    },
    Ok,
    Error {
        message: String,
    },
    Fetch {
        file: u32,
        offset: u64,
    },
    Vertices {
        data: String,
    },
    File {
        data: String,
        size: u64,
    },
    List {
        entries: Vec<String>,
    },
    Check {
        code: i32,
        stdout: String,
        stderr: String,
        truncated: bool,
    },
    Visual {
        stdout: String,
        stderr: String,
        truncated: bool,
        screenshot: Option<String>,
    },
    Mcp {
        result: serde_json::Value,
    },
}

pub fn frame(data: &[u8], limit: usize) -> Result<Vec<u8>> {
    ensure!(
        data.len() <= limit && data.len() <= u32::MAX as usize,
        "frame exceeds configured limit"
    );
    let mut v = Vec::with_capacity(data.len() + 4);
    v.extend((data.len() as u32).to_be_bytes());
    v.extend(data);
    Ok(v)
}
pub fn read_frame<R: Read>(r: &mut R, limit: usize) -> Result<Vec<u8>> {
    let mut h = [0; 4];
    r.read_exact(&mut h)?;
    let n = u32::from_be_bytes(h) as usize;
    ensure!(n <= limit, "frame exceeds configured limit");
    let mut body = vec![0; n];
    r.read_exact(&mut body)?;
    Ok(body)
}
pub fn authenticated<T: Serialize>(key: &[u8; 32], sequence: u64, v: &T) -> Result<Vec<u8>> {
    let mut payload = sequence.to_be_bytes().to_vec();
    serde_json::to_writer(&mut payload, v)?;
    let mac = blake3::keyed_hash(key, &payload);
    payload.extend(mac.as_bytes());
    frame(&payload, MAX_FRAME)
}
pub fn open<T: DeserializeOwned>(key: &[u8; 32], sequence: u64, body: &[u8]) -> Result<T> {
    ensure!((40..=MAX_FRAME).contains(&body.len()), "invalid frame size");
    let (payload, tag) = body.split_at(body.len() - 32);
    let tag = blake3::Hash::from_bytes(tag.try_into()?);
    ensure!(
        blake3::keyed_hash(key, payload) == tag && payload[..8] == sequence.to_be_bytes(),
        "wrong key or sequence"
    );
    Ok(serde_json::from_slice(&payload[8..])?)
}

#[cfg(unix)]
pub fn home() -> std::path::PathBuf {
    if let Some(p) = std::env::var_os("KITHRAIL_HOME") {
        return p.into();
    }
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Kithrail")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
            .join("kithrail")
    }
}
#[cfg(windows)]
pub fn home() -> std::path::PathBuf {
    if let Some(path) = std::env::var_os("KITHRAIL_HOME") {
        return path.into();
    }
    // A missing LOCALAPPDATA gives a relative path which the daemon refuses.
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_default()
        .join("Kithrail")
}

#[cfg(unix)]
fn exchange(home: &std::path::Path, body: &[u8], wait: u64) -> Result<Vec<u8>> {
    let mut s = std::os::unix::net::UnixStream::connect(home.join("control.sock"))
        .context("cannot reach kithraild")?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(wait)))?;
    s.set_write_timeout(Some(std::time::Duration::from_secs(15)))?;
    s.write_all(&frame(body, MAX_IPC)?)?;
    read_frame(&mut s, MAX_IPC)
}
#[cfg(windows)]
use pipe::exchange;

pub fn rpc(home: &std::path::Path, request: &serde_json::Value) -> Result<serde_json::Value> {
    // Model downloads have an independent 30-minute timeout per model.
    // A slow approved team setup or VM baseline can outlive ordinary RPCs.
    let wait = match request["op"].as_str() {
        Some(
            "setup_local" | "setup_team" | "import_ollama" | "baseline" | "prepare_cargo" | "share",
        ) => 24_000,
        _ => 600,
    };
    let response: serde_json::Value =
        serde_json::from_slice(&exchange(home, &serde_json::to_vec(request)?, wait)?)?;
    if let Some(err) = response.get("error").and_then(|v| v.as_str()) {
        anyhow::bail!("{}", err)
    }
    response
        .get("result")
        .cloned()
        .context("invalid daemon response")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authenticated_round_trip() -> Result<()> {
        let mut v = authenticated(&[4; 32], 2, &Request::Hello)?;
        assert!(matches!(
            open::<Request>(&[4; 32], 2, &v[4..])?,
            Request::Hello
        ));
        assert!(open::<Request>(&[4; 32], 4, &v[4..]).is_err());
        v[13] ^= 1;
        assert!(open::<Request>(&[4; 32], 2, &v[4..]).is_err());
        assert!(read_frame(&mut &u32::MAX.to_be_bytes()[..], MAX_FRAME).is_err());
        Ok(())
    }
}
