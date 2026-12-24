# Battlecruiser plan

Written 2026-12-24. This file is the source of truth for scope. When a milestone lands or something gets cut, rewrite the affected lines here instead of appending notes.

## Goal

A fast native app for driving coding agents (Claude Code, Codex, Kimi, Grok, Antigravity, Gemini and others) on one machine, for one person. It follows the model of T3 Code (projects, threads, structured chat) with a fraction of the features and a fraction of the weight.

This is a new codebase. The previous Battlecruiser (Next.js, Go agent, Postgres, team platform) is archived as `battlecruiser-legacy` and nothing is carried over from it except the name.

## Shape

- A daemon in Rust (`battlecruiserd`) drives the agents and keeps all state in SQLite.
- A native window in Rust and GPUI (`battlecruiser`) talks to the daemon over a Unix socket. No webview.
- Agents are driven through their structured protocols. A PTY is used only for the terminal tab.

Cargo workspace, six crates:

| Crate | Role |
|---|---|
| `bc-proto` | Messages between daemon and clients |
| `bc-daemon` | Projects, threads, persistence, engine supervision |
| `bc-engine-claude` | Claude Code over `stream-json` |
| `bc-engine-codex` | Codex over `app-server` |
| `bc-engine-acp` | Any agent that speaks the Agent Client Protocol |
| `bc-ui` | The GPUI client |

## Milestones

Each milestone ends with something usable. Do them in order.

| # | Delivers | Done when |
|---|---|---|
| 0 | Workspace, CI that runs tests and the performance checks, an empty GPUI window connected to the daemon | The window opens and shows daemon status |
| 1 | One thread with Claude over `stream-json`, with account profiles | I can chat, see tool calls, and resume the same session under another profile |
| 2 | Sidebar of projects and threads, virtualized, with fuzzy search; import of existing Claude and Codex sessions | All my projects and old sessions are listed, with nothing cut off |
| 3 | Codex over `app-server` and the generic ACP engine | Codex, Kimi, Grok, Antigravity and Gemini run in the same window |
| 4 | Subagent panel per thread | The subagent tree updates live |
| 5 | Terminal tab built on `alacritty_terminal` | A persistent shell sits next to a thread |
| 6 | Optional worktree per thread, and a diff view | I can start a thread in a worktree and read its diff |
| 7 | Remote access from a phone | I can follow and answer a thread over Tailscale |

## Rules for every milestone

- No list is ever truncated silently. Long lists are virtualized and searchable over the full set.
- Full access is the default permission mode. Approval UI stays minimal.
- Account profiles are a core concept: one home directory per provider instance, and switching account inside a thread resumes the session.
- A feature that is not in this file does not get built. Cutting scope is always allowed.

## Performance budgets

Measured in CI from milestone 0 on, on Linux.

| Budget | Target |
|---|---|
| Launch to first frame | under 200 ms |
| Memory, daemon plus window, idle | under 150 MB |
| Sidebar with 1,000 threads | scrolls and filters without dropped frames |

Baselines measured on the development workstation on 2026-12-23: T3 Code used 1,415 MB across 11 processes and wrote about 100 MB of trace logs in 90 minutes; herdr used 228 MB across 3 processes.

## What drives the scope

Scope comes from how the tools are used today, read from the herdr session and the T3 Code database on 2026-12-23:

- herdr: 26 workspaces, 198 tabs, no splits. 127 agent panes and 71 plain shells. The largest project has 62 tabs.
- T3 Code: 13 provider instances (5 Claude profiles, 2 Codex, 2 Kimi, Grok, OpenCode, Muse, Antigravity). 47 threads run in two days, all in full access mode, 18 of them in a worktree. 64 subagents.
- Used in T3 Code and worth keeping: the project sidebar, the subagent display, remote access.
- Never used in T3 Code: scheduled tasks, workflows, issue trackers, in-app pull requests, widgets, provider handoffs, notifications, voice.

## Out of scope

Scheduled tasks, workflows, issue trackers, in-app pull requests, built-in browser, voice, relay service, telemetry, translations, teams and organizations, kanban, shared memory.

## Decisions

- GPUI comes through the `takitani-labs/gpui-component` fork, which pins a Zed revision. Fallback: the `gpui-pre` crate, as monocode does.
- Persistence is SQLite through `rusqlite`.
- Linux and Wayland first. Other platforms only after milestone 7.
- Code and docs are in English.

## Open questions

- OpenCode and Muse: do they speak ACP well enough for `bc-engine-acp`, or does each need its own engine? Decide during milestone 3.
- Importing sessions: which on-disk formats of Claude and Codex history are stable enough to read directly. Decide during milestone 2.
- Remote client for milestone 7: a small web client served by the daemon, or a second native client.

## Risks

- `stream-json` and `app-server` are the vendors' protocols and can change between CLI releases. Each engine needs recorded-session tests so a CLI upgrade that breaks parsing fails in CI.
- GPUI is pre-1.0 and renders through Vulkan on Linux. The development workstation has a history of amdgpu hangs, so a freeze is a driver suspect before it is an app bug.

## References

Shallow clones on the development machine, for reading only. See `AGENTS.md` for how to use them.

- `~/work/repos/references/t3code` and `~/work/repos/references/t3code-forks/` (12 forks)
- `~/work/repos/references/agent-guis-rust/` (monocode, goat, codeg, kivio, localix-code, duolo, pi-gpui, agent-client-protocol)
