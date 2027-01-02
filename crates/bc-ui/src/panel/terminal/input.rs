//! Keys, text, the clipboard and the pointer.

use super::select::{Selection, Touch, Unit, text};
use super::{State, Terminal};
use crate::clipboard;
use crate::keys::{self, CopyText, EndShell, PasteText, context, in_part};
use crate::theme::code_line;
use crate::widgets::open_menu;
use bc_proto::MAX_CALL_BYTES;
use bc_proto::terminal::{Call, Input, Key, Mods};
use gpui::{
    Bounds, ClipboardItem, Context, EntityInputHandler, KeyDownEvent, Keystroke, MouseDownEvent,
    Pixels, Point, ScrollWheelEvent, Subscription, UTF16Selection, Window, px,
};
use gpui_component::native_menu::NativeMenu;
use std::ops::Range;
use std::time::Duration;

/// Escaped in JSON a character can become six.
const MOST: usize = MAX_CALL_BYTES / 8;
/// What GPUI makes of one turn of a wheel, in lines.
const TURN: f32 = 3.;
/// How often it scrolls while a selection is pulled over the edge.
const PULL: Duration = Duration::from_millis(50);

/// `None` for what is text, which comes by way of the input method, and for what stays with the window.
fn input(stroke: &Keystroke) -> Option<Input> {
    let held = stroke.modifiers;
    let mods = Mods {
        shift: held.shift,
        alt: held.alt,
        ctrl: held.control,
    };
    let mut chars = stroke.key.chars();
    let only = chars.next().filter(|_| chars.next().is_none());
    let number = stroke.key.strip_prefix('f').and_then(|n| n.parse().ok());
    let number = number.filter(|n| (1..=12).contains(n));
    let key = match stroke.key.as_str() {
        _ if held.platform => return None,
        "enter" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "escape" => Key::Escape,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "insert" => Key::Insert,
        "delete" => Key::Delete,
        "space" if held.control || held.alt => Key::Char(' '),
        _ if number.is_some() => Key::F(number?),
        _ if held.control && held.shift && only.is_some_and(char::is_alphabetic) => return None,
        _ if held.control => Key::Char(only?),
        _ if held.alt => {
            // As the layout has it, with Shift in it.
            let typed = stroke.key_char.as_ref().and_then(|typed| {
                let mut chars = typed.chars();
                chars.next().filter(|_| chars.next().is_none())
            });
            Key::Char(typed.or(only)?)
        }
        _ => return None,
    };
    Some(Input::Key { key, mods })
}

fn is_text(stroke: &Keystroke) -> bool {
    let held = stroke.modifiers;
    stroke.key_char.is_some() && !held.control && !held.alt && !held.platform
}

impl Terminal {
    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stroke = &event.keystroke;
        // The button below has its own.
        if !self.is_live() || !self.focus.is_focused(window) {
            // The window would write it to the agent. It was meant for a shell.
            if is_text(stroke) {
                cx.stop_propagation();
            }
        } else if let Some(input) = input(stroke) {
            cx.stop_propagation();
            if let Input::Key { key, mods } = input
                && mods == Mods::default()
                && matches!(
                    key,
                    Key::Enter | Key::Escape | Key::Up | Key::Down | Key::Left | Key::Right
                )
                && self.dialog_key(key, cx)
            {
                return;
            }
            self.send(input, cx);
        }
    }

    /// Whoever types looks at the end.
    fn send(&mut self, input: Input, cx: &mut Context<Self>) {
        self.keep(cx);
        if self.selection.take().is_some() || !self.place.get().is_at_end() {
            self.place.change(|place| place.go_to_end());
            cx.notify();
        }
        // Another window may have given it its own size.
        let size = self.screen.frame.size;
        if self.state == State::Up && self.cells.is_some_and(|cells| cells.size != size) {
            self.resize(cx);
        }
        self.tell(input, cx);
    }

    pub(super) fn paste(&mut self, _: &PasteText, _: &mut Window, cx: &mut Context<Self>) {
        if !self.is_live() || keys::held(cx) {
            return;
        }
        match clipboard::text(cx) {
            Some(text) if text.len() > MOST => {
                self.say(Some("The copied text is too long to paste.".into()), cx)
            }
            Some(text) => self.send(Input::Paste(text), cx),
            None => self.say(Some("No text is copied.".into()), cx),
        }
    }

    pub(super) fn copy(&mut self, _: &CopyText, _: &mut Window, cx: &mut Context<Self>) {
        let Some(range) = self.selection.as_ref().map(|all| all.range.clone()) else {
            return self.say(Some("Nothing is selected.".into()), cx);
        };
        let place = self.place.get();
        let row = |line| match line < place.top {
            true => self.past.known(line),
            false => self.row(line),
        };
        let lines = range.start.line..=range.end.line;
        let rows: Option<Vec<_>> = lines.map(|line| Some((line, row(line)?))).collect();
        let Some(rows) = rows else {
            return self.copy_lines(range, cx);
        };
        let text = text(&range, rows.into_iter());
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn end(&mut self, _: &EndShell, _: &mut Window, cx: &mut Context<Self>) {
        if self.instance.is_some() || self.state != State::Up || keys::held(cx) {
            return;
        }
        let runs = self.store.read(cx).runs_program(self.id);
        if self.asked.take().is_none() && runs {
            self.asked = Some(Self::until_another_key(cx));
            return cx.notify();
        }
        self.say(Some("Ending the shell.".into()), cx);
        drop(self.call(Call::End, cx));
    }

    /// Nobody asks for the end any more.
    pub(super) fn keep(&mut self, cx: &mut Context<Self>) {
        if self.asked.take().is_some() {
            cx.notify();
        }
    }

    fn until_another_key(cx: &mut Context<Self>) -> Subscription {
        let this = cx.weak_entity();
        cx.intercept_keystrokes(move |event, window, cx| {
            let ends = match event.keystroke.unparse().as_str() {
                "ctrl-shift-q" => true,
                // They press the button when it has the focus.
                "enter" | "space" => {
                    in_part(window, context::SCREEN) && in_part(window, context::BUTTON)
                }
                _ => false,
            };
            if !ends {
                let _ = this.update(cx, |this, cx| this.keep(cx));
            }
        })
    }

    /// `pages` is negative for what was before.
    pub(super) fn turn(&mut self, pages: i64, cx: &mut Context<Self>) {
        let up = pages < 0;
        if self.is_live() && self.screen.frame.alternate {
            let key = if up { Key::PageUp } else { Key::PageDown };
            let mods = Mods {
                shift: true,
                ..Mods::default()
            };
            return self.send(Input::Key { key, mods }, cx);
        }
        let page = self.place.get().height.saturating_sub(1).max(1);
        self.scroll(pages * page as i64, cx);
    }

    fn scroll(&mut self, lines: i64, cx: &mut Context<Self>) {
        let before = self.place.get();
        self.place.change(|place| place.scroll(lines));
        if self.place.get() != before {
            cx.notify();
        }
    }

    pub(super) fn wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cell = self.cell(event.position).filter(|_| self.is_live());
        let mouse = self.screen.frame.mouse && cell.is_some();
        let each = if mouse { TURN } else { 1. };
        let turned =
            self.wheel + f32::from(event.delta.pixel_delta(px(code_line())).y) / code_line();
        let lines = (turned / each).trunc();
        self.wheel = turned - lines * each;
        if lines == 0. {
            return;
        }
        if let Some((column, row)) = cell.filter(|_| mouse || self.screen.frame.alternate) {
            let input = Input::Wheel {
                up: lines > 0.,
                lines: lines.abs() as u16,
                column,
                row,
            };
            return self.tell(input, cx);
        }
        self.scroll(-lines as i64, cx);
        if let Some(at) = self.pointer {
            self.select_to(at, cx);
        }
    }

    /// Where that is in the text, and by how many rows it is above or below.
    fn touch(&self, at: Point<Pixels>) -> Option<(Touch, i64)> {
        let cells = self.cells?;
        let place = self.place.get();
        let from = at - cells.origin;
        let row = (f32::from(from.y) / code_line()).floor() as i64;
        let last = i64::from(cells.size.rows) - 1;
        let line = (place.lines().start).saturating_add(row.clamp(0, last) as u64);
        let line = line.min(place.bottom.saturating_sub(1));
        let column = (from.x / cells.width).clamp(0., f32::from(cells.size.columns));
        Some((Touch { line, column }, row.min(0) + (row - last).max(0)))
    }

    /// The column and row on the screen. `None` over the scrollback.
    fn cell(&self, at: Point<Pixels>) -> Option<(u16, u16)> {
        let frame = &self.screen.frame;
        let (Touch { line, column }, _) = self.touch(at)?;
        let row = u16::try_from(line.checked_sub(frame.top)?).ok()?;
        Some((
            (column as u16).min(frame.size.columns.saturating_sub(1)),
            row.min(frame.size.rows.saturating_sub(1)),
        ))
    }

    pub(super) fn press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let unit = match event.click_count {
            1 => Unit::Character,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        if let Some((touch, _)) = self.touch(event.position) {
            self.selection = Some(Selection::new(unit, touch, |line| self.row(line)));
            self.pointer = Some(event.position);
            self.notice = None;
            cx.notify();
        }
    }

    pub(super) fn select_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((touch, over)) = self.touch(at) else {
            return;
        };
        self.pointer = Some(at);
        if let Some(mut selection) = self.selection.take() {
            let before = selection.range.clone();
            selection.extend(touch, |line| self.row(line));
            if selection.range != before {
                cx.notify();
            }
            self.selection = Some(selection);
        }
        if over == 0 {
            self.pulling = None;
        } else if self.pulling.is_none() {
            self.pulling = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(PULL).await;
                    if this.update(cx, |this, cx| this.pull(cx)).is_err() {
                        return;
                    }
                }
            }));
        }
    }

    /// The further the pointer is away, the faster.
    fn pull(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.pointer
            && let Some((_, over)) = self.touch(at)
        {
            self.scroll(over, cx);
            self.select_to(at, cx);
        }
    }

    pub(super) fn stop_selecting(&mut self, cx: &mut Context<Self>) {
        self.pointer = None;
        self.pulling = None;
        self.selection.take_if(|selection| selection.is_empty());
        cx.notify();
    }

    pub(super) fn menu(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let menu = NativeMenu::new()
            .menu_with_disabled("Copy", self.selection.is_none(), Box::new(CopyText))
            .menu_with_disabled("Paste", !self.is_live(), Box::new(PasteText));
        open_menu(menu, &self.focus, event.position, window, cx);
    }
}

/// The program has the text. Here is only what the input method has not finished.
impl EntityInputHandler for Terminal {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.marked.is_empty() {
            self.unmark_text(window, cx);
        }
        if self.is_live() && !text.is_empty() {
            self.send(Input::Text(text.into()), cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = text.into();
        self.place.change(|place| place.go_to_end());
        cx.notify();
    }

    /// Where the list of the input method opens.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, cursor) = self.cursor()?;
        let row = line.checked_sub(self.place.get().lines().start)?;
        Some(self.cells?.cursor(cursor.column, u16::try_from(row).ok()?))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.is_live()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(stroke: &str) -> Option<(Key, Mods)> {
        match input(&Keystroke::parse(stroke).unwrap())? {
            Input::Key { key, mods } => Some((key, mods)),
            other => panic!("{other:?}"),
        }
    }

    fn mods(shift: bool, alt: bool, ctrl: bool) -> Mods {
        Mods { shift, alt, ctrl }
    }

    #[test]
    fn every_key_that_is_not_text_goes_to_the_program() {
        let plain = mods(false, false, false);
        for (stroke, expected) in [
            ("enter", Key::Enter),
            ("tab", Key::Tab),
            ("backspace", Key::Backspace),
            ("escape", Key::Escape),
            ("up", Key::Up),
            ("down", Key::Down),
            ("left", Key::Left),
            ("right", Key::Right),
            ("home", Key::Home),
            ("end", Key::End),
            ("pageup", Key::PageUp),
            ("pagedown", Key::PageDown),
            ("insert", Key::Insert),
            ("delete", Key::Delete),
            ("f1", Key::F(1)),
            ("f12", Key::F(12)),
        ] {
            assert_eq!(key(stroke), Some((expected, plain)), "{stroke}");
            let all = format!("ctrl-alt-shift-{stroke}");
            assert_eq!(key(&all), Some((expected, mods(true, true, true))), "{all}");
        }
        for c in ('a'..='z').chain("[]\\/@ ^_".chars()) {
            let name = if c == ' ' {
                "space".into()
            } else {
                c.to_string()
            };
            let ctrl = mods(false, false, true);
            assert_eq!(
                key(&format!("ctrl-{name}")),
                Some((Key::Char(c), ctrl)),
                "{c}"
            );
            let alt = mods(false, true, false);
            assert_eq!(
                key(&format!("alt-{name}")),
                Some((Key::Char(c), alt)),
                "{c}"
            );
        }
    }

    #[test]
    fn text_and_what_belongs_to_the_window_does_not() {
        for text in [
            "a",
            "shift-a",
            "space",
            "shift-space",
            "1",
            "é",
            "atilde",
            "f13",
            "fn",
            "f",
        ] {
            assert_eq!(key(text), None, "{text}");
        }
        for c in 'a'..='z' {
            assert_eq!(key(&format!("ctrl-shift-{c}")), None);
        }
        for super_ in ["cmd-a", "cmd-enter", "cmd-f1", "cmd-ctrl-c"] {
            assert_eq!(key(super_), None, "{super_}");
        }
    }

    #[test]
    fn alt_takes_the_character_of_the_layout() {
        let mut stroke = Keystroke::parse("alt-shift-f").unwrap();
        stroke.key_char = Some("F".into());
        let expected = Input::Key {
            key: Key::Char('F'),
            mods: mods(true, true, false),
        };
        assert_eq!(input(&stroke), Some(expected));
    }
}
