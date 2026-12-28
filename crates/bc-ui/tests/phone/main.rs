//! The page for a phone computes the same as the window. Its tests run here, on what the window's own code says.

#![cfg(test)]

use bc_proto::*;
use serde_json::{Value, from_value, json, to_value};
use std::path::Path;
use std::process::Command;

#[allow(dead_code)]
#[path = "../../src"]
mod window {
    pub mod clock;
    pub mod code;
    pub mod format;
    pub mod names;
    pub mod rank;
    #[path = "transcript"]
    pub mod transcript {
        pub mod body;
        pub mod document;
        pub mod failure;
        pub mod links;
        pub mod markdown;
        pub mod rows;
    }
}
use window::{clock, code, format, names, rank, transcript};

/// What `names` needs besides.
#[allow(dead_code)]
mod theme {
    pub const TINTS: usize = 8;
}

mod prose;
mod threads;

/// Numbers that look random and are the same in every run.
pub struct Dice(u64);

impl Dice {
    pub fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33) % sides
    }

    pub fn pick<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.roll(all.len() as u64) as usize]
    }
}

fn numbers() -> Value {
    let mut dice = Dice(7);
    let mut sizes = vec![
        0, 1, 49, 50, 999, 1000, 1023, 1024, 9_949, 9_950, 59_999, 60_000, 999_499, 999_500,
        1_048_063,
    ];
    sizes.extend([
        1_048_064, 1_250_000, 1_350_000, 3_599_999, 3_600_000, 86_399_999, 86_400_000, 1_310_720,
    ]);
    for digits in 1..15 {
        sizes.extend((0..40).map(|_| dice.roll(10u64.pow(digits)) as i64));
    }
    let sizes = sizes.iter().map(|&n| {
        let u = n as u64;
        json!({
            "n": n, "took": format::took(n), "running": format::running(n), "age": format::age(n),
            "count": format::count(u), "counted": format::counted(u, "file"), "tokens": format::tokens(u),
            "bytes": format::bytes(u),
        })
    });
    let sizes: Vec<_> = sizes.collect();
    let clocks = (0..300).map(|_| {
        let now = 1_700_000_000_000 + dice.roll(100_000_000_000) as i64;
        let at = now + dice.roll(20 * 86_400_000) as i64 - 10 * 86_400_000;
        json!({ "at": at, "now": now, "clock": format::clock(at, now) })
    });
    let mut clocks: Vec<_> = clocks.collect();
    clocks.push(json!({"at":0,"now":12345,"clock":format::clock(0,12345)}));
    let calls: Vec<_> = [
        (0, Some(5000)),
        (1, Some(0)),
        (0, None),
        (1, None),
        (2, Some(5555)),
        (4, Some(55)),
    ]
    .into_iter()
    .flat_map(|(at, end)| {
        [false, true]
            .map(|active| json!([at, end, active, format::call_time(at, end, 9000, active)]))
    })
    .collect();
    let names = [
        "Façade",
        "ÀÉÎõü",
        "İstanbul",
        "Łódź ĄĘ",
        "ŞĞı",
        "naïve café",
        "日本",
        "E\u{301}cole",
        "ǅ ß",
        "plain",
    ];
    let names: Vec<_> = names.iter().map(|n| json!([n, rank::fold(n)])).collect();
    json!({ "sizes": sizes, "clocks": clocks, "calls":calls, "names": names })
}

#[test]
fn the_page_says_what_the_window_says() {
    let vectors = json!({
        "numbers": numbers(),
        "threads": threads::orders(),
        "accounts": threads::accounts(),
        "transcripts": threads::transcripts(),
        "rows": threads::rows(),
        "hints": threads::hints(),
        "markdown": prose::markdown(),
    });
    let mut file = tempfile::NamedTempFile::new().unwrap();
    serde_json::to_writer(&mut file, &vectors).unwrap();
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tests = [
        "vectors", "hostile", "writing", "page", "notify", "voice", "worker",
    ]
    .map(|name| here.join(format!("tests/phone/{name}.test.mjs")));
    let out = Command::new("node")
        .args(["--test", "--test-force-exit"])
        .args(tests)
        .env("VECTORS", file.path())
        .output()
        .expect("node runs the tests of the page: install Node 22 or later");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{said}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
