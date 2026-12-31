//! Prompt anchors and quick navigation rail in the left margin of a conversation.

use super::Transcript;
use super::rows::{Key, Row};
use super::update::item;
use crate::format::{clock, count, counted, now};
use crate::shortcuts::{Command, key_of};
use crate::theme::{CONTROL, GUTTER, SMALL, Themed as _, column};
use crate::widgets::{Look, Type as _, action, icon, unless_covered};
use bc_proto::{Content, ItemId, Millis, PendingState, Prompt};
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, Entity, InteractiveElement as _,
    IntoElement, ListOffset, MouseButton, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, UniformListScrollHandle,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::scroll::Scrollbar;
use gpui_component::tooltip::Tooltip;
use std::ops::Range;
use std::sync::Arc;

/// Minimum left margin beside the centered conversation column for each rail mode.
const WIDE_MARGIN: f32 = 176.;
const COMPACT_MARGIN: f32 = 52.;
const MIN_VIEWPORT_HEIGHT: f32 = 120.;

const LABELED_LEFT: f32 = 14.;
const LABELED_MIN_WIDTH: f32 = 146.;
const LABELED_MAX_WIDTH: f32 = 224.;
const LABELED_GAP_TOTAL: f32 = 30.;
const COMPACT_LEFT: f32 = 12.;
const COMPACT_WIDTH: f32 = 32.;

const HEADER_HEIGHT: f32 = 24.;
const OLDER_HEIGHT: f32 = 24.;
const COMPACT_OLDER_HEIGHT: f32 = 22.;
const LABELED_ROW: f32 = 26.;
const COMPACT_ROW: f32 = 16.;

const LABEL_CHARS: usize = 96;
const TIP_CHARS: usize = 320;
const TIP_LINES: usize = 6;
/// Tolerance when deciding whether the top prompt is already aligned with the top of the viewport.
const TOP_SLOP: f32 = 8.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum RailMode {
    #[default]
    Hidden,
    Compact,
    Labeled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct RailLayout {
    mode: RailMode,
    width: f32,
    total_height: f32,
    list_height: f32,
    scrolls: bool,
    more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Anchor {
    pub key: Key,
    pub row_ix: usize,
    pub label: SharedString,
    pub at: Millis,
    pub pending: bool,
}

/// Separate view that owns its own snapshot so GPUI caches it across transcript scroll and streaming frames.
/// Never reads `Transcript` inside `render()`, otherwise GPUI would invalidate the cache on every transcript notify.
pub(super) struct PromptRailView {
    transcript: WeakEntity<Transcript>,
    anchors: Arc<[Anchor]>,
    active: Option<usize>,
    layout: RailLayout,
    scroll: UniformListScrollHandle,
}

pub(super) struct Rail {
    view: Entity<PromptRailView>,
    /// When `Pane` mounts the rail as a sibling of the cached transcript so transcript renders do not invalidate it.
    pub external: bool,
    /// Exact pane width supplied by `Shell` on each layout pass, avoiding a stale 1-frame lag after resizes.
    pub pane_width: Option<gpui::Pixels>,
    pub anchors: Vec<Anchor>,
    pub dirty: bool,
    pub active: Option<usize>,
    /// Explicit target of a click or shortcut jump, preserved across GPUI scroll clamping until the person scrolls.
    pub pinned: Option<Key>,
    pin_pending: bool,
    last_top: ListOffset,
    /// Pending `PreviousPrompt` waiting for an older page to prepend. `Some(id)` wants a prompt before `id`.
    seeking_older: Option<Option<ItemId>>,
    layout: RailLayout,
}

impl Rail {
    pub fn new(cx: &mut Context<Transcript>) -> Self {
        let transcript = cx.weak_entity();
        let view = cx.new(|_| PromptRailView {
            transcript,
            anchors: Arc::from([]),
            active: None,
            layout: RailLayout::default(),
            scroll: UniformListScrollHandle::new(),
        });
        Self {
            view,
            external: false,
            pane_width: None,
            anchors: vec![],
            dirty: false,
            active: None,
            pinned: None,
            pin_pending: false,
            last_top: ListOffset::default(),
            seeking_older: None,
            layout: RailLayout::default(),
        }
    }

    fn push_snapshot(&self, sync_anchors: bool, scroll_to_active: bool, cx: &mut App) {
        let anchors = sync_anchors.then(|| Arc::<[Anchor]>::from(self.anchors.as_slice()));
        let active = self.active;
        let layout = self.layout;
        self.view.update(cx, |this, cx| {
            if let Some(anchors) = anchors {
                this.anchors = anchors;
            }
            this.active = active;
            this.layout = layout;
            if scroll_to_active
                && let Some(ix) = active
                && layout.mode != RailMode::Hidden
            {
                this.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            }
            cx.notify();
        });
    }

    pub fn clear(&mut self, cx: &mut App) {
        let had = !self.anchors.is_empty() || self.layout.mode != RailMode::Hidden;
        self.anchors.clear();
        self.dirty = false;
        self.active = None;
        self.pinned = None;
        self.pin_pending = false;
        self.last_top = ListOffset::default();
        self.seeking_older = None;
        self.layout = RailLayout::default();
        if had {
            self.push_snapshot(true, false, cx);
        }
    }

    pub fn cancel_seek(&mut self) {
        self.seeking_older = None;
        self.pinned = None;
        self.pin_pending = false;
    }

    /// Updates cached anchor indices after `Transcript::rows` is spliced at `offset`.
    /// Tail-only streaming updates after the last anchor return immediately in O(1).
    pub fn note_replace(&mut self, offset: usize, old: &[Row], new: &[Row]) {
        let touches_prompt = old
            .iter()
            .chain(new.iter())
            .any(|row| is_anchor_key(row.key));
        if touches_prompt {
            self.dirty = true;
            return;
        }
        let delta = new.len() as isize - old.len() as isize;
        if delta == 0 || self.dirty {
            return;
        }
        if self.anchors.last().is_none_or(|last| last.row_ix < offset) {
            return;
        }
        let from = self.anchors.partition_point(|a| a.row_ix < offset);
        for anchor in &mut self.anchors[from..] {
            anchor.row_ix = (anchor.row_ix as isize + delta) as usize;
        }
    }
}

fn is_anchor_key(key: Key) -> bool {
    matches!(key, Key::Message(_, 0) | Key::Pending(_, 0))
}

fn anchor_label(prompt: &Prompt) -> SharedString {
    let text = &prompt.text;
    let end = text.floor_char_boundary(text.len().min(512));
    let sample = if end == text.len() {
        prompt.words()
    } else {
        Prompt {
            text: text[..end].into(),
            pictures: prompt.pictures.clone(),
        }
        .words()
    };
    let mut out = String::new();
    let mut chars = 0usize;
    let mut hit_limit = false;
    for word in sample.split_whitespace() {
        if !out.is_empty() {
            if chars + 1 >= LABEL_CHARS {
                hit_limit = true;
                break;
            }
            out.push(' ');
            chars += 1;
        }
        for c in word.chars() {
            if chars >= LABEL_CHARS {
                hit_limit = true;
                break;
            }
            out.push(c);
            chars += 1;
        }
        if hit_limit {
            break;
        }
    }
    let truncated = hit_limit || end < text.len();
    if out.is_empty() {
        if !prompt.pictures.is_empty() {
            return counted(prompt.pictures.len() as u64, "picture").into();
        }
        return "Prompt".into();
    }
    if truncated {
        out.push('…');
    }
    out.into()
}

fn anchor_preview(prompt: &Prompt) -> SharedString {
    let text = &prompt.text;
    let end = text.floor_char_boundary(text.len().min(2048));
    let mut preview = if end == text.len() {
        prompt.words()
    } else {
        Prompt {
            text: text[..end].into(),
            pictures: prompt.pictures.clone(),
        }
        .words()
    };
    let trimmed = preview.trim();
    if trimmed.len() != preview.len() {
        preview = trimmed.to_owned();
    }
    let line_cut = preview
        .match_indices('\n')
        .nth(TIP_LINES.saturating_sub(1))
        .map(|(at, _)| at);
    let char_cut = preview.char_indices().nth(TIP_CHARS).map(|(at, _)| at);
    let cut = match (line_cut, char_cut) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    if let Some(at) = cut {
        preview.truncate(at);
        preview = preview.trim_end().to_owned();
    }
    if end < text.len() || cut.is_some() {
        preview.push('…');
    }
    preview.into()
}

struct AnchorTip {
    meta: SharedString,
    pictures: Option<SharedString>,
    body: SharedString,
}

impl Transcript {
    pub(crate) fn set_external_rail(&mut self, external: bool) {
        self.rail.external = external;
    }

    pub(crate) fn set_pane_width(
        &mut self,
        width: gpui::Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.rail.pane_width == Some(width) {
            return;
        }
        self.rail.pane_width = Some(width);
        let next = self.rail_layout(Some(window), cx);
        if next != self.rail.layout {
            self.rail.layout = next;
            self.rail.push_snapshot(false, false, cx);
        }
    }

    pub(super) fn sync_anchors(&mut self, window: Option<&Window>, cx: &mut Context<Self>) {
        if !self.rail.dirty {
            return;
        }
        self.rail.dirty = false;
        self.rail.anchors.clear();
        if self.document {
            self.rail.active = None;
            self.rail.pinned = None;
            self.rail.push_snapshot(true, false, cx);
            return;
        }
        let transcript = self
            .conversation()
            .and_then(|open| open.read(cx).transcript());
        for (row_ix, row) in self.rows.iter().enumerate() {
            match row.key {
                Key::Message(id, 0) => {
                    let found = transcript.and_then(|t| item(&t.page, id));
                    let (label, at) = match found {
                        Some(item) if let Content::User(prompt) = &item.content => {
                            (anchor_label(prompt), item.at)
                        }
                        _ => (
                            anchor_label(&Prompt {
                                text: row.text().to_owned(),
                                pictures: vec![],
                            }),
                            0,
                        ),
                    };
                    self.rail.anchors.push(Anchor {
                        key: row.key,
                        row_ix,
                        label,
                        at,
                        pending: false,
                    });
                }
                Key::Pending(request, 0) => {
                    let found = transcript
                        .and_then(|t| t.live.pending.iter().find(|p| p.request == request));
                    let label = match found {
                        Some(pending) => anchor_label(&pending.prompt),
                        None => anchor_label(&Prompt {
                            text: row.text().to_owned(),
                            pictures: vec![],
                        }),
                    };
                    self.rail.anchors.push(Anchor {
                        key: row.key,
                        row_ix,
                        label,
                        at: 0,
                        pending: true,
                    });
                }
                _ => {}
            }
        }
        if let Some(pinned) = self.rail.pinned
            && !self.rail.anchors.iter().any(|a| a.key == pinned)
        {
            self.rail.pinned = None;
        }
        let next_active = self.compute_active_anchor();
        let active_changed = next_active != self.rail.active;
        self.rail.active = next_active;
        let next_layout = self.rail_layout(window, cx);
        let layout_changed = next_layout != self.rail.layout;
        self.rail.layout = next_layout;
        self.rail
            .push_snapshot(true, active_changed || layout_changed, cx);
    }

    pub(super) fn sync_rail_before_draw(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.sync_anchors(Some(window), cx);
        let top = self.list.logical_scroll_top();
        if !self.rail.pin_pending
            && (top.item_ix != self.rail.last_top.item_ix
                || top.offset_in_item != self.rail.last_top.offset_in_item)
        {
            self.rail.last_top = top;
            self.rail.pinned = None;
        }
        let next_active = self.compute_active_anchor();
        let active_changed = next_active != self.rail.active;
        self.rail.active = next_active;
        let next_layout = self.rail_layout(Some(window), cx);
        let layout_changed = next_layout != self.rail.layout;
        self.rail.layout = next_layout;
        if active_changed || layout_changed {
            self.rail
                .push_snapshot(false, active_changed || layout_changed, cx);
        }
    }

    fn compute_active_anchor(&self) -> Option<usize> {
        if self.rail.anchors.is_empty() {
            return None;
        }
        if let Some(pinned) = self.rail.pinned
            && let Some(pos) = self.rail.anchors.iter().position(|a| a.key == pinned)
        {
            return Some(pos);
        }
        if self.list.is_following_tail() {
            return self.rail.anchors.len().checked_sub(1);
        }
        let top_ix = self.list.logical_scroll_top().item_ix;
        let next = self.rail.anchors.partition_point(|a| a.row_ix <= top_ix);
        Some(next.saturating_sub(1))
    }

    fn can_load_older(&self, cx: &App) -> bool {
        self.conversation().is_some_and(|open| {
            let conv = open.read(cx);
            conv.missing().is_none() && conv.transcript().is_some_and(|t| t.page.more.is_some())
        })
    }

    fn rail_layout(&self, window: Option<&Window>, cx: &App) -> RailLayout {
        if self.document
            || self.inside.is_some()
            || self.rail.anchors.is_empty()
            || self.empty_outside(cx).is_some()
        {
            return RailLayout::default();
        }
        let bounds = self.list.viewport_bounds().size;
        let width = self
            .rail
            .pane_width
            .map(f32::from)
            .filter(|w| *w > 0.)
            .unwrap_or_else(|| {
                if !self.rail.external
                    && let Some(w) = window
                {
                    f32::from(w.viewport_size().width)
                } else {
                    f32::from(bounds.width)
                }
            });
        let left_margin = (width - column(cx)) / 2.;
        if left_margin < COMPACT_MARGIN {
            return RailLayout::default();
        }
        let height = if bounds.height > px(0.) {
            f32::from(bounds.height)
        } else if let Some(w) = window {
            (f32::from(w.viewport_size().height) - 220.).max(0.)
        } else {
            0.
        };
        if height < MIN_VIEWPORT_HEIGHT {
            return RailLayout::default();
        }
        let more = self.can_load_older(cx);
        let count = self.rail.anchors.len() as f32;
        if left_margin >= WIDE_MARGIN {
            let rail_w =
                (left_margin - LABELED_GAP_TOTAL).clamp(LABELED_MIN_WIDTH, LABELED_MAX_WIDTH);
            let overhead = HEADER_HEIGHT + if more { OLDER_HEIGHT } else { 0. };
            let max_list_h = height - 32. - overhead;
            if max_list_h < LABELED_ROW {
                return RailLayout::default();
            }
            let total = count * LABELED_ROW;
            let list_height = total.min(max_list_h).floor();
            RailLayout {
                mode: RailMode::Labeled,
                width: rail_w.floor(),
                total_height: overhead + list_height,
                list_height,
                scrolls: total > max_list_h,
                more,
            }
        } else {
            let overhead = if more { COMPACT_OLDER_HEIGHT } else { 0. };
            let max_list_h = height - 32. - overhead;
            if max_list_h < COMPACT_ROW {
                return RailLayout::default();
            }
            let total = count * COMPACT_ROW;
            let list_height = total.min(max_list_h).floor();
            RailLayout {
                mode: RailMode::Compact,
                width: COMPACT_WIDTH,
                total_height: overhead + list_height,
                list_height,
                scrolls: total > max_list_h,
                more,
            }
        }
    }

    pub(super) fn sync_rail_after_draw(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.rail.dirty {
            self.sync_anchors(Some(window), cx);
        }
        let top = self.list.logical_scroll_top();
        if std::mem::take(&mut self.rail.pin_pending) {
            self.rail.last_top = top;
        } else if top.item_ix != self.rail.last_top.item_ix
            || top.offset_in_item != self.rail.last_top.offset_in_item
        {
            self.rail.last_top = top;
            self.rail.pinned = None;
            self.rail.seeking_older = None;
        }
        let next_active = self.compute_active_anchor();
        let active_changed = next_active != self.rail.active;
        self.rail.active = next_active;
        let next_layout = self.rail_layout(Some(window), cx);
        let layout_changed = next_layout != self.rail.layout;
        self.rail.layout = next_layout;
        if active_changed || layout_changed {
            self.rail
                .push_snapshot(false, active_changed || layout_changed, cx);
        }
        if layout_changed && !self.rail.external {
            cx.notify();
        }
    }

    pub(super) fn jump_to_anchor(&mut self, key: Key, cx: &mut Context<Self>) {
        self.sync_anchors(None, cx);
        self.seeking = None;
        self.rail.seeking_older = None;
        let Some(item_ix) = self.index(key) else {
            return;
        };
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(0.),
        });
        self.cursor = Some(key);
        self.rail.pinned = Some(key);
        self.rail.pin_pending = true;
        if let Some(pos) = self.rail.anchors.iter().position(|a| a.key == key) {
            self.rail.active = Some(pos);
        }
        self.rail.push_snapshot(false, true, cx);
        cx.notify();
    }

    /// Jumps to the previous (`next == false`) or next (`next == true`) prompt in the conversation.
    pub fn step_prompt(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.document {
            return;
        }
        self.sync_anchors(None, cx);
        self.seeking = None;
        self.rail.seeking_older = None;

        if self.rail.anchors.is_empty() {
            if !next {
                self.load_older_for_prompt(None, cx);
            }
            return;
        }

        let top = self.list.logical_scroll_top();

        if let Some(pinned) = self.rail.pinned
            && let Some(pos) = self.rail.anchors.iter().position(|a| a.key == pinned)
        {
            if next {
                if let Some(target) = self.rail.anchors.get(pos + 1).map(|a| a.key) {
                    self.jump_to_anchor(target, cx);
                } else {
                    self.go_to_end(cx);
                }
            } else if let Some(prev) = pos.checked_sub(1) {
                let target = self.rail.anchors[prev].key;
                self.jump_to_anchor(target, cx);
            } else {
                let first = self.rail.anchors[0].key.item();
                self.load_older_for_prompt(first, cx);
            }
            return;
        }

        if next {
            if self.list.is_following_tail() {
                return;
            }
            let target = self
                .rail
                .anchors
                .iter()
                .find(|a| a.row_ix > top.item_ix)
                .map(|a| a.key);
            if let Some(key) = target {
                self.jump_to_anchor(key, cx);
            } else {
                self.go_to_end(cx);
            }
        } else {
            let target = self
                .rail
                .anchors
                .iter()
                .rev()
                .find(|a| {
                    a.row_ix < top.item_ix
                        || (a.row_ix == top.item_ix && top.offset_in_item > px(TOP_SLOP))
                })
                .map(|a| a.key);
            if let Some(key) = target {
                self.jump_to_anchor(key, cx);
            } else {
                let first = self.rail.anchors[0].key.item();
                self.load_older_for_prompt(first, cx);
            }
        }
    }

    fn load_older_for_prompt(&mut self, before: Option<ItemId>, cx: &mut Context<Self>) {
        if !self.can_load_older(cx) {
            return;
        }
        self.rail.seeking_older = Some(before);
        if let Some(open) = self.conversation().cloned() {
            open.update(cx, |open, cx| open.load_older(cx));
        }
    }

    pub(super) fn finish_seeking_older_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(before) = self.rail.seeking_older else {
            return;
        };
        self.sync_anchors(None, cx);
        let found = self
            .rail
            .anchors
            .iter()
            .rev()
            .find(|a| match (before, a.key.item()) {
                (Some(limit), Some(id)) => id < limit,
                (None, _) => true,
                _ => false,
            })
            .map(|a| a.key);
        if let Some(key) = found {
            self.jump_to_anchor(key, cx);
        } else if self.can_load_older(cx) {
            self.rail.last_top = self.list.logical_scroll_top();
            if let Some(open) = self.conversation().cloned() {
                open.update(cx, |open, cx| open.load_older(cx));
            }
        } else {
            self.rail.seeking_older = None;
        }
    }

    fn anchor_tip(
        &self,
        key: Key,
        ix: usize,
        total: usize,
        more: bool,
        cx: &App,
    ) -> Option<AnchorTip> {
        let transcript = self.conversation()?.read(cx).transcript()?;
        let (prompt, at, pending_state) = match key {
            Key::Message(id, 0) => {
                let found = item(&transcript.page, id)?;
                let Content::User(prompt) = &found.content else {
                    return None;
                };
                (prompt, found.at, None)
            }
            Key::Pending(request, 0) => {
                let pending = transcript
                    .live
                    .pending
                    .iter()
                    .find(|p| p.request == request)?;
                (&pending.prompt, 0, Some(pending.state))
            }
            _ => return None,
        };
        let mut parts = Vec::with_capacity(2);
        if more {
            parts.push(format!("#{}", count((ix + 1) as u64)));
        } else {
            parts.push(format!(
                "#{} of {}",
                count((ix + 1) as u64),
                count(total as u64)
            ));
        }
        if let Some(state) = pending_state {
            parts.push(
                match state {
                    PendingState::Waiting => "Waiting to be read",
                    PendingState::NotSent => "Not sent",
                    PendingState::Unsure => "May not have been sent",
                }
                .to_owned(),
            );
        } else if at != 0 {
            parts.push(clock(at, now()));
        }
        let pictures = (!prompt.pictures.is_empty())
            .then(|| SharedString::from(counted(prompt.pictures.len() as u64, "picture")));
        Some(AnchorTip {
            meta: parts.join(" · ").into(),
            pictures,
            body: anchor_preview(prompt),
        })
    }

    /// Cached overlay element that hosts the left-margin prompt rail without invalidating on transcript repaints.
    pub(crate) fn rail_overlay(&self) -> AnyElement {
        let style = StyleRefinement::default().absolute().inset_0();
        let view = AnyView::from(self.rail.view.clone());
        #[cfg(not(test))]
        return view.cached(style).into_any_element();
        #[cfg(test)]
        {
            let mut wrap = div().child(view);
            *wrap.style() = style;
            wrap.into_any_element()
        }
    }

    pub(super) fn inline_rail(&self) -> Option<AnyElement> {
        (!self.rail.external).then(|| self.rail_overlay())
    }
}

impl PromptRailView {
    fn anchor_tooltip(
        &self,
        key: Key,
        ix: usize,
        total: usize,
        more: bool,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let view = self.transcript.clone();
        unless_covered(move |window, cx| {
            let view = view.clone();
            Tooltip::element(move |_, cx| {
                let p = cx.palette();
                let tip = view
                    .read_with(cx, |this, cx| this.anchor_tip(key, ix, total, more, cx))
                    .ok()
                    .flatten();
                let Some(tip) = tip else {
                    return div();
                };
                div()
                    .debug_selector(move || format!("rail tip {ix}"))
                    .max_w(px(320.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .t12()
                            .figures()
                            .text_color(p.text_3)
                            .child(tip.meta)
                            .when_some(tip.pictures, |d, pics| d.child(pics)),
                    )
                    .when(!tip.body.is_empty(), |d| {
                        d.child(div().t12().text_color(p.text).child(tip.body))
                    })
            })
            .build(window, cx)
        })
    }

    fn labeled_row(&self, ix: usize, scrolls: bool, more: bool, cx: &Context<Self>) -> Option<Div> {
        let anchor = self.anchors.get(ix)?;
        let p = cx.palette();
        let active = self.active == Some(ix);
        let key = anchor.key;
        let total = self.anchors.len();
        let transcript = self.transcript.clone();
        let spine_color = if active { p.focus } else { p.line };
        let spine_hover = p.text_2;
        let fill = p.fill;
        let ink = p.text;
        let group: SharedString = format!("rail-anchor-{ix}").into();
        let label = div()
            .flex_1()
            .min_w_0()
            .h(px(LABELED_ROW - 4.))
            .ml(px(6.))
            .px(px(6.))
            .rounded(px(SMALL))
            .flex()
            .items_center()
            .gap(px(6.))
            .group_hover(group.clone(), move |s| s.bg(fill))
            .when(anchor.pending, |d| {
                d.child(div().flex_none().size(px(5.)).rounded_full().bg(p.strong))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .cut()
                    .t12()
                    .when(active, |d| d.medium().text_color(ink))
                    .when(!active, |d| {
                        d.text_color(p.text_3)
                            .group_hover(group.clone(), move |s| s.text_color(ink))
                    })
                    .child(anchor.label.clone()),
            );
        Some(
            div()
                .w_full()
                .h(px(LABELED_ROW))
                .pr(px(if scrolls { 10. } else { 0. }))
                .flex()
                .items_center()
                .child(
                    div()
                        .id(("rail-anchor", ix))
                        .group(group.clone())
                        .debug_selector(move || {
                            if active {
                                format!("rail anchor {ix} active")
                            } else {
                                format!("rail anchor {ix}")
                            }
                        })
                        .cursor_pointer()
                        .size_full()
                        .flex()
                        .items_center()
                        .on_any_mouse_down(|_, window, _| window.prevent_default())
                        .on_click(move |_, _, cx| {
                            let _ = transcript.update(cx, |this, cx| this.jump_to_anchor(key, cx));
                        })
                        .tooltip(self.anchor_tooltip(key, ix, total, more))
                        .child(
                            div()
                                .flex_none()
                                .w(px(2.))
                                .h_full()
                                .bg(spine_color)
                                .when(!active, |d| {
                                    d.group_hover(group, move |s| s.bg(spine_hover))
                                }),
                        )
                        .child(label),
                ),
        )
    }

    fn compact_row(&self, ix: usize, more: bool, cx: &Context<Self>) -> Option<Div> {
        let anchor = self.anchors.get(ix)?;
        let p = cx.palette();
        let active = self.active == Some(ix);
        let key = anchor.key;
        let total = self.anchors.len();
        let transcript = self.transcript.clone();
        let group: SharedString = format!("rail-tick-{ix}").into();
        let bar_color = if active {
            p.focus
        } else if anchor.pending {
            p.strong
        } else {
            p.edge
        };
        let hover_color = p.text;
        let bar = div()
            .rounded_full()
            .bg(bar_color)
            .when(active, |d| d.w(px(22.)).h(px(3.)))
            .when(!active, |d| {
                d.w(px(12.))
                    .h(px(2.))
                    .group_hover(group.clone(), move |s| s.w(px(20.)).bg(hover_color))
            });
        Some(
            div()
                .w_full()
                .h(px(COMPACT_ROW))
                .flex()
                .items_center()
                .child(
                    div()
                        .id(("rail-tick", ix))
                        .group(group)
                        .debug_selector(move || {
                            if active {
                                format!("rail anchor {ix} active")
                            } else {
                                format!("rail anchor {ix}")
                            }
                        })
                        .cursor_pointer()
                        .size_full()
                        .flex()
                        .items_center()
                        .on_any_mouse_down(|_, window, _| window.prevent_default())
                        .on_click(move |_, _, cx| {
                            let _ = transcript.update(cx, |this, cx| this.jump_to_anchor(key, cx));
                        })
                        .tooltip(self.anchor_tooltip(key, ix, total, more))
                        .child(bar),
                ),
        )
    }
}

impl Render for PromptRailView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = self.layout;
        let count_len = self.anchors.len();
        if layout.mode == RailMode::Hidden || count_len == 0 {
            return div().size_0().into_any_element();
        }
        let p = cx.palette();
        let more = layout.more;
        let fill = p.fill;
        let ink = p.text;

        match layout.mode {
            RailMode::Hidden => div().size_0().into_any_element(),
            RailMode::Labeled => {
                let total_label = if more {
                    format!("{}+", count(count_len as u64))
                } else {
                    count(count_len as u64)
                };
                let prev_t = self.transcript.clone();
                let next_t = self.transcript.clone();
                let older_t = self.transcript.clone();
                let header = div()
                    .h(px(HEADER_HEIGHT))
                    .pb(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().t12().medium().text_color(p.text_3).child("Prompts"))
                    .child(
                        div()
                            .t12()
                            .figures()
                            .text_color(p.text_3)
                            .child(total_label),
                    )
                    .child(div().flex_1())
                    .child(
                        action("rail-prev", Look::Ghost, cx)
                            .debug_selector(|| "rail prev prompt".into())
                            .size(px(20.))
                            .px(px(0.))
                            .child(icon("icons/chevron-up.svg", 13., p.text_3))
                            .tooltip(unless_covered(|w, cx| {
                                let key = key_of(Command::PreviousPrompt, cx);
                                Tooltip::new(format!("Previous prompt ({key})")).build(w, cx)
                            }))
                            .on_click(move |_, _, cx| {
                                let _ = prev_t.update(cx, |this, cx| this.step_prompt(false, cx));
                            }),
                    )
                    .child(
                        action("rail-next", Look::Ghost, cx)
                            .debug_selector(|| "rail next prompt".into())
                            .size(px(20.))
                            .px(px(0.))
                            .child(icon("icons/chevron-down.svg", 13., p.text_3))
                            .tooltip(unless_covered(|w, cx| {
                                let key = key_of(Command::NextPrompt, cx);
                                Tooltip::new(format!("Next prompt ({key})")).build(w, cx)
                            }))
                            .on_click(move |_, _, cx| {
                                let _ = next_t.update(cx, |this, cx| this.step_prompt(true, cx));
                            }),
                    );

                let older = more.then(|| {
                    div()
                        .id("rail-load-older")
                        .debug_selector(|| "rail load older".into())
                        .h(px(OLDER_HEIGHT))
                        .px(px(6.))
                        .rounded(px(SMALL))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .t12()
                        .text_color(p.text_3)
                        .hover(move |s| s.bg(fill).text_color(ink))
                        .on_any_mouse_down(|_, window, _| window.prevent_default())
                        .on_click(move |_, _, cx| {
                            let _ = older_t.update(cx, |this, cx| {
                                if let Some(open) = this.conversation().cloned() {
                                    open.update(cx, |open, cx| open.load_older(cx));
                                }
                            });
                        })
                        .child(icon("icons/chevron-up.svg", 12., p.text_3))
                        .child("Older prompts…")
                });

                let scrolls = layout.scrolls;
                let list = uniform_list(
                    "prompt-rail-labeled",
                    count_len,
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|ix| this.labeled_row(ix, scrolls, more, cx))
                            .collect()
                    }),
                )
                .size_full()
                .track_scroll(&self.scroll);

                let body = div()
                    .relative()
                    .w_full()
                    .h(px(layout.list_height))
                    .overflow_hidden()
                    .child(list)
                    .when(scrolls, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .child(Scrollbar::vertical(&self.scroll)),
                        )
                    });

                div()
                    .id("prompt-rail-labeled-wrap")
                    .debug_selector(|| "prompt rail labeled".into())
                    .absolute()
                    .top(px(GUTTER))
                    .left(px(LABELED_LEFT))
                    .w(px(layout.width))
                    .h(px(layout.total_height))
                    .flex()
                    .flex_col()
                    .block_mouse_except_scroll()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_mouse_down(MouseButton::Right, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(header)
                    .children(older)
                    .child(body)
                    .into_any_element()
            }
            RailMode::Compact => {
                let older_t = self.transcript.clone();
                let older = more.then(|| {
                    div()
                        .id("rail-load-older-compact")
                        .debug_selector(|| "rail load older".into())
                        .w(px(24.))
                        .h(px(COMPACT_OLDER_HEIGHT))
                        .rounded(px(CONTROL))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(move |s| s.bg(fill))
                        .tooltip(unless_covered(|w, cx| {
                            Tooltip::new("Load older prompts").build(w, cx)
                        }))
                        .on_any_mouse_down(|_, window, _| window.prevent_default())
                        .on_click(move |_, _, cx| {
                            let _ = older_t.update(cx, |this, cx| {
                                if let Some(open) = this.conversation().cloned() {
                                    open.update(cx, |open, cx| open.load_older(cx));
                                }
                            });
                        })
                        .child(icon("icons/chevron-up.svg", 12., p.text_3))
                });

                let list = uniform_list(
                    "prompt-rail-compact",
                    count_len,
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|ix| this.compact_row(ix, more, cx))
                            .collect()
                    }),
                )
                .size_full()
                .track_scroll(&self.scroll);

                let body = div()
                    .relative()
                    .w_full()
                    .h(px(layout.list_height))
                    .overflow_hidden()
                    .child(list);

                div()
                    .id("prompt-rail-compact-wrap")
                    .debug_selector(|| "prompt rail compact".into())
                    .absolute()
                    .top(px(GUTTER))
                    .left(px(COMPACT_LEFT))
                    .w(px(layout.width))
                    .h(px(layout.total_height))
                    .flex()
                    .flex_col()
                    .block_mouse_except_scroll()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_mouse_down(MouseButton::Right, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .children(older)
                    .child(body)
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
impl Transcript {
    pub(crate) fn rail_anchors(&self) -> usize {
        self.rail.anchors.len()
    }

    pub(crate) fn rail_active(&self) -> Option<usize> {
        self.rail.active
    }

    pub(crate) fn rail_label(&self, ix: usize) -> Option<&str> {
        self.rail.anchors.get(ix).map(|a| a.label.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_prompts_keep_full_label_prefix_instead_of_stopping_at_first_word() {
        let long = format!(
            "Check the prices on café menu 238.{}",
            "\nCompare every line with last week's specials.".repeat(100)
        );
        let label = anchor_label(&Prompt::from(long));
        assert!(label.starts_with("Check the prices on café menu 238. Compare every"));
        assert!(label.ends_with('…'));
        assert!(label.chars().count() <= LABEL_CHARS + 1);
    }
}
