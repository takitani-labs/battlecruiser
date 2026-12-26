# Battlecruiser

Battlecruiser is a native Linux app for working with coding agents: Claude Code, Codex, Kimi, Grok, Antigravity, Gemini, OpenCode and Muse. A Rust daemon runs the agents and stores conversations in SQLite, and a GPUI window connects to it over a Unix socket.

A thread can move to another account and go on with the same conversation. It can also move to another agent, which sees only its own part. A panel beside the thread shows its subagents (Ctrl+Shift+S), a terminal (Ctrl+Shift+T) and the changes in its folder (Ctrl+Shift+D). In a git repository, a new thread can start in a worktree of its own, in a folder called `<repository>--worktrees` beside the repository. Ctrl+Shift+P lets a phone on the same Tailscale network follow and answer threads. Ctrl+/ lists all keys.

## Build and run

Use a Wayland session with Vulkan, Rust via rustup, and at least one of the agents signed in. Building on Ubuntu requires a C compiler, pkg-config, libfontconfig-dev and libxkbcommon-x11-dev.

```sh
cargo build --release --locked -p bc-daemon -p bc-ui
target/release/battlecruiser
```

The window starts the daemon beside it. Agents run with full permissions where they allow that. To install both programs in the same bin directory, run

```sh
cargo install --locked --path crates/bc-daemon
cargo install --locked --path crates/bc-ui
battlecruiser
```

## Data and shutdown

Data lives in `$XDG_DATA_HOME/battlecruiser`, normally `~/.local/share/battlecruiser`. Set `BATTLECRUISER_HOME` to use a separate directory for the window and daemon. Accounts come from the folders where the agents keep their sign-in, such as `~/.claude` and `~/.codex`. More accounts of one agent are found in `~/.claude-profiles/*`, `~/.codex-profiles/*` and `~/.kimi-code-profiles/*`.

The first window asks which accounts to use and whether to suggest projects from their sessions. Both choices start empty. Press `Ctrl+,` to open Accounts again. New accounts wait there until you choose them.

Closing the window leaves the agents running. Close all windows before running `battlecruiserd stop` so they do not restart the daemon. Use `battlecruiserd stop --if-idle` to leave active work alone.

## Trying a build beside the installed one

Give the build a directory of its own:

```sh
BATTLECRUISER_HOME=$HOME/battlecruiser-trial target/release/battlecruiser
```

An empty trial directory starts with its own account choices and threads. The first window asks which accounts to use. Once you choose them, their agents use your quota and can change your files. To stop it, close its windows and run

```sh
BATTLECRUISER_HOME=$HOME/battlecruiser-trial target/release/battlecruiserd stop
```

Without the variable the build replaces the installed daemon and uses its data. If that data is from an older version, the window asks before upgrading it, and a copy such as `state.v2.bak` stays beside `state.db`. The older version cannot open upgraded data. To go back to it, close all windows, stop the daemon, delete `state.db-wal` and `state.db-shm`, and copy the backup over `state.db`. Everything since the upgrade is lost.

See [PLAN.md](PLAN.md) for scope and [AGENTS.md](AGENTS.md) for development and testing.
