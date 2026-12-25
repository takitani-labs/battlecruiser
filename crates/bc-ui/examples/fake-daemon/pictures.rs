use bc_proto::{Picture, PictureId};
use image::{Rgb, RgbImage, codecs::png::PngEncoder};

pub fn sample(number: u64) -> Picture {
    let mut id = [0; 32];
    id[..8].copy_from_slice(b"example-");
    id[8..16].copy_from_slice(&number.to_le_bytes());
    let (width, height) = match number {
        6 => (4000, 200),
        7 => (800, 10000),
        _ => (1200, 750),
    };
    Picture {
        id: PictureId(id),
        width,
        height,
        bytes: 12_000,
    }
}

/// The PNG file of a sample.
pub fn draw(id: PictureId, small: bool) -> Option<Vec<u8>> {
    let number = u64::from_le_bytes(id.0[8..16].try_into().ok()?);
    let picture = sample(number);
    if picture.id != id {
        return None;
    }
    let (width, height, scale) = match (small, number) {
        (true, 6) => (400, 100, 2),
        (true, 7) => (100, 250, 8),
        (true, _) => (400, 250, 3),
        _ => (picture.width, picture.height, 1),
    };
    let colors = [
        [130, 202, 185],
        [241, 180, 110],
        [167, 175, 240],
        [230, 132, 158],
    ];
    let screenshot = RgbImage::from_fn(width, height, |x, y| {
        let (x, y) = (scale * x, scale * y);
        let line = y / 30;
        let n = line.wrapping_mul(37).wrapping_add(number as u32);
        let offset = 60 + n % 4 * 32;
        Rgb(match (x, y) {
            (x, 0..54) if (18..80).contains(&x) && x % 24 < 14 && (20..34).contains(&y) => {
                colors[(x / 24) as usize]
            }
            (_, 0..54) => [50, 55, 66],
            (0..44, _) => [35, 40, 50],
            _ if y % 30 < 12 && (offset..offset + 120 + n % 470).contains(&x) && x % 77 < 64 => {
                colors[((n + x / 77) % 4) as usize]
            }
            _ => [25, 29, 39],
        })
    });
    let mut png = Vec::new();
    screenshot
        .write_with_encoder(PngEncoder::new(&mut png))
        .ok()?;
    Some(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bc_proto::{Content, ThreadId};

    #[test]
    fn the_long_thread_keeps_only_a_number_for_every_fifth_message() {
        let world = crate::data::world(11, 10000, 0, 0, false, false);
        let messages = world.transcripts[&ThreadId(10)]
            .page
            .items
            .iter()
            .filter_map(|item| match &item.content {
                Content::User(prompt) => Some(prompt),
                _ => None,
            });
        for (n, message) in messages.enumerate() {
            assert_eq!(message.pictures.len(), usize::from(n % 5 == 4));
        }
        assert!(world.pictures.is_empty());
        assert_eq!(
            world.transcripts[&ThreadId(3)].live.pending[0]
                .prompt
                .pictures
                .len(),
            1
        );
        for n in [1, 6, 7, 199] {
            let img = image::load_from_memory(&draw(sample(n).id, true).unwrap()).unwrap();
            assert!(img.width() <= 400 && img.height() <= 250);
        }
    }
}
