//! Links inbox settings: Chrome bookmarks (default) or external command, interval, and Sync now.

use super::*;
use crate::format::{age, count, now};
use crate::theme::CONTROL;
use crate::widgets::{Spinner, button, field, input, waiting};
use bc_proto::{
    Call, DEFAULT_LINK_SYNC_MAX_ITEMS, LinkSyncConfig, LinkSyncSource, LinkSyncStatus, Reply,
};

const INTERVALS: &[(u32, &str)] = &[
    (0, "Manual only"),
    (15, "15 min"),
    (30, "30 min"),
    (60, "60 min"),
];

pub(super) struct LinkSettings {
    store: Entity<Store>,
    focus: FocusHandle,
    command: Entity<InputState>,
    max_items: Entity<InputState>,
    saved: Option<LinkSyncConfig>,
    draft: LinkSyncConfig,
    status: LinkSyncStatus,
    pending: Option<Task<()>>,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl LinkSettings {
    pub(super) fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let command =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. x-bookmarks --jsonl"));
        let max_items = cx.new(|cx| {
            InputState::new(window, cx).placeholder(DEFAULT_LINK_SYNC_MAX_ITEMS.to_string())
        });
        let mut subscriptions = vec![cx.subscribe(&store, |this, store, event, cx| {
            if matches!(event, crate::store::StoreEvent::Links) {
                this.status = store.read(cx).link_sync().clone();
                cx.notify();
            }
        })];
        for entity in [&command, &max_items] {
            subscriptions.push(
                cx.subscribe_in(entity, window, |this, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.save_fields(window, cx);
                    }
                }),
            );
        }
        Self {
            store,
            focus: cx.focus_handle().tab_stop(true),
            command,
            max_items,
            saved: None,
            draft: LinkSyncConfig::default(),
            status: LinkSyncStatus::default(),
            pending: None,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.load(window, cx);
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = self.store.update(cx, |s, _| s.call(Call::LinkSyncSettings));
        self.error = None;
        self.pending = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pending = None;
                match answer {
                    Ok(Reply::LinkSyncSettings { config, status }) => {
                        this.command.update(cx, |i, cx| {
                            i.set_value(config.command.clone(), window, cx);
                        });
                        this.max_items.update(cx, |i, cx| {
                            i.set_value(config.effective_max_items().to_string(), window, cx);
                        });
                        this.draft = config.clone();
                        this.saved = Some(config);
                        this.status = status;
                    }
                    Err(why) => this.error = Some(why.to_string()),
                    _ => this.error = Some("Could not load links settings.".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn read_draft(&self, cx: &App) -> LinkSyncConfig {
        let parsed_max = self
            .max_items
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|&n| n > 0)
            .unwrap_or(DEFAULT_LINK_SYNC_MAX_ITEMS)
            .min(500);
        LinkSyncConfig {
            source: self.draft.source,
            command: self.command.read(cx).value().trim().to_owned(),
            interval_minutes: self.draft.interval_minutes,
            max_items: parsed_max,
        }
    }

    fn save(&mut self, next: LinkSyncConfig, window: &mut Window, cx: &mut Context<Self>) {
        if self.saved.as_ref() == Some(&next) {
            return;
        }
        self.draft = next.clone();
        let answer = self
            .store
            .update(cx, |s, _| s.call(Call::ConfigureLinkSync(next.clone())));
        self.error = None;
        self.pending = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.pending = None;
                match answer {
                    Ok(Reply::Done) => this.saved = Some(next),
                    Err(why) => this.error = Some(why.to_string()),
                    _ => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saved.is_none() {
            return;
        }
        let next = self.read_draft(cx);
        self.save(next, window, cx);
    }

    fn choose_source(
        &mut self,
        source: LinkSyncSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.read_draft(cx);
        next.source = source;
        self.save(next, window, cx);
    }

    fn choose_interval(&mut self, minutes: u32, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.read_draft(cx);
        next.interval_minutes = minutes;
        self.save(next, window, cx);
    }

    fn sync_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.read_draft(cx);
        if self.saved.as_ref() != Some(&next) {
            self.save(next, window, cx);
        }
        self.error = None;
        let answer = self.store.update(cx, |s, _| s.call(Call::SyncLinks));
        cx.spawn(async move |this, cx| {
            if let Err(why) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(why.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

impl Render for LinkSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let form = div().w_full().min_w_0().flex().flex_col().gap(px(14.));
        if self.saved.is_none() {
            let form = form.track_focus(&self.focus);
            return match &self.error {
                Some(why) => form
                    .child(div().text_color(p.fault).child(why.clone()))
                    .child(
                        button("retry-links", "Try again", Look::Secondary, cx)
                            .on_click(cx.listener(|s, _, w, cx| s.load(w, cx))),
                    ),
                None => form.child(waiting("Loading links settings")),
            };
        }

        let source = self.draft.source;
        let interval = self.draft.interval_minutes;
        let fill = p.fill;

        let option_row = |id: &'static str,
                          title: &'static str,
                          desc: &'static str,
                          chosen: bool,
                          pick: LinkSyncSource| {
            div()
                .id(id)
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap(px(10.))
                .p(px(10.))
                .rounded(px(CONTROL))
                .border_1()
                .border_color(if chosen { p.focus } else { p.line })
                .bg(if chosen { p.fill } else { p.display })
                .hover(move |d| d.bg(fill))
                .cursor_pointer()
                .on_click(cx.listener(move |s, _, w, cx| s.choose_source(pick, w, cx)))
                .child(check(usize::from(chosen), 1, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().medium().child(title))
                        .child(div().t12().text_color(p.text_2).child(desc)),
                )
        };

        let sync_note = if self.status.syncing {
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .t12()
                    .text_color(p.text_2)
                    .child(Spinner)
                    .child("Syncing bookmarks…"),
            )
        } else if let Some(err) = self.error.as_deref().or(self.status.last_error.as_deref()) {
            Some(div().t12().text_color(p.fault).child(err.to_owned()))
        } else if let Some(at) = self.status.last_at {
            let when = age(now().saturating_sub(at));
            Some(div().t12().text_color(p.text_2).child(format!(
                "Last synced {when} ago ({} new).",
                count(self.status.last_added as u64)
            )))
        } else {
            None
        };

        form.track_focus(&self.focus)
            .child(
                div()
                    .t12()
                    .text_color(p.text_2)
                    .child("Android shares go straight into the inbox through the phone page. Choose how X bookmarks sync into the same inbox."),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().t12().bold().text_color(p.text_2).child("Bookmarks source"))
                    .child(option_row(
                        "link-src-browser",
                        "Chrome bookmarks (default)",
                        "Reads x.com/i/bookmarks via Chrome remote debugging using your existing Chrome session. Battlecruiser stores no X credentials.",
                        source == LinkSyncSource::Browser,
                        LinkSyncSource::Browser,
                    ))
                    .child(option_row(
                        "link-src-command",
                        "Shell command",
                        "Runs your own command (for example an X API pay-per-use script or Raindrop sync) that prints JSON lines or plain URLs to stdout.",
                        source == LinkSyncSource::Command,
                        LinkSyncSource::Command,
                    )),
            )
            .when(source == LinkSyncSource::Command, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(div().t12().medium().child("Sync command"))
                        .child(
                            field(self.command.focus_handle(cx).is_focused(window), cx)
                                .h(px(crate::theme::HEIGHT))
                                .px(px(8.))
                                .bg(p.display)
                                .flex()
                                .items_center()
                                .child(input(&self.command, false, cx).t13()),
                        )
                        .child(div().t12().text_color(p.text_3).child(
                            r#"Outputs JSON lines like {"url":"...","author":"@...","body":"...","links":["..."]} or one URL per line. Receives BATTLECRUISER_LINKS_MAX."#,
                        )),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().t12().bold().text_color(p.text_2).child("Auto-sync"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .children(INTERVALS.iter().map(|&(mins, label)| {
                                let chosen = interval == mins;
                                button(
                                    ("link-int", mins as usize),
                                    label,
                                    if chosen {
                                        Look::Primary
                                    } else {
                                        Look::Secondary
                                    },
                                    cx,
                                )
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.choose_interval(mins, w, cx);
                                }))
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().t12().text_color(p.text_2).child("Max items per sync"))
                    .child(
                        field(self.max_items.focus_handle(cx).is_focused(window), cx)
                            .w(px(80.))
                            .h(px(crate::theme::HEIGHT))
                            .px(px(8.))
                            .bg(p.display)
                            .flex()
                            .items_center()
                            .child(input(&self.max_items, false, cx).t13()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        button("settings-sync-now", "Sync now", Look::Primary, cx)
                            .when(self.status.syncing, |d| d.opacity(0.5))
                            .on_click(cx.listener(|s, _, w, cx| s.sync_now(w, cx))),
                    )
                    .children(sync_note),
            )
    }
}
