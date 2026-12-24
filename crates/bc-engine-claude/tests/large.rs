#![cfg(test)]

mod common;

use bc_engine::{Cx, Event};
use bc_proto::{Content, Status};

#[cfg(target_os = "linux")]
fn peak_kib() -> usize {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn large_pdf_is_parsed_once_and_only_its_kind_is_reported() {
    let mut wire = common::wire();
    let mut cx = Cx::default();
    wire.line(br#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"read","name":"Read","input":{"file_path":"book.pdf"}}]}}"#, &mut cx);
    cx.events.clear();

    // Claude sends the same data in the message block and the structured result.
    let mut line = Vec::with_capacity(31 * 1024 * 1024);
    line.extend(br#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"read","content":[{"type":"document","source":{"type":"base64","data":""#);
    line.resize(line.len() + 15 * 1024 * 1024, b'A');
    line.extend(br#""}}]}]},"tool_use_result":{"type":"pdf","file":{"base64":""#);
    line.resize(line.len() + 15 * 1024 * 1024, b'A');
    line.extend(br#""}}}"#);

    #[cfg(target_os = "linux")]
    let before = peak_kib();
    wire.line(&line, &mut cx);
    #[cfg(target_os = "linux")]
    {
        let extra = peak_kib() - before;
        eprintln!("Peak RSS increased by {extra} KiB for {} bytes", line.len());
        assert!(extra < 2 * line.len() / 1024);
    }
    assert!(matches!(cx.events.as_slice(),
        [Event::Item {status: Status::Done,content:Content::Tool(t), parts: Some(parts),..}]
        if t.note=="PDF" && parts.is_empty() && t.label=="Read book.pdf" && t.detail.is_empty()));
    assert!(cx.lines.is_empty());
}
