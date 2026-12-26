use crate::*;
use serde::{Deserialize, Serialize};

/// What a client follows of a call that runs: the end of all that its program prints, as much as a part can hold, or
/// only the last line of that.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Follow {
    pub item: ItemId,
    pub whole: bool,
}

/// What it printed by now. The first one after a `Call::Follow` has all of it. While a program prints without a pause
/// there are a few in a second, and each has what was printed since the one before.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Printed {
    pub of: Follow,
    /// How many bytes it printed before this text begins.
    pub before: u64,
    /// The text begins with so many bytes of what this client has of it, and goes on with `text`.
    pub keep: u64,
    pub text: String,
    /// There is no file that can be read now. What came before still stands.
    pub gone: bool,
}

impl Printed {
    /// Brings `text` up to date, and says whether this continues it. After a new `Call::Follow` it always does in the end.
    pub fn apply(&self, text: &mut String) -> bool {
        let keep = usize::try_from(self.keep).unwrap_or(usize::MAX);
        let continues = text.is_char_boundary(keep);
        if continues {
            text.truncate(keep);
            text.push_str(&self.text);
        }
        continues
    }
}

impl Item {
    /// The part that its program still writes, for `Call::Follow`. The daemon keeps nothing of it before the end.
    pub fn prints(&self) -> Option<(u32, &Part)> {
        let running = self.status == Status::Running;
        self.in_file().filter(|_| running)
    }

    /// The output that is in a file, whether something of it is kept or not.
    pub fn in_file(&self) -> Option<(u32, &Part)> {
        let mut parts = (0..).zip(&self.parts);
        parts.find(|(_, part)| part.format == Format::Output && part.file.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_does_not_continue_the_text_is_left_out() {
        let mut text = String::from("a\u{e4}b");
        for (keep, new, continues, now) in [
            (5, "x", false, "a\u{e4}b"),
            (2, "x", false, "a\u{e4}b"),
            (u64::MAX, "x", false, "a\u{e4}b"),
            (4, "c", true, "a\u{e4}bc"),
            (3, "", true, "a\u{e4}"),
            (0, "new", true, "new"),
        ] {
            let of = Follow {
                item: ItemId(1),
                whole: true,
            };
            let news = Printed {
                of,
                before: 0,
                keep,
                text: new.into(),
                gone: false,
            };
            assert_eq!(news.apply(&mut text), continues);
            assert_eq!(text, now);
        }
    }
}
