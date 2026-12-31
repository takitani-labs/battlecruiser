use super::*;
use std::io::Write as _;
use std::net::Shutdown;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::os::unix::net::{UnixListener, UnixStream};

// The script runs the test binary in place of SSH to forward connections over Unix sockets.
const FAKE: &str = r#"#!/bin/sh
set -eu
cd "${0%/*}"
if [ "$1" = -T ]; then
    printf '%s\n' "$*" >> probes
    printf 'Login notice\nBC_SOCKET=/old\n'
    export BATTLECRUISER_HOME="$PWD/remote home"
    while [ "$1" != -- ]; do shift; done
    exec sh -c "$3"
fi
printf '%s\n' "$*" >> tunnels
while [ "$1" != -L ]; do shift; done
export BC_TEST_FORWARD="$2"
exec ./client --exact link::ssh::tests::forward
"#;

#[test]
fn forward() -> io::Result<()> {
    let Ok(spec) = std::env::var("BC_TEST_FORWARD") else {
        return Ok(());
    };
    let (local, remote) = spec.split_once(':').ok_or(ErrorKind::InvalidInput)?;
    for client in UnixListener::bind(local)?.incoming() {
        let client = client?;
        let server = UnixStream::connect(remote)?;
        thread::scope(|scope| {
            scope.spawn(|| copy(&client, &server));
            copy(&server, &client);
        });
    }
    Ok(())
}

fn copy(mut from: &UnixStream, mut to: &UnixStream) {
    let _ = io::copy(&mut from, &mut to);
    let _ = to.shutdown(Shutdown::Write);
}

fn fake(dir: &Path, script: &str, remote: Option<String>) -> io::Result<(Tunnel, Cleanup)> {
    let path = dir.join("local");
    let (mut tunnel, cleanup) = Tunnel::new(path, "desk".into(), remote);
    tunnel.program = dir.join("ssh");
    symlink(std::env::current_exe()?, dir.join("client"))?;
    // A sibling test can fork with a writable script fd, making exec fail with ETXTBSY.
    let mut writer = Command::new("/bin/sh")
        .args(["-ec", r#"cat > "$1"; chmod 0700 "$1""#, "sh"])
        .arg(&tunnel.program)
        .stdin(Stdio::piped())
        .spawn()?;
    let written = writer
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("No script pipe"))
        .and_then(|mut stdin| stdin.write_all(script.as_bytes()));
    let status = writer.wait()?;
    written?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "Writing fake SSH failed ({status})"
        )));
    }
    Ok((tunnel, cleanup))
}

fn pid(tunnel: &Tunnel) -> i32 {
    tunnel.guard.state().child.as_ref().unwrap().id() as i32
}

fn reaped(pid: i32, path: &Path) {
    assert!(!path.exists());
    no_child(pid);
}

fn no_child(pid: i32) {
    assert_eq!(
        unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) },
        -1
    );
    assert_eq!(
        io::Error::last_os_error().raw_os_error(),
        Some(libc::ECHILD)
    );
}

#[test]
fn resolve_once_forward_and_reconnect_after_ssh_exits() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut tunnel, guard) = fake(dir.path(), FAKE, None)?;
    let local = &guard.socket;
    let remote = dir.path().join("remote home/socket");
    fs::create_dir(dir.path().join("remote home"))?;
    let listener = UnixListener::bind(&remote)?;
    smol::block_on(tunnel.ensure())?;
    let first = pid(&tunnel);
    assert_eq!(tunnel.remote.as_deref(), remote.to_str());
    let mut client = UnixStream::connect(local)?;
    client.write_all(b"hello")?;
    drop(client);
    let (mut stream, _) = listener.accept()?;
    let mut data = String::new();
    stream.read_to_string(&mut data)?;
    assert_eq!(data, "hello");
    drop(stream);
    guard
        .state()
        .child
        .as_mut()
        .ok_or(ErrorKind::NotFound)?
        .kill()?;
    let start = Instant::now();
    while tunnel.status()?.is_none() {
        assert!(start.elapsed() < REMOTE_TIMEOUT);
        thread::sleep(POLL);
    }
    smol::block_on(tunnel.ensure())?;
    no_child(first);
    assert!(local.exists());
    let probes = fs::read_to_string(dir.path().join("probes"))?;
    let common = "-o BatchMode=yes -o ConnectTimeout=10 -o ControlMaster=no -o ControlPath=none -o ControlPersist=no -o ForkAfterAuthentication=no";
    assert_eq!(probes, format!("-T {common} -- desk {LOOKUP}\n"));
    let forwards = fs::read_to_string(dir.path().join("tunnels"))?;
    let expected = format!(
        "-N -T -C {common} -o ExitOnForwardFailure=yes -o StreamLocalBindUnlink=yes -o ServerAliveInterval=10 -o ServerAliveCountMax=3 -L {}:{} -- desk\n",
        local.display(),
        remote.display()
    );
    assert_eq!(forwards, expected.repeat(2));
    let second = pid(&tunnel);
    drop(tunnel);
    reaped(second, local);
    Ok(())
}

#[test]
fn the_link_reuses_ssh_after_a_closed_greeting_and_stops_it_on_a_version_mismatch() -> io::Result<()>
{
    use crate::link::{self, Down, Event};
    use bc_proto::{ClientMsg, PROTO, ServerMsg, encode};
    use smol::future;
    use smol::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let dir = tempfile::tempdir()?;
    let remote = dir.path().join("remote");
    let listener = smol::net::unix::UnixListener::bind(&remote)?;
    let (tunnel, guard) = fake(dir.path(), FAKE, Some(remote.display().to_string()))?;
    let daemon = Daemon {
        remote: Some(Remote::Ssh(tunnel)),
        ..Daemon::forwarded(guard.socket.clone())
    };
    let (events, heard) = link::events();
    let (restart, requests) = bounded(1);
    let run = async {
        link::run(daemon, events.clone(), events, requests).await;
        Err(io::Error::other("The link ended early"))
    };
    let check = async {
        let hello = encode(&ClientMsg::Hello {
            proto: PROTO,
            build: String::new(),
        });
        for reply in [None, Some(PROTO), Some(PROTO + 1)] {
            let (mut stream, _) = listener.accept().await?;
            let mut bytes = vec![0; hello.len()];
            stream.read_exact(&mut bytes).await?;
            assert_eq!(bytes, hello);
            let Some(proto) = reply else {
                drop(stream);
                assert!(matches!(
                    heard.recv().await,
                    Ok(Event::Down(Down::Unreachable { .. }))
                ));
                restart.send(()).await.unwrap();
                continue;
            };
            stream
                .write_all(&encode(&ServerMsg::Welcome {
                    proto,
                    build: "desk".into(),
                }))
                .await?;
            if proto == PROTO {
                assert!(matches!(heard.recv().await, Ok(Event::Met { .. })));
                assert!(matches!(heard.recv().await, Ok(Event::Up { .. })));
            } else {
                assert!(matches!(heard.recv().await, Ok(Event::Down(Down::Lost(_)))));
                assert!(
                    matches!(heard.recv().await, Ok(Event::Down(Down::RemoteVersion { daemon })) if daemon == proto)
                );
                assert!(guard.state().child.is_none());
                assert!(!guard.socket.exists());
            }
        }
        assert_eq!(
            fs::read_to_string(dir.path().join("tunnels"))?
                .lines()
                .count(),
            1
        );
        Ok(())
    };
    let timeout = async {
        smol::Timer::after(REMOTE_TIMEOUT).await;
        Err(ErrorKind::TimedOut.into())
    };
    smol::block_on(future::or(check, future::or(run, timeout)))
}

#[test]
fn timeout_and_application_exit_each_clean_up_the_child() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut tunnel, guard) = fake(dir.path(), FAKE, Some("/explicit".into()))?;
    let local = guard.socket.clone();
    smol::block_on(tunnel.ensure())?;
    let first = pid(&tunnel);
    let error = smol::block_on(tunnel.failed(ErrorKind::TimedOut.into()));
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    reaped(first, &local);
    smol::block_on(tunnel.ensure())?;
    let second = pid(&tunnel);
    assert!(!dir.path().join("probes").exists());
    drop(guard);
    reaped(second, &local);
    assert!(smol::block_on(tunnel.ensure()).is_err());
    assert!(smol::block_on(tunnel.ensure()).is_err());
    Ok(())
}

#[test]
fn live_ssh_errors_are_visible_and_stopping_also_closes_the_proxy_pipe() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = format!("#!/bin/sh\nsleep 15 &\nprintf 'forwarding failed\\n \\n' >&2\n{FAKE}");
    let (mut tunnel, guard) = fake(dir.path(), &script, Some("/explicit".into()))?;
    smol::block_on(tunnel.ensure())?;
    let start = Instant::now();
    loop {
        let error = tunnel.with_stderr(ErrorKind::UnexpectedEof.into());
        assert_eq!(error.kind(), ErrorKind::UnexpectedEof);
        if error.to_string() == "forwarding failed" {
            break;
        }
        assert!(start.elapsed() < REMOTE_TIMEOUT);
        thread::sleep(POLL);
    }
    assert!(tunnel.status()?.is_none());
    let stderr = tunnel.stderr.as_ref().ok_or(ErrorKind::NotFound)?;
    assert!(stderr.done.is_empty());
    guard.stop();
    assert_eq!(smol::block_on(drained(&stderr.done)), Some(()));
    Ok(())
}

#[test]
fn ssh_drains_stderr_and_reports_the_last_non_empty_line() -> io::Result<()> {
    let script = r#"#!/bin/sh
dd if=/dev/zero bs=4096 count=100 1>&2 2>/dev/null
printf '\nfirst\nPermission denied by desk\n \n' >&2
exit 255
"#;
    for socket in [Some("/explicit".into()), None] {
        let dir = tempfile::tempdir()?;
        let (mut tunnel, _guard) = fake(dir.path(), script, socket)?;
        let error = smol::block_on(tunnel.ensure()).unwrap_err();
        assert_eq!(error.to_string(), "Permission denied by desk");
        assert!(tunnel.guard.state().child.is_none());
    }
    Ok(())
}

#[test]
fn resolve_skips_oversized_lines_and_returns_the_last_valid_socket() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = r#"#!/bin/sh
printf 'BC_SOCKET=/old\nBC_SOCKET=/'
dd if=/dev/zero bs=4096 count=6 2>/dev/null | tr '\000' x
printf '\nBC_SOCKET=/desk/socket\nBC_SOCKET=/bad:port\n'
"#;
    let (mut tunnel, _guard) = fake(dir.path(), script, None)?;
    assert_eq!(smol::block_on(tunnel.resolve())?, "/desk/socket");
    let mut input = io::repeat(b'a').take(2 * 1024 * 1024);
    assert_eq!(socket_in(&mut input), None);
    assert_eq!(input.limit(), 1024 * 1024);
    Ok(())
}

#[test]
fn invalid_socket_lines_prevent_forwarding() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = r#"#!/bin/sh
printf '%s\n' 'BC_SOCKET=/host:port' 'BC_SOCKET=/%h' 'BC_SOCKET=/$home' 'BC_SOCKET=/a\b'
"#;
    let (mut tunnel, _guard) = fake(dir.path(), script, None)?;
    let error = smol::block_on(tunnel.ensure()).unwrap_err();
    assert!(error.to_string().contains("valid remote socket"));
    assert!(tunnel.remote.is_none());
    Ok(())
}

#[test]
fn socket_paths_are_short_and_private() -> io::Result<()> {
    let runtime = Path::new("/run/user/1");
    let home = Path::new("/data");
    let long = PathBuf::from(format!("/{}", "é".repeat(51)));
    let temp = Path::new("/tmp");
    let name = format!("ssh-{}-0.sock", std::process::id());
    assert_eq!(
        local_path(Some(runtime), home, temp, 0)?,
        runtime.join("battlecruiser").join(&name)
    );
    for runtime in [
        None,
        Some(Path::new("")),
        Some(long.as_path()),
        Some(Path::new("/a:b")),
    ] {
        assert_eq!(
            local_path(runtime, home, temp, 0)?,
            home.join("ssh").join(&name)
        );
    }
    let uid = unsafe { libc::geteuid() };
    assert_eq!(
        local_path(None, &long, temp, 0)?,
        temp.join(format!("bc-ssh-{uid}/{}-0.sock", std::process::id()))
    );
    assert!(local_path(None, &long, &long, 0).is_err());
    for path in ["/a:b", "/%h", "/$home", r"/a\b", "/a\0b", "/a\rb", "/a\nb"] {
        assert!(local_path(None, &long, Path::new(path), 0).is_err());
    }
    let dir = tempfile::tempdir()?;
    let folder = dir.path().join("private");
    let socket = folder.join("test.sock");
    prepare(&socket)?;
    let info = folder.metadata()?;
    assert_eq!(info.mode() & 0o777, 0o700);
    assert_eq!(info.uid(), uid);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o2700))?;
    prepare(&socket)?;
    fs::write(&socket, "keep me")?;
    assert!(prepare(&socket).is_err());
    assert_eq!(fs::read_to_string(&socket)?, "keep me");
    fs::remove_file(&socket)?;
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755))?;
    assert!(prepare(&socket).is_err());
    Ok(())
}
