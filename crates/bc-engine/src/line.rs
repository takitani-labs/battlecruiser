use serde_json::Value;

/// What an agent wrote on one line.
pub fn frame(line: &[u8]) -> Option<Value> {
    serde_json::from_slice(line)
        .or_else(|_| {
            let text = String::from_utf8_lossy(line);
            serde_json::from_slice(&whole_characters(text.as_bytes()))
        })
        .ok()
}

/// JavaScript cuts text between the two halves of an emoji and writes the half that is left, which serde_json refuses.
fn whole_characters(line: &[u8]) -> Vec<u8> {
    let unit = |at: usize| {
        let hex = line.get(at..at + 6)?.strip_prefix(b"\\u")?;
        u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
    };
    let mut out = Vec::with_capacity(line.len());
    let mut at = 0;
    while let Some(byte) = line.get(at) {
        let length = match (unit(at), unit(at + 6)) {
            (Some(0xd800..=0xdbff), Some(0xdc00..=0xdfff)) => 12,
            (Some(0xd800..=0xdfff), _) => {
                out.extend_from_slice(b"\\ufffd");
                at += 6;
                continue;
            }
            _ if *byte == b'\\' => 2,
            _ => 1,
        };
        out.extend(line.iter().skip(at).take(length));
        at += length;
    }
    out
}
