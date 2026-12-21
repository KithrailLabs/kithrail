//! A visual check observes the private X server. No project-supplied PNG,
//! capture path or log line can stand in for a mapped window.
use super::{cmd, drain};
use crate::{capture::drain_signalling, surface::Surface};
use anyhow::{Context, Result, bail, ensure};
use kithrail_protocol::{Reply, b64};
use std::{
    io::{BufRead, BufReader, Read},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::xproto::{ConnectionExt, ImageFormat, ImageOrder, MapState},
    rust_connection::RustConnection,
};

const WIDTH: u16 = 1024;
const HEIGHT: u16 = 640;

pub(super) struct Group(pub(super) Child);
impl Group {
    pub(super) fn start(cmd: &mut Command) -> Result<Self> {
        Ok(Self(cmd.process_group(0).spawn()?))
    }
}
impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: only the separate process group started above is targeted.
        unsafe {
            libc::kill(-(self.0.id() as i32), libc::SIGKILL);
        }
        let _ = self.0.wait();
    }
}

pub(super) struct Display {
    _server: Group,
    address: String,
    connection: RustConnection,
    root: u32,
}
impl Display {
    pub(super) fn start() -> Result<Self> {
        let mut command = cmd("display", &["/opt/tools/bin/Xvfb".to_owned()])?;
        command
            .current_dir("/")
            .args([
                "-screen",
                "0",
                &format!("{WIDTH}x{HEIGHT}x24"),
                "-displayfd",
                "1",
                "-nolisten",
                "tcp",
                "-noreset",
                "-ac",
                "-fp",
                "built-ins",
            ])
            .stderr(Stdio::piped());
        Self::software(&mut command);
        let mut server =
            Group::start(&mut command).context("start Xvfb from the approved graphics layer")?;
        let errors = server.0.stderr.take().unwrap();
        let log = thread::spawn(move || drain(errors));
        let mut number = String::new();
        BufReader::new(server.0.stdout.take().unwrap().take(8)).read_line(&mut number)?;
        if number.is_empty() {
            drop(server);
            let stderr = log.join().map(|r| r.0).unwrap_or_default();
            bail!(
                "display unavailable: {}",
                stderr.chars().take(2048).collect::<String>()
            );
        }
        let address = format!(":{}", number.trim().parse::<u16>()?);
        let (connection, screen) = x11rb::connect(Some(&address))?;
        let setup = connection.setup();
        let screen = &setup.roots[screen];
        ensure!(
            screen.width_in_pixels == WIDTH
                && screen.height_in_pixels == HEIGHT
                && screen.root_depth == 24
                && setup.image_byte_order == ImageOrder::LSB_FIRST
                && setup
                    .pixmap_formats
                    .iter()
                    .any(|f| f.depth == 24 && f.bits_per_pixel == 32),
            "unexpected display mode"
        );
        let root = screen.root;
        Ok(Self {
            _server: server,
            address,
            connection,
            root,
        })
    }
    fn software(command: &mut Command) {
        command
            .env("LIBGL_ALWAYS_SOFTWARE", "1")
            .env("GALLIUM_DRIVER", "llvmpipe")
            .env("LIBGL_DRIVERS_PATH", "/opt/tools/lib/dri")
            .env("XDG_RUNTIME_DIR", "/work/.home/tmp")
            .env("XKB_CONFIG_ROOT", "/usr/share/X11/xkb")
            .env("XLOCALEDIR", "/usr/share/X11/locale");
    }
    pub(super) fn attach(&self, command: &mut Command) {
        Self::software(command);
        if std::path::Path::new("/opt/tools/gnu/usr/lib").is_dir() {
            command.env(
                "LIBGL_DRIVERS_PATH",
                format!("/usr/lib/{}-linux-gnu/dri", std::env::consts::ARCH),
            );
        }
        command.env("DISPLAY", &self.address);
    }
    fn mapped(&self) -> Result<Option<Surface>> {
        let c = &self.connection;
        for id in c
            .query_tree(self.root)?
            .reply()?
            .children
            .into_iter()
            .rev()
            .take(128)
        {
            let Ok(attributes) = c.get_window_attributes(id)?.reply() else {
                continue;
            };
            if attributes.map_state != MapState::VIEWABLE {
                continue;
            }
            let Ok(bounds) = c.get_geometry(id)?.reply() else {
                continue;
            };
            if bounds.depth > 0
                && let Some(visible) = Surface::visible(
                    id,
                    bounds.x,
                    bounds.y,
                    bounds.width,
                    bounds.height,
                    (WIDTH, HEIGHT),
                )
            {
                return Ok(Some(visible));
            }
        }
        Ok(None)
    }
    fn capture(&self, client: &mut Group, ready: &AtomicBool) -> Result<String> {
        // Projects may announce that a particular scene is ready to inspect.
        // Never let an earlier splash satisfy the stable-window timer. The
        // host's guest lifetime and cancellation still bound the whole job.
        let waiting = Instant::now();
        while !ready.load(Ordering::Acquire) {
            if let Some(status) = client.0.try_wait()? {
                bail!("application exited before the requested capture line ({status})")
            }
            ensure!(
                waiting.elapsed() < Duration::from_secs(1800),
                "the requested capture line did not arrive within 30 minutes"
            );
            thread::sleep(Duration::from_millis(100));
        }
        let start = Instant::now();
        let mut mapped = None;
        let mut since = start;
        let image = loop {
            ensure!(
                start.elapsed() < Duration::from_secs(90),
                "no stable, painted graphical window within 90 seconds"
            );
            if let Some(status) = client.0.try_wait()? {
                bail!("application exited before a graphical capture ({status})")
            }
            let now = self.mapped()?;
            if now != mapped {
                mapped = now;
                since = Instant::now();
            }
            if let Some(window) = mapped
                && since.elapsed() >= Duration::from_secs(3)
            {
                let image = self
                    .connection
                    .get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, WIDTH, HEIGHT, !0)?
                    .reply()?;
                ensure!(
                    image.depth == 24
                        && image.data.len() == usize::from(WIDTH) * usize::from(HEIGHT) * 4
                        && client.0.try_wait()?.is_none()
                        && self.mapped()? == mapped,
                    "window disappeared during capture"
                );
                if window.painted(&image.data, WIDTH.into()) {
                    break image;
                }
                thread::sleep(Duration::from_millis(500));
            } else {
                thread::sleep(Duration::from_millis(150));
            }
        };
        let rgb: Vec<_> = image
            .data
            .chunks_exact(4)
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        let mut data = Vec::new();
        let mut encoder = png::Encoder::new(&mut data, WIDTH.into(), HEIGHT.into());
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut stream = encoder.write_header()?;
        stream.write_image_data(&rgb)?;
        stream.finish()?;
        Ok(b64(&data))
    }
}
pub(super) fn inspect(cwd: &str, argv: &[String], cue: Option<String>) -> Reply {
    let mut stdout = String::new();
    let mut stderr = String::new();
    let mut truncated = false;
    let capture = (|| -> Result<String> {
        let display = Display::start()?;
        let mut command = cmd(cwd, argv)?;
        display.attach(&mut command);
        let mut client = Group::start(&mut command)?;
        let out = client.0.stdout.take().unwrap();
        let err = client.0.stderr.take().unwrap();
        let ready = Arc::new(AtomicBool::new(cue.is_none()));
        let signal = ready.clone();
        let a = thread::spawn(move || {
            drain_signalling(out, cue.as_deref().map(|s| (s, signal.as_ref())))
        });
        let b = thread::spawn(move || drain(err));
        let result = display.capture(&mut client, &ready);
        drop(client);
        let (text, t1) = a
            .join()
            .map_err(|_| anyhow::anyhow!("display stdout failed"))?;
        let (errors, t2) = b
            .join()
            .map_err(|_| anyhow::anyhow!("display stderr failed"))?;
        stdout = text;
        stderr = errors;
        truncated = t1 || t2;
        result
    })();
    let screenshot = match capture {
        Ok(png) => Some(png),
        Err(err) => {
            stderr.push_str(&format!("\nVisual check failed: {err:#}"));
            None
        }
    };
    Reply::Visual {
        stdout,
        stderr,
        truncated,
        screenshot,
    }
}
