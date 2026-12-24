# Battlecruiser

Battlecruiser is a native Linux app for working with Claude Code. A Rust daemon runs the sessions and stores conversations in SQLite, and a GPUI window connects to it over a Unix socket.

## Build and run

Use a Wayland session with Vulkan, Rust via rustup, and Claude Code signed in. Building on Ubuntu requires a C compiler, pkg-config, libfontconfig-dev and libxkbcommon-x11-dev.

```sh
cargo build --release --locked -p bc-daemon -p bc-ui
target/release/battlecruiser
```

The window starts the daemon beside it. Claude Code runs with full permissions. To install both programs in the same bin directory, run

```sh
cargo install --locked --path crates/bc-daemon
cargo install --locked --path crates/bc-ui
battlecruiser
```

## Data and shutdown

Data lives in `$XDG_DATA_HOME/battlecruiser`, normally `~/.local/share/battlecruiser`. Set `BATTLECRUISER_HOME` to use a separate directory for the window and daemon. Claude Code accounts come from `~/.claude` and `~/.claude-profiles/*`.

Closing the window leaves sessions running. Close all windows before running `battlecruiserd stop` so they do not restart the daemon. Use `battlecruiserd stop --if-idle` to leave active work alone.

See [PLAN.md](PLAN.md) for scope and [AGENTS.md](AGENTS.md) for development and testing.
