use crate::keys;
use crate::panel::{self, changes, pictures, prompts, reader, subagents, terminal};
use crate::widgets::open_menu;
use bc_proto::Feature;
use gpui::{App, Div, InteractiveElement as _, MouseButton, Stateful};
use gpui_component::native_menu::NativeMenu;

pub struct About {
    pub name: &'static str,
    pub icon: &'static str,
    /// Empty without one.
    pub key: &'static str,
    pub text: &'static str,
}

const fn tab(about: panel::About, text: &'static str) -> About {
    About {
        name: about.name,
        icon: about.icon,
        key: about.key,
        text,
    }
}

pub const fn about(feature: Feature) -> About {
    match feature {
        Feature::Subagents => tab(
            subagents::ABOUT,
            "A list of the subagents of a thread. Without it, a click in the conversation still opens one.",
        ),
        Feature::Background => tab(
            subagents::BACKGROUND,
            "What the agents of a thread left running. Without it, the conversation still shows what that prints, and closing the thread still warns.",
        ),
        Feature::Agents => About {
            name: "Agents open threads",
            icon: "bc/branches.svg",
            key: "",
            text: "An agent can open threads and message other agents. They use your quota. Edit the hint sent to new sessions in Settings > Agents.",
        },
        Feature::Terminal => tab(
            terminal::ABOUT,
            "Open a shell in each thread or run the agent in Terminal, Split or Hybrid. Return to Native before turning this off. Turning it off ends open shells.",
        ),
        Feature::Changes => tab(
            changes::ABOUT,
            "What changed in the folder of a thread, file by file. Without it, a right-click on a thread still removes its worktree.",
        ),
        Feature::File => tab(
            reader::ABOUT,
            "A click on a path in a conversation opens the file or the folder. Without it, paths are plain text.",
        ),
        Feature::HtmlInBrowser => About {
            name: "HTML in the browser",
            icon: "icons/globe.svg",
            key: "",
            text: "A click on an HTML file opens it in the browser, which runs its scripts. Without it, the File tab shows the source.",
        },
        Feature::Pictures => tab(
            pictures::ABOUT,
            "A list of every picture in a thread. Without it, pictures still show in the conversation and open large.",
        ),
        Feature::Prompts => tab(
            prompts::ABOUT,
            "A list of sent and unsent prompts in a thread. With the tab off, the daemon still keeps unsent prompts and Up still brings them back.",
        ),
        Feature::Continue => About {
            name: "Continue",
            icon: "bc/continue.svg",
            key: "Ctrl+Shift+O",
            text: "Goes on with a session that an agent has on disk. The threads that began like that stay.",
        },
        Feature::Machines => About {
            name: "Machines",
            icon: "icons/network.svg",
            key: "",
            text: "Add computers over SSH in Settings > Machines in the local window. Choose where to run agents and checks. Teleport runs Codex tools on Linux using your local account.",
        },
        Feature::Worktree => About {
            name: "Worktrees",
            icon: "bc/worktree.svg",
            key: "Ctrl+Shift+W",
            text: "A new thread can start in a folder and a branch of its own, and a tab lists all worktrees of the repository. Without it, every new thread starts in the folder of its project.",
        },
        Feature::Phone => About {
            name: "Phone",
            icon: "bc/phone.svg",
            key: "Ctrl+Shift+P",
            text: "Threads on your phone, over Tailscale, and notifications. Turning it off ends both and keeps the paired phones.",
        },
        Feature::Dictation => About {
            name: "Dictation",
            icon: "bc/microphone.svg",
            key: "Ctrl+Shift+H",
            text: "A microphone in the composer and on the phone. A program on this computer writes down what you say.",
        },
        Feature::Translate => About {
            name: "Translation",
            icon: "bc/translate.svg",
            key: "Ctrl+Shift+K",
            text: "Translates prompts with local Ollama or your own command, after dictation, on demand or on send.",
        },
        Feature::BrowserTabs => About {
            name: "Chrome tabs",
            icon: "bc/browser-tabs.svg",
            key: "Ctrl+Shift+I",
            text: "Pages that are open in Chrome as part of a message. Turning it off ends the connection to Chrome and keeps the saved pages.",
        },
        Feature::HidePrivateTabs => About {
            name: "Hide private tabs",
            icon: "icons/eye-off.svg",
            key: "",
            text: "The list of Chrome tabs leaves out those of private and guest windows.",
        },
        Feature::Links => About {
            name: "Inbox",
            icon: "bc/inbox.svg",
            key: "Ctrl+L",
            text: "A synced inbox of saved tweets and links in the sidebar, fed by Android Share on your phone and X bookmarks via Chrome or a command.",
        },
        Feature::AutoName => About {
            name: "Auto-name threads",
            icon: "bc/compose.svg",
            key: "",
            text: "Gives each thread a short title from its conversation, using the thread's own account. A title set by hand stays.",
        },
        Feature::QuickReplies => About {
            name: "Quick replies",
            icon: "bc/continue.svg",
            key: "",
            text: "Shows short messages you often send. Click to send or Shift+click to edit. Learned locally from your messages.",
        },
        Feature::NextPrompt => About {
            name: "Next prompt",
            icon: "bc/keyboard.svg",
            key: "",
            text: "Suggests a follow-up after a turn using the thread's account. Press Tab to edit it or Esc to dismiss it.",
        },
        Feature::Resume => About {
            name: "Resume stopped agents",
            icon: "bc/continue.svg",
            key: "",
            text: "When the computer or the daemon went down while agents worked, asks which of them go on. Without it, a thread goes on with your next message.",
        },
        Feature::Releases => About {
            name: "New versions",
            icon: "icons/arrow-up.svg",
            key: "",
            text: "Asks GitHub at the start and then once a day whether a newer version is out, and says so below the threads. GitHub sees your IP address and nothing else about you.",
        },
        Feature::Highlights => About {
            name: "Session highlights",
            icon: "icons/gallery-vertical-end.svg",
            key: "",
            text: "Keeps a timeline of what a thread has done, shown on hover in the sidebar. Uses the thread's own account.",
        },
    }
}

pub fn menu(button: Stateful<Div>, feature: Feature) -> Stateful<Div> {
    menu_below(button, feature, |menu, _| menu)
}

/// `first` adds what the button has besides.
pub fn menu_below(
    button: Stateful<Div>,
    feature: Feature,
    first: impl Fn(NativeMenu, &App) -> NativeMenu + 'static,
) -> Stateful<Div> {
    button.on_mouse_down(MouseButton::Right, move |event, w, cx| {
        let menu = first(NativeMenu::new(), cx)
            .menu(
                format!("Turn off {}", about(feature).name),
                Box::new(keys::TurnOff(feature)),
            )
            .separator()
            .menu("Features", Box::new(keys::ShowFeatures));
        if let Some(focus) = w.focused(cx) {
            open_menu(menu, &focus, event.position, w, cx);
        }
    })
}
