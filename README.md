<img src="crates/bc-ui/assets/logo/icon.svg" width="96" alt="">

# Battlecruiser

Battlecruiser is a native Linux app for working with coding agents: Claude Code, Codex, Kimi, Grok, Antigravity, Gemini, OpenCode and Muse. A Rust daemon runs the agents and stores conversations in SQLite, and a GPUI window connects to it over a Unix socket.

Commands, code and changes have colours on a dark or light ground to match the desktop. Pointing at a link shows where it leads, and a right-click offers to copy the address.

A thread can move to another account and go on with the same conversation. It can also move to another agent, which sees only its own part. A panel beside the thread shows its subagents (Ctrl+Shift+S), the commands that they or the agent left running, with what they print (Ctrl+Shift+B), a terminal (Ctrl+Shift+T), the changes in its folder (Ctrl+Shift+D) and its pictures: the ones that its agents looked at and the ones that you sent (Ctrl+Shift+G). A click on the name of a `.md` file in the conversation opens it there too, formatted (Ctrl+Shift+F). A picture that you paste into a message leaves a mark like `[Image #1]` where the caret was, so that the words around it can refer to it. In a git repository, a new thread can start in a worktree of its own, in a folder called `<repository>--worktrees` beside the repository. Ctrl+Shift+O lists the sessions that the agents have on disk for the accounts in use. Its filter also takes an id, or a whole command with one in it, such as `agy --conversation=<id>`. Picking one opens a new thread with the conversation so far in it. The session itself stays as it was, except with Gemini and Muse, which can't make a copy. Ctrl+Shift+P lets a phone on the same Tailscale network follow and answer threads. While one is connected, the phone icon below the list of threads has a dot. Ctrl+/ lists all keys.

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

Ctrl+W or a right-click in the list closes a thread, which ends its agent and its shell. If something still runs in it, the window asks first. Nothing is deleted: "closed threads" below the list shows them, the filter finds them, and Reopen or a new message brings one back.

Ctrl+F finds words in the open conversation, also in what is folded or was not loaded yet. In the panel it does the same for the subagent or the file that is open there. What a command printed is searched only while its row is open. In a shell, Ctrl+F belongs to the program that runs there.

Up brings back what you sent before, first in this thread and then in the others of its project, with no end. Down goes the other way, back to what you were writing. Esc twice clears what you are writing, with its pictures, and Ctrl+Z brings it back.

Closing the window leaves the agents running. The next one shows the same thread and the same panel. After the computer was off, a terminal that somebody used shows what was in it, and a new shell starts below that. For this the last 5,000 lines of each terminal are kept in `screens` in the data directory, readable only by you. Ending a shell with `exit` deletes them.

To stop the daemon, close all windows before running `battlecruiserd stop`, or they start it again. Use `battlecruiserd stop --if-idle` to leave active work alone.

## Loading a new build

Build again, or install again, while the window is open. "New build" then appears below the threads. Its Reload button (Ctrl+Shift+R) replaces the window and the daemon, and agents and shells go on where they are, also in the middle of a turn. If the new window does not open, the one you have stays and says why. If the new daemon cannot take over, the old one goes on.

Daemons from before this was there cannot hand over. The window then waits until nothing runs, or asks before it interrupts something.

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
