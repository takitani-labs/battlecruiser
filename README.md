<p align="center"><img src="crates/bc-ui/assets/logo/icon.png" width="128" alt=""></p>

<h1 align="center">Battlecruiser</h1>

Battlecruiser is a native app for Linux, the Mac and Windows, for working with coding agents: Claude Code, Codex, Kimi, Grok, Antigravity, Gemini, OpenCode and Muse. One window shows all your projects, with as many agents at work as you like, on several accounts.

## Get started

You need Linux with Wayland and a Vulkan driver, a Mac with macOS 15 or later, or Windows 11, and at least one of the agents installed and signed in.

On Linux, one script does steps 1 to 3 and puts Battlecruiser in the application menu:

```sh
git clone https://github.com/takitani-labs/battlecruiser.git
cd battlecruiser
./install.sh
```

It installs the packages that are missing with `sudo` on Arch, Debian, Ubuntu and their relatives, and Rust if there is no `rustup`. On other distributions it names what the build needs. The script puts both programs in `$CARGO_HOME/bin` (normally `~/.cargo/bin`). Set `CARGO_INSTALL_ROOT` to use another directory instead of `$CARGO_HOME`, also each time you update. Go on with step 4.

On a Mac or Windows:

1. Install what the build needs. On a Mac, Apple's command line tools. Xcode is not needed:

   ```sh
   xcode-select --install
   ```

   On Windows, [Git](https://git-scm.com/downloads/win) and the [build tools of Visual Studio](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with "Desktop development with C++", which brings the Windows SDK.

2. Install Rust, unless you have `rustup` already. Then open a new terminal.

   ```sh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```

   On Windows, run the installer from [rustup.rs](https://rustup.rs).

3. Build and install the two programs. The first build takes about 7 minutes on 10 cores, and 3 GB of disk.

   ```sh
   git clone https://github.com/takitani-labs/battlecruiser.git
   cd battlecruiser
   cargo install --locked --path crates/bc-daemon
   cargo install --locked --path crates/bc-ui
   ```

   On a Mac without Xcode, the last command is:

   ```sh
   cargo install --locked --path crates/bc-ui --features gpui_platform/runtime_shaders
   ```

4. Start it:

   ```sh
   battlecruiser
   ```

The window asks for the rest:

1. Choose the accounts to use. It finds the agents that you are signed in to. If it finds none, sign in to one in a terminal, for example with `claude` or `codex`, and open the window again.
2. Choose your layout. Click a row or its picture to turn on grouping or tabs. You can use either, both or neither. Click Continue or press Ctrl+Enter or Esc to keep your choices.
3. If you have no projects, add one. A project is any folder. Enter goes into a folder and adds a repository. Ctrl+Enter adds the folder that you are in.
4. Write what you want done and press Enter.

Agents run with full permissions where they allow that: they change files and run commands without asking. The mode stands beside Send in the words of each agent, such as "bypass permissions" or "yolo", with an open padlock. Click it to choose a mode for that agent. In Codex, "supervised" asks before writes and untrusted commands. Both "auto-accept edits" and "auto" allow workspace changes. For extra access the first asks you and the second uses the Codex reviewer. The choice stays with the thread and is what the next thread in the project starts with. A shield is there instead when the agent has no full access. Start with a folder that is under version control.

Ctrl+N starts another thread, Ctrl+O adds another project, and Ctrl+/ lists all keys. On a Mac, press Command where this page says Ctrl.

To update, click "What's new" below the threads when a newer version is out. It shows what changed since your version and the commands to run in a terminal. The daemon asks GitHub shortly after it starts and then once a day, or every hour until it gets an answer. GitHub sees your IP address and nothing else about you. Turn off "New versions" in Settings to stop the checks.

To update by hand, run `./install.sh` again, which also pulls. On a Mac or Windows, run `git pull` and the two `cargo install` commands. An open window then offers to [load the new build](#loading-a-new-build). On Windows, close the window first.

## What it does

A Rust daemon runs the agents and stores conversations in SQLite. The window, made with GPUI, connects to it over a Unix socket, also on Windows.

The window follows the desktop by default. On an Omarchy desktop it takes the colours of its theme and changes with it. Press `Ctrl+,` and open Themes to choose Light, Dark, Dracula, Monokai or Nord. Click a preview or use the arrow keys and press Enter or Space. The window remembers your choice for conversations, code, changes and the terminal. Choose System to follow the desktop again. The phone follows its own device.

Point at a link to see where it leads. Click a folder to open it in the file manager. On a Mac the Finder shows it in the folder around it instead, because a folder can be a program there. PDFs, pictures, spreadsheets and other media open in the desktop's default program. An HTML file opens in the browser, which runs its scripts. Turn off "HTML in the browser" in Settings to see its source in the File tab instead, or right-click a link to see it once. A link with a line, like `page.html:12`, always shows the source. For an unknown file or a program, a click shows it in its folder. Right-click a path to open its folder or copy the full path. Right-click a web link to copy its address.

You can change accounts or agents in the composer. If you switch from Claude to Codex, your next message includes the recent conversation, up to 32 KiB of text. When you switch back, Claude resumes its session and gets the messages it missed. Pictures, Chrome page contents, tool output and private reasoning stay out of that history.

You can ask the agent in one thread to [message another agent](#messaging-other-threads) or open a thread for a second opinion. For example, Claude can ask Codex and Antigravity to review the same pull request.

A panel beside the thread shows its subagents (Ctrl+Shift+S), the commands that they or the agent left running, with what they print (Ctrl+Shift+B), the worktrees of its repository and who works in each (Ctrl+Shift+J), a terminal (Ctrl+Shift+T), the changes in its folder (Ctrl+Shift+D) and its pictures: the ones that its agents looked at and the ones that you sent (Ctrl+Shift+G). Click a text file in the conversation to read it in the File tab (Ctrl+Shift+F). It formats Markdown and shows other text as code with line numbers. A link like `src/main.rs:12-20` takes you to the marked lines. Follow a link in a document and use Back to return to it.

New desktop threads start in Hybrid. Choose the account and model before sending the first message. To change the default, open Settings > Layout > Default agent view. You can pick Hybrid, Terminal, Split or Native. The change leaves running sessions alone. With Terminal turned off in Features, new threads use Native.

Press Ctrl+Shift+X to switch between Hybrid and the agent's terminal for menus and permission requests. You can also click `>_` in the Hybrid composer or thread header. A dot on the composer button shows activity. Hover to see what the agent is doing. Click the chat bubble in the header to return to Hybrid. Right-click either icon to switch views for this thread. In a new thread, the `>_` button beside the project path opens the CLI without sending your draft. Ctrl+Shift+T opens a separate shell.

Terminal fills the conversation area with the interactive CLI. Split puts the terminal beside the formatted conversation. Native runs the agent through its structured interface. In Claude Code, Shift+Enter inserts a line break and Enter sends the message.

Hybrid gives the formatted conversation the full width of the window. Write in the field at the bottom and press Enter to send the text to the same CLI. Shift+Enter adds a line. Hybrid shares the Native draft, dictation, translation and next prompt suggestions. Paste or drop pictures into the field. Codex receives individual image pastes. Other CLIs get local file references and may ask for permission to read them. The conversation and Pictures tab show the original pictures. If the CLI has no support for multiline paste, the draft stays in the field.

When the agent is idle, changing the model, effort or permission mode in Hybrid reopens the CLI on the same session. To change accounts after the first message, choose Native. Pictures the agent reads appear in Pictures (Ctrl+Shift+G) when its session records include them.

Close the tab to stop the CLI and keep the conversation. If the agent may still be working or the terminal has unsent input, Battlecruiser asks before stopping it.

Right-click the agent view icon and choose Native to close the interactive CLI and continue the same saved session in the composer. If the agent is working or has yet to save a message, the terminal stays open. Wait for it to finish and choose Native again. If Battlecruiser cannot tell whether the prompt is empty, check the terminal before confirming. Gemini can add tool calls after it saves an answer, so Battlecruiser asks you to confirm that it has finished. You can also exit the CLI yourself.

Other windows and phones cannot send Native messages or answer approvals while the terminal owns the thread. Keep the same session in the CLI. Use Continue to open a different one. If a session still needs a copy, continue in Native first. On Windows, Battlecruiser cannot verify terminal sessions for Codex, Muse or Antigravity. For those agents, exit the CLI yourself and use Continue to find a saved session.

Opening Terminal, Split or Hybrid trusts the selected project by default. This includes sending the first message in a new Hybrid thread. Only open projects whose code you trust. Claude Code remembers trust for the repository in the selected account, including when you open a linked worktree. If Battlecruiser cannot safely update that entry, Claude can still ask. Project trust leaves the selected permission mode in place.

A picture that you paste into a message leaves a mark like `[Image #1]` where the caret was, so that the words around it can refer to it.

Tabs that are open in Chrome can go into a message, such as a few posts or a chat. Ctrl+Shift+I lists all of them by title and address. Those of private windows are there only if you turn off "Hide private tabs" in Settings. Type to filter, press Tab to tick several and Enter to add them. Each one leaves a mark like `[Tab #12 Weekly report]` where the caret was, and the agent gets the text and the address of the page and the path to its HTML. Battlecruiser reads a page only when you pick it, and gets what the page has loaded so far. If you selected something in it, only the selection goes. Delete a mark to leave its page out, or click it after sending to read the saved copy. This needs remote debugging, which you turn on once in Chrome at `chrome://inspect/#remote-debugging`. Chrome asks for your permission the first time you open the list after the daemon started.

Type `/` at the start of a word to search the commands and skills available to the current account in this folder. Claude Code puts recent and frequent choices first. Codex lists enabled skills and inserts `$name`. Other agents list the commands they announce over ACP. Use the arrow keys, then Enter or Tab to insert a choice. Esc closes the list. For a slash command you have typed in full, Enter sends the message.

The microphone beside Send, or Ctrl+Shift+H, writes down what you say. Press it again or press Enter to end the recording: the words appear where the caret was, and nothing is sent until you press Enter once more. Esc drops the recording. If you have what you say translated and that fails, the words come as you said them and the composer says why. Battlecruiser uses the dictation program that you have. Voxtype and Superwhisper work as they are. For any other program or an API, open Settings at Dictation and write a command that prints the text of the sound file in `$AUDIO`, for example:

```sh
curl -s http://localhost:9000/v1/audio/transcriptions -F model=whisper-1 -F response_format=text -F file=@"$AUDIO"
```

The daemon needs `pw-record`, which comes with PipeWire, to record for Superwhisper or a command. Voxtype records by itself, so its daemon has to run and its own time limit counts. On Windows there is no dictation yet.

In a git repository, a new thread starts in a worktree of its own, in a folder called `<repository>--worktrees` beside the repository. The button beside the model says where the thread will start, and a press or Ctrl+Shift+W changes that. To start in the folder of the project instead, untick the worktrees in the first window or choose it in Settings, under Worktrees. A project without git, or without a commit yet, always uses its folder. A right-click on the button gives one project a default of its own. Once the thread runs, the name of its worktree stands beside the model, also when the agent made that worktree by itself. A right-click on the thread in the list removes the worktree that Battlecruiser made for it and keeps its branch. If that would lose something, the window says what, and the worktree stays.

Ctrl+Shift+O lists the sessions that the agents have on disk for the accounts in use. Its filter also takes an id, or a whole command with one in it, such as `agy --conversation=<id>`. Picking one opens a new thread with the conversation so far in it. The session itself stays as it was, except with Gemini and Muse, which can't make a copy.

Ctrl+Shift+P lets a phone on the same Tailscale network follow and answer threads, on a page that can be installed like an app, or in the native Android app under `android/`. The web page stays available for any browser and iOS: its bell turns on Web Push notifications when nobody is at the computer, and its microphone records up to 3 minutes for the computer to write down. The native Android app pairs with the same QR code or 8-character code, caches threads and pictures on the phone, records 16 kHz PCM directly for dictation, supports Battlecruiser's themes and multiple computers, and offers an optional foreground connection for direct Android notifications with inline replies and no third-party push relay.

The Android app opens on a list of threads, with the ones that need you first. The strip above it has All and every project with an open thread, the most recently active first. Tap a project or swipe the list sideways to change. **Projects** opens the full set, with a search over names and paths, including projects with no open thread. The field beside it searches the threads of the project you are in, or of every project from All, and also finds snoozed and closed ones. When nothing matches in one project, a button looks for the same words in all of them. **Resume** returns to the last thread you had open there.

In a conversation, the tabs are the open threads of its project. Tap one, or swipe the title sideways. **Threads** lists the open threads of every project, and the button beside it goes to the next one that needs you, in whatever project it is. To do without the tabs, turn off **Show conversation tabs** in the app's Settings. Swiping the title works either way.

Hold a thread in a list or a tab, or tap the title of a conversation, to snooze it, close it or see its details. Closing works as on the computer: it ends the agent and deletes nothing, the app asks first when something still runs, and a message opens the thread again. Snoozed and closed threads are at the end of All and of each project.

Back goes from a conversation straight to the list you left, at the same row and with the same search, however many threads you went through. After a restart the app shows the project you were in last on that computer. It opens no thread by itself, because that would mark it as read.

A reply typed into a notification is sent as it is and leaves the draft of that thread alone. If the computer can't be reached, the reply waits on the phone until it can. If the computer refuses it, a notification says why and keeps your text. Snoozed threads send no notifications until they wake.

A link that you share while the computer can't be reached waits on the phone too. If the computer refuses it, for example because Links is off there, the app says why and keeps the link. A line on Home opens the list, where you can try again or discard it. The app also tries again when it connects and when Links is turned on. Pairing the same computer again keeps everything that waits for it. To start over, remove it first.

To install and keep the Android app updated automatically without Play Store, add `https://github.com/takitani-labs/battlecruiser` in [Obtainium](https://obtainium.imranr.dev/), which tracks the signed APK attached to each GitHub Release. Or build from source:

```sh
cd android
./gradlew assembleRelease
```

The page and app need HTTPS certificates, which are switched on once, on the DNS page of Tailscale's admin console. While a phone is connected, the phone icon below the list of threads has a dot. On a Mac this works with the open source `tailscaled` only, not yet with Tailscale's app. On Windows there is no phone access yet.

## Use the desktop from a laptop

Start Battlecruiser on the desktop and keep the computer awake. On Linux with systemd, run `loginctl enable-linger "$USER"` on the desktop to keep your user services running after logout. After a reboot the phone reaches it again once a window has opened on the desktop, which starts the daemon. On Linux, turn on "Open at login" in Settings > Layout to have that happen when you log in.

On a Linux or macOS laptop, check that you can SSH into the desktop as the user who runs `battlecruiserd` without a password prompt. You can use a Tailscale name or an SSH alias. Run `battlecruiser --ssh <host>`, for example `battlecruiser --ssh alex@desktop`. The window asks the host where its socket lives. If the daemon uses a different data directory, give the absolute path with `battlecruiser --ssh desktop --remote-socket /data/battlecruiser/socket`. If you already forward the socket yourself, run `battlecruiser --socket <path>` with the local end of the forward.

The window reconnects after a network interruption. It keeps a separate layout for each target and uses the laptop's shortcuts. The two programs must speak the same protocol. Update them on their own computers. A remote window cannot start, stop or reload the daemon.

Files stay on the desktop. The File tab shows text and HTML source. Opening a folder, media file or other binary, or asking to show a file in its folder, copies the remote path. Dictation is off in this window because the microphone belongs to the desktop.

## Use several machines in one window

On Linux or macOS, run the same version of the daemon on each computer. Add each project and choose the accounts you trust on that computer. Check that OpenSSH can log in without a prompt. Put keys, ports and aliases in your SSH configuration. The window opens configured connections only. It never installs or starts a remote daemon.

In the local window, open **Settings > Machines** and click **Add machine**. If the tab is missing, turn on **Machines** in **Settings > Features**. Enter a name and an SSH target such as `dev@build-box`. Leave the socket blank for automatic detection. **Test connection** asks the remote daemon for its CPU and memory readings without saving the machine. **Check load** does the same for this computer.

Click **Add mapping** for each project you want to start or continue on that machine. Enter the full project path on each computer and click **Save**. Use **Edit** to change the connection, disable it or remove it. Removing a machine leaves the remote daemon and its threads running.

Click **Auto** before typing in a new thread. It chooses once. A machine marked **In Auto** can compete when the project and account match. **Manual** leaves it out. Existing threads stay where they are.

Set the weight for each machine directly in the list. **Global** sets the defaults. Choose **Repository**, search by name or path and change only the machines you want to treat differently for that project. Click **Global** in a machine's row to return to the default shown there. Changes apply to the next Auto choice for a thread or a check.

**Docker in Auto** lets Auto choose a remote machine for checks that need Docker. Set it for each machine under **Global** or choose **Repository** to make an exception for a mapped project. Machines added in Settings start with Docker off. Entries without a `docker` field keep accepting Docker checks. **Test Docker** checks that the SSH user can reach the Docker engine without sending project files, installing anything or changing permissions. You can test even when the setting is off.

The window and the command line share `machines.json` in the local data directory (`$BATTLECRUISER_HOME`, normally `~/.local/share/battlecruiser`). If you edit the file by hand, reopen the window to load it. For example, this configuration favors `build` over the local computer and connects to `lab` on demand.

```json
{
  "local": "less",
  "hosts": [
    {
      "name": "build",
      "ssh": "dev@build-box",
      "preference": "prefer",
      "docker": true,
      "projects": { "/home/alex/src/app": "/Users/alex/work/app" }
    },
    {
      "name": "lab",
      "ssh": "lab-alias",
      "socket": "/data/battlecruiser/socket",
      "preference": "manual",
      "docker": false,
      "projects": { "/home/alex/src/app": "/srv/src/app" }
    }
  ]
}
```

For an exception, add `"overrides": { "/home/alex/src/app": "less" }` or `"docker_overrides": { "/home/alex/src/app": false }` inside a host. Use `local_overrides` at the top level for this computer. Each uses the exact local project path. Removing a mapping also removes both overrides. A remote machine connects on demand when its global preference and all its overrides are `manual`.

Use unique names and SSH targets. A target can be an alias or a MagicDNS name. Add `"enabled": false` to a host to keep its settings without connecting to it. The optional socket must be absolute. Project keys are exact local project paths. The values are their counterparts on the named host. Two remote projects correspond when they share a local key. Check these mappings before sending any files. The window never matches by folder name. Standalone `--ssh` and `--socket` windows still connect to one daemon.

Click the machine name in the conversation header for connection details or to open another workspace. For an on-demand connection, click **Connect** first. After a connection failure, **Connect** retries immediately. The sidebar filter searches all connected machines. Each machine keeps its own drafts, pictures, links, conversations, terminals and layout. Before typing in a new thread, use **Start on** under the project name or click **Auto**. The conversation header shows where the agent runs. With **Teleport**, it shows separate locations for Codex and its tools. Switching workspaces leaves each draft on its original machine. Placement across machines requires an empty composer on both sides. To keep working on an existing draft after a failed choice, select **Start here** on its machine.

Auto samples the connected machines once. It allows three seconds for replies and rejects readings five seconds old, CPU usage of at least 95%, or 5% or less RAM available. It multiplies the geometric mean of free CPU cores and available memory by 2 for `prefer`, 1 for `normal` (the default), or 0.5 for `less`. Choose a `manual` machine explicitly. The destination needs a mapped project and an enabled account with the same engine and permission mode. Check the selected account before sending. A failed choice leaves the original composer open.

### Continue an idle thread

Click the machine name in the header and choose **Copy and continue** next to the destination. The source stays open. The destination needs Worktrees enabled and the source HEAD commit already present. If it is missing, push and fetch it first. Battlecruiser checks out that commit in a fresh detached worktree beside the destination repository. It copies tracked edits, deletions and nonignored new files as working files. Staging and branch names stay behind. Only Git roots with regular files among the changes are supported. Resolve conflicts and finish running work first. A draft, attachments, cleared context, delegated work or an edit in another worktree can block continuation.

The new thread shows the original user messages and assistant replies. The first prompt receives recent text through the usual 32 KiB context block. No vendor session, tool results, database, account home or sign-in travels. Limits are 10,000 messages, 4 MiB of conversation and 16 MiB of file changes. Git can hide tracked edits with `assume-unchanged` or `skip-worktree`, so continuation refuses those checkouts. If the connection drops during import, check the destination list before retrying.

### Run a check on a dirty working copy

Turn on **Settings > Machines > Global > Auto builds and tests** to let agents choose which heavy checks can run elsewhere. This applies to mapped projects on this computer. Hover over the option to read the instruction. The next ordinary message in Native or Hybrid gives it to the eligible agent once per process, including in an open conversation. In Hybrid it travels with your message. The CLI can keep it in its own history. Battlecruiser keeps your original text. It leaves commands typed in a terminal alone.

For a suitable check the agent runs `battlecruiserd run --auto -- cargo test` at the Git root. Auto compares this computer with mapped remotes using the same weights as new threads. This computer wins ties. If no remote is available, the command can still run here when installed and the local preference allows it. The helper checks the switch again on each call. Turning it off prevents further automatic transfers. It leaves running checks alone.

Auto recognizes `docker` and `docker-compose` commands. When a script uses Docker, declare it with `battlecruiserd run --auto --docker -- npm run test:e2e`. Use `--host auto --docker` to consider only remotes. Auto skips remotes with **Docker in Auto** off and checks Docker access on each candidate before choosing. The setting only affects automatic placement. It cannot detect Docker inside an unmarked script or prevent a command on a named host from using it.

Use trusted machines. A remote check sends files and arguments to the selected computer and leaves build output there. Keep a build local when you need its artifacts here. Run checks that depend on local services, credentials or Git metadata directly.

Run `battlecruiserd run --host auto -- cargo test` to pick a remote machine for this check. When an agent sends a check to another machine, the header highlights its name above the agent's location. The sidebar marks the same thread while the check runs. In both Native and Hybrid, **Last remote check** shows the last destination until another remote check starts or the daemon restarts. It says nothing about whether the check passed. Map the project in **Settings > Machines** and update `battlecruiserd` on both ends. A linked worktree uses its own mappings if any, otherwise it uses the main repository's mappings. Auto skips disabled and manual machines. It checks for the command and ranks fresh CPU and memory readings with the same preferences as **Start on**.

Auto checks the executable you name. For `sh -c 'cargo test'` it can only check `sh`. A relative command such as `./gradlew` must be executable in the files being sent. Only the selected host gets the files and arguments. If its build directory is busy, Auto tries the next machine before sending anything else. It prints the chosen name on stderr, runs the command once and never falls back to this computer.

Run `battlecruiserd run --host build -- cargo test` in a Git working tree. An unrestricted agent can use `"$BATTLECRUISERD" run --host build -- cargo test`. The SSH login needs the matching `battlecruiserd` on its PATH and the tools for the command. The command runs from a private copy of the working tree root, without Git metadata or interactive input. It streams output and returns the remote exit status. Ctrl+C cancels the check. SSH failure never runs the command locally.

Each run compares file hashes, sends changed contents and removes only paths managed by the previous sync. The remote SSH account keeps the copy and build caches under its Battlecruiser data directory in `checks/<key>/source`. Only one check can use a copy at a time. Use foreground commands and trusted machines. The helper runs with your remote user's permissions. It uses the data directory of the SSH login, independently of the optional forwarded socket.

The remote copy starts without ignored dependencies such as `node_modules`. To install them and run the tests on the same remote, use `battlecruiserd run --host auto --docker -- sh -c 'npm ci && npm run test:e2e'`.

The helper checks the calling agent's thread, account and reported permission mode. It identifies agents through the environment the daemon gives them. A process with access to your SSH keys can also use SSH directly. Use separate OS accounts or a sandbox to keep untrusted code away from those keys.

Checks include tracked files and nonignored untracked files. They skip common private paths such as `.env*`, SSH keys, credential files, agent settings and nested checkouts. Transfers reject links, special files, non-UTF-8 paths and files over 8 MiB. A check allows 50,000 files, 512 MiB of source and a 16 MiB manifest. Continuation refuses private paths among the changes. The filters detect some token formats but cannot identify arbitrary secrets in source or chat. Review both before transferring. Machine actions are unavailable on phones.

## Messaging other threads

By default, Battlecruiser sends the following hint to the agent once, before your first message in a new session.

`To message other Battlecruiser threads, run "$BATTLECRUISERD" agents for instructions.`

The hint travels in a separate text block. Your message stays as you wrote it in the Battlecruiser transcript and prompt history. The agent can keep the hint in its own session. Battlecruiser skips resumed sessions and threads opened by agents. Only the hint goes along automatically. The full guide appears when the agent runs the command. The [Battlecruiser skill](skills/battlecruiser/SKILL.md) is optional.

Open **Settings > Agents** to see the exact text, edit it, restore the default or turn off the hint. Click Save. Changes apply to new sessions across all projects and accounts. Turning off the hint keeps your edits and leaves messaging available. To turn off messaging and delegation as well, uncheck "Agents open threads" in Settings > Features.

An agent can list open threads in the same project with `"$BATTLECRUISERD" agents list` and send a message from standard input with `"$BATTLECRUISERD" agents prompt THREAD -`. Each message names the sending thread.

Threads opened by agents share the original folder and worktree and use your quota. In the sidebar they are folded into the thread whose agent opened them. The button with their number on that thread shows them below it and hides them again, and the next window remembers it. One that needs an approval or an answer has a row of its own until it has it. If that thread is closed or snoozed, they stand alone.

To keep them out of the sidebar and the tabs, open **Settings > Layout** and set **Threads opened by agents** to **Only in Subagents**. You then reach them from the Subagents tab of the thread that opened them. The filter still finds them. One that needs an approval or an answer comes back to the sidebar until it has it. If you turn off the Subagents tab, they are all back in the sidebar with the thread that opened them.

They cannot open more threads. If you chose a permission mode, the new agent must use the same vendor and mode. An agent can answer questions in a thread it opened. Only you can grant approvals if you chose a permission mode for either thread.

## Skills

A skill is a way of working that comes with Battlecruiser. There is one so far, Yamato, and it is off until you turn it on in **Settings > Skills**. The page says what it does, and **What your agent reads** shows the whole text.

With Yamato your agent passes a task through other agents, each in a thread of its own: one writes the spec, one writes the code, and up to two review it. Your agent leads them, checks the findings, sends back what has to be fixed and asks you about decisions that are hard to undo. This uses the quota of every account that takes part.

Begin a message with `/yamato`, or ask for it by its name:

`/yamato add a retry to the importer`

To work like this all the time, choose **In every new thread**. The button beside the model changes it for one thread, from the next message on. Your agent still answers questions itself. The transcript and the prompt history show your message as you wrote it, and the agent gets the instruction along with it.

**Who does it** lists the stages. Each has a model, an effort and an account. With several accounts for a model, **in turns** takes the one whose quota renews first and skips those that are at their limit. Battlecruiser learns how much is left from Native sessions of Claude Code and Codex, which includes the threads that agents open. The other agents do not say it, so their accounts take turns by when they last worked. You can leave out a review by choosing **Nobody**.

You can have several line-ups, such as one with your usual models and one with others. **New line-up** copies the one you look at. `/yamato` uses the first, and the name chooses another:

`/yamato night-shift add a retry to the importer`

Skills need "Agents open threads" in Settings > Features. A thread that an agent opened cannot use them. An agent that was already open in Hybrid when you updated Battlecruiser has to be opened again first.

## Threads by project

This is about the window on the computer. The Android app has its own list and its own settings.

After you first choose accounts, the window shows a picture of each layout option. Both start off. To change them later, press `Ctrl+,` to open Settings and choose Layout. Click anywhere in a row, including its picture, or move with Up and Down and press Enter or Space.

**Group by project** puts each project's open threads under its name. Projects stay in name order. Within a project, threads that need you come first, together with the thread that opened them and the others it opened. Click a heading or press Enter on it to fold or unfold its stack. Right-click to start a thread there, snooze the project, or fold or unfold all stacks. The threads of a snoozed project wait under Snoozed, below the list, and their agents go on. To bring it back, right-click one of them there and choose **Unsnooze project**. A thread that gets a message or asks you something comes back by itself.

**Tabs** shows the current project's threads above the conversation in the order you started them. Scroll with the wheel and use + to start another thread there. With grouping off, the sidebar lists projects. Picking one returns to its last thread, or the first open one if that thread closed.

Drag a thread or a project to where you want it. A thread moves within its project, in the sidebar or among the tabs, and both show the same order. It takes along the threads its agent opened, and you can't drag those by themselves. The project then keeps that order, even when a thread needs you, and new threads come last. Press Escape to let go without moving anything. To go back, right-click the project and choose **Sort threads automatically** or **Sort projects by name**. With both options off, the list always sorts itself.

**Conversation width**, also in Layout, sets how wide the messages and the composer can get: Standard (760 pixels), Wide (1100) or Full, which uses all the room beside the sidebar. **Your messages** below it shows them as bubbles on the right or across the full width of the conversation, with the text on the left.

**Text font**, **Code font** and **Text size** are in Layout too. The text font is for the whole window. The code font has to be monospaced and is also the one of the terminal. The size, from 11 to 22 pixels, changes the conversation, the composer, code, changes and the terminal. The sidebar and the buttons keep their size.

Ctrl+Tab and Ctrl+Shift+Tab move through tabs when they are on, otherwise through visible threads. Ctrl+1 to Ctrl+9 open rows by number, skipping headings. Ctrl+J still finds threads in folded stacks. Ctrl+K searches all projects and includes closed threads. Clear the filter to return to your layout. The next window remembers the switches, folded stacks, your order and the last thread in each project.

## Data and shutdown

Data lives in `$XDG_DATA_HOME/battlecruiser`, normally `~/.local/share/battlecruiser`, and in `%LOCALAPPDATA%\battlecruiser` on Windows. Set `BATTLECRUISER_HOME` to use a separate directory for the window and daemon. Accounts come from the folders where the agents keep their sign-in, such as `~/.claude` and `~/.codex`. More accounts of one agent are found in `~/.claude-profiles/*`, `~/.codex-profiles/*` and `~/.kimi-code-profiles/*`.

The daemon keeps each page or selection in `tabs` as Markdown and HTML, readable only by you. The copies stay there even if you delete a mark. If Chrome keeps its data elsewhere, set `BATTLECRUISER_CHROME` to the directory that contains `DevToolsActivePort` before starting the daemon.

The first window asks which accounts to use and whether to suggest projects from their sessions. Both start empty. It also asks whether new threads start in a git worktree, which they do unless you untick it. Press `Ctrl+,` to open Settings at Accounts, where new accounts wait until you choose them. Each further press goes to Features, Layout, Themes, Worktrees, Dictation, Translation, Agents, Skills, Machines, Inbox, Shortcuts and back to Accounts, skipping sections for features you turned off. In Features you can turn off what you do not use: each tab of the panel, continuing a session, worktrees, the phone, dictation, Chrome tabs, the question about stopped agents and the notice of new versions. A right-click on the button of one of them does that too. HTML files in the browser have a switch there as well. Nothing is deleted, and what belongs to the conversation stays: subagents and pictures still open from there. With Prompts off, the daemon still keeps unsent prompts and Up still recalls them. Turning off the terminal ends the open shells and asks first. Turning off the phone closes access and stops the notifications, but keeps the paired phones. To let them in again, turn the feature back on and allow access. Turning off Chrome tabs ends the connection to Chrome and keeps the saved pages. Worktrees has the default for new threads. In Dictation you choose the program that writes down what you say.

Ctrl+W or a right-click in the list closes a thread, which ends its agent and its shell. If something still runs in it, the window asks first. Nothing is deleted, and Reopen or a new message brings one back. The trash button below the list shows the closed threads on cards, with more about each one on hover. Those that you opened stand by day. Those that agents opened are in a list of their own, folded under the thread that opened them, and Ctrl+Tab switches between the two. Escape leaves.

Ctrl+F finds words in the open conversation, also in what is folded or was not loaded yet. In the panel it does the same for the subagent or the file that is open there. What a command printed is searched only while its row is open. In a shell, Ctrl+F belongs to the program that runs there.

The composer saves your draft about every half second while you type. Press Esc twice to clear it, pictures included. Up or Ctrl+Z brings it back right away. Up also goes through earlier prompts, first in this thread and then in the rest of the project. Down takes you back to your draft.

Ctrl+Shift+Y opens Prompts beside the thread. Type to filter the full text. Click a message or press Enter to find it in the conversation. On an unsent draft, the same action puts its text and pictures before what you are writing. The pencil does this for any row. Ctrl+C copies the full text.

The list keeps what you clear, what you or a translation replaces or cuts in one edit of at least half the draft and at least 20 characters, and drafts you leave behind while editing earlier prompts. The daemon removes the unsent copy when a later prompt in the same thread includes its full text as whole words and all its pictures. To remove an unsent prompt yourself, select it and press Delete.

Closing the window leaves the agents running. The next one shows the same thread and the same panel. After the computer was off, a terminal that somebody used shows what was in it, and a new shell starts below that. For this the last 5,000 lines of each terminal are kept in `screens` in the data directory, readable only by you. Ending a shell with `exit` deletes them.

If the computer or the daemon went down while agents worked, the next window lists the threads that were cut and asks which ones go on. All are ticked. Up and Down move, Enter or a click ticks and unticks, and Ctrl+Enter resumes the ticked ones: each agent hears that it was cut, checks what is done and goes on. Messages that had not reached the agent follow. An agent that worked in its terminal goes on in Native, with the same conversation, and you can switch back when it is idle. A message marked "May not have been sent" waits for you, because the agent could get it twice. The threads you untick wait for your next message, and "Leave all stopped" does that for all of them. Esc puts the question off, and "Resume" below the threads brings it back.

To stop the daemon, close all windows before running `battlecruiserd stop`, or they start it again. Use `battlecruiserd stop --if-idle` to leave active work alone.

## Loading a new build

Reload works only in a local window. For a remote window, update each computer separately and open Battlecruiser again.

Build again, or install again, while the local window is open. "New build" then appears below the threads. Its Reload button (Ctrl+Shift+R) replaces the window and the daemon, and agents and shells go on where they are, also in the middle of a turn. If the new window does not open, the one you have stays and says why. If the new daemon cannot take over, the old one goes on.

With no window open, the daemon becomes the new build by itself when the last agent is done, so that a phone still finds it. If that would upgrade the data, or something runs in a terminal, the old daemon stays until a window loads the new build.

Daemons from before this was there cannot hand over, and on Windows no daemon can. The window then waits until nothing runs, or asks before it interrupts something. Windows also locks the file of a program that runs, so close the window there before you install a new build.

## Trying a build beside the installed one

Build without installing, and give the build a directory of its own:

```sh
cargo build --release --locked -p bc-daemon -p bc-ui
BATTLECRUISER_HOME=$HOME/battlecruiser-trial target/release/battlecruiser
```

An empty trial directory has its own accounts, layout and threads. The first window asks which accounts to use, then shows the layout choices. Once you choose accounts, their agents use your quota and can change your files. To stop the trial, close its windows and run

```sh
BATTLECRUISER_HOME=$HOME/battlecruiser-trial target/release/battlecruiserd stop
```

Without the variable the build replaces the installed daemon and uses its data. If that data is from an older version, the window asks before upgrading it, and a copy such as `state.v2.bak` stays beside `state.db`. The older version cannot open upgraded data. To go back to it, close all windows, stop the daemon, delete `state.db-wal` and `state.db-shm`, and copy the backup over `state.db`. Everything since the upgrade is lost.

## Development

[PLAN.md](PLAN.md) has the scope and the decisions, and [AGENTS.md](AGENTS.md) how to work on the code and test it.

## License

[Apache 2.0](LICENSE). The fonts and the icons of the agents have licenses of their own, which are beside the files. The marks of the agents belong to their owners.
