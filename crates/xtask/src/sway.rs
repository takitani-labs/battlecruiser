use crate::process::{Process, pause};
use anyhow::{Context as _, Result, ensure};
use serde_json::Value;
use std::fs;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::FileTypeExt as _;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// A tiled window gets resized after its first frame, before we sample memory.
const CONFIG: &str = r#"output HEADLESS-1 mode --custom 1600x1000@180Hz scale 1
default_border none
default_floating_border none
for_window [app_id=".*"] floating enable
xwayland disable
"#;

pub fn isolated(program: &Path, dir: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", dir)
        .env("TMPDIR", dir)
        .env("XDG_RUNTIME_DIR", dir)
        .env("MESA_SHADER_CACHE_DIR", dir.join("shaders"))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(driver) = std::env::var_os("VK_DRIVER_FILES") {
        command.env("VK_DRIVER_FILES", driver);
    }
    command
}

pub struct Sway {
    keyboard: Process,
    _process: Process,
    events: UnixStream,
    pub display: String,
}

impl Sway {
    pub fn start(dir: &Path) -> Result<Self> {
        let config = dir.join("sway.conf");
        fs::write(&config, CONFIG)?;
        let socket = dir.join("sway.sock");
        let log = dir.join("sway.log");
        let mut sway = Process::start(
            isolated(Path::new("sway"), dir)
                .arg("-c")
                .arg(config)
                .env("SWAYSOCK", &socket)
                .env("WLR_BACKENDS", "headless")
                .env("WLR_LIBINPUT_NO_DEVICES", "1")
                .env("WLR_RENDERER", renderer())
                .stderr(fs::File::create(&log)?),
        )?;
        let start = Instant::now();
        let (display, mut events) = loop {
            if let (Some(display), Ok(events)) = (display(dir), UnixStream::connect(&socket)) {
                break (display, events);
            }
            ensure!(
                start.elapsed() < Duration::from_secs(10) && sway.running().is_ok(),
                "headless sway failed to start\n{}",
                fs::read_to_string(&log).unwrap_or_default()
            );
            pause(Duration::from_millis(10))?;
        };
        events.set_read_timeout(Some(Duration::from_secs(2)))?;
        // GPUI needs a keyboard at launch to activate the window and draw at full speed.
        let mut keyboard = Process::start(
            isolated(Path::new("wtype"), dir)
                .env("WAYLAND_DISPLAY", &display)
                .args(["-s", "2147483647"]),
        )?;
        loop {
            keyboard.running().context("headless keyboard exited")?;
            events.write_all(b"i3-ipc")?;
            events.write_all(&0_u32.to_ne_bytes())?;
            events.write_all(&100_u32.to_ne_bytes())?;
            let (_, inputs) = receive(&mut events)?;
            if inputs
                .as_array()
                .is_some_and(|list| list.iter().any(|i| i["type"] == "keyboard"))
            {
                break;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(10),
                "no headless keyboard"
            );
            pause(Duration::from_millis(10))?;
        }
        let subscribe = br#"["window"]"#;
        events.write_all(b"i3-ipc")?;
        events.write_all(&(subscribe.len() as u32).to_ne_bytes())?;
        events.write_all(&2_u32.to_ne_bytes())?;
        events.write_all(subscribe)?;
        let (_, reply) = receive(&mut events)?;
        ensure!(reply["success"] == true, "sway refused window events");
        Ok(Self {
            keyboard,
            _process: sway,
            events,
            display,
        })
    }

    /// Sway maps the surface on the first commit carrying a buffer. GPUI's
    /// first on_next_frame callback runs before that draw.
    pub fn first_frame(&mut self, window: &mut Process, start: Instant) -> Result<f64> {
        self.keyboard
            .running()
            .context("lost the headless keyboard")?;
        let mut fd = libc::pollfd {
            fd: std::os::fd::AsRawFd::as_raw_fd(&self.events),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            pause(Duration::ZERO)?;
            window.running().context("no first frame")?;
            ensure!(
                start.elapsed() < Duration::from_secs(30),
                "no first frame after 30 seconds"
            );
            let ready = unsafe { libc::poll(&mut fd, 1, 50) };
            ensure!(ready >= 0, "could not poll sway");
            if ready == 0 {
                continue;
            }
            let elapsed = start.elapsed();
            let (kind, event) = receive(&mut self.events)?;
            if kind == 0x8000_0003
                && event["change"] == "new"
                && event["container"]["pid"] == window.pid()
            {
                return Ok(elapsed.as_secs_f64() * 1000.);
            }
        }
    }
}

fn receive(events: &mut UnixStream) -> Result<(u32, Value)> {
    let mut magic = [0; 6];
    let mut len = [0; 4];
    let mut kind = [0; 4];
    events.read_exact(&mut magic)?;
    events.read_exact(&mut len)?;
    events.read_exact(&mut kind)?;
    let len = u32::from_ne_bytes(len) as usize;
    ensure!(
        &magic == b"i3-ipc" && len <= 1024 * 1024,
        "invalid sway IPC header"
    );
    let mut body = vec![0; len];
    events.read_exact(&mut body)?;
    Ok((u32::from_ne_bytes(kind), serde_json::from_slice(&body)?))
}

fn display(dir: &Path) -> Option<String> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|entry| {
            entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(b"wayland-")
                && entry.file_type().is_ok_and(|t| t.is_socket())
        })?
        .file_name()
        .into_string()
        .ok()
}

fn renderer() -> &'static str {
    // Pixman cannot import a real GPU's dmabufs.
    let gpu = fs::read_dir("/dev/dri").is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| entry.file_name().as_encoded_bytes().starts_with(b"renderD"))
    });
    if gpu { "gles2" } else { "pixman" }
}
