# Battlecruiser plan

Written 2026-12-24. This file is the source of truth for scope. When a milestone lands or something gets cut, rewrite the affected lines here instead of appending notes.

## Goal

A fast native app for driving coding agents (Claude Code, Codex, Kimi, Grok, Antigravity, Gemini and others) on one machine, for one person. It follows the model of T3 Code (projects, threads, structured chat) with a fraction of the features and a fraction of the weight.

This is a new codebase. Nothing is carried over from the previous Battlecruiser, a web platform for teams, except the name.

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

Each milestone ends with something usable. Milestones 0 to 6, 26 and 27 have landed. Milestone 28 is planned. Milestone 13 is under way: the app runs and passes its tests on macOS 26 with Apple silicon, on one of GitHub's Macs, and on macOS 15 with an Intel processor, in a virtual machine. Two things remain: a Mac that somebody works on, with real agents, and phone access with Tailscale's app for the Mac. Milestone 17 is under way too: the window, threads, the terminal, worktrees and changes work in a virtual machine. Phone access, dictation, links from Windows paths in the conversation and work on a real machine remain.

| # | Delivers | Done when |
|---|---|---|
| 0 | Workspace, CI that runs tests and the performance checks, a GPUI window connected to the daemon | The window opens and shows what the daemon knows |
| 1 | A first screen that asks which accounts to use and whether to look for projects in their sessions; threads with Claude over `stream-json` on several accounts; pasting pictures into a message, with a mark in its text for each; the sidebar of all threads, virtualized, with a filter; closing a thread and opening it again; finding words in a conversation; saving drafts while typing and recalling sent and unsent prompts across a project; adding any folder as a project, with the folders where agents worked lately suggested first | I can chat, show a screenshot, see tool calls, and go on with the same conversation on another account. Every thread, every folder and what was said in a thread can be found |
| 2 | Codex over `app-server` and the generic ACP engine | Codex, Kimi, Grok, Antigravity and Gemini run in the same window |
| 3 | A panel per thread with a searchable list of its prompts, its subagents, the agents of any program that its commands start, and the other work that its agent left running, plus a compact corner card over the conversation while the panel is closed | The tree updates live, clicking a subagent in the conversation or the corner card opens it in the panel, and what a command prints can be followed there and read after its end |
| 4 | Terminal tab built on `alacritty_terminal` | A persistent shell sits next to a thread |
| 5 | Optional worktree per thread, with a default for all projects and one for each, a list of the worktrees around a thread, a diff view, links to files and folders in the conversation, and a reader for Markdown and code | I can start a thread in a worktree and read its diff, see in which one each thread works also when its agent made it, read what an agent wrote for me without leaving the app, and go from a path in the conversation to the file or the folder |
| 6 | Remote access from a phone: a page that can be installed like an app, with notifications | I can follow and answer a thread over Tailscale, and the phone tells me when an agent needs me or is done |
| 7 | Continuing a session that an agent has on disk | I can pick a session that I had in a terminal with any of the agents, or paste its id, and go on with it in a thread, with the conversation in front of me |
| 8 | Switches for what not everybody uses: the tabs of the panel, continuing a session, worktrees, the phone, dictation, Chrome tabs, HTML files in the browser and the notice of new versions | What I do not use is out of the window with its keys. When I turn it on again it comes back as it was |
| 9 | Open Chrome tabs as part of a message, read over Chrome's own remote debugging | I can search all my open tabs, pick several, and the agent gets their text and links |
| 10 | Dictation, in the composer and on the phone, with the program that the person already uses for it | I press a button, speak, and what I said is in the message. What I say to the phone is written down by the computer |
| 11 | Auto-naming threads, session highlights on hover, and manual rename from the sidebar and header | Threads get a short title automatically without overwriting one I set by hand, and hovering a thread in the sidebar shows what it has been doing, newest first |
| 12 | OS shortcut conflict check on Linux, macOS and Windows, shown during first-use setup and in the Keys sheet | If the desktop, window manager or input method captures a Battlecruiser shortcut, the app points it out and explains how to change it |
| 13 | The same app on a Mac with Apple silicon, built from source | I can do on a Mac what the milestones before this one deliver, and its tests pass there |
| 14 | Custom shortcuts in Settings, stored beside the database and checked against the OS before saving | I can rebind any Battlecruiser shortcut in Settings, get warned before saving if the OS or another action uses it, and reset to defaults |
| 15 | Prompt translation for dictation, manual composer translation and optional auto-translate on send | Spoken words land in the composer already translated, a composer button or shortcut translates a draft in place, and an optional toggle translates on send |
| 16 | Learned quick replies and next-prompt suggestions in the window and on the phone, each with its own switch | I can send a frequent reply in one click, edit it first, or accept a suggested follow-up into an empty draft |
| 17 | The same app on Windows 11, built from source | I can do on Windows what I do on a Mac, with a terminal that runs PowerShell |
| 18 | Two independent layout choices for threads, stacks by project in the sidebar and tabs above the conversation, with pictures on first use and in Settings, and an order of my own by dragging | I can keep a project's threads together, fold the ones I am not looking at and return to the last thread I read in each project |
| 19 | A conversation width in Settings: Standard, Wide or Full | On a wide screen I can read and write across all the room beside the sidebar |
| 20 | The text font, the code font and the text size in Settings | I can read and write in the fonts and the size that suit me |
| 21 | The theme of an Omarchy desktop in the window, without choosing it | When I switch the theme of the desktop, the open window changes with it |
| 22 | My messages as bubbles or across the full width, in Settings | I can read what I wrote from the left edge, like the rest of the conversation |
| 23 | Published versions on GitHub and a notice below the threads | I can read what changed since my version and copy the commands to install the newest one |
| 24 | A menu of commands and skills for the current account and folder | I type `/` at the start of a word, search the full list and pick a command with the keyboard or mouse |
| 25 | Agents that open threads with other agents, message them, wait for them and read their answers | A skill of mine can have Codex and Antigravity review what Claude wrote, and I see each of them work |
| 26 | A synced links inbox in the sidebar, fed by Android Share on the phone page and X bookmarks via Chrome or a configured command, with automatic tweet lookup, optional full HTML/Markdown capture, project clustering and subscription-account triage | I can share a tweet or link from my phone (optionally targeting a project) or sync X bookmarks, let Battlecruiser capture the page HTML/Markdown and summarize/classify it with one of my configured accounts, filter by project or signal, and attach it to a thread or start a new thread in that project |
| 27 | Option 1. The native window on a second Linux or macOS computer, through SSH | I can use `battlecruiser --ssh <host>` or `battlecruiser --socket <path>` to work with the daemon on my desktop and reconnect after a network interruption |
| 28 | Option 2 (planned). A direct connection over Tailscale using HTTPS and WebSocket on port 7447 | I can pair a full-access window on a Windows notebook or a computer without SSH, then list and revoke that device on the host |

## Rules for every milestone

- No list is ever truncated silently. Long lists are virtualized and searchable over the full set.
- Full access is the default permission mode. The composer shows the mode in the words of the agent's vendor, and says so when the agent did not take full access. For Claude the person can choose another mode for a thread there. A switch to an agent without that mode says which one it runs in. Approval UI stays minimal.
- An account is an engine plus a home directory. A thread keeps a session for each engine. When you switch agents, the next message carries the recent conversation the new agent missed.
- The daemon uses an account only after the person chooses it. Until then it checks which files and folders exist and reads nothing in the account's home. Accounts that turn up later wait for the same choice.
- The agent's own command signs in to an account. Where that happens in the browser, the daemon runs it when the person asks. Battlecruiser never handles a credential.
- Only with the person's permission does the daemon read session files for project suggestions. It takes only the folder and time of each session, only from accounts in use.
- An agent that a command starts, such as `codex exec` or `claude -p`, is a subagent of the thread. The daemon finds it among the processes below the thread's agent and never talks to it. Of Codex and Claude it reads the session file while the agent runs, only of accounts in use. The others show only that they run.
- When the person opens the list of sessions that can be continued, the daemon reads what the agents keep on disk about their sessions, only of the accounts in use. It reads a conversation only when the person picks that session to continue, and then only that one.
- The daemon first connects to Chrome when the person asks for open tabs. The list has only titles and addresses, and those of private and guest windows only if the person wants them there. The daemon reads a page only when the person picks it, and only the selection if there is one. If Chrome had unloaded that page, the daemon loads it first, in the background.
- The microphone is on only after the person asks, and the window or the page says so for as long as it is. A recording is deleted once it is written down. The words go into the message for the person to read, and are never sent by themselves.
- A feature that is not in this file does not get built. Cutting scope is always allowed.

## Performance budgets

`cargo xtask perf` checks them on a release build in a headless Wayland session of its own, on Linux. It launches the window with the real daemon. With `--daemon fake` it launches it with sample data and then idles, scrolls, streams, and pastes and sends a screenshot that another program put on the clipboard. CI has no GPU, so it renders in software. It takes the build that the tests use, and `--quick`: 3 launches, shorter scrolls and 3 idle seconds.

| Check | GPU | Software |
|---|---|---|
| First frame after spawning the window, median | < 200 ms | < 500 ms |
| Idle RSS of window and daemon combined, median | < 150 MB | < 230 MB |
| Draw time, p95 for each scroll direction, transcript and streamed answer | <= 5.5 ms | Report only |
| Pasted screenshot sent and in the conversation, from the key press | < 100 ms | < 1000 ms |
| Draws during 10 seconds with transcript focus | 0 | 0 |

The medians use 20 launches after two warmups. Sway reports the first frame. RSS is sampled one second later. The sidebar has 1,000 threads and the open transcript loads at least 10,000 items. Every measured action must draw, and the streamed turn must append text and complete.

## What drives the scope

Scope comes from daily use of a terminal multiplexer and of T3 Code by one person:

- Many projects at once, each with several agents and some plain shells.
- Several accounts of the same agent.
- Agents with full access, often in a worktree of their own, and with subagents.
- Used in T3 Code and worth keeping: the project sidebar, the subagent display, remote access.
- Never used in T3 Code: scheduled tasks, workflows, issue trackers, in-app pull requests, widgets, provider handoffs, notifications, voice.

## Out of scope

Importing old sessions in bulk, scheduled tasks, workflows, issue trackers, in-app pull requests, built-in browser, spoken answers, relay service, telemetry, UI translations, teams and organizations, kanban, shared memory.

## Decisions

- GPUI comes from the Zed revision that the `takitani-labs/gpui-component` fork uses. Fallback: the `gpui-pre` crate, as monocode does.
- The window follows the desktop by default. Settings can pin Light, Dark, Dracula, Monokai or Nord in the window's view file. The last desktop appearance stays separate so switching back to System takes effect at once. On an Omarchy desktop System follows the theme there, which the window reads from `colors.toml` in Omarchy's state folder. Omarchy promises neither that place nor that its colours read well together. So the window moves a colour until it can be read, uses its own where a theme has only greys, and falls back to the desktop's mode without the file. The terminal keeps the theme's hues. Each palette covers the conversation, code, changes and the terminal. Failures and deletions keep their own colour. The phone follows its own device.
- A wait for the daemon has a spinner beside its words, because still text looks like a window that hangs. It turns twelve steps a second and is the only thing that moves without news. It is gone with the wait and stands still without a connection, so an idle window still paints nothing. What an agent does has no spinner: that can take hours.
- The window has a small reader of code of its own. A grammar for each language would cost memory, space in the build and time at startup. A wrong colour in a rare case costs nothing.
- The text font is for the whole window and the code font also for the terminal. The size is for what is read and written: the conversation, the composer, code, changes and the terminal. The sidebar and the controls keep theirs, because their rows have fixed heights. The window keeps the three in its view file, and a font that is no longer installed gives way to the default.
- Persistence is SQLite through `rusqlite`.
- When the agent changes, the daemon sends up to 32 KiB of recent conversation text in a separate block before the next prompt. It reads the thread in SQLite back to the last prompt that engine read or the last conversation reset. Only the person's messages and the main agents' replies go along. The window says what the next account will receive, and the transcript and prompt history keep the original prompt.
- The composer can set a default model for each account and a default effort for each of its models. Battlecruiser keeps these choices in SQLite, leaves the agent's files alone and applies them at session start only where the thread has no choice of its own.
- A picture of a message is a file that the daemon keeps under its SHA-256. The agent gets the bytes that were pasted, unless it would see something else than the person does. The window draws small versions of them. Nothing deletes these files yet, because threads cannot be deleted either.
- The daemon keeps what leaves the composer unsent, including its pictures, until a later prompt contains it or the person deletes it. A prompt cleared before a thread starts goes to the next thread in that project. Sent and unsent prompts share the order of conversation items so the composer and the Prompts tab agree.
- Where a person puts a picture into a message, the text has `[Image #N]`, which the agents know from their own programs. N is the place of the picture in that message. The pictures count, not the marks: a mark can be deleted and its picture is still sent, and one that is removed takes its mark along.
- A tab leaves a mark such as `[Tab #12 Weekly report]`. The number names one copy on this machine for good. A person can paste the mark into another draft or bring it back with Up. The mark itself counts, so deleting it leaves the page out and no list beside the text has to follow those edits.
- Saved links live in SQLite (deduplicated by canonical URL or X status ID) with Markdown copies under `links/<id>.md` (and optional HTML snapshots under `links/<id>.html`), and leave a mark such as `[Link #12 @handle: summary]` that expands on send inside the same randomized delimiter block as tabs. The phone page registers as an Android Web Share Target (`/share`) without weakening its `SameSite=Strict` cookie and secret check, queueing shares locally while offline and letting the person optionally tag a project. When a saved link is an X status without a body, the daemon looks up its author, text, connected author thread replies (so links posted in follow-up self-replies are captured), quote and expanded URLs in the background via public `api.fxtwitter.com` (`/2/thread/{id}` with `/2/conversation/{id}`, `/status/{id}` and `publish.twitter.com/oembed` fallbacks), and reads `<title>` and meta description for other pages; when full page capture is enabled in Settings > Links, it also saves the page's HTML snapshot and extracted Markdown (or the first non-X linked URL inside a tweet). Links can be assigned to a project in Battlecruiser (and optionally mirrored into `<project>/.battlecruiser/links.md`, automatically excluded via `.git/info/exclude` so `git status` stays clean). Settings > Links also lets the person pick one of their configured subscription accounts and models (no API key) to summarize, suggest a project and flag low-signal noise via `engine.brief`, without hiding or deleting items. Syncing X bookmarks defaults to Chrome (`x.com/i/bookmarks` over CDP on the logged-in browser) with a shell command writing JSON lines to stdout as an alternative.
- The daemon keeps the text, address and HTML of each pick. The agent gets the text and address once per number, with the path to the HTML. The pages share 100,000 characters. Where one is cut, the agent gets the path to the rest. A page can say anything, even give orders. Its title and words go between lines with a fresh random code so the page cannot choose where the person's words start again.
- Chrome asks the person to allow every connection. The daemon keeps one open for as long as both programs run, or until the person turns the feature off.
- Whether a new thread starts in a worktree is what the person chose for that thread, else for its project, else for all. The last one is a worktree until somebody says otherwise, in the first window or in the settings. Where git has no commit to start from, the thread starts in the folder of the project. It never follows what the thread before it did.
- An agent can make a worktree and go there without a word to the daemon. Agents do not report it, so the daemon looks at the folder of each file that the main agent edits and asks git what that folder belongs to. The files it only reads say nothing, and neither do those of its subagents. The window then shows that worktree for the thread. The next turn still runs where the thread started.
- An agent often names a file without its folder. The daemon looks beside the document that names it, in the folder of the thread, where its agents read or wrote that name, then in the repository. For Markdown it also looks beside other Markdown files the agents used. Last, it checks the same path in the other worktrees of the repository. The window reads text up to 4 MB. A click must never run a program named by an agent, so only folders, known media types and HTML go to the desktop's default program. A browser runs the scripts of a page, within its own limits for local files, so HTML has a switch: without it a click shows the source. The daemon resolves symbolic links before checking the type. The window shows other binary files in their folder. A phone cannot ask for a lookup or a file.
- Battlecruiser has no speech model. Voxtype, Superwhisper or a command of the person writes the words down, and the first of the two that is installed does it until the person chooses. Voxtype also does the recording, because it has its model loaded only there. For the others the daemon records with `pw-record` and gives them a file. While recording it streams coarse sound levels only to the listening window. The bar above the composer shows the live level and warns after two seconds of silence that the microphone may be muted.
- Battlecruiser has no translation model. Local Ollama (defaulting to `http://127.0.0.1:11434` and listing installed models) or a shell command (`stdin` to `stdout`) translates prompts into the configured target language, keeping `[Image #N]` and `[Tab #N ...]` marks, code blocks and slash commands intact. When enabled in Settings, dictation translates after writing words down (here and on the phone) and keeps them as they were said when that fails, a composer shortcut translates the draft in place, and an optional toggle translates on send.
- The phone sends plain samples, 16,000 a second, so the daemon needs no decoder for what each browser records. That is 2 MB a minute, and a recording ends after 3 minutes. A phone can only have its own recording written down. It cannot turn on the microphone of the computer or choose the program.
- Closing a thread ends its agent and its shell and takes it out of the list. It deletes nothing, not even the worktree, so there is nothing to undo: the list says how many are closed, the filter skips them in the window until Show closed is checked (and finds them on the phone), and a message opens one again.
- The window looks for words in a conversation, not the daemon, so that it finds what it draws, also where that is folded, and can mark it. For this it loads the whole conversation, which is about 1 MB of text in the longest ones seen so far. What the calls brought is some twenty times that. It stays in the daemon and is searched only while the call is open.
- Linux with Wayland, the Mac and Windows 11.
- What differs between the systems is in one module for each system, with the same names in both: `system` in `bc-engine`, `bc-daemon` and `bc-ui`, `builds` and `away` in `bc-ui`. On a Mac the shortcuts of the window have Command where Linux has Control.
- `xtask` runs on Linux only, so the performance budgets are checked there. On a Mac and on Windows the system draws the menu of the right button, so the tests of that menu run on Linux too. The tests with a whole daemon run on Linux and the Mac.
- When the daemon dies on Linux, the kernel ends its agents. A Mac does not do that. There they end when they find that nobody reads what they write. On Windows the agent of a thread and all that it starts are in one job, which ends with the daemon.
- Every path that the daemon tells a window has `/` in it, also on Windows, so the window and the database know one form of it. What an agent or a shell gets has the form of the system.
- On Windows a reload does not keep the process: no other program can take over a console, and the system locks the file of a program that runs. The daemon runs from a copy in `running` beside the database, so that a build can replace the installed one. A new window stops a daemon that is idle and asks before it stops one that is not.
- OpenCode and Muse run through `bc-engine-acp`, like Kimi, Grok, Antigravity and Gemini. No agent has an engine of its own besides Claude and Codex.
- The list of sessions that can be continued comes from the files of the agents. To ask the agents would take a process per account, up to half a minute and more than a gigabyte, and some leave sessions out. The conversation of a picked session comes from the file with Claude Code. The others tell it over their own protocol, in a process that ends after that and asks no model for anything. When a session's folder is gone and its agent can continue in another folder (Codex, Claude Code, Antigravity, Kimi, Grok and Muse), the daemon looks for the moved folder automatically among nearby directories and known projects using git commits, remote URLs, worktree layouts and referenced files.
- A reload keeps the process of the daemon. It hands its children, their pipes and what it knows of them to the new program and becomes that program, so an agent never notices. The new program says first whether it can do that. If it cannot, the old one goes on. With no window open, the daemon does the same without being asked when the last agent is done, so that a phone still finds it. It does not when that would upgrade the data, because only a person says yes to that.
- On a reload the new window opens first, and the old one closes when the new one shows the same. A build that does not work costs nobody their window. A new window that cannot connect says why in the old one and ends. A build writes its two programs one after the other, so a window asks the next daemon whether both speak the same protocol before it lets that one take over.
- The daemon asks GitHub for published versions ten seconds after it starts and then once a day, or every hour until it gets an answer. There is no server of ours, and GitHub learns nothing about the person but the IP address. The window compares the list with its own version. It only tells what is new and shows the commands for the person to run. The version number alone goes into the commands, so nothing the notes say ends up in a terminal.
- What the window shows and what is in the terminals is kept in plain files beside the database. Losing them loses no conversation.
- Grouping and tabs start off. They change only how the window lists threads, so the window keeps both choices, folded projects, the last thread of each project and the order the person dragged them to in its view file. The sidebar and the tabs share that order. A project nobody arranged still sorts itself. The daemon and the phone need no layout settings.
- What a command prints that runs on is in a file, whose path only the engine gives. The daemon reads it while somebody looks at it, when the kernel tells of a change, and keeps its end like any other part once the command is over. It has the file open until then, because an agent can delete it first.
- A part that not everybody uses is built in and has a switch. The conversation, the list of threads, projects, accounts, the questions of the agents, finding words and the reload have none. There are no plugins from outside, which would need a stable interface and a language for their views. Keeping an unused part in the build costs little memory. What gets in the way is clutter.
- Auto-naming and session highlights are built-in features with their own switches in Settings. Both run a short, tool-free, ephemeral one-shot request using the thread's own account, so Battlecruiser never handles credentials and `Continue` never lists those helper sessions. A title set by hand (`F2`, sidebar menu or double-click on the header title) stays and is never overwritten by auto-naming. Highlights are kept in SQLite and shown newest first on hover in the sidebar.
- The daemon ranks repeated short messages locally across projects, giving extra weight to the current project. Only a learned reply can be sent in one click. A suggested next prompt comes from the same tool-free request as the completed turn's title and highlight and always goes into the draft first.
- The `/` menu asks the agent for commands without sending a prompt. Claude Code supplies its commands and usage counts. Codex lists enabled skills through `skills/list` and uses `$name` in the message. ACP agents announce commands for a session. The daemon uses the running session's list when available. Before the first message the first lookup opens a session, which the agent may keep in its history.
- The window checks for OS shortcut conflicts read-only in the background (Hyprland, Sway, GNOME, KDE, fcitx5 and IBus on Linux; `com.apple.symbolichotkeys.plist` on macOS; `RegisterHotKey` probes on Windows). It never edits OS configuration files; it lists only active conflicts for enabled features during first-use setup and in the Keys sheet (`Ctrl+/`).
- Custom shortcut overrides are kept in `shortcuts.json` beside the database so they stay local to the machine's keyboard and OS. Rebinding checks both the OS detector and other Battlecruiser shortcuts before applying, updates GPUI's live keymap immediately, and can be reset per shortcut or all at once.
- Settings > Shortcuts and Settings > Layout let the person choose what Ctrl+Tab and Ctrl+Shift+Tab move to: Next (the default: next or previous tab or visible thread), Needs attention (approvals, questions, failures and unread finished turns across all open projects), or Ready for action (every open thread not currently working, urgent ones first). Both smart modes focus an approval or question card on arrival and fall back to the next thread when no other thread matches. The choice stays in the window's view file.
- An agent opens other threads with `battlecruiserd agents`, a client of the same socket as the window, so nothing types into a terminal or reads a screen. The daemon gives eligible agents the path to it and their thread number. It sends a short hint with the first prompt of a new session, in the context block that all engines use, so no account needs a skill installed. It skips resumed sessions and threads opened by agents. Settings > Agents shows the exact text and lets the person edit or disable it independently of messaging. The new thread works in the same folder and worktree. It inherits the permission mode of the first thread. A thread with a chosen mode cannot delegate to another vendor. It cannot open threads itself, so agents never multiply on their own. The agent that opened a thread can answer its approvals and questions, but where the person chose a permission mode for either of the two, only they can allow something. Each message says which thread sent it. The opened thread also appears as a clickable subagent row in the parent thread's conversation, list and corner card, and opens in the side panel with a jump to the thread itself.
- While the side panel is closed and a thread has subagents or delegated threads, a compact corner card at the top right shows the running ones and a toggleable list of finished ones, collapsing to a pill when there is not enough room and hiding while the panel or find bar is open. When nothing runs, it does not repaint.
- Option 1 uses OpenSSH to forward the Unix socket. The SSH server opens the socket as the logged-in user, so the daemon's existing `peer_cred().uid()` check works without a daemon change. SSH shipped first because it already authenticates the user and carries the window protocol. Each window talks to one daemon. A remote window requires the same `PROTO` and never starts, stops, upgrades or takes over a daemon. The person updates the older program on its own computer.
- Remote windows keep a separate `remotes/<key>.view` on the laptop for each SSH target or forwarded socket. The laptop's appearance and keyboard shortcuts stay local. A remote path can name a different file on the laptop, so the window reads text and HTML source through the daemon and copies paths for folders, media, other binaries and requests to show a file in its folder. Dictation stays off in the remote window because the daemon records on the host.
- Option 2 is planned for Windows notebooks and computers without SSH. It needs a TLS and WebSocket client in `bc-ui` for the Tailscale HTTPS listener on port 7447. Window pairing needs a separate full-access scope. A phone pairing must never grant it. The host must list paired devices and let the owner revoke each one. This needs a security review because a window token lets its holder run commands as the host OS user.
- The phone uses a web page that the daemon serves over Tailscale, with the HTTPS certificate that Tailscale gets for the machine's name. Without HTTPS a browser does not install a page, shows no notifications and gives it no microphone. There is no native phone app.
- Notifications go through the push service of the phone's browser, which is Google's for Chrome. There is no other way to wake a page. The daemon encrypts them for the phone, so the service learns when one comes and not what it says. Whoever is at the computer is not told on the phone: the window asks the compositor whether somebody touched the mouse or the keyboard in the last two minutes.
- Code and docs are in English.

## Risks

- `stream-json` and `app-server` are the vendors' protocols and can change between CLI releases. Each engine needs recorded-session tests so a CLI upgrade that breaks parsing fails in CI.
- GPUI is pre-1.0 and renders through Vulkan on Linux, Metal on a Mac and Direct3D on Windows. A freeze can come from the graphics driver, so rule that out before looking for a bug in the app.

## References

Shallow clones on the development machine, for reading only. See `AGENTS.md` for how to use them.

- `~/work/repos/references/t3code` and `~/work/repos/references/t3code-forks/` (12 forks)
- `~/work/repos/references/agent-guis-rust/` (monocode, goat, codeg, kivio, localix-code, duolo, pi-gpui, agent-client-protocol)
