// Or a console opens with the window.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use ashpd::desktop::settings::{ColorScheme, Settings};
use bc_proto::home;
use bc_ui::assets::{Assets, add_fonts};
use bc_ui::away;
use bc_ui::builds::Builds;
#[cfg(target_os = "linux")]
use bc_ui::clipboard::Direct;
use bc_ui::link::{self, Daemon};
use bc_ui::shell::view::View;
use bc_ui::shell::{Shell, reload};
use bc_ui::shortcuts::CustomShortcuts;
use bc_ui::store::Store;
use bc_ui::theme::Themed as _;
use bc_ui::{bench, bind_keys, system, theme};
use gpui::{
    App, AppContext as _, QuitMode, TitlebarOptions, Window, WindowDecorations, WindowOptions, px,
    size,
};
use gpui_component::Root;
use gpui_component::theme::ThemeMode;
use sha2::{Digest as _, Sha256};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = r#"Usage: battlecruiser [--help | --version]
       battlecruiser --ssh <host> [--remote-socket <path>]
       battlecruiser --socket <path>

Run without arguments to open the Battlecruiser window.
  --ssh <host>            Connect through SSH on Linux or macOS
  --remote-socket <path>  Use this absolute socket path on the SSH host
  --socket <path>         Connect to an already forwarded socket
  -h, --help              Show this help
  -V, --version           Show the version

To message other threads, run "$BATTLECRUISERD" agents for instructions."#;

#[derive(Debug, PartialEq)]
enum Target {
    Socket(String),
    #[cfg(unix)]
    Ssh {
        host: String,
        socket: Option<String>,
    },
}

impl Target {
    fn parse(args: &[OsString]) -> Result<Self, &'static str> {
        let (mut ssh, mut socket, mut remote) = (None, None, None);
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let arg = arg.to_str().ok_or("Invalid argument")?;
            let (flag, value) = match arg.split_once('=') {
                Some(pair) => pair,
                None => {
                    let value = args
                        .next()
                        .and_then(|s| s.to_str())
                        .filter(|s| !s.starts_with('-'));
                    (arg, value.ok_or("Expected an option and a value")?)
                }
            };
            if value.is_empty() {
                return Err("An option needs a value");
            }
            match flag {
                "--ssh" if ssh.is_none() => {
                    if value.starts_with('-')
                        || value
                            .bytes()
                            .any(|b| b.is_ascii_whitespace() || matches!(b, b'\0' | b'\x0b'))
                    {
                        return Err("Invalid SSH host");
                    }
                    ssh = Some(value);
                }
                "--socket" if socket.is_none() => socket = Some(value),
                "--remote-socket" if remote.is_none() => {
                    if !link::valid_remote_socket(value) {
                        return Err(
                            "Use an absolute remote socket path without a colon, %, $, backslash, NUL or line break",
                        );
                    }
                    remote = Some(value);
                }
                _ => return Err("Unknown or repeated option"),
            }
        }
        match (ssh, socket, remote) {
            (None, Some(path), None) => Ok(Self::Socket(path.into())),
            #[cfg(unix)]
            (Some(host), None, socket) => Ok(Self::Ssh {
                host: host.into(),
                socket: socket.map(String::from),
            }),
            #[cfg(windows)]
            (Some(_), None, _) => Err("SSH socket forwarding is supported on Linux and macOS"),
            _ => Err("Use --ssh with an optional --remote-socket, or --socket alone"),
        }
    }

    fn view_path(&self, home: &Path) -> PathBuf {
        let (label, target) = match self {
            Self::Socket(path) => {
                let absolute = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
                let label = absolute.display().to_string();
                let target = format!("socket\0{label}");
                (label, target)
            }
            #[cfg(unix)]
            Self::Ssh { host, socket } => (
                host.clone(),
                format!("ssh\0{host}\0{}", socket.as_deref().unwrap_or_default()),
            ),
        };
        let slug: String = label
            .chars()
            .take(40)
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let digest = format!("{:x}", Sha256::digest(target));
        let key = format!("{slug}-{}", &digest[..16]);
        home.join("remotes").join(format!("{key}.view"))
    }
}

fn main() -> ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [] => window(false, None),
        [arg] if arg == reload::ARGUMENT => window(true, None),
        _ => match Target::parse(&args) {
            Ok(target) => window(false, Some(target)),
            Err(why) => terminal(&args, why),
        },
    }
}

fn terminal(args: &[OsString], why: &str) -> ExitCode {
    // A Windows GUI program does not get its parent's console on startup.
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
    match args {
        [arg] if arg == "--help" || arg == "-h" => println!("{HELP}"),
        [arg] if arg == "--version" || arg == "-V" => {
            println!("battlecruiser {}", env!("CARGO_PKG_VERSION"));
        }
        _ => {
            eprintln!("battlecruiser: {why}. Try 'battlecruiser --help'.");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

fn window(after_reload: bool, target: Option<Target>) -> ExitCode {
    // Or each of GPUI's threads keeps what it freed, and long conversations add up.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
    // The window before this one starts it from a thread of the system, which blocks nearly all signals. Ctrl+C in the
    // terminal would do nothing.
    #[cfg(target_os = "macos")]
    unsafe {
        let mut none = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
    }
    home::name_the_person();
    let Some(home) = home::home() else {
        eprintln!("battlecruiser: there is no home directory to work in");
        return ExitCode::FAILURE;
    };
    // Another build can lie there soon.
    let exe = if target.is_none() {
        std::env::current_exe().ok()
    } else {
        None
    };
    let view_at = target
        .as_ref()
        .map_or_else(|| home.join("view"), |t| t.view_path(&home));
    #[cfg(unix)]
    let mut cleanup = None;
    let daemon = match target {
        None => None,
        Some(Target::Socket(path)) => Some(Daemon::forwarded(path.into())),
        #[cfg(unix)]
        Some(Target::Ssh { host, socket }) => match link::ssh::open(&home, host, socket) {
            Ok((daemon, guard)) => {
                let tunnels = link::ssh::Tunnels::default();
                tunnels.add(guard);
                if let Err(error) = tunnels.on_signals() {
                    eprintln!("battlecruiser: cannot install SSH signal handlers: {error}");
                    return ExitCode::FAILURE;
                }
                cleanup = Some(tunnels);
                Some(daemon)
            }
            Err(error) => {
                eprintln!("battlecruiser: cannot prepare the SSH socket: {error}");
                return ExitCode::FAILURE;
            }
        },
    };
    let view = View::read(&view_at);
    let path = home.join("appearance");
    let shortcuts_at = home.join("shortcuts.json");
    let mode = last_mode(&path);
    #[cfg(unix)]
    let on_quit = cleanup.clone();
    gpui_platform::application()
        .with_assets(Assets)
        // Also on a Mac, where a program can go on without one.
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            // On macOS, terminating the application can bypass the return from run().
            #[cfg(unix)]
            if let Some(guard) = on_quit {
                cx.on_app_quit(move |_| {
                    guard.stop();
                    std::future::ready(())
                })
                .detach();
            }
            if let Err(error) = add_fonts(cx) {
                eprintln!("battlecruiser: cannot load its fonts: {error:#}");
            }
            gpui_component::init(cx);
            theme::follow_omarchy(cx);
            theme::apply(mode, cx);
            cx.set_global(CustomShortcuts::load(shortcuts_at));
            bind_keys(cx);
            #[cfg(target_os = "linux")]
            cx.set_global(Direct);
            let title = daemon.as_ref().and_then(Daemon::remote_label).map_or_else(
                || "Battlecruiser".to_owned(),
                |label| format!("Battlecruiser ({label})"),
            );
            let options = WindowOptions {
                app_id: Some("battlecruiser".into()),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    ..TitlebarOptions::default()
                }),
                // Asking for client decorations makes the entire Wayland surface translucent.
                window_decorations: Some(WindowDecorations::Server),
                window_min_size: Some(size(px(640.), px(400.))),
                window_bounds: view.bounds(cx),
                ..WindowOptions::default()
            };
            let window = cx.open_window(options, |window, cx| {
                #[cfg(unix)]
                let machines = daemon
                    .is_none()
                    .then(|| (home.clone(), bc_proto::machines::Machines::read(&home)));
                let store = cx.new(|cx| match (daemon, exe.clone()) {
                    (Some(daemon), _) => Store::new(daemon, cx),
                    (None, Some(exe)) => Store::beside(exe, home, cx),
                    (None, None) => Store::new(
                        Daemon {
                            socket: home::socket(&home),
                            program: None,
                            asks: true,
                            remote: None,
                        },
                        cx,
                    ),
                });
                let away_store = store.clone();
                window.on_next_frame(move |window, cx| {
                    away_store.update(cx, |store, cx| store.watch_away(Box::new(away::watch), cx));
                    follow_desktop(mode, path.clone(), window, cx);
                    window
                        .observe_window_appearance(move |window, cx| {
                            follow(window.appearance().into(), &path, window, cx);
                        })
                        .detach();
                });
                if after_reload {
                    reload::say_when_there(&store, window, cx);
                }
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(store, window, cx);
                    shell.go_on(view, view_at, window, cx);
                    if let Some(exe) = exe {
                        shell.watch_builds(Builds::new(exe), window, cx);
                    }
                    shell
                });
                bench::run_if_asked(&shell, window, cx);
                #[cfg(unix)]
                if let Some((home, config)) = machines
                    && !config.as_ref().is_ok_and(|m| m.hosts.is_empty())
                {
                    let fleet = cx.new(|cx| {
                        bc_ui::shell::machines::Fleet::new(shell, home, config, window, cx)
                    });
                    return cx.new(|cx| Root::new(fleet, window, cx).bordered(false));
                }
                cx.new(|cx| Root::new(shell, window, cx).bordered(false))
            });
            if let Err(error) = window {
                eprintln!("battlecruiser: cannot open a window: {error:#}");
                // On Linux cx.quit() has no effect until the launch callback returns.
                std::process::exit(1);
            }
            // Without this, the terminal that it was started from stays in front of it.
            #[cfg(target_os = "macos")]
            cx.activate(true);
        });
    #[cfg(unix)]
    if let Some(tunnels) = cleanup {
        tunnels.stop();
    }
    ExitCode::SUCCESS
}

#[cfg(not(target_os = "linux"))]
fn follow_desktop(_saved: ThemeMode, path: PathBuf, window: &mut Window, cx: &mut App) {
    follow(window.appearance().into(), &path, window, cx);
}

#[cfg(target_os = "linux")]
fn follow_desktop(saved: ThemeMode, path: PathBuf, window: &mut Window, cx: &App) {
    let scheme = cx.background_spawn(async { Settings::new().await?.color_scheme().await });
    window
        .spawn(cx, async move |cx| {
            let mode = desktop_mode(scheme.await, saved);
            let _ = cx.update(|window, cx| {
                if cx.palette().desktop != mode {
                    follow(mode, &path, window, cx);
                }
            });
        })
        .detach();
}

// GPUI can report Light for NoPreference as well as before the portal answers.
#[cfg(target_os = "linux")]
fn desktop_mode(scheme: Result<ColorScheme, ashpd::Error>, saved: ThemeMode) -> ThemeMode {
    match scheme {
        Ok(ColorScheme::PreferDark) => ThemeMode::Dark,
        Ok(ColorScheme::PreferLight) => ThemeMode::Light,
        Ok(ColorScheme::NoPreference) | Err(_) => saved,
    }
}

fn last_mode(path: &Path) -> ThemeMode {
    match fs::read_to_string(path).as_deref().map(str::trim) {
        Ok("light") => ThemeMode::Light,
        _ => ThemeMode::Dark,
    }
}

fn follow(mode: ThemeMode, path: &Path, window: &mut Window, cx: &mut App) {
    if cx.palette().desktop != mode {
        theme::apply(mode, cx);
        window.refresh();
    }
    if let Some(home) = path.parent() {
        let _ = system::own_folder(home);
    }
    let name = if mode.is_dark() { "dark" } else { "light" };
    if let Err(error) = fs::write(path, name) {
        eprintln!("battlecruiser: cannot save the appearance: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use gpui_component::theme::Theme;

    fn parse(args: &[&str]) -> Result<Target, &'static str> {
        Target::parse(&args.iter().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn relative_and_absolute_socket_paths_share_a_view() -> std::io::Result<()> {
        let home = Path::new("home");
        let absolute = std::env::current_dir()?.join("desk.sock");
        assert_eq!(
            Target::Socket("./desk.sock".into()).view_path(home),
            Target::Socket(absolute.display().to_string()).view_path(home)
        );
        Ok(())
    }

    #[test]
    fn socket_arguments_and_view_paths() {
        let target = parse(&["--socket", "/a/../name=b"]).unwrap();
        assert_eq!(target, parse(&["--socket=/a/../name=b"]).unwrap());
        let home = Path::new("home");
        let path = target.view_path(home);
        assert_eq!(path.parent().unwrap(), home.join("remotes"));
        let key = path.file_stem().unwrap().to_str().unwrap();
        assert!(key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        assert_ne!(
            path,
            parse(&["--socket=/a/../name-b"]).unwrap().view_path(home)
        );
        // An OS argument cannot contain NUL, so exercise the parser directly.
        assert!(parse(&["--ssh=x\0y"]).is_err());
        assert!(parse(&["--ssh=x", "--remote-socket=/s\0"]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn each_ssh_target_keeps_its_own_view() {
        let home = Path::new("home");
        let target =
            parse(&["--ssh", "user@desktop", "--remote-socket", "/a path/socket"]).unwrap();
        assert_eq!(
            target,
            parse(&["--remote-socket=/a path/socket", "--ssh=user@desktop"]).unwrap()
        );
        let path = target.view_path(home);
        assert_ne!(
            path,
            parse(&["--ssh=user@desktop"]).unwrap().view_path(home)
        );
        assert_ne!(
            path,
            parse(&["--ssh=user-desktop", "--remote-socket=/a path/socket"])
                .unwrap()
                .view_path(home)
        );
        assert_ne!(
            path,
            parse(&["--ssh=user@desktop", "--remote-socket=/other"])
                .unwrap()
                .view_path(home)
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn only_an_explicit_desktop_preference_overrides_the_saved_mode() {
        use ThemeMode::{Dark, Light};
        for saved in [Dark, Light] {
            assert_eq!(desktop_mode(Ok(ColorScheme::PreferLight), saved), Light);
            assert_eq!(desktop_mode(Ok(ColorScheme::PreferDark), saved), Dark);
            assert_eq!(desktop_mode(Ok(ColorScheme::NoPreference), saved), saved);
            assert_eq!(desktop_mode(Err(ashpd::Error::NoResponse), saved), saved);
        }
    }

    #[gpui::test]
    fn appearance_changes_the_palette_and_the_next_launch(cx: &mut TestAppContext) {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("new/appearance");
        cx.update(|cx| {
            gpui_component::init(cx);
            theme::apply(last_mode(&path), cx);
        });
        cx.add_empty_window().update(|window, cx| {
            let dark = cx.palette().display;
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                follow(mode, &path, window, cx);
                assert_eq!(cx.palette().display == dark, mode.is_dark());
                assert_eq!(Theme::global(cx).mode, mode);
                assert_eq!(last_mode(&path), mode);
            }
        });
        fs::write(&path, [0xff]).unwrap();
        assert_eq!(last_mode(&path), ThemeMode::Dark);
    }
}
