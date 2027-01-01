use crate::past::Store;
use bc_proto::Mode;

/// How a thread gets its own copy of a session.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum CopySession {
    /// `session/fork` opens the copy.
    Fork,
    /// `_x.ai/session/fork` makes a copy that still needs to be resumed.
    Grok,
    /// The thread goes on in the session itself.
    Never,
}

/// How the messages begin that Gemini writes in the name of the person.
pub(crate) const GEMINI_OWN: &[&str] = &["<session_context>", "[Function Response: "];
pub(crate) const GROK_HIDDEN: &str = "/_meta/hideFromScrollback";

/// What the agent says about an old conversation beyond the protocol.
pub(crate) struct History {
    pub method: &'static str,
    pub end: &'static str,
    pub reason: &'static str,
    pub timestamp: &'static str,
    pub hidden: &'static str,
}

pub(crate) struct Agent {
    /// How to copy a session before the first prompt.
    pub copy: CopySession,
    /// Whether a past session can be continued in another folder when its original folder is gone.
    pub relocates: bool,
    /// What else to listen for during `session/load`.
    pub history: Option<History>,
    /// How the messages begin that it writes in the name of the person.
    pub own_words: &'static [&'static str],
    /// Stored with accounts and threads, so it never changes.
    pub name: &'static str,
    pub title: &'static str,
    /// Where the agent keeps its sessions on disk.
    pub store: Store,
    pub program: &'static str,
    /// The variable that names another program.
    pub own: &'static str,
    /// Where the program is under the person's home, before `PATH` is asked. `{}` is what the file `version` says.
    pub first: &'static [&'static str],
    pub version: Option<&'static str>,
    /// How the name of its process begins once it runs, if not with `program`. It can lose its arguments with that.
    pub renamed: Option<&'static str>,
    pub args: &'static [&'static str],
    pub restricted_args: &'static [&'static str],
    pub modes: &'static [Choice],
    /// Any of these arguments gives it one thing to do, after which it ends.
    pub once: &'static [&'static str],
    pub env: &'static [(&'static str, &'static str)],
    /// The prefixes of the variables that would lead it to another account.
    pub vendor: &'static [&'static str],
    /// The variables that it looks for the key of a service in, one in a line. It can begin with the model of any that
    /// is there.
    pub keys: &'static str,
    /// Its settings, in the home of the person and in every folder above the project. A key that they name stays.
    pub settings: &'static [&'static str],
    pub home: &'static str,
    /// The variable that names another home, and the folder that has them.
    pub homes: Option<(&'static str, &'static str)>,
    /// In the home when somebody signed in: one of these files, or a folder with something in it.
    pub signed_in: &'static [&'static str],
    pub login: &'static str,
    /// That opens the browser and needs no terminal.
    pub browser: bool,
    /// The mode of a session that asks for nothing, where no argument says so.
    pub mode: Option<&'static str>,
    /// What it calls that.
    pub mode_name: &'static str,
    /// A session offers the efforts of the model that it runs on.
    pub efforts: bool,
    /// Effort is passed via `-c reasoning_effort=...` at process launch rather than ACP `thought_level`.
    pub effort_config: bool,
    /// The changes that it shows are only the parts of a file, and do not say where they are.
    pub excerpts: bool,
    /// It begins a call with the name of the tool as its title, and says what the call does after that.
    pub names_first: bool,
    /// What an error says about a usage limit, in lower case. The other words here are as well.
    pub limit: &'static [&'static str],
    pub signed_out: &'static [&'static str],
    /// What it prints, outside of the protocol, when it waits for somebody to sign in.
    pub asks: Option<&'static str>,
    /// About a conversation that it does not have.
    pub no_session: &'static [&'static str],
    /// It keeps a conversation only once it has answered.
    pub forgets: bool,
    /// Begins the message that it writes instead of failing the turn.
    pub failed: Option<&'static str>,
    /// Updates that say nothing to the person: what a subagent does, when that comes in the name of the conversation.
    pub skips: &'static [Mark],
    /// A call that goes on after its turn.
    pub runs_on: &'static [Mark],
    /// The updates that end such a call, with the place of the name that the call had for it.
    pub over: &'static [(&'static str, &'static str)],
    /// When such a call is over between two turns, it says no more than what it does by itself then.
    pub wakes: bool,
    /// A prompt that comes while it does something by itself becomes part of that. It would say no more about its own
    /// work once the conversation was closed.
    pub joins: bool,
    pub rests: Rest,
    pub meanwhile: Meanwhile,
}

/// A place in an update, and a word that is there.
pub(crate) type Mark = (&'static str, &'static str);

/// How the end of what it does by itself is known. What it writes comes last.
pub(crate) enum Rest {
    /// It says so with this update.
    Said(&'static str),
    /// This update comes after each of its steps.
    Step(&'static str),
    /// It says nothing, so that ends when it begins to write.
    Silent,
}

/// What it does with a message that comes while it does something by itself.
pub(crate) enum Meanwhile {
    /// The model gets it, also after a stop.
    Takes,
    /// It answers that after what it does. A stop before then loses it.
    Queues,
    /// This is in the error.
    Refuses(&'static str),
}

type Choice = (&'static str, &'static str, &'static str);
const MANUAL: Choice = ("default", "default", "uses the agent's approval settings");
const PLAN: Choice = ("plan", "plan", "plans before making changes");

pub(crate) static ALL: [Agent; 6] = [
    Agent {
        name: "kimi",
        copy: CopySession::Fork,
        relocates: true,
        history: None,
        own_words: &[],
        store: Store::Kimi,
        title: "Kimi",
        program: "kimi",
        own: "BATTLECRUISER_KIMI",
        // The one on PATH can be a launcher that updates itself first.
        first: &[".kimi-code/bin/kimi"],
        version: None,
        renamed: Some("kimi-code"),
        args: &["acp"],
        restricted_args: &["acp"],
        modes: &[
            MANUAL,
            PLAN,
            ("yolo", "yolo", "may ask about sensitive actions"),
        ],
        once: &["-p", "--prompt"],
        env: &[("KIMI_CODE_NO_AUTO_UPDATE", "1")],
        vendor: &["KIMI_", "MOONSHOT_"],
        keys: "",
        settings: &[],
        home: ".kimi-code",
        homes: Some(("KIMI_CODE_HOME", ".kimi-code-profiles")),
        signed_in: &["credentials"],
        login: "kimi login",
        browser: true,
        // Its "yolo" still asks about what it finds dangerous.
        mode: Some("auto"),
        mode_name: "auto",
        efforts: true,
        effort_config: false,
        excerpts: true,
        names_first: true,
        limit: &["usage limit", "rate_limit"],
        signed_out: &[],
        asks: None,
        no_session: &["unknown sessionid"],
        forgets: false,
        failed: None,
        skips: &[],
        runs_on: &[("/rawInput/run_in_background", "true")],
        over: &[],
        wakes: true,
        joins: false,
        rests: Rest::Said("usage_update"),
        meanwhile: Meanwhile::Refuses("turn.agent_busy"),
    },
    Agent {
        name: "grok",
        copy: CopySession::Grok,
        relocates: true,
        history: Some(History {
            method: "_x.ai/session/update",
            end: "turn_completed",
            reason: "stop_reason",
            timestamp: "/_meta/agentTimestampMs",
            hidden: GROK_HIDDEN,
        }),
        own_words: &[],
        store: Store::Grok,
        title: "Grok",
        program: "grok",
        own: "BATTLECRUISER_GROK",
        first: &[],
        version: None,
        renamed: None,
        args: &["agent", "--always-approve", "stdio"],
        restricted_args: &["agent", "stdio"],
        modes: &[MANUAL],
        once: &["-p", "--single", "--prompt-file", "--prompt-json"],
        env: &[("GROK_DISABLE_AUTOUPDATER", "1")],
        vendor: &["GROK_", "XAI_"],
        keys: "",
        settings: &[],
        home: ".grok",
        homes: None,
        signed_in: &["auth.json"],
        login: "grok login",
        browser: true,
        mode: None,
        mode_name: "always approve",
        efforts: true,
        effort_config: false,
        excerpts: true,
        names_first: true,
        limit: &["usage limit", "rate_limit", "status 429"],
        signed_out: &["unauthorized (401)"],
        asks: None,
        no_session: &["fs_not_found", r#""code":"not_found""#],
        forgets: false,
        failed: None,
        skips: &[],
        runs_on: &[
            ("/rawOutput/type", "BackgroundTaskStarted"),
            ("/rawOutput/text", "Subagent started in background"),
        ],
        over: &[
            ("task_completed", "/task_snapshot/task_id"),
            ("subagent_finished", "/subagent_id"),
        ],
        wakes: false,
        joins: false,
        rests: Rest::Said("turn_completed"),
        meanwhile: Meanwhile::Takes,
    },
    Agent {
        name: "antigravity",
        copy: CopySession::Fork,
        relocates: true,
        history: None,
        own_words: &[],
        store: Store::Antigravity,
        title: "Antigravity",
        program: "agy",
        own: "BATTLECRUISER_ANTIGRAVITY",
        first: &[],
        version: None,
        renamed: None,
        args: &["acp", "--dangerously-skip-permissions"],
        restricted_args: &["acp"],
        modes: &[
            MANUAL,
            ("accept-edits", "accept edits", "approves workspace edits"),
            PLAN,
        ],
        once: &["-p", "--print", "--prompt"],
        env: &[("AGY_CLI_DISABLE_AUTO_UPDATE", "true")],
        vendor: &[
            "AGY_",
            "ANTIGRAVITY_",
            "GEMINI_",
            "GOOGLE_API_KEY",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "GOOGLE_CLOUD_",
            "GOOGLE_GEMINI_",
            "GOOGLE_GENAI_",
        ],
        keys: "",
        settings: &[],
        home: ".gemini/antigravity-cli",
        homes: None,
        // The token itself is in the keyring where there is one.
        signed_in: &[
            "antigravity-oauth-token-unified",
            "antigravity-oauth-token",
            "../../.config/antigravity/credential-user-scope",
        ],
        login: "agy login",
        browser: true,
        mode: None,
        mode_name: "skip permissions",
        efforts: true,
        effort_config: false,
        excerpts: false,
        names_first: false,
        limit: &["resource_exhausted", "error 429"],
        signed_out: &["unauthenticated"],
        asks: None,
        no_session: &[],
        forgets: false,
        failed: Some("⚠ agent executor error: "),
        skips: &[],
        runs_on: &[],
        over: &[],
        wakes: false,
        joins: false,
        rests: Rest::Silent,
        meanwhile: Meanwhile::Takes,
    },
    Agent {
        name: "gemini",
        copy: CopySession::Never,
        relocates: false,
        history: None,
        own_words: GEMINI_OWN,
        store: Store::Gemini,
        title: "Gemini",
        program: "gemini",
        own: "BATTLECRUISER_GEMINI",
        first: &[],
        version: None,
        renamed: None,
        args: &["--acp", "--approval-mode", "yolo", "--skip-trust"],
        restricted_args: &["--acp"],
        modes: &[
            MANUAL,
            ("autoEdit", "auto edit", "approves workspace edits"),
            PLAN,
        ],
        once: &["-p", "--prompt"],
        // It opens a page to sign in on the desktop otherwise.
        env: &[("NO_BROWSER", "true")],
        vendor: &[
            "GEMINI_",
            "GOOGLE_API_KEY",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "GOOGLE_CLOUD_",
            "GOOGLE_GEMINI_",
            "GOOGLE_GENAI_",
            "GOOGLE_VERTEX_",
        ],
        keys: "",
        settings: &[],
        home: ".gemini",
        homes: None,
        signed_in: &["oauth_creds.json"],
        login: "gemini",
        browser: false,
        mode: None,
        mode_name: "yolo",
        efforts: false,
        effort_config: false,
        excerpts: false,
        names_first: false,
        limit: &["\"code\":429"],
        signed_out: &["unauthenticated", "api key is missing"],
        asks: Some("to authorize the application"),
        no_session: &["invalid session identifier"],
        forgets: true,
        failed: None,
        skips: &[],
        runs_on: &[],
        over: &[],
        wakes: false,
        joins: false,
        rests: Rest::Silent,
        meanwhile: Meanwhile::Takes,
    },
    Agent {
        name: "opencode",
        copy: CopySession::Fork,
        relocates: false,
        history: None,
        own_words: &[],
        store: Store::OpenCode,
        title: "OpenCode",
        program: "opencode",
        own: "BATTLECRUISER_OPENCODE",
        first: &[],
        version: None,
        renamed: None,
        args: &["acp"],
        restricted_args: &["acp"],
        modes: &[
            ("ask", "supervised", "asks before edits and commands"),
            (
                "edits",
                "auto-accept edits",
                "allows edits, asks before commands",
            ),
        ],
        once: &["run"],
        env: &[("OPENCODE_DISABLE_AUTOUPDATE", "1")],
        vendor: &["OPENCODE_"],
        keys: include_str!("opencode-keys.txt"),
        settings: &[
            ".config/opencode/opencode.json",
            ".config/opencode/opencode.jsonc",
            "opencode.json",
            "opencode.jsonc",
            ".opencode/opencode.json",
            ".opencode/opencode.jsonc",
        ],
        home: ".local/share/opencode",
        homes: None,
        signed_in: &["auth.json"],
        login: "opencode auth login",
        browser: false,
        mode: None,
        mode_name: "allow all",
        efforts: true,
        effort_config: false,
        excerpts: false,
        names_first: false,
        limit: &["provider.quota", "usage limit"],
        signed_out: &[],
        asks: None,
        no_session: &["invalid session id", "session not found:"],
        forgets: false,
        failed: None,
        skips: &[("/_meta/opencode~1child-session/id", "")],
        runs_on: &[("/rawOutput/metadata/status", "running")],
        over: &[],
        wakes: true,
        joins: true,
        rests: Rest::Silent,
        meanwhile: Meanwhile::Takes,
    },
    Agent {
        name: "muse",
        copy: CopySession::Never,
        relocates: true,
        history: None,
        own_words: &[],
        store: Store::Muse,
        title: "Muse",
        program: "muse",
        own: "BATTLECRUISER_MUSE",
        // The one on PATH fetches updates and starts this.
        first: &[".local/bin/muse-bin-{}"],
        version: Some(".local/bin/.muse-version"),
        renamed: Some("muse-bin-"),
        args: &["acp", "--disable-sandbox", "--trust-workspace"],
        restricted_args: &["acp"],
        modes: &[
            ("onRequest", "on request", "asks when an action requires it"),
            (
                "promptUnmatched",
                "ask unmatched",
                "asks when no rule applies",
            ),
            (
                "denyUnmatched",
                "deny unmatched",
                "refuses when no rule applies",
            ),
        ],
        once: &["exec"],
        env: &[],
        vendor: &["MUSE_", "META_"],
        keys: "",
        settings: &[],
        home: ".config/muse",
        homes: None,
        signed_in: &["auth.json"],
        login: "muse login",
        browser: false,
        mode: Some("allowAll"),
        mode_name: "allow all",
        efforts: false,
        effort_config: true,
        excerpts: false,
        names_first: false,
        limit: &["usage limit", "[rate_limited]"],
        signed_out: &["log in to muse", "authrequired"],
        asks: None,
        no_session: &["sessionnotfound"],
        forgets: false,
        failed: None,
        skips: &[("/title", "backgroundTerminalCompletion")],
        runs_on: &[("/rawOutput", "background_running")],
        over: &[],
        wakes: false,
        joins: false,
        rests: Rest::Step("usage_update"),
        meanwhile: Meanwhile::Queues,
    },
];

impl Agent {
    pub fn runs_in(&self, full: bool) -> Mode {
        let name = if full { self.mode_name } else { "may ask" };
        let name = name.into();
        Mode { name, full }
    }
}

/// An agent in what is saved of a session.
pub(crate) mod by_name {
    use super::{ALL, Agent};
    use serde::{Deserialize as _, Deserializer, Serializer, de::Error as _};

    pub fn serialize<S: Serializer>(agent: &&'static Agent, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(agent.name)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<&'static Agent, D::Error> {
        let name = String::deserialize(from)?;
        let agent = ALL.iter().find(|agent| agent.name == name);
        agent.ok_or_else(|| D::Error::custom(format!("there is no agent called {name}")))
    }
}
