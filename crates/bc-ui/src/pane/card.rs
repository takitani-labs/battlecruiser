mod long;
mod view;

use super::{
    Pane, Showing,
    message::{MAX_TEXT, composing, join, too_long},
};
use crate::store::CallFailed;
use bc_proto::{Answer, Ask, AskId, Call, ErrorCode, OpenAsk, Place, Question, Reply};
use gpui::{Context, Focusable as _, ListState, Pixels, SharedString, Window, point, px};
use gpui_component::input::Rope;
use std::collections::BTreeSet;

#[derive(Default)]
struct Response {
    cursor: usize,
    marked: BTreeSet<usize>,
    own: SharedString,
}

impl Response {
    fn labels(&self, question: &Question) -> Vec<String> {
        let own = (!self.own.trim().is_empty()).then(|| self.own.to_string());
        if question.multi {
            self.marked
                .iter()
                .filter_map(|i| question.choices.get(*i))
                .map(|c| c.label.clone())
                .chain(own)
                .collect()
        } else if self.cursor == question.choices.len() {
            own.into_iter().collect()
        } else {
            question
                .choices
                .get(self.cursor)
                .map(|c| vec![c.label.clone()])
                .unwrap_or_default()
        }
    }

    fn toggle(&mut self) {
        if !self.marked.insert(self.cursor) {
            self.marked.remove(&self.cursor);
        }
    }
}

pub(super) struct Card {
    id: AskId,
    pub ask: Ask,
    count: usize,
    page: usize,
    responses: Vec<Response>,
    selection: Option<view::Selection>,
    long: Option<long::Long>,
}

impl Card {
    fn new(open: &OpenAsk, count: usize) -> Self {
        let mut ask = open.ask.clone();
        let responses = match &mut ask {
            Ask::Questions(q) => q.iter().map(|_| Response::default()).collect(),
            Ask::Approval {
                title,
                subject,
                reason,
            } => {
                for text in [title, subject, reason] {
                    *text = visible(text);
                }
                Vec::new()
            }
        };
        Self {
            id: open.id,
            long: long::Long::new(&ask),
            ask,
            count,
            page: 0,
            responses,
            selection: None,
        }
    }

    fn question(&self) -> Option<&Question> {
        match &self.ask {
            Ask::Questions(q) => q.get(self.page),
            Ask::Approval { .. } => None,
        }
    }

    fn typed(&self) -> String {
        self.left_out(&Answer::Deny)
    }

    /// The typed words that the answer does not hold.
    fn left_out(&self, answer: &Answer) -> String {
        let said = |question: usize, own: &str| match answer {
            Answer::Choices(all) => (all.get(question)).is_some_and(|a| a.iter().any(|s| s == own)),
            _ => false,
        };
        self.responses
            .iter()
            .map(|r| r.own.as_str())
            .enumerate()
            .filter(|(question, own)| !own.trim().is_empty() && !said(*question, own))
            .map(|(_, own)| own)
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn take_typed(&mut self) -> String {
        let typed = self.typed();
        for response in &mut self.responses {
            response.own = SharedString::default();
        }
        typed
    }

    pub(super) fn type_answer(&mut self, text: SharedString) {
        if let Some(q) = self.question() {
            let row = q.choices.len();
            if let Some(response) = self.responses.get_mut(self.page) {
                response.cursor = row;
                response.own = text;
            }
        }
    }

    fn choices(&self) -> Option<Answer> {
        let Ask::Questions(questions) = &self.ask else {
            return None;
        };
        let answers: Vec<_> = self
            .responses
            .iter()
            .zip(questions)
            .map(|(r, q)| r.labels(q))
            .collect();
        (!answers.is_empty() && answers.iter().all(|a| !a.is_empty()))
            .then_some(Answer::Choices(answers))
    }
}

/// What a person allows must read as it runs. Some characters do not show, look like a space or turn the order around.
fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let hidden = match c {
            // The last one belongs to ordinary emoji.
            ' ' | '\n' | '\t' | '\u{fe0f}' => false,
            // `Default_Ignorable_Code_Point` of Unicode, with U+2800 and U+FFF9 to U+FFFB.
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' => true,
            '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' => true,
            '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' => true,
            '\u{fe00}'..='\u{fe0e}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' => true,
            '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' => true,
            '\u{e0000}'..='\u{e0fff}' => true,
            c => c.is_control() || c.is_whitespace(),
        };
        if hidden {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

impl Pane {
    pub(super) fn card_mut(&mut self) -> Option<&mut Card> {
        let place = self.place()?;
        self.local.get_mut(&place)?.card.as_mut()
    }

    pub(super) fn sync_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((open, _)) = &self.open else { return };
        let Some(t) = open.read(cx).transcript() else {
            return;
        };
        let place = Place::Thread(open.read(cx).thread());
        let local = self.local.entry(place).or_default();
        local
            .answering
            .retain(|id| t.live.asks.iter().any(|a| a.id == *id));
        let asks = t
            .live
            .asks
            .iter()
            .filter(|ask| !local.answering.contains(&ask.id));
        let count = asks.clone().count();
        let oldest = asks.min_by_key(|ask| ask.id);
        if let Some(card) = &mut local.card
            && Some(card.id) == oldest.map(|a| a.id)
        {
            card.count = count;
            return;
        }
        let awaiting = std::mem::take(&mut self.awaiting);
        if oldest.is_none() && local.card.is_none() {
            if awaiting && self.field.focus_handle(cx).is_focused(window) {
                self.go_to_ask(window, cx);
            }
            return;
        }
        let old = local.card.take();
        local.card = oldest.map(|ask| Card::new(ask, count));
        if let Some(old) = old {
            self.return_text(place, &old.typed(), window, cx);
            if self.card_focus.contains_focused(window, cx) {
                self.focus_composer(window, cx);
            }
        }
        self.restore_answer(window, cx);
        if awaiting && self.field.focus_handle(cx).is_focused(window) {
            self.go_to_ask(window, cx);
        }
    }

    /// Only a draft outlives the window.
    pub(super) fn keep_answers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for place in self.local.keys().copied().collect::<Vec<_>>() {
            let local = self.local.entry(place).or_default();
            let typed = local.card.as_mut().map(Card::take_typed);
            self.return_text(place, &typed.unwrap_or_default(), window, cx);
        }
        self.restore_answer(window, cx);
    }

    pub(super) fn restore_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll = Default::default();
        let text = self
            .current()
            .and_then(|s| s.card.as_ref())
            .and_then(|c| c.responses.get(c.page))
            .map(|r| r.own.clone())
            .unwrap_or_default();
        self.forget_text(self.answer.clone(), window, cx);
        self.set_text(self.answer.clone(), &text, window, cx);
    }

    pub fn go_to_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if (self.checking_terminal || self.owner(cx).is_some_and(|o| o.prompt.is_some()))
            && let Some(terminal) = &self.terminal
            && !terminal.focus_handle(cx).is_focused(window)
        {
            self.menu = None;
            terminal.focus_handle(cx).focus(window, cx);
            return true;
        }
        if self.current().is_none_or(|s| s.card.is_none())
            || self.card_focus.contains_focused(window, cx)
        {
            return false;
        }
        self.menu = None;
        self.focus_card(window, cx);
        true
    }

    pub fn ask(&self) -> Option<AskId> {
        Some(self.current()?.card.as_ref()?.id)
    }

    /// Goes to the ask as soon as the thread that was just opened has loaded, unless the person types or
    /// goes elsewhere before that.
    pub fn await_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.awaiting = !self.go_to_ask(window, cx);
    }

    pub(super) fn move_to_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(place) = self.place() else {
            return false;
        };
        let own = |card: &&mut Card| card.question().is_some_and(|q| !q.choices_only);
        let Some(card) = self.card_mut().filter(own) else {
            return false;
        };
        let own = card
            .responses
            .get(card.page)
            .map(|r| r.own.clone())
            .unwrap_or_default();
        let tiles = self.local.get(&place).map_or(0, |l| l.draft.tiles.len());
        let text = bc_proto::retag(&self.field.read(cx).value(), &vec![None; tiles]);
        let mut marks = Vec::new();
        let mut words = String::new();
        let mut at = 0;
        let mut ranges: Vec<std::ops::Range<usize>> = bc_proto::tab_marks(&text)
            .map(|(range, _, _)| range)
            .chain(bc_proto::link_marks(&text).map(|(range, _, _)| range))
            .collect();
        ranges.sort_by_key(|r| r.start);
        for range in ranges {
            if range.start < at {
                continue;
            }
            words.push_str(&text[at..range.start]);
            at = range.end;
            if text[at..].starts_with(' ')
                && (words.is_empty() || words.ends_with(char::is_whitespace))
            {
                at += 1;
            }
            marks.push(&text[range]);
        }
        words.push_str(&text[at..]);
        if !marks.is_empty() {
            words.truncate(words.trim_end().len());
        }
        if !words.is_empty() {
            let combined = join(&own, &words);
            if let Some(card) = self.card_mut() {
                card.type_answer(combined.clone().into());
            }
            self.set_text(self.answer.clone(), &combined, window, cx);
            self.edit(place, Rope::from(marks.join(" ")), window, cx);
            self.restore_field(window, cx);
            let own = self.local.entry(place).or_default().leave_history();
            self.return_prompt(place, &own, window, cx);
        }
        let draft = &mut self.local.entry(place).or_default().draft;
        if !draft.tiles.is_empty() || !marks.is_empty() {
            draft.error = Some(super::message::ANSWER.into());
        }
        self.focus_answer(window, cx);
        cx.notify();
        true
    }

    /// Without choices there is only the field.
    fn focus_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.card_mut().and_then(|card| card.question());
        if question.is_some_and(|q| q.choices.is_empty()) {
            self.focus_answer(window, cx);
        } else {
            window.focus(&self.card_focus, cx);
        }
    }

    fn focus_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll.scroll_to_bottom();
        window.focus(&self.answer.focus_handle(cx), cx);
        self.restore_caret(self.answer.clone(), window, cx);
    }

    fn choose(&mut self, row: usize, mark: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.card_mut() else { return };
        let Some(question) = card.question() else {
            return;
        };
        let (len, multi) = (question.choices.len(), question.multi);
        let own = !question.choices_only;
        let Some(response) = card.responses.get_mut(card.page) else {
            return;
        };
        if row > len || (row == len && !own) {
            return;
        }
        response.cursor = row;
        if row == len {
            self.focus_answer(window, cx);
        } else {
            if mark && multi {
                response.toggle();
            }
            self.scroll.scroll_to_item(row + 1);
            window.focus(&self.card_focus, cx);
        }
        cx.notify();
    }

    /// An approval has no choices to move between. There it scrolls what is asked.
    fn move_cursor(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.card_mut() else { return };
        if let Some(r) = card.responses.get(card.page) {
            let row = r.cursor.saturating_add_signed(delta);
            self.choose(row, delta == 0, window, cx);
        } else {
            self.scroll_by(px(20. * delta as f32), cx);
        }
    }

    pub(super) fn long(&self) -> Option<&ListState> {
        let long = self.current()?.card.as_ref()?.long.as_ref()?;
        Some(&long.list)
    }

    fn scroll_by(&self, down: Pixels, cx: &mut Context<Self>) {
        if let Some(list) = self.long() {
            list.scroll_by(down);
        } else {
            let at = self.scroll.offset();
            self.scroll.set_offset(at - point(px(0.), down));
        }
        cx.notify();
    }

    fn scroll_page(&self, pages: f32, cx: &mut Context<Self>) {
        let seen = match self.long() {
            Some(list) => list.viewport_bounds(),
            None => self.scroll.bounds(),
        };
        self.scroll_by(seen.size.height * pages, cx);
    }

    fn scroll_to_end(&self, cx: &mut Context<Self>) {
        match self.long() {
            Some(list) => list.scroll_to_end(),
            None => self.scroll.scroll_to_bottom(),
        }
        cx.notify();
    }

    fn advance(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if composing(&self.answer, window, cx) {
            return;
        }
        let Some(card) = self.card_mut() else { return };
        let Some(q) = card.question() else { return };
        if back {
            card.page = card.page.saturating_sub(1);
        } else if card
            .responses
            .get(card.page)
            .is_none_or(|r| r.labels(q).is_empty())
        {
            return;
        } else if card.page + 1 < card.responses.len() {
            card.page += 1;
        } else if let Some(answer) = card.choices() {
            self.respond(answer, window, cx);
            return;
        }
        card.selection = None;
        self.restore_answer(window, cx);
        self.focus_card(window, cx);
        cx.notify();
    }

    fn approval(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .card_mut()
            .is_some_and(|c| matches!(c.ask, Ask::Approval { .. }))
        {
            self.respond(answer, window, cx);
        }
    }

    fn respond(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Showing::Thread(thread)) = self.showing else {
            return;
        };
        let place = Place::Thread(thread);
        let local = self.local.entry(place).or_default();
        if let Answer::Choices(answers) = &answer {
            let bytes = answers.iter().flatten().map(String::len).sum::<usize>();
            if bytes > MAX_TEXT {
                local.draft.error = Some(too_long(bytes));
                cx.notify();
                return;
            }
        }
        let Some(card) = local.card.take() else {
            return;
        };
        let ask = card.id;
        let left_out = card.left_out(&answer);
        local.answering.push(ask);
        self.focus_composer(window, cx);
        self.refresh(window, cx);
        let reply = self.call(
            Call::Answer {
                thread,
                ask,
                answer,
            },
            cx,
        );
        self.when_back(reply, window, cx, move |this, result, window, cx| {
            match result {
                Ok(Reply::Done) => {
                    this.return_text(place, &left_out, window, cx);
                    return;
                }
                Err(CallFailed::Refused(error)) if error.code == ErrorCode::Gone => {
                    this.return_text(place, &card.typed(), window, cx);
                }
                result => {
                    let local = this.local.entry(place).or_default();
                    local.answering.retain(|id| *id != ask);
                    let error = result.err().unwrap_or(CallFailed::Unanswered);
                    local.draft.error = Some(error.to_string());
                    if let Some(other) = local.card.replace(card) {
                        this.return_text(place, &other.typed(), window, cx);
                        if this.place() == Some(place)
                            && this.card_focus.contains_focused(window, cx)
                        {
                            this.focus_composer(window, cx);
                        }
                    }
                    if this.place() == Some(place) {
                        this.restore_answer(window, cx);
                    }
                }
            }
            if this.place() == Some(place) {
                this.refresh(window, cx);
            }
        });
    }
}
