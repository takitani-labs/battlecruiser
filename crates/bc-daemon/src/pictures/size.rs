//! How large a picture says it is, from the start of its file. Nothing is decoded, so it can be wrong.

fn two(file: &[u8], at: usize) -> Option<[u8; 2]> {
    file.get(at..)?.first_chunk().copied()
}

fn four(file: &[u8], at: usize) -> Option<[u8; 4]> {
    file.get(at..)?.first_chunk().copied()
}

/// `None` when it ends before that or is damaged there.
pub(super) fn size(file: &[u8]) -> Option<(u32, u32)> {
    match file {
        [0x89, ..] if four(file, 12)? == *b"IHDR" => Some((
            u32::from_be_bytes(four(file, 16)?),
            u32::from_be_bytes(four(file, 20)?),
        )),
        [b'G', ..] => Some((
            u16::from_le_bytes(two(file, 6)?).into(),
            u16::from_le_bytes(two(file, 8)?).into(),
        )),
        [b'R', ..] => webp(file),
        [0xff, ..] => jpeg(file),
        _ => None,
    }
}

fn webp(file: &[u8]) -> Option<(u32, u32)> {
    match &four(file, 12)? {
        b"VP8 " => {
            let side = |at| Some(u32::from(u16::from_le_bytes(two(file, at)?) & 0x3fff));
            Some((side(26)?, side(28)?))
        }
        b"VP8L" => {
            let sides = u32::from_le_bytes(four(file, 21)?);
            Some(((sides & 0x3fff) + 1, (sides >> 14 & 0x3fff) + 1))
        }
        b"VP8X" => {
            let side = |at| Some((u32::from_le_bytes(four(file, at)?) & 0xff_ffff) + 1);
            // The second one ends with the header, and the byte after it is not needed.
            let height = u32::from_le_bytes(four(file, 26)?) >> 8;
            Some((side(24)?, height + 1))
        }
        _ => None,
    }
}

fn jpeg(file: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        let [0xff, marker] = two(file, at)? else {
            return None;
        };
        match marker {
            // One that fills, and those that have no length.
            0xff => at += 1,
            0x01 | 0xd0..=0xd8 => at += 2,
            0xc0..=0xcf if ![0xc4, 0xc8, 0xcc].contains(&marker) => {
                let side = |at| Some(u32::from(u16::from_be_bytes(two(file, at)?)));
                return Some((side(at + 7)?, side(at + 5)?));
            }
            0xd9 | 0xda => return None,
            _ => at += 2 + usize::from(u16::from_be_bytes(two(file, at + 2)?)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_of_every_kind_says_its_size() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x05\0\0\0\x03\x20";
        let gif = b"GIF89a\0\x05\x20\x03";
        let lossy = b"RIFF....WEBPVP8 ....\0\0\0\x9d\x01\x2a\0\x05\x20\x03";
        // 1279 and 799 beside each other, in 14 bits each.
        let sides = (799u32 << 14 | 1279).to_le_bytes();
        let lossless = [&b"RIFF....WEBPVP8L....\x2f"[..], &sides].concat();
        let extended = b"RIFF....WEBPVP8X....\0\0\0\0\xff\x04\0\x1f\x03\0";
        // Something before it, a byte that fills, and tables whose marker is close to the right one.
        let jpeg =
            b"\xff\xd8\xff\xe0\0\x04ab\xff\xff\xc4\0\x03a\xff\xc2\0\x11\x08\x03\x20\x05\0\x03";
        for file in [&png[..], gif, lossy, &lossless, extended, jpeg] {
            assert_eq!(size(file), Some((1280, 800)), "{file:?}");
            for end in 0..file.len() - 1 {
                assert_eq!(size(&file[..end]), None, "{end} of {file:?}");
            }
        }
    }

    #[test]
    fn a_damaged_start_says_nothing() {
        let endless = [&b"\xff\xd8"[..], &[0xff; 5000]].concat();
        for file in [
            &b""[..],
            b"\x89PNG\r\n\x1a\n\0\0\0\rIDAT\0\0\x05\0\0\0\x03\x20",
            b"RIFF....WEBPALPH..................",
            b"\xff\xd8\xff\xe0\xff\xffab",
            b"\xff\xd8\xff\xda\0\x02\xff\xc0\0\x11\x08\x03\x20\x05\0",
            &endless,
        ] {
            assert_eq!(size(file), None);
        }
    }
}
