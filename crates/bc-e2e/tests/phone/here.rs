//! Whether a phone is connected, as every window hears it.

use super::*;
use bc_ui::link::{Daemon, Down};
use bc_ui::store::{Link, Store};
use gpui::{AppContext as _, Entity, TestAppContext};

fn store(home: &Home, cx: &mut TestAppContext) -> Entity<Store> {
    let socket = home.path("state/socket");
    let daemon = move || Daemon {
        socket,
        program: None,
        asks: true,
    };
    cx.new(|cx| Store::new(daemon, cx))
}

/// Until each of them knows that so many are connected.
fn know(windows: &[Entity<Store>], here: usize, cx: &mut TestAppContext) {
    until(WAIT, || {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        let knows = |store: &Entity<Store>| {
            store.read_with(cx, |store, _| {
                let phones = store.phones();
                phones.is_some_and(|all| all.paired.iter().filter(|p| p.here).count() == here)
            })
        };
        windows.iter().all(knows).then_some(())
    });
}

#[gpui::test]
fn two_windows_know_who_is_connected_also_after_a_restart(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (mut home, mut window, site) = access::open(access::DONE);
    let windows = [store(&home, cx), store(&home, cx)];
    know(&windows, 0, cx);
    let passes = [site.pair(&mut window), site.pair(&mut window)];
    let first = site.talk(&passes[0]);
    know(&windows, 1, cx);
    let second = site.talk(&passes[1]);
    know(&windows, 2, cx);
    drop(first);
    know(&windows, 1, cx);

    home.kill();
    know(&windows, 0, cx);
    for window in &windows {
        window.read_with(cx, |s, _| {
            assert!(matches!(s.link(), Link::Down(Down::Lost(_))))
        });
    }
    drop(second);
    let mut window = home.start();
    let site = Site::find(&mut window);
    // This daemon has another port, and the name of the cookie has it too.
    let token = passes[1].cookie.split_once('=').unwrap().1;
    let pass = Pass {
        cookie: format!("battlecruiser-{}={token}", site.address.port()),
        secret: passes[1].secret.clone(),
    };
    let _second = site.talk(&pass);
    know(&windows, 1, cx);
    let off = ask(PhoneCall::Allow { on: false });
    assert_eq!(window.call(off), Reply::Done);
    know(&windows, 0, cx);
    home.stop(true);
}

/// Another program can count the lines on the socket: here a phone does all that it can do and still stays.
#[test]
fn a_phone_that_stays_connected_is_not_talked_about() {
    let (mut home, mut window, site) = access::open(access::DONE);
    let passes = [site.pair(&mut window), site.pair(&mut window)];
    // Both were here before, so what follows is not the first time.
    for (n, pass) in passes.iter().enumerate() {
        drop(site.talk(pass));
        phones(&mut window, |all| {
            let phone = &all.paired[n];
            phone.seen > phone.paired && !phone.here
        });
    }
    let mut phone = site.talk(&passes[0]);
    let known = phones(&mut window, |all| all.paired[0].here);
    let known = Some(known);
    window.request(ask(PhoneCall::Watch { known }));
    phone.call(Call::Watch);
    phone.open(T);
    let place = Place::Thread(T);
    phone.call(Call::Draft { place });
    let _again = site.talk(&passes[0]);
    assert_eq!(site.get("/", &passes[0].cookie).status, 200);
    // An answer to the watch would come before this one.
    assert!(matches!(
        window.call(Call::Draft { place }),
        Reply::Draft(_)
    ));
    home.stop(true);
}
