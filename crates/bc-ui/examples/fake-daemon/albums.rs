//! The list of the pictures of a thread, and the threads that have many of them.

use crate::World;
use crate::data::{Pen, tool};
use crate::pictures::{broken, sample, screen};
use bc_proto::*;
use std::collections::HashMap;

pub const SHOTS: ThreadId = ThreadId(21);
const MINUTE: Millis = 60_000;

/// What stands over the pictures of each turn.
fn headings(page: &Page) -> Vec<Heading> {
    let first = |turn: &Turn| {
        page.items.iter().find_map(|item| match &item.content {
            Content::User(prompt) if item.turn == Some(turn.id) => prompt.text.lines().next(),
            _ => None,
        })
    };
    let heading = |turn: &Turn| Heading {
        id: turn.id,
        at: turn.at,
        title: (!turn.by_agent).then(|| first(turn).unwrap_or_default().into()),
    };
    page.turns.iter().map(heading).collect()
}

/// What the calls of a page looked at, and what the person sent if it is the page of the thread itself.
fn of_page(page: &Page, subagent: Option<ItemId>, turns: &[Heading]) -> Vec<Album> {
    let album = |item: &Item| {
        let (tool, looks): (_, Vec<Look>) = match &item.content {
            Content::User(prompt) if subagent.is_none() => {
                (None, prompt.pictures.iter().map(|p| (*p).into()).collect())
            }
            Content::Tool(tool) => {
                let looks = item.parts.iter().filter_map(|part| part.picture.clone());
                (Some(tool), looks.collect())
            }
            _ => return None,
        };
        let turn = turns.iter().rev().find(|turn| turn.id.0 < item.id.0);
        (!looks.is_empty()).then(|| Album {
            item: item.id,
            subagent,
            at: item.ended.unwrap_or(item.at),
            call: tool.map(|tool| tool.label.clone()),
            tool: tool.map(|tool| tool.name.clone()),
            turn: turn.cloned(),
            looks,
        })
    };
    page.items.iter().filter_map(album).collect()
}

pub fn list(
    page: &Page,
    subagents: &[Subagent],
    all: &HashMap<ThreadId, Transcript>,
) -> Vec<Album> {
    let turns = headings(page);
    let mut albums = of_page(page, None, &turns);
    for subagent in subagents {
        if let Some(inside) = all.get(&ThreadId(subagent.id.0)) {
            albums.extend(of_page(&inside.page, Some(subagent.id), &turns));
        }
    }
    albums.sort_by_key(|album| album.item);
    albums
}

impl World {
    /// After something changed in it.
    pub fn list_pictures(&mut self, thread: ThreadId) {
        let Some(t) = self.transcripts.get(&thread) else {
            return;
        };
        let new = list(&t.page, &t.subagents, &self.transcripts);
        let changed: Vec<_> = (new
            .iter()
            .filter(|album| !t.albums.contains(album))
            .cloned())
        .collect();
        if changed.is_empty() {
            return;
        }
        if let Some(t) = self.transcripts.get_mut(&thread) {
            t.albums = new;
        }
        let news = Albums {
            thread,
            changed,
            removed: vec![],
        };
        self.tell(ServerMsg::Albums(news), Some(thread));
    }

    /// The agent takes one more.
    pub fn take_picture(&mut self, thread: ThreadId, number: u64) {
        let (call, look) = screenshot(number);
        let id = self.add(thread, Content::Tool(call), Status::Done);
        self.change(thread, |t| {
            if let Some(item) = t.page.items.iter_mut().find(|item| item.id == id) {
                item.parts = vec![part(look)];
            }
        });
        self.list_pictures(thread);
    }
}

pub fn part(look: Look) -> Part {
    Part {
        format: Format::Plain,
        before: 0,
        bytes: 0,
        total: 0,
        file: None,
        picture: Some(look),
    }
}

fn screenshot(n: u64) -> (Tool, Look) {
    let look = Look {
        file: Some(format!("/tmp/shots/m{n}.png")),
        ..screen(n).into()
    };
    let label = format!("Read m{n}.png");
    (tool("Read", ToolKind::Read, &label, "/tmp/shots", ""), look)
}

impl Pen<'_> {
    pub fn photograph(&mut self, number: u64) {
        let (call, look) = screenshot(number);
        self.look(call, &[], vec![look]);
    }

    pub fn look(&mut self, call: Tool, texts: &[(Format, String)], looks: Vec<Look>) {
        self.call(call, Status::Done, 700, texts);
        if let Some(item) = self.page.items.last_mut() {
            item.parts.extend(looks.into_iter().map(part));
        }
    }
}

/// Every kind of result, and everything that can be wrong with one.
pub fn every_state(pen: &mut Pen<'_>) {
    let browser = |label: &str| tool("mcp__browser__shot", ToolKind::Other, label, "", "");
    let read = |name: &str| {
        tool(
            "Read",
            ToolKind::Read,
            &format!("Read {name}"),
            "/tmp/shots",
            "",
        )
    };
    let named = |name: &str, picture: Picture| Look {
        file: Some(format!("/tmp/shots/{name}")),
        ..picture.into()
    };
    let refused = |name: &str, why: &str| Look {
        kept: Err(why.into()),
        file: Some(format!("/tmp/shots/{name}")),
        original: None,
    };
    let shot = |n: u64| screen(n);
    pen.at += MINUTE;
    pen.message(
        "Open the settings in both sizes and look at them.",
        vec![sample(8)],
    );
    pen.command("Start the app", "npm run preview", "Listening on port 4173");
    let original = Original {
        width: 3840,
        height: 2400,
        bytes: 2_914_000,
    };
    let larger = Look {
        original: Some(original),
        ..named("settings-large-screen.png", shot(9001))
    };
    pen.look(read("settings-large-screen.png"), &[], vec![larger]);
    let page = "- heading \"Settings\"\n- button \"Save\"\n- 14 links".into();
    pen.look(
        browser("Browser: take a screenshot"),
        &[(Format::Plain, page)],
        vec![shot(9002).into()],
    );
    let three = (9003..9006).map(|n| shot(n).into()).collect();
    pen.look(
        browser("Browser: take a screenshot of each page"),
        &[],
        three,
    );
    let command = "grim -g '0,0 1600x1000' -".to_owned();
    let call = tool(
        "Bash",
        ToolKind::Command,
        "Photograph the window",
        &command,
        "",
    );
    pen.look(call, &[(Format::Command, command)], vec![shot(9006).into()]);
    pen.read("settings.css", 80);
    pen.look(
        read("before.png"),
        &[],
        vec![named("before.png", shot(9000))],
    );
    pen.look(read("after.png"), &[], vec![named("after.png", shot(9008))]);
    pen.text("The sidebar is two pixels off in the small window. The rest is as it should be.");
    pen.end(Outcome::Completed);
    pen.at += MINUTE;
    pen.turn("And the other files of that folder?");
    let odd = |width, height, n| Picture {
        width,
        height,
        ..broken(n)
    };
    for (name, look) in [
        (
            "icon.svg",
            refused(
                "icon.svg",
                "A picture of a kind that cannot be shown (image/svg+xml, 12 KB).",
            ),
        ),
        ("empty.png", refused("empty.png", "The picture is empty.")),
        (
            "huge.png",
            refused(
                "huge.png",
                "The picture has more than 20 MB, which is the most that is kept.",
            ),
        ),
        ("cut.png", named("cut.png", odd(1600, 1000, 1))),
        ("wide.png", named("wide.png", odd(30_000, 30_000, 2))),
        ("gone.png", named("gone.png", odd(1600, 1000, 3))),
        ("logo.png", named("logo.png", sample(5))),
        ("banner.png", named("banner.png", sample(6))),
        ("page.png", named("page.png", sample(7))),
    ] {
        pen.look(read(name), &[], vec![look]);
    }
    let mut call = read("video.mp4");
    call.note = "video".into();
    pen.call(call, Status::Done, 40, &[]);
    pen.text("Six of them can be looked at.");
    pen.end(Outcome::Completed);
}

/// As many as after some days of work on a window.
pub fn many(pen: &mut Pen<'_>, count: usize) {
    let mut n = 0;
    for turn in 0.. {
        if n >= count as u64 {
            break;
        }
        let asked = [
            "Make the sidebar narrower and look at it in both sizes.",
            "The button is too close to the edge.",
            "Now the light theme. Compare it with this one.",
            "Again, with 700 threads.",
        ][turn % 4];
        let own = (turn % 4 == 2).then(|| sample(turn as u64 + 200));
        pen.message(asked, own.into_iter().collect());
        for step in 0..(turn as u64 * 7 % 24 + 1).min(count as u64 - n) {
            if step % 5 == 0 {
                pen.edit();
            }
            n += 1;
            pen.photograph(n);
        }
        pen.text("It looks right in both sizes.");
        pen.end(Outcome::Completed);
        pen.at += 3 * MINUTE;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_has_seven_hundred_that_its_agent_took() {
        let world = crate::data::world(40, 400, 0, 100, 700, false, false);
        let albums = &world.transcripts[&SHOTS].albums;
        let taken = albums.iter().filter(|album| album.call.is_some());
        assert_eq!(taken.count(), 700);
        assert!(albums.iter().any(|album| album.call.is_none()));
        assert!(albums.is_sorted_by_key(|album| album.item));
        let site = &world.transcripts[&ThreadId(12)];
        let inside: Vec<_> = site
            .albums
            .iter()
            .filter_map(|album| album.subagent)
            .collect();
        assert!(!inside.is_empty());
        assert!(
            inside
                .iter()
                .all(|id| Subagent::find(&site.subagents, *id).is_some())
        );
    }
}
