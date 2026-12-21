//! Own one Studio process group per private VM. The protocol cannot
//! select a server command, a host filesystem path or a transport.
use super::{
    cmd,
    display::{Display, Group},
    drain, safe,
};
use anyhow::{Context, Result, ensure};
use kithrail_protocol::{MAX_FRAME, Reply, studio_read};
use rmcp::{ServiceExt, model::CallToolRequestParams, transport::TokioChildProcess};
use serde_json::{Map, Value};
use std::{
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

const FOLDER: &str = "game.shared";
const MANIFEST: &str = "game.shared/viewer/mcp/Cargo.toml";
const BRIDGE: &str = "game.shared/viewer/.review_bridge/session.json";

pub(super) struct Viewer {
    app: Group,
    server: String,
    _display: Display,
}

fn run_checked(args: &[&str]) -> Result<()> {
    let mut command = cmd(
        FOLDER,
        &args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
    )?;
    command
        .env("CARGO_TARGET_DIR", "/work/.home/studio-build")
        .env("CARGO_PROFILE_DEV_DEBUG", "0")
        .env("CARGO_INCREMENTAL", "0")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut app = Group::start(&mut command)?;
    ensure!(app.0.wait()?.success(), "Studio build or import failed");
    Ok(())
}
impl Viewer {
    fn open() -> Result<Self> {
        let path = safe(MANIFEST)?;
        let meta = path.metadata()?;
        ensure!(
            meta.is_file() && meta.len() <= 64 * 1024,
            "invalid Studio manifest"
        );
        let server = crate::studio_tool::server(&std::fs::read_to_string(path)?)?;
        run_checked(&[
            "cargo",
            "run",
            "--offline",
            "--locked",
            "--manifest-path",
            "viewer/rust/build/Cargo.toml",
        ])?;
        ensure!(
            safe(&format!("{FOLDER}/{server}"))?.is_file(),
            "Studio build omitted MCP"
        );
        run_checked(&["godot", "--headless", "--import", "--path", "viewer"])?;
        let path = safe(BRIDGE)?;
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        let display = Display::start()?;
        let mut cmd = cmd(
            FOLDER,
            &[
                "godot",
                "--path",
                "viewer",
                "--rendering-method",
                "gl_compatibility",
                "--rendering-driver",
                "opengl3",
                "--audio-driver",
                "Dummy",
            ]
            .map(str::to_owned),
        )?;
        display.attach(&mut cmd);
        let mut app = Group::start(&mut cmd)?;
        let out = app.0.stdout.take().unwrap();
        let err = app.0.stderr.take().unwrap();
        thread::spawn(move || drain(out));
        thread::spawn(move || drain(err));
        let now = Instant::now();
        loop {
            ensure!(
                app.0.try_wait()?.is_none(),
                "Studio exited before opening its local mailbox"
            );
            if safe(BRIDGE)?.is_file() {
                break;
            }
            ensure!(
                now.elapsed() < Duration::from_secs(120),
                "timed out waiting for Studio"
            );
            thread::sleep(Duration::from_millis(150));
        }
        Ok(Self {
            app,
            server,
            _display: display,
        })
    }
    pub(super) fn call(
        viewer: &mut Option<Self>,
        name: String,
        arguments: Map<String, Value>,
    ) -> Result<Reply> {
        ensure!(studio_read(&name, &arguments), "unapproved Studio request");
        if viewer.is_none() {
            *viewer = Some(Self::open()?);
        }
        ensure!(
            viewer.as_mut().unwrap().app.0.try_wait()?.is_none(),
            "Studio is no longer running"
        );
        let executable = &viewer.as_ref().unwrap().server;
        ensure!(
            safe(&format!("{FOLDER}/{executable}"))?.is_file(),
            "missing Studio server"
        );
        let mut server = tokio::process::Command::from(cmd(
            FOLDER,
            &[
                executable.clone(),
                "--viewer".into(),
                "/work/game.shared/viewer".into(),
            ],
        )?);
        server.kill_on_drop(true).stderr(Stdio::null());
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                tokio::time::timeout(Duration::from_secs(30), async {
                    let client = ().serve(TokioChildProcess::new(server)?).await?;
                    let tools = client.list_all_tools().await?;
                    ensure!(
                        tools.iter().any(|tool| tool.name == name),
                        "Studio does not advertise this tool"
                    );
                    let out = client
                        .call_tool(CallToolRequestParams::new(name).with_arguments(arguments))
                        .await?;
                    client.cancel().await?;
                    ensure!(
                        out.is_error != Some(true),
                        "Studio could not serve this request"
                    );
                    let result = serde_json::to_value(out)?;
                    ensure!(
                        serde_json::to_vec(&result)?.len() <= MAX_FRAME / 2,
                        "MCP response too large"
                    );
                    Ok(Reply::Mcp { result })
                })
                .await
                .context("Studio response timed out")?
            })
    }
}
