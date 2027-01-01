//! What the skills of Battlecruiser do, and who does it. Every change is kept at once.

use super::*;
use crate::format::clock;
use crate::names::{logo, logo_of};
use crate::store::StoreEvent;
use crate::theme::LOW;
use crate::widgets::{chip, field, input, pill};
use bc_proto::{Account, Lineup, Millis, Seat, Skill, SkillSetup, Stage, Thread, slug};
use gpui::{AnyElement, Pixels, Point};
use gpui_component::input::SelectAll;
use std::collections::BTreeMap;

/// The best of a model first. What is beyond is never taken without the person.
const EFFORTS: [&str; 3] = ["max", "xhigh", "high"];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Model,
    Effort,
    Account,
}

/// `None` leaves the stage out.
type SeatPicker = Picker<Option<Seat>>;

struct Open {
    stage: &'static str,
    part: Part,
    picker: Entity<SeatPicker>,
    /// Where the page was.
    from: Point<Pixels>,
    _events: Subscription,
}

pub(super) struct SkillSettings {
    store: Entity<Store>,
    scroll: ScrollHandle,
    skill: Skill,
    toggle: FocusHandle,
    lineup: Option<u16>,
    open: Option<Open>,
    name: Option<(Entity<InputState>, Vec<Subscription>)>,
    /// Shows what the agent reads.
    reads: bool,
    saving: Option<Task<()>>,
    error: Option<String>,
    _changed: Subscription,
}

fn now() -> Millis {
    crate::format::now()
}

/// The models that the accounts in use have, each once for an agent, with how many accounts have it.
fn models(accounts: &[Account]) -> Vec<(&Account, Option<&bc_proto::Model>, usize)> {
    let mut at = BTreeMap::new();
    let mut all: Vec<(&Account, Option<&bc_proto::Model>, usize)> = vec![];
    for account in accounts.iter().filter(|a| a.in_use()) {
        let none = account.models.is_empty().then_some(None);
        for model in account.models.iter().map(Some).chain(none) {
            let key = (&account.engine, model.map(|m| &m.id));
            let known = *at.entry(key).or_insert_with(|| {
                all.push((account, model, 0));
                all.len() - 1
            });
            all[known].2 += 1;
        }
    }
    // Those of one agent stand together, as in the composer.
    let order: Vec<_> = accounts.iter().map(|a| &a.engine).collect();
    all.sort_by_key(|(a, ..)| order.iter().position(|engine| **engine == a.engine));
    all
}

fn model<'a>(accounts: &'a [Account], seat: &Seat) -> Option<&'a bc_proto::Model> {
    let id = seat.model.as_ref()?;
    let fit = accounts.iter().filter(|a| seat.fits(a));
    fit.flat_map(|a| &a.models).find(|m| m.id == *id)
}

/// How much is used up, where the vendor says it.
fn used(account: &Account, now: Millis) -> String {
    if let Some(until) = account.limited_until.filter(|until| *until > now) {
        return format!("limit until {}", clock(until, now));
    }
    let long = account.quota.and_then(|q| q.long);
    let Some(used) = long.filter(|w| w.renews.is_none_or(|at| at > now)) else {
        return String::new();
    };
    let left = 100 - used.percent.min(100);
    match used.renews {
        Some(at) => format!("{left}% left, renews {}", clock(at, now)),
        None => format!("{left}% left"),
    }
}

impl SkillSettings {
    pub(super) fn new(store: Entity<Store>, scroll: ScrollHandle, cx: &mut Context<Self>) -> Self {
        let changed = cx.subscribe(&store, |_, _, event, cx| {
            if matches!(event, StoreEvent::Features | StoreEvent::Accounts) {
                cx.notify();
            }
        });
        Self {
            store,
            scroll,
            skill: Skill::Yamato,
            toggle: cx.focus_handle().tab_stop(true),
            lineup: None,
            open: None,
            name: None,
            reads: false,
            saving: None,
            error: None,
            _changed: changed,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.toggle.focus(window, cx);
    }

    fn setup(&self, cx: &App) -> Option<SkillSetup> {
        let all = self.store.read(cx).skills();
        all.iter().find(|s| s.skill == self.skill).cloned()
    }

    fn accounts(&self, cx: &App) -> Vec<Account> {
        self.store.read(cx).accounts().cloned().collect()
    }

    /// The line-up that shows.
    fn shown(&self, setup: &SkillSetup) -> Option<Lineup> {
        let shown = self.lineup.and_then(|id| setup.lineup(id));
        shown.or(setup.lineups.first()).cloned()
    }

    fn change(&mut self, change: impl FnOnce(&mut SkillSetup), cx: &mut Context<Self>) {
        let Some(mut setup) = self.setup(cx) else {
            return;
        };
        let before = setup.clone();
        change(&mut setup);
        self.error = None;
        cx.notify();
        if setup == before {
            return;
        }
        if let Err(why) = setup.check() {
            self.error = Some(why.message);
            return;
        }
        let answer = self
            .store
            .update(cx, |store, _| store.call(Call::SetSkill(setup)));
        self.saving = Some(cx.spawn(async move |this, cx| {
            let why = answer.await.err().map(|why| why.to_string());
            let _ = this.update(cx, |this, cx| {
                this.error = why;
                cx.notify();
            });
        }));
    }

    fn change_lineup(&mut self, id: u16, change: impl FnOnce(&mut Lineup), cx: &mut Context<Self>) {
        self.change(
            |setup| {
                if let Some(lineup) = setup.lineups.iter_mut().find(|l| l.id == id) {
                    change(lineup);
                }
            },
            cx,
        );
    }

    fn show(&mut self, id: u16, cx: &mut Context<Self>) {
        self.lineup = Some(id);
        self.open = None;
        self.name = None;
        self.error = None;
        cx.notify();
    }

    /// A copy of the one that shows, to change from there.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = self.setup(cx) else { return };
        let Some(from) = self.shown(&setup) else {
            return;
        };
        let id = setup.lineups.iter().map(|l| l.id).max().unwrap_or(0) + 1;
        let taken = |name: &str| setup.named(name).is_some();
        let name = (2..)
            .map(|n| format!("Line-up {n}"))
            .find(|name| !taken(name))
            .unwrap_or_default();
        self.change(
            |setup| {
                setup.lineups.push(Lineup {
                    id,
                    name: name.clone(),
                    ..from
                })
            },
            cx,
        );
        self.show(id, cx);
        self.rename(&name, window, cx);
    }

    fn rename(&mut self, now: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(now.to_owned())
                .placeholder("Name")
        });
        let events = cx.subscribe(&name, |s, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                s.error = None;
                cx.notify();
            }
        });
        // Typing replaces what is there.
        let select = cx.on_focus(&name.focus_handle(cx), window, |s, window, cx| {
            if let Some((_, events)) = &mut s.name {
                events.truncate(1);
                window.dispatch_action(Box::new(SelectAll), cx);
            }
        });
        name.update(cx, |name, cx| name.focus(window, cx));
        self.name = Some((name, vec![events, select]));
        cx.notify();
    }

    fn keep_name(&mut self, id: u16, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, _)) = &self.name else { return };
        let name = name.read(cx).value().trim().to_owned();
        self.change_lineup(id, |lineup| lineup.name = name, cx);
        if self.error.is_none() {
            self.name = None;
            self.focus(window, cx);
        }
    }

    fn remove(&mut self, id: u16, cx: &mut Context<Self>) {
        self.change(
            |setup| {
                if setup.lineups.len() > 1 {
                    setup.lineups.retain(|l| l.id != id);
                }
            },
            cx,
        );
        self.lineup = None;
        self.open = None;
        self.name = None;
    }

    /// The seat with another model keeps what that model also has.
    fn on_model(
        &self,
        stage: &Stage,
        was: Option<&Seat>,
        account: &Account,
        id: Option<&str>,
        accounts: &[Account],
    ) -> Seat {
        let mut seat = Seat {
            engine: account.engine.clone(),
            model: id.map(Into::into),
            effort: None,
            account: None,
        };
        let efforts = model(accounts, &seat).map_or(&[][..], |m| &m.efforts);
        let has = |effort: &str| efforts.iter().any(|e| e == effort);
        // The one who writes the code thinks a step less than those who plan and review.
        let best = &EFFORTS[usize::from(stage.id == "exec")..];
        seat.effort = was
            .and_then(|w| w.effort.clone())
            .filter(|e| has(e))
            .or_else(|| best.iter().find(|e| has(e)).map(|e| (*e).into()));
        if let Some(own) = was.and_then(|w| w.account) {
            let fixed = Seat {
                account: Some(own),
                ..seat.clone()
            };
            if accounts.iter().any(|a| fixed.fits(a)) {
                return fixed;
            }
        }
        seat
    }

    fn choices(
        &self,
        stage: &Stage,
        seat: Option<&Seat>,
        part: Part,
        cx: &App,
    ) -> Vec<Choice<Option<Seat>>> {
        let (accounts, now) = (self.accounts(cx), now());
        let store = self.store.read(cx);
        let choice = |value: Option<Seat>, symbol, label: String, detail: String, current| Choice {
            value,
            symbol,
            label: label.into(),
            detail: detail.into(),
            note: SharedString::default(),
            action: None,
            current,
            off: false,
        };
        let sign = |account: &Account| logo(account).map_or(Symbol::None, Symbol::Icon);
        match (part, seat) {
            (Part::Model, _) => {
                let without = stage.optional.then(|| {
                    let label = "Nobody".to_owned();
                    choice(
                        None,
                        Symbol::None,
                        label,
                        "leaves this stage out".into(),
                        seat.is_none(),
                    )
                });
                let all = models(&accounts)
                    .into_iter()
                    .map(|(account, model, count)| {
                        let id = model.map(|m| m.id.as_str());
                        let to = self.on_model(stage, seat, account, id, &accounts);
                        let is = seat.is_some_and(|s| s.engine == to.engine && s.model == to.model);
                        let label = model.map_or("Default model", |m| &m.name).to_owned();
                        let detail = match count {
                            1 => account.agent.clone(),
                            n => format!("{}, {n} accounts", account.agent),
                        };
                        choice(Some(to), sign(account), label, detail, is)
                    });
                without.into_iter().chain(all).collect()
            }
            (Part::Effort, Some(seat)) => {
                let efforts = model(&accounts, seat).map_or(&[][..], |m| &m.efforts);
                let to = |effort: Option<String>| {
                    let label = effort.clone().unwrap_or("Default".into());
                    let is = seat.effort == effort;
                    let seat = Seat {
                        effort,
                        ..seat.clone()
                    };
                    choice(Some(seat), Symbol::None, label, String::new(), is)
                };
                let all = efforts.iter().cloned().map(Some);
                std::iter::once(None).chain(all).map(to).collect()
            }
            (Part::Account, Some(seat)) => {
                let free = Seat {
                    account: None,
                    ..seat.clone()
                };
                let threads: Vec<Thread> = store.threads().cloned().collect();
                let turns = free.turns(&accounts, &threads, now);
                let first = choice(
                    Some(free.clone()),
                    Symbol::None,
                    "In turns".into(),
                    "the one whose quota renews first".into(),
                    seat.account.is_none(),
                );
                let rest = turns.into_iter().enumerate().map(|(at, account)| {
                    let to = Seat {
                        account: Some(account.id),
                        ..free.clone()
                    };
                    let is = seat.account == Some(account.id);
                    let label = store.label(account);
                    Choice {
                        note: if at == 0 { "next" } else { "" }.into(),
                        ..choice(Some(to), sign(account), label, used(account, now), is)
                    }
                });
                std::iter::once(first).chain(rest).collect()
            }
            (_, None) => vec![],
        }
    }

    fn pick(
        &mut self,
        lineup: &Lineup,
        stage: &'static Stage,
        part: Part,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choices = self.choices(stage, lineup.seats.get(stage.id), part, cx);
        let at = choices.iter().position(|c| c.current).unwrap_or_default();
        let title = match part {
            Part::Model => "Model",
            Part::Effort => "Effort",
            Part::Account => "Account",
        };
        let picker = cx.new(|cx| Picker::new(title, 560., choices, at, window, cx));
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        let id = lineup.id;
        let events = cx.subscribe_in(&picker, window, move |s, _, event, w, cx| {
            if let PickerEvent::Picked(seat) = event {
                let seat = seat.clone();
                s.change_lineup(
                    id,
                    |lineup| match seat {
                        Some(seat) => drop(lineup.seats.insert(stage.id.into(), seat)),
                        None => drop(lineup.seats.remove(stage.id)),
                    },
                    cx,
                );
            }
            s.close(w, cx);
        });
        let from = (self.open.as_ref()).map_or_else(|| self.scroll.offset(), |open| open.from);
        self.scroll.set_offset(Point::default());
        self.open = Some(Open {
            stage: stage.id,
            part,
            picker,
            from,
            _events: events,
        });
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.open.take() {
            self.scroll.set_offset(open.from);
        }
        self.focus(window, cx);
        cx.notify();
    }

    fn stage(
        &self,
        on: bool,
        lineup: &Lineup,
        stage: &'static Stage,
        accounts: &[Account],
        cx: &Context<Self>,
    ) -> Div {
        let p = cx.palette();
        let store = self.store.read(cx);
        let seat = lineup.seats.get(stage.id);
        let button = |part: Part, sign, label: String, strong: bool| {
            let to = lineup.clone();
            let name = format!("{} {part:?}", stage.id);
            let open = (self.open.as_ref()).is_some_and(|o| o.stage == stage.id && o.part == part);
            chip(SharedString::from(name.clone()), sign, label, strong, cx)
                .debug_selector(move || name)
                .max_w(px(240.))
                .when(open, |d| d.bg(p.selected))
                .on_click(cx.listener(move |s, _, w, cx| match open {
                    true => s.close(w, cx),
                    false => s.pick(&to, stage, part, w, cx),
                }))
        };
        let mut wrong = None;
        let chips: Vec<AnyElement> = match seat {
            None => vec![button(Part::Model, None, "Nobody".into(), false).into_any_element()],
            Some(seat) => {
                let fit: Vec<_> = accounts.iter().filter(|a| seat.fits(a)).collect();
                let found = model(accounts, seat);
                let label = found
                    .map(|m| m.name.clone())
                    .or(seat.model.clone())
                    .unwrap_or_else(|| "Default model".into());
                if fit.is_empty() {
                    wrong = Some(format!(
                        "No account in use has {label}. Choose another model."
                    ));
                }
                let exec = lineup.seats.get("exec").filter(|_| stage.optional);
                if exec.is_some_and(|e| e.engine == seat.engine && e.model == seat.model) {
                    wrong = Some("This model would review its own code.".into());
                }
                let who = match (seat.account, fit.as_slice()) {
                    (Some(_), [account, ..]) => store.label(account),
                    (None, [account]) => store.label(account),
                    (_, []) => "No account".into(),
                    (None, all) => format!("{} accounts in turns", all.len()),
                };
                let some = seat.effort.is_some() || found.is_some_and(|m| !m.efforts.is_empty());
                let effort = seat.effort.clone().unwrap_or("Default effort".into());
                let mut chips = vec![
                    button(Part::Model, logo_of(&seat.engine), label, true).into_any_element(),
                ];
                if some {
                    chips.push(button(Part::Effort, None, effort, false).into_any_element());
                }
                chips.push(button(Part::Account, None, who, false).into_any_element());
                chips
            }
        };
        let text = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap_x(px(8.))
            .child(div().medium().child(stage.name))
            .child(div().t12().text_color(p.text_2).child(stage.does));
        let open = self.open.as_ref().filter(|o| o.stage == stage.id);
        div()
            .border_t_1()
            .border_color(p.line)
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(text)
            .child(div().flex().flex_wrap().gap(px(6.)).children(chips))
            .children(wrong.map(|why| {
                div()
                    .t12()
                    .text_color(if on { p.fault } else { p.text_2 })
                    .debug_selector(|| why.clone())
                    .child(why)
            }))
            .children(open.map(|open| {
                div()
                    .p(px(4.))
                    .rounded(px(CONTROL))
                    .border_1()
                    .border_color(p.line)
                    .child(open.picker.clone())
            }))
    }

    fn lineups(
        &self,
        setup: &SkillSetup,
        shown: &Lineup,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = cx.palette();
        let tabs = setup.lineups.iter().map(|lineup| {
            let (id, on) = (lineup.id, lineup.id == shown.id);
            let name = lineup.name.clone();
            pill(("line-up", id as usize), on, cx)
                .debug_selector(move || format!("line-up {name} {on}"))
                .max_w(px(200.))
                .when(on, |d| d.bg(p.selected))
                .child(div().cut().child(lineup.name.clone()))
                .on_click(cx.listener(move |s, _, _, cx| s.show(id, cx)))
        });
        let small = |id: &'static str, label: &'static str| {
            button(id, label, Look::Ghost, cx)
                .debug_selector(move || id.into())
                .h(px(LOW))
                .px(px(6.))
        };
        let (id, name) = (shown.id, shown.name.clone());
        let first = setup.lineups.first().is_some_and(|l| l.id == id);
        let called = match first {
            true => format!("/{} uses this one.", setup.skill.id()),
            false => format!("/{} {} uses this one.", setup.skill.id(), slug(&shown.name)),
        };
        let line = match &self.name {
            Some((name, _)) => div()
                .key_context(context::RENAME)
                .on_action(cx.listener(move |s, _: &keys::Pick, w, cx| s.keep_name(id, w, cx)))
                .on_action(cx.listener(|s, _: &keys::Back, w, cx| {
                    s.name = None;
                    s.error = None;
                    s.focus(w, cx);
                    cx.notify();
                }))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    field(name.focus_handle(cx).is_focused(window), cx)
                        .debug_selector(|| "line-up name".into())
                        .flex_1()
                        .bg(p.display)
                        .px(px(8.))
                        .child(input(name, false, cx)),
                )
                .child(
                    small("keep name", "Keep name")
                        .on_click(cx.listener(move |s, _, w, cx| s.keep_name(id, w, cx))),
                ),
            None => div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(200.))
                        .t12()
                        .text_color(p.text_2)
                        .child(called),
                )
                .when(!first, |d| {
                    d.child(small("first line-up", "Make default").on_click(cx.listener(
                        move |s, _, _, cx| {
                            s.change(
                                |setup| {
                                    let at = setup.lineups.iter().position(|l| l.id == id);
                                    if let Some(at) = at {
                                        setup.lineups[..=at].rotate_right(1);
                                    }
                                },
                                cx,
                            )
                        },
                    )))
                })
                .child(
                    small("rename line-up", "Rename")
                        .on_click(cx.listener(move |s, _, w, cx| s.rename(&name, w, cx))),
                )
                .when(setup.lineups.len() > 1, |d| {
                    d.child(
                        small("delete line-up", "Delete")
                            .on_click(cx.listener(move |s, _, _, cx| s.remove(id, cx))),
                    )
                }),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .children(tabs)
                    .child(
                        small("add line-up", "New line-up")
                            .on_click(cx.listener(|s, _, w, cx| s.add(w, cx))),
                    ),
            )
            .child(line)
    }

    fn when(&self, setup: &SkillSetup, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let always = setup.always;
        let choices = [(false, "Only when I ask"), (true, "In every new thread")];
        let choices = choices.map(|(to, name)| {
            button(name, name, Look::Secondary, cx)
                .debug_selector(move || format!("{name} {}", to == always))
                .when(to == always, |d| d.bg(p.selected).text_color(p.text))
                .on_click(cx.listener(move |s, _, _, cx| s.change(|setup| setup.always = to, cx)))
        });
        let id = setup.skill.id();
        let text = match always {
            false => format!("Begin a message with /{id}, or ask for it by its name."),
            true => {
                "The agent passes on what you ask it to change and answers questions itself.".into()
            }
        };
        let text = format!("{text} The button beside the model changes that for one thread.");
        Settings::option("When it runs", text, div().children(choices), cx).px(px(0.))
    }
}

impl Render for SkillSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let page = div()
            .debug_selector(|| "skills".into())
            .flex()
            .flex_col()
            .gap(px(12.));
        let Some(setup) = self.setup(cx) else {
            return page.track_focus(&self.toggle);
        };
        let Some(shown) = self.shown(&setup) else {
            return page.track_focus(&self.toggle);
        };
        let accounts = self.accounts(cx);
        // The list has the page for itself, so that it never opens below what is in view.
        if let Some(open) = &self.open
            && let Some(stage) = setup.skill.stages().iter().find(|s| s.id == open.stage)
        {
            let stage = self.stage(setup.on, &shown, stage, &accounts, cx);
            return page.child(stage.border_0().px(px(10.)));
        }
        let (on, fill, name) = (setup.on, p.fill, setup.skill.name());
        let toggle = div()
            .id("skill")
            .debug_selector(move || format!("skill {name} {on}"))
            .focus_stop(cx)
            .track_focus(&self.toggle)
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(10.))
            .rounded(px(CONTROL))
            .hover(move |d| d.bg(fill))
            .child(check(usize::from(on), 1, cx))
            .child(icon("bc/yamato.svg", 16., p.text_2))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium().child(name))
                    .child(div().t12().text_color(p.text_2).child(setup.skill.about())),
            )
            .on_click(cx.listener(|s, _, w, cx| {
                s.toggle.focus(w, cx);
                s.change(|setup| setup.on = !setup.on, cx);
            }));
        let stages = setup.skill.stages().iter();
        let stages = stages.map(|stage| self.stage(on, &shown, stage, &accounts, cx));
        let heading = |text: &'static str| div().t12().bold().text_color(p.text_2).child(text);
        let reads = self.reads;
        let label = if reads { "Hide" } else { "Show" };
        let read = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .pt(px(10.))
            .child(
                div()
                    .child(div().medium().child("What your agent reads"))
                    .child(div().t12().text_color(p.text_2).child(
                        "Nothing is written into the folders of your accounts. Your agent reads this when the skill begins.",
                    )),
            )
            .child(
                button("reads", label, Look::Secondary, cx)
                    .debug_selector(|| "reads".into())
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.reads = !s.reads;
                        cx.notify();
                    })),
            );
        let text = reads.then(|| {
            div()
                .debug_selector(|| "guide".into())
                .p(px(10.))
                .rounded(px(CONTROL))
                .bg(p.display)
                .mono()
                .t12()
                .child(setup.guide(&shown, &accounts))
        });
        page.child(toggle).child(
            div()
                .px(px(10.))
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(12.))
                .child(self.when(&setup, cx))
                .child(heading("Who does it"))
                .child(self.lineups(&setup, &shown, window, cx))
                .children(self.error.clone().map(|why| {
                    div()
                        .text_color(p.fault)
                        .debug_selector(|| why.clone())
                        .child(why)
                }))
                .child(div().flex_none().children(stages))
                .child(
                    div()
                        .flex_none()
                        .border_t_1()
                        .border_color(p.line)
                        .child(read),
                )
                .children(text),
        )
    }
}
