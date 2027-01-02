//! `BC_BENCH` runs steps in a normal release window after the first snapshot, then quits.
//! For example, `open:10,load:10,key:shift-f6:1,wait:500,scroll:600:300:300:160,idle:10000`.
//! `load` fetches every page. `scroll` sends a wheel event per frame at x:y, count times,
//! by dy pixels. `key:ctrl-k:1` presses a key per frame, count times. `echo:a:100` waits each time until what the key
//! changed is drawn, and reports how long that took. With `BC_BENCH_FAKE=1`,
//! `send:8` measures a complete answer in thread 8, and `paste:8` sends the picture on the clipboard there.
//! `launch` alone reports the renderer and leaves the window up for memory sampling.

use crate::pane::Showing;
use crate::shell::Shell;
use crate::store::{ConversationEvent, Loaded, Store};
use bc_proto::{Call, Content, Outcome, Prompt, Reply, RequestId, ThreadId, Transcript, home};
use gpui::profiler::{FrameTiming, FrameTimingCollector, set_frame_trace_enabled};
use gpui::{
    App, AsyncWindowContext, Entity, Keystroke, Modifiers, PlatformInput, ScrollDelta,
    ScrollWheelEvent, TouchPhase, Window, point, px,
};
use serde_json::json;
use std::time::{Duration, Instant};

pub fn run_if_asked(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
    let Ok(script) = std::env::var("BC_BENCH") else {
        return;
    };
    let shell = shell.clone();
    let run = window.spawn(cx, async move |cx| {
        let store = shell.read_with(cx, |shell, _| shell.store().clone());
        while !store.read_with(cx, |store, _| store.is_known()) {
            next_frame(cx).await;
        }
        if script == "launch" {
            if let Ok(Some(gpu)) = cx.update(|window, _| window.gpu_specs()) {
                println!(
                    "{}",
                    json!({
                        "adapter": gpu.device_name,
                        "software": gpu.is_software_emulated,
                    })
                );
            }
            return;
        }
        set_frame_trace_enabled(true);
        for step in script.split(',') {
            if do_step(step, &shell, &store, cx).await.is_none() {
                eprintln!(
                    "BC_BENCH failed at {}",
                    step.split(':').next().unwrap_or_default()
                );
                break;
            }
        }
        let _ = cx.update(|_, cx| cx.quit());
    });
    run.detach();
}

async fn do_step(
    step: &str,
    shell: &Entity<Shell>,
    store: &Entity<Store>,
    cx: &mut AsyncWindowContext,
) -> Option<()> {
    let mut frames = FrameTimingCollector::new();
    let fields: Vec<_> = step.split(':').collect();
    let name = match fields.as_slice() {
        ["open", id] => {
            let thread = ThreadId(id.parse().ok()?);
            if !store.read_with(cx, |store, _| store.thread(thread).is_some()) {
                return None;
            }
            shell
                .update_in(cx, |shell, window, cx| {
                    shell.open(Showing::Thread(thread), window, cx)
                })
                .ok()?;
            return load(thread, false, store, cx).await.map(|_| ());
        }
        ["load", id] => {
            let thread = ThreadId(id.parse().ok()?);
            let items = load(thread, true, store, cx).await?;
            let threads = store.read_with(cx, |store, _| store.threads().len());
            println!(
                "{}",
                json!({"step":"load", "thread":thread, "items":items, "threads":threads})
            );
            return Some(());
        }
        ["wait", ms] => {
            pause(ms.parse().ok()?, cx).await;
            return Some(());
        }
        ["idle", ms] => {
            pause(ms.parse().ok()?, cx).await;
            "idle"
        }
        ["scroll", x, y, count, dy] => {
            let pixels = |n: &str| n.parse::<f32>().ok().filter(|v| v.is_finite()).map(px);
            let position = point(pixels(x)?, pixels(y)?);
            let delta = ScrollDelta::Pixels(point(px(0.), pixels(dy)?));
            for _ in 0..count.parse::<u32>().ok()? {
                let wheel = PlatformInput::ScrollWheel(ScrollWheelEvent {
                    position,
                    delta,
                    modifiers: Modifiers::default(),
                    touch_phase: TouchPhase::Moved,
                });
                cx.update(|window, cx| window.dispatch_event(wheel, cx))
                    .ok()?;
                next_frame(cx).await;
            }
            "scroll"
        }
        ["key", key, count] => {
            let key = Keystroke::parse(key).ok()?;
            for _ in 0..count.parse::<u32>().ok()? {
                cx.update(|window, cx| window.dispatch_keystroke(key.clone(), cx))
                    .ok()?;
                next_frame(cx).await;
            }
            "key"
        }
        ["echo", key, count] => {
            let key = Keystroke::parse(key).ok()?;
            let mut times = vec![];
            for n in 0..count.parse::<u32>().ok()? {
                // At every moment between two frames of the screen.
                pause(20 + n % 17, cx).await;
                frames.collect_unseen();
                let start = Instant::now();
                cx.update(|window, cx| window.dispatch_keystroke(key.clone(), cx))
                    .ok()?;
                let drawn = loop {
                    if let Some(frame) = frames.collect_unseen().first() {
                        break frame.draw_end;
                    }
                    if start.elapsed() > Duration::from_secs(5) {
                        return None;
                    }
                    pause(1, cx).await;
                };
                times.push(drawn.duration_since(start).as_secs_f64() * 1e3);
            }
            report("echo", times);
            return Some(());
        }
        ["send", id] => {
            stream(ThreadId(id.parse().ok()?), store, cx).await?;
            "send"
        }
        ["paste", id] => {
            let ms = paste(ThreadId(id.parse().ok()?), store, cx).await?;
            println!("{}", json!({"step":"paste", "ms":ms}));
            return Some(());
        }
        _ => return None,
    };
    let draws = frames.collect_unseen();
    let time = |frame: &FrameTiming| frame.draw_duration().as_secs_f64() * 1e3;
    report(name, draws.iter().map(time).collect());
    Some(())
}

fn report(step: &str, mut times: Vec<f64>) {
    times.sort_by(f64::total_cmp);
    let at = |share: usize| {
        times
            .get((times.len() * share).div_ceil(100).checked_sub(1)?)
            .copied()
    };
    let line = json!({
        "step": step,
        "draws": times.len(),
        "p50_ms": at(50),
        "p95_ms": at(95),
        "max_ms": times.last(),
    });
    println!("{line}");
}

async fn load(
    thread: ThreadId,
    all: bool,
    store: &Entity<Store>,
    cx: &mut AsyncWindowContext,
) -> Option<usize> {
    let open = store.update(cx, |store, cx| store.conversation(thread, cx));
    while open.read_with(cx, |open, _| matches!(open.loaded(), Loaded::Not)) {
        pause(10, cx).await;
    }
    while all
        && open.read_with(cx, |open, _| {
            open.transcript().is_some_and(|t| t.page.more.is_some())
        })
    {
        open.update(cx, |open, cx| open.load_older(cx));
        pause(10, cx).await;
    }
    open.read_with(cx, |open, _| Some(open.transcript()?.page.items.len()))
}

async fn stream(
    thread: ThreadId,
    store: &Entity<Store>,
    cx: &mut AsyncWindowContext,
) -> Option<()> {
    if std::env::var("BC_BENCH_FAKE").as_deref() != Ok("1") {
        return None;
    }
    std::env::var_os(home::HOME_VAR).filter(|v| !v.is_empty())?;
    let open = store.update(cx, |store, cx| store.conversation(thread, cx));
    let (tell, done) = smol::channel::bounded(1);
    let mut streamed = false;
    let _watch = cx
        .update(|_, cx| {
            cx.subscribe(&open, move |_, event, _| {
                if let Some(ok) = answer(event, &mut streamed) {
                    let _ = tell.try_send(ok);
                }
            })
        })
        .ok()?;
    let account = store.read_with(cx, |store, _| {
        store.thread(thread).map(|t| t.config.account)
    })?;
    let sent = store.update(cx, |store, _| {
        store.call(Call::Send {
            by: None,
            request: RequestId::new_v4(),
            thread,
            account,
            was: Prompt::default(),
            prompt: "How does the retry work?".into(),
        })
    });
    if !matches!(sent.await, Ok(Reply::Done)) || !done.recv().await.ok()? {
        return None;
    }
    next_frame(cx).await;
    Some(())
}

/// From Ctrl+V, with Enter right behind it, until the message is in the conversation with its picture.
async fn paste(
    thread: ThreadId,
    store: &Entity<Store>,
    cx: &mut AsyncWindowContext,
) -> Option<f64> {
    let open = store.update(cx, |store, cx| store.conversation(thread, cx));
    let known = open.read_with(cx, |open, _| open.transcript().map(pictures))?;
    let start = Instant::now();
    for key in ["ctrl-v", "enter"] {
        let key = Keystroke::parse(key).ok()?;
        cx.update(|window, cx| window.dispatch_keystroke(key, cx))
            .ok()?;
    }
    while open.read_with(cx, |open, _| open.transcript().map(pictures))? == known {
        if start.elapsed() > Duration::from_secs(5) {
            return None;
        }
        pause(1, cx).await;
    }
    Some(start.elapsed().as_secs_f64() * 1e3)
}

fn pictures(t: &Transcript) -> usize {
    let said = t.page.items.iter().filter_map(|item| match &item.content {
        Content::User(prompt) => Some(prompt),
        _ => None,
    });
    said.chain(t.live.pending.iter().map(|p| &p.prompt))
        .map(|prompt| prompt.pictures.len())
        .sum()
}

fn answer(event: &ConversationEvent, streamed: &mut bool) -> Option<bool> {
    match event {
        ConversationEvent::Appended(_) => *streamed = true,
        ConversationEvent::Changed(change) => {
            let end = change.turns.iter().find_map(|turn| turn.end.as_ref())?;
            return Some(*streamed && end.outcome == Outcome::Completed);
        }
        _ => {}
    }
    None
}

async fn pause(ms: u32, cx: &mut AsyncWindowContext) {
    cx.background_executor()
        .timer(Duration::from_millis(ms.into()))
        .await;
}

async fn next_frame(cx: &mut AsyncWindowContext) {
    let (tell, drawn) = smol::channel::bounded(1);
    let asked = cx.update(|window, _| {
        window.on_next_frame(move |_, _| {
            let _ = tell.try_send(());
        });
    });
    if asked.is_ok() {
        let _ = drawn.recv().await;
    }
}

#[test]
fn send_needs_streamed_text_and_a_completed_turn() {
    use bc_proto::{AccountId, Append, Change, End, Failure, ItemId, Turn, TurnId};
    let thread = ThreadId(8);
    let end = |outcome| {
        ConversationEvent::Changed(Change {
            thread,
            turns: vec![Turn {
                id: TurnId(1),
                account: Some(AccountId(1)),
                at: 0,
                by_agent: false,
                end: Some(End { at: 1, outcome }),
            }],
            items: vec![],
            removed: vec![],
            live: None,
        })
    };
    let mut streamed = false;
    assert_eq!(answer(&end(Outcome::Completed), &mut streamed), Some(false));
    let append = ConversationEvent::Appended(Append {
        thread,
        item: ItemId(2),
        at: 0,
        text: "ok".into(),
    });
    assert_eq!(answer(&append, &mut streamed), None);
    for failed in [Outcome::Stopped, Outcome::Failed(Failure::NoSession)] {
        assert_eq!(answer(&end(failed), &mut streamed), Some(false));
    }
    assert_eq!(answer(&end(Outcome::Completed), &mut streamed), Some(true));
}
