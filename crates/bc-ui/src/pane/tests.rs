use super::*;
use crate::keys;
use crate::link::{Down, Event};
use crate::store::next_call;
use bc_proto::{
    Account, AccountId, Activity, Ask, AskId, CallError, Change, Choice, Defaults, ErrorCode, Live,
    Model, OpenAsk, Page, Project, Question, Reply, ServerMsg, Shell, State, Thread, Turn,
};
use gpui::{
    ClipboardItem, EntityInputHandler as _, Image, InteractiveElement as _, IntoElement, Modifiers,
    ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, div,
};
use gpui_component::{Root, theme::ThemeMode};
use smol::channel::Receiver;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

mod accounts;
mod agents;
mod cards;
mod clear;
mod dictation;
mod drafts;
mod history;
mod pictures;
mod replies;
mod sending;
mod settings;
mod skill;
mod slash;
mod stopping;
mod terminal;
mod translation;
mod two_windows;
mod worktree;

const ONE: ThreadId = ThreadId(1);
const TWO: ThreadId = ThreadId(2);
const PROJECT: ProjectId = ProjectId(10);
const NEW: Showing = Showing::New(PROJECT);
/// The field undoes in one step what was typed within a second.
const STEP: Duration = Duration::from_millis(1100);

pub(super) fn config(account: i64) -> Config {
    Config {
        mode: None,
        account: AccountId(account),
        model: Some("opus".into()),
        effort: Some("high".into()),
        teleport: None,
        ultracode: false,
    }
}

fn thread(id: ThreadId) -> Thread {
    Thread {
        id,
        project: PROJECT,
        title: format!("Thread {}", id.0),
        config: config(1),
        state: State::Idle,
        since: 0,
        returned: 0,
        unseen: false,
        worktree: None,
        elsewhere: None,
        closed: None,
        snoozed: None,
        highlights: vec![],
        highlights_more: 0,
        suggestion: None,
        opened_by: None,
        approach: Default::default(),
    }
}

pub(super) fn shell() -> Shell {
    let account = |id, name: &str| Account {
        modes: vec![],
        id: AccountId(id),
        name: name.into(),
        home: String::new(),
        engine: "claude".into(),
        agent: "Claude".into(),
        shares: true,
        signs_in: true,
        used: Some(true),
        present: id != 3,
        models: vec![
            Model {
                id: "opus".into(),
                name: "Opus 5.6".into(),
                efforts: vec!["low".into(), "high".into()],
                efforts_later: false,
                effort: None,
                ultracode: false,
            },
            Model {
                id: "haiku".into(),
                name: "Haiku".into(),
                efforts: vec![],
                efforts_later: false,
                effort: None,
                ultracode: false,
            },
        ],
        model: Some("opus".into()),
        effort: Some("low".into()),
        defaults: Defaults::default(),
        limited_until: None,
        mode: None,
        quota: None,
    };
    Shell {
        search: Some(true),
        in_worktrees: false,
        off: Default::default(),
        translation: Default::default(),
        releases: vec![],
        accounts: vec![
            account(1, "client-max"),
            account(2, "team-max"),
            account(3, "gone"),
        ],
        projects: vec![Project {
            id: PROJECT,
            path: "/repo/importer".into(),
            name: "importer".into(),
            config: None,
            in_worktree: None,
        }],
        threads: vec![thread(ONE), thread(TWO)],
        interrupted: Default::default(),
        links_inbox: 0,
        skills: vec![],
    }
}

pub(super) fn running(live: Live) -> bc_proto::Transcript {
    bc_proto::Transcript {
        page: Page {
            turns: vec![Turn {
                id: TurnId(4),
                account: Some(AccountId(1)),
                by_agent: false,
                at: now(),
                end: None,
            }],
            ..Page::default()
        },
        live,
        ..Default::default()
    }
}

/// For the tests of the shell.
impl Pane {
    pub(crate) fn text(&self, cx: &App) -> String {
        self.field.read(cx).value().to_string()
    }

    /// What stands above the composer.
    pub(crate) fn fault(&self) -> Option<String> {
        self.current()?.draft.fault()
    }

    pub(crate) fn at(&self, cx: &App) -> (usize, gpui::Pixels) {
        self.transcript.read(cx).at()
    }

    /// Something in it counts time.
    pub(crate) fn counts(&self, cx: &App) -> bool {
        self.status.read(cx).counts() || self.transcript.read(cx).counts()
    }

    pub(crate) fn last_frame(&self, cx: &App) -> Rc<dyn std::any::Any> {
        self.transcript.read(cx).last_frame()
    }
}

struct TestShell(Entity<Pane>, Rc<Cell<usize>>);

impl Render for TestShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.1.set(self.1.get() + 1);
        div()
            .size_full()
            .key_context(keys::context::SHELL)
            .capture_key_up(keys::released)
            .on_key_down(cx.listener(|s, event, w, cx| {
                if !keys::in_part(w, "Input") {
                    s.0.update(cx, |p, cx| p.type_in_composer(event, w, cx))
                }
            }))
            .on_action(
                cx.listener(|s, _: &keys::StopTurn, _, cx| s.0.update(cx, |p, cx| p.stop_turn(cx))),
            )
            .on_action(cx.listener(|s, _: &keys::NextNeedsYou, w, cx| {
                s.0.update(cx, |p, cx| p.go_to_ask(w, cx));
            }))
            .on_action(cx.listener(|s, _: &keys::PickAccount, w, cx| {
                s.0.update(cx, |p, cx| p.pick(Setting::Account, w, cx))
            }))
            .on_action(cx.listener(|s, _: &keys::PickModel, w, cx| {
                s.0.update(cx, |p, cx| p.pick(Setting::Model, w, cx))
            }))
            .on_action(cx.listener(|s, _: &keys::PickEffort, w, cx| {
                s.0.update(cx, |p, cx| p.pick(Setting::Effort, w, cx))
            }))
            .on_action(
                cx.listener(|s, _: &keys::Dictate, w, cx| s.0.update(cx, |p, cx| p.dictate(w, cx))),
            )
            .on_action(cx.listener(|s, _: &keys::Translate, w, cx| {
                s.0.update(cx, |p, cx| p.translate_draft(w, cx))
            }))
            .on_action(cx.listener(|s, _: &keys::ToggleTranslateDictation, w, cx| {
                s.0.update(cx, |p, cx| {
                    p.toggle_translation(TranslationMode::Dictation, w, cx)
                })
            }))
            .on_action(cx.listener(|s, _: &keys::ToggleTranslateOnSend, w, cx| {
                s.0.update(cx, |p, cx| {
                    p.toggle_translation(TranslationMode::Send, w, cx)
                })
            }))
            .on_action(cx.listener(|s, _: &keys::ToggleWorktree, _, cx| {
                s.0.update(cx, |p, cx| p.toggle_worktree(cx))
            }))
            .child(self.0.clone())
    }
}

struct Ui<'a> {
    cx: &'a mut VisualTestContext,
    pane: Entity<Pane>,
    store: Entity<Store>,
    calls: Receiver<Vec<u8>>,
    draws: Rc<Cell<usize>>,
}

impl<'a> Ui<'a> {
    fn new(cx: &'a mut TestAppContext, shell: Shell) -> Self {
        cx.update(|cx| {
            // Some tests go through several windows.
            if !cx.has_global::<gpui_component::Theme>() {
                gpui_component::init(cx);
                keys::bind(cx);
            }
            crate::theme::apply(ThemeMode::Dark, cx);
        });
        let mut calls = None;
        let store = cx.new(|cx| {
            let (store, rx) = Store::fake(shell, cx);
            calls = Some(rx);
            store
        });
        let draws = Rc::new(Cell::new(0));
        let mut view = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let pane = cx.new(|cx| Pane::new(store.clone(), window, cx));
            pane.update(cx, |p, _| p.default_view = AgentView::Native);
            view = Some(pane.clone());
            let shell = cx.new(|_| TestShell(pane, draws.clone()));
            Root::new(shell, window, cx).bordered(false)
        });
        cx.update(|window, _| window.activate_window());
        Self {
            cx,
            pane: view.unwrap(),
            store,
            calls: calls.unwrap(),
            draws,
        }
    }

    fn open(cx: &'a mut TestAppContext, t: bc_proto::Transcript) -> Self {
        let mut ui = Self::new(cx, shell());
        ui.show(Showing::Thread(ONE));
        ui.opened(t);
        ui.draft("");
        ui
    }

    fn show(&mut self, showing: Showing) {
        self.update(|pane, window, cx| {
            pane.show(Some(showing), window, cx);
            pane.focus_composer(window, cx);
        });
    }

    fn update<R>(&mut self, f: impl FnOnce(&mut Pane, &mut Window, &mut Context<Pane>) -> R) -> R {
        let r = self
            .cx
            .update(|w, cx| self.pane.update(cx, |p, cx| f(p, w, cx)));
        self.cx.run_until_parked();
        r
    }

    fn next(&self) -> (u64, Call) {
        loop {
            let (id, call) = next_call(&self.calls);
            if !matches!(
                call,
                Call::Close { .. } | Call::Seen { .. } | Call::InRepository { .. }
            ) {
                return (id, call);
            }
        }
    }

    fn reply(&mut self, id: u64, result: Result<Reply, CallError>) {
        self.store
            .update(self.cx, |store, cx| store.reply(id, result, cx));
        self.cx.run_until_parked();
    }

    fn error(&mut self, id: u64, code: ErrorCode) {
        self.reply(
            id,
            Err(CallError {
                code,
                message: "Try later.".into(),
            }),
        );
    }

    fn opened(&mut self, t: bc_proto::Transcript) {
        let (id, call) = self.next();
        assert!(matches!(call, Call::Open { .. }), "{call:?}");
        self.reply(id, Ok(Reply::Opened(t)));
    }

    fn draft(&mut self, text: &str) {
        let (id, call) = self.next();
        assert!(matches!(call, Call::Draft { .. }), "{call:?}");
        self.reply(id, Ok(Reply::Draft(text.into())));
    }

    fn push(&mut self, message: ServerMsg) {
        self.store.update(self.cx, |s, cx| s.push(message, cx));
        self.cx.run_until_parked();
    }

    fn live(&mut self, live: Live) {
        self.push(ServerMsg::Change(Change {
            thread: ONE,
            live: Some(live),
            items: vec![],
            turns: vec![],
            removed: vec![],
        }));
    }

    fn keys(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.hold(key, 1);
            let keystroke = keys::pressed(key);
            self.cx.simulate_event(gpui::KeyUpEvent { keystroke });
        }
    }

    /// It is still down after that.
    fn hold(&mut self, key: &str, times: usize) {
        for _ in 0..times {
            self.cx
                .update(|w, cx| w.dispatch_keystroke(keys::pressed(key), cx));
            self.cx.run_until_parked();
        }
    }

    fn click(&mut self, selector: &'static str) {
        let center = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"))
            .center();
        self.cx.simulate_click(center, Modifiers::default());
        self.cx.run_until_parked();
    }

    fn tick(&mut self, millis: u64) {
        self.cx
            .executor()
            .advance_clock(Duration::from_millis(millis));
        self.cx.run_until_parked();
    }

    fn text(&mut self) -> String {
        self.update(|pane, _, cx| pane.field.read(cx).value().to_string())
    }

    fn fault(&mut self) -> Option<String> {
        self.update(|pane, _, _| pane.current().unwrap().draft.fault())
    }

    /// Counts how often the pane tells the window from now on that it does not close.
    fn refusals(&mut self) -> Rc<Cell<usize>> {
        let told = Rc::new(Cell::new(0));
        let count = told.clone();
        let heard = move |_, event: &PaneEvent, _: &mut App| {
            if matches!(event, PaneEvent::Refused) {
                count.set(count.get() + 1);
            }
        };
        let pane = self.pane.clone();
        self.cx.update(|_, cx| cx.subscribe(&pane, heard).detach());
        told
    }

    fn focused(&mut self) -> bool {
        self.update(|pane, window, cx| pane.field.focus_handle(cx).is_focused(window))
    }

    /// The field is closed in the meantime.
    fn sending(&mut self) -> bool {
        self.update(|pane, _, _| pane.current().unwrap().draft.locked())
    }

    fn saves(&self, place: Place, expected: &str) -> u64 {
        let (id, call) = self.next();
        let Call::SaveDraft {
            place: at, prompt, ..
        } = call
        else {
            panic!("{call:?}")
        };
        assert_eq!((at, &*prompt.prompt.text), (place, expected));
        id
    }

    fn sent(&self, expected: &str) -> (u64, bc_proto::RequestId) {
        let (id, call) = loop {
            let next = self.next();
            if !matches!(next.1, Call::SaveDraft { .. }) {
                break next;
            }
        };
        let Call::Send {
            thread,
            request,
            prompt,
            ..
        } = call
        else {
            panic!("{call:?}")
        };
        assert_eq!(thread, ONE);
        assert_eq!(prompt.text, expected);
        (id, request)
    }
}
