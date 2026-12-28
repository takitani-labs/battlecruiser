# Battlecruiser plan

Written 2026-12-24. This file is the source of truth for scope. When a milestone lands or something gets cut, rewrite the affected lines here instead of appending notes.

## Goal

A fast native app for driving coding agents (Claude Code, Codex, Kimi, Grok, Antigravity, Gemini and others) on one machine, for one person. It follows the model of T3 Code (projects, threads, structured chat) with a fraction of the features and a fraction of the weight.

This is a new codebase. The previous Battlecruiser (Next.js, Go agent, Postgres, team platform) is archived as `battlecruiser-legacy` and nothing is carried over from it except the name.

## Shape

- A daemon in Rust (`battlecruiserd`) drives the agents and keeps all state in SQLite.
- A native window in Rust and GPUI (`battlecruiser`) talks to the daemon over a Unix socket. No webview.
- Agents are driven through their structured protocols. A PTY is used only for the terminal tab.
- A new build is loaded from inside the app, with one button. Agents and shells go on. After the computer was off, the window shows what it did before, and the agents wait for the next message.

Cargo workspace:

| Crate | Role |
|---|---|
| `bc-proto` | Messages between daemon and clients |
| `bc-engine` | What the daemon knows about a vendor: how to start a session, and what its lines mean |
| `bc-engine-claude` | Claude Code over `stream-json` |
| `bc-engine-codex` | Codex over `app-server` |
| `bc-engine-acp` | Any agent that speaks the Agent Client Protocol |
| `bc-daemon` | Projects, threads, persistence, agent processes |
| `bc-ui` | The GPUI client |
| `bc-e2e` | Tests that run the real programs against a stand-in for the agent |
| `xtask` | `cargo xtask perf`, the performance checks |

## Milestones

Each milestone ends with something usable. Milestones 0 to 6 have landed.

| # | Delivers | Done when |
|---|---|---|
| 0 | Workspace, CI that runs tests and the performance checks, a GPUI window connected to the daemon | The window opens and shows what the daemon knows |
| 1 | A first screen that asks which accounts to use and whether to look for projects in their sessions; threads with Claude over `stream-json` on several accounts; pasting pictures into a message, with a mark in its text for each; the sidebar of all threads, virtualized, with a filter; closing a thread and opening it again; finding words in a conversation; going back to every message that was sent in a project; adding any folder as a project, with the folders where agents worked lately suggested first | I can chat, show a screenshot, see tool calls, and go on with the same conversation on another account. Every thread, every folder and what was said in a thread can be found |
| 2 | Codex over `app-server` and the generic ACP engine | Codex, Kimi, Grok, Antigravity and Gemini run in the same window |
| 3 | A panel per thread with its subagents, the agents of any program that its commands start, and the other work that its agent left running | The tree updates live, and what a command prints can be followed there and read after its end |
| 4 | Terminal tab built on `alacritty_terminal` | A persistent shell sits next to a thread |
| 5 | Optional worktree per thread, a diff view, and a reader for the `.md` files that the conversation names | I can start a thread in a worktree and read its diff, and read what an agent wrote for me without leaving the app |
| 6 | Remote access from a phone | I can follow and answer a thread over Tailscale |
| 7 | Continuing a session that an agent has on disk | I can pick a session that I had in a terminal with any of the agents, or paste its id, and go on with it in a thread, with the conversation in front of me |

## Rules for every milestone

- No list is ever truncated silently. Long lists are virtualized and searchable over the full set.
- Full access is the default permission mode. Approval UI stays minimal.
- Accounts are a core concept: an account is an engine plus a home directory, and a thread that moves to another account keeps its conversation.
- The daemon uses an account only after the person chooses it. Until then it checks which files and folders exist and reads nothing in the account's home. Accounts that turn up later wait for the same choice.
- The agent's own command signs in to an account. Where that happens in the browser, the daemon runs it when the person asks. Battlecruiser never handles a credential.
- Only with the person's permission does the daemon read session files for project suggestions. It takes only the folder and time of each session, only from accounts in use.
- An agent that a command starts, such as `codex exec` or `claude -p`, is a subagent of the thread. The daemon finds it among the processes below the thread's agent and never talks to it. Of Codex and Claude it reads the session file while the agent runs, only of accounts in use. The others show only that they run.
- When the person opens the list of sessions that can be continued, the daemon reads what the agents keep on disk about their sessions, only of the accounts in use. It reads a conversation only when the person picks that session to continue, and then only that one.
- A feature that is not in this file does not get built. Cutting scope is always allowed.

## Performance budgets

`cargo xtask perf` checks them on a release build in a headless Wayland session of its own, on Linux. It launches the window with the real daemon. With `--daemon fake` it launches it with sample data and then idles, scrolls, streams, and pastes and sends a screenshot that another program put on the clipboard. CI has no GPU, so it renders in software. It takes the build that the tests use, and `--quick`: 3 launches, shorter scrolls and 3 idle seconds.

| Check | GPU | Software |
|---|---|---|
| First frame after spawning the window, median | < 200 ms | < 400 ms |
| Idle RSS of window and daemon combined, median | < 150 MB | < 230 MB |
| Draw time, p95 for each scroll direction, transcript and streamed answer | <= 5.5 ms | Report only |
| Pasted screenshot sent and in the conversation, from the key press | < 100 ms | < 1000 ms |
| Draws during 10 seconds with transcript focus | 0 | 0 |

The medians use 20 launches after two warmups. Sway reports the first frame. RSS is sampled one second later. The sidebar has 1,000 threads and the open transcript loads at least 10,000 items. Every measured action must draw, and the streamed turn must append text and complete.

Baselines measured on the development workstation on 2026-12-23: T3 Code used 1,415 MB across 11 processes and wrote about 100 MB of trace logs in 90 minutes; herdr used 228 MB across 3 processes.

## What drives the scope

Scope comes from how the tools are used today, read from the herdr session and the T3 Code database on 2026-12-23:

- herdr: 26 workspaces, 198 tabs, no splits. 127 agent panes and 71 plain shells. The largest project has 62 tabs.
- T3 Code: 13 provider instances (5 Claude profiles, 2 Codex, 2 Kimi, Grok, OpenCode, Muse, Antigravity). 47 threads run in two days, all in full access mode, 18 of them in a worktree. 64 subagents.
- Used in T3 Code and worth keeping: the project sidebar, the subagent display, remote access.
- Never used in T3 Code: scheduled tasks, workflows, issue trackers, in-app pull requests, widgets, provider handoffs, notifications, voice.

## Out of scope

Importing old sessions in bulk, scheduled tasks, workflows, issue trackers, in-app pull requests, built-in browser, voice, relay service, telemetry, translations, teams and organizations, kanban, shared memory.

## Decisions

- GPUI comes from the Zed revision that the `takitani-labs/gpui-component` fork uses. Fallback: the `gpui-pre` crate, as monocode does.
- One table holds every colour for a dark and a light desktop. There is no choice of themes. Blue marks links, calls and keys, green names and strings, orange strong words and numbers, purple headings, keywords and effort, teal list marks, shell operators and the branch, gold types and the model, and pink command options. Red is only for what failed or is gone.
- The window has a small reader of code of its own. A grammar for each language would cost memory, space in the build and time at startup. A wrong colour in a rare case costs nothing.
- Persistence is SQLite through `rusqlite`.
- A picture of a message is a file that the daemon keeps under its SHA-256. The agent gets the bytes that were pasted, unless it would see something else than the person does. The window draws small versions of them. Nothing deletes these files yet, because threads cannot be deleted either.
- Where a person puts a picture into a message, the text has `[Image #N]`, which the agents know from their own programs. N is the place of the picture in that message. The pictures count, not the marks: a mark can be deleted and its picture is still sent, and one that is removed takes its mark along.
- An agent often names a file without its folder, so the daemon looks for it: beside the document that names it, in the folder of the thread, where agents of the thread read or wrote a file of that name, in the repository, and where they had other `.md` files. The window can only read a file, up to 4 MB. A phone cannot ask for one.
- Closing a thread ends its agent and its shell and takes it out of the list. It deletes nothing, not even the worktree, so there is nothing to undo: the list says how many are closed, the filter finds them, and a message opens one again.
- The window looks for words in a conversation, not the daemon, so that it finds what it draws, also where that is folded, and can mark it. For this it loads the whole conversation, which is about 1 MB of text in the longest ones of the development workstation. What the calls brought is some twenty times that. It stays in the daemon and is searched only while the call is open.
- Linux and Wayland first. Other platforms only after milestone 6.
- OpenCode and Muse run through `bc-engine-acp`, like Kimi, Grok, Antigravity and Gemini. No agent has an engine of its own besides Claude and Codex.
- The list of sessions that can be continued comes from the files of the agents. To ask the agents would take a process per account, up to half a minute and more than a gigabyte, and some leave sessions out. The conversation of a picked session comes from the file with Claude Code. The others tell it over their own protocol, in a process that ends after that and asks no model for anything.
- A reload keeps the process of the daemon. It hands its children, their pipes and what it knows of them to the new program and becomes that program, so an agent never notices. The new program says first whether it can do that. If it cannot, the old one goes on.
- On a reload the new window opens first, and the old one closes when the new one shows the same. A build that does not work costs nobody their window.
- What the window shows and what is in the terminals is kept in plain files beside the database. Losing them loses no conversation.
- What a command prints that runs on is in a file, whose path only the engine gives. The daemon reads it while somebody looks at it, when the kernel tells of a change, and keeps its end like any other part once the command is over. It has the file open until then, because an agent can delete it first.
- The phone uses a web page that the daemon serves over Tailscale. There is no second native client.
- Code and docs are in English.

## Risks

- `stream-json` and `app-server` are the vendors' protocols and can change between CLI releases. Each engine needs recorded-session tests so a CLI upgrade that breaks parsing fails in CI.
- GPUI is pre-1.0 and renders through Vulkan on Linux. The development workstation has a history of amdgpu hangs, so a freeze is a driver suspect before it is an app bug.

## References

Shallow clones on the development machine, for reading only. See `AGENTS.md` for how to use them.

- `~/work/repos/references/t3code` and `~/work/repos/references/t3code-forks/` (12 forks)
- `~/work/repos/references/agent-guis-rust/` (monocode, goat, codeg, kivio, localix-code, duolo, pi-gpui, agent-client-protocol)
