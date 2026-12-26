use super::*;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use image::{ImageEncoder as _, Rgb, Rgba, RgbaImage};

fn encoded(picture: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut file = Cursor::new(vec![]);
    picture.write_to(&mut file, format).unwrap();
    file.into_inner()
}

/// Red above, blue below, so that it can be told which side is up.
fn flag(width: u32, height: u32) -> DynamicImage {
    RgbImage::from_fn(width, height, |_, y| {
        Rgb(if y < height / 2 {
            [255, 0, 0]
        } else {
            [0, 0, 255]
        })
    })
    .into()
}

fn turned(mark: u8, picture: &DynamicImage) -> Vec<u8> {
    let mut file = vec![];
    let mut encoder = JpegEncoder::new_with_quality(&mut file, 95);
    let exif = [
        &b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0"[..],
        &[mark, 0, 0, 0, 0, 0, 0, 0],
    ];
    encoder.set_exif_metadata(exif.concat()).unwrap();
    picture.to_rgb8().write_with_encoder(encoder).unwrap();
    file
}

/// As it is drawn: blue, green, red.
fn drawn(image: &RenderImage, x: u32, y: u32) -> [u8; 4] {
    let width = image.size(0).width.0 as u32;
    let at = ((y * width + x) * 4) as usize;
    image.as_bytes(0).unwrap()[at..at + 4].try_into().unwrap()
}

fn size(image: &RenderImage) -> (u32, u32) {
    let size = image.size(0);
    (size.width.0 as u32, size.height.0 as u32)
}

#[test]
fn a_picture_that_the_agent_can_read_is_passed_on_as_it_is() {
    for (format, small) in [
        (ImageFormat::Png, true),
        (ImageFormat::Jpeg, true),
        (ImageFormat::WebP, true),
        (ImageFormat::Png, false),
    ] {
        let (width, height) = if small { (1131, 658) } else { (300, 200) };
        let file = encoded(&flag(width, height), format);
        let checked = check(file.clone()).unwrap();
        assert!(checked.data == file, "{format:?}");
        assert_eq!((checked.width, checked.height), (width, height));
        assert_eq!(checked.small.is_some(), small);
        assert_eq!(size(&checked.image), small_size(width, height));
        let [blue, _, red, alpha] = drawn(&checked.image, 5, 5);
        assert!(red > 240 && blue < 15 && alpha == 255, "{format:?}");
        if let Some(file) = checked.small {
            let again = super::small(&file, false).unwrap().image;
            assert_eq!(again.as_bytes(0), checked.image.as_bytes(0));
        }
    }
}

#[test]
fn other_kinds_become_a_png() {
    for format in [ImageFormat::Bmp, ImageFormat::Tiff, ImageFormat::Gif] {
        let checked = check(encoded(&flag(64, 32), format)).unwrap();
        assert!(checked.data.starts_with(b"\x89PNG"));
        let again = image::load_from_memory(&checked.data).unwrap();
        assert_eq!(again.to_rgb8(), flag(64, 32).to_rgb8());
    }
    let deep = DynamicImage::from(flag(64, 32).to_rgb16());
    let checked = check(encoded(&deep, ImageFormat::Tiff)).unwrap();
    let again = image::load_from_memory(&checked.data).unwrap();
    assert_eq!(again, flag(64, 32));
}

#[test]
fn a_photo_is_upright_for_everybody() {
    // How the picture lies in the file for each mark, and that it stands upright afterwards.
    for (mark, stored) in [
        (3, flag(80, 40).rotate180()),
        (4, flag(80, 40).flipv()),
        (6, flag(80, 40).rotate270()),
        (8, flag(80, 40).rotate90()),
    ] {
        let checked = check(turned(mark, &stored)).unwrap();
        assert_eq!((checked.width, checked.height), (80, 40), "{mark}");
        assert!(drawn(&checked.image, 40, 5)[2] > 200, "{mark}");
        assert!(checked.data.starts_with(b"\xff\xd8"));
        let again = image::load_from_memory(&checked.data).unwrap().to_rgb8();
        assert_eq!(again.dimensions(), (80, 40));
        assert!(again.get_pixel(40, 5).0[0] > 200, "{mark}");
        assert_eq!(size(&check(checked.data).unwrap().image), (80, 40));
    }
    let upright = turned(1, &flag(80, 40));
    assert!(check(upright.clone()).unwrap().data == upright);
}

#[test]
fn what_shows_through_is_white_for_everybody() {
    let clear = RgbaImage::from_fn(40, 40, |x, _| {
        Rgba(if x < 20 { [0, 0, 0, 0] } else { [0, 0, 0, 128] })
    });
    let checked = check(encoded(&clear.into(), ImageFormat::Png)).unwrap();
    assert_eq!(drawn(&checked.image, 5, 5), [255; 4]);
    assert_eq!(drawn(&checked.image, 30, 5), [127, 127, 127, 255]);
    let again = image::load_from_memory(&checked.data).unwrap();
    assert!(!again.has_alpha());
    assert_eq!(again.to_rgb8().get_pixel(5, 5).0, [255; 3]);
    // Having room for it is not enough to be written anew.
    let solid = encoded(&flag(40, 40).to_rgba8().into(), ImageFormat::Png);
    assert!(check(solid.clone()).unwrap().data == solid);
}

#[test]
fn half_a_picture_is_refused() {
    let noise = RgbImage::from_fn(300, 300, |x, y| {
        Rgb([(x * 7 + y * 13) as u8, (x * y) as u8, (x ^ y) as u8])
    });
    for format in [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::WebP,
        ImageFormat::Gif,
        ImageFormat::Bmp,
        ImageFormat::Tiff,
    ] {
        let file = encoded(&noise.clone().into(), format);
        assert!(check(file.clone()).is_ok(), "{format:?}");
        for part in [file.len() / 2, file.len() * 9 / 10] {
            let error = check(file[..part].to_vec()).err();
            assert_eq!(error, Some(Fault::Broken.advises()), "{format:?} {part}");
        }
    }
}

/// The agent looks at the whole file, and a decoder is content with its first picture.
#[test]
fn a_file_that_ends_elsewhere_is_written_anew() {
    let picture = flag(300, 200);
    let mut png = encoded(&picture, ImageFormat::Png);
    png.extend(b"the start of another picture");
    let mut webp = encoded(&picture, ImageFormat::WebP);
    let length = u32::from_le_bytes(webp[4..8].try_into().unwrap());
    webp[4..8].copy_from_slice(&(length + 100).to_le_bytes());
    for file in [png, webp] {
        let checked = check(file.clone()).unwrap();
        assert!(checked.data != file);
        let again = image::load_from_memory(&checked.data).unwrap();
        assert_eq!(again.to_rgb8(), picture.to_rgb8());
        assert!(check(checked.data.clone()).unwrap().data == checked.data);
    }
}

/// It says that four gigabytes about the camera follow, and they do not.
#[test]
fn a_file_that_lies_about_its_length_costs_nothing() {
    let file = encoded(&flag(30, 20), ImageFormat::WebP);
    let chunk =
        |name: &[u8], length: u32, data: &[u8]| [name, &length.to_le_bytes(), data].concat();
    let canvas = [&[0x08, 0, 0, 0][..], &[29, 0, 0, 19, 0, 0]].concat();
    let parts = [
        b"WEBP".to_vec(),
        chunk(b"VP8X", 10, &canvas),
        file[12..].to_vec(),
        chunk(b"EXIF", u32::MAX - 1, b"II"),
    ];
    let parts = parts.concat();
    let file = chunk(b"RIFF", u32::MAX - 9, &parts);
    let start = std::time::Instant::now();
    let checked = check(file).unwrap();
    assert_eq!((checked.width, checked.height), (30, 20));
    assert!(checked.data.starts_with(b"\x89PNG"));
    assert!(start.elapsed() < std::time::Duration::from_secs(1));
}

/// Its palette has two bytes, and its checksums are right.
#[test]
fn a_file_that_makes_the_decoder_panic_is_damaged() {
    let file = BASE64_STANDARD
        .decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAMAAAAoyzS7AAAAAlBMVEUAABJxy8IAAAAKSURBVHicY2AAAAACAAFIr6RxAAAAAElF\
             TkSuQmCC",
        )
        .unwrap();
    assert_eq!(check(file.clone()).err().unwrap(), Fault::Broken.advises());
    assert_eq!(small(&file, true).err(), Some(Fault::Broken));
    assert_eq!(large(&file, Zoom::Real, (1, 1)).err(), Some(Fault::Broken));
}

/// A fax in a TIFF, one pixel large.
#[test]
fn a_kind_that_cannot_be_read_is_not_called_damaged() {
    let tags: [(u16, u32); 9] = [
        (256, 1),
        (257, 1),
        (258, 1),
        (259, 3),
        (262, 0),
        (273, 8),
        (277, 1),
        (278, 1),
        (279, 1),
    ];
    let mut file = b"II*\0\x08\0\0\0\x09\0".to_vec();
    for (tag, value) in tags {
        file.extend(tag.to_le_bytes());
        file.extend([3, 0, 1, 0, 0, 0]);
        file.extend(value.to_le_bytes());
    }
    file.extend([0; 4]);
    assert_eq!(check(file).err().unwrap(), Fault::Unsupported.advises());
}

#[test]
fn the_end_of_a_photo_is_not_that_of_its_preview() {
    let preview = encoded(&flag(16, 16), ImageFormat::Jpeg);
    let photo = encoded(&flag(200, 100), ImageFormat::Jpeg);
    let length = (preview.len() as u16 + 2).to_be_bytes();
    let file = [&photo[..2], b"\xff\xe1", &length, &preview, &photo[2..]].concat();
    assert!(check(file.clone()).is_ok());
    let cut = file[..file.len() - 40].to_vec();
    assert_eq!(check(cut).err(), Some(Fault::Broken.advises()));
    // A phone puts a video behind the photo.
    let video = [&file[..], &[0; 100_000]].concat();
    assert!(check(video).is_ok());
}

#[test]
fn anything_else_is_refused_with_a_sentence() {
    for file in [
        &b""[..],
        b"not a picture",
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        b"\0\0\0\x1cftypavif",
        b"P6 1 1 255 abc",
    ] {
        assert_eq!(check(file.to_vec()).err(), Some(Fault::Unknown.advises()));
    }
    // It says 100,000 x 100,000 and has no more than that.
    let mut huge = encoded(&flag(1, 1), ImageFormat::Bmp);
    huge[18..22].copy_from_slice(&100_000_u32.to_le_bytes());
    huge[22..26].copy_from_slice(&100_000_u32.to_le_bytes());
    assert!(check(huge).is_err());
    let grey = image::GrayImage::new(8001, 8001);
    let file = encoded(&grey.into(), ImageFormat::Png);
    assert_eq!(check(file).err(), Some(Fault::TooLarge.advises()));
}

#[test]
fn a_file_that_is_too_heavy_becomes_a_jpeg() {
    let mut random = 1_u32;
    let noise = RgbImage::from_fn(2800, 2500, |_, _| {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        Rgb([random as u8, (random >> 8) as u8, (random >> 16) as u8])
    });
    let file = png(&noise).unwrap();
    assert!(file.len() > MAX_PICTURE_BYTES);
    let checked = check(file).unwrap();
    assert!(checked.data.starts_with(b"\xff\xd8"));
    assert!(checked.data.len() < MAX_PICTURE_BYTES);
}

#[test]
fn sizes_of_the_small_version() {
    for (picture, small) in [
        ((1131, 658), (400, 233)),
        ((3440, 1440), (400, 167)),
        ((3840, 2160), (400, 225)),
        ((1170, 2532), (116, 250)),
        ((48, 48), (48, 48)),
        ((400, 250), (400, 250)),
        ((401, 250), (400, 249)),
        // Long ones show their start.
        ((1200, 60), (400, 60)),
        ((2560, 300), (400, 100)),
        ((1400, 20_000), (100, 250)),
        ((20_000, 10), (400, 10)),
        // What another window may have stored.
        ((0, 0), (1, 1)),
        ((u32::MAX, 1), (400, 1)),
        ((u32::MAX, u32::MAX), (250, 250)),
    ] {
        assert_eq!(small_size(picture.0, picture.1), small, "{picture:?}");
    }
    for (picture, part) in [
        ((1131, 658), (1., 1.)),
        ((48, 48), (1., 1.)),
        ((1400, 20_000), (1., 0.175)),
        ((1200, 60), (1. / 3., 1.)),
        ((0, 0), (1., 1.)),
    ] {
        let (width, height) = small_part(picture.0, picture.1);
        assert!((width - part.0).abs() < 0.01, "{picture:?} {width}");
        assert!((height - part.1).abs() < 0.01, "{picture:?} {height}");
    }
    let mut long = RgbImage::from_pixel(1400, 5600, Rgb([0, 255, 0]));
    for y in 0..3000 {
        for x in 0..1400 {
            long.put_pixel(x, y, Rgb([255, 0, 0]));
        }
    }
    let image = check(png(&long).unwrap()).unwrap().image;
    assert_eq!(size(&image), (100, 250));
    assert_eq!(drawn(&image, 50, 200), [0, 0, 255, 255]);
    assert_eq!(drawn(&image, 50, 230), [0, 255, 0, 255]);
}

#[test]
fn sizes_in_a_window() {
    for (picture, shown) in [
        ((1131, 658), (1131, 658)),
        ((3840, 2160), (2000, 1125)),
        ((1170, 2532), (555, 1200)),
        ((1400, 20_000), (1400, 20_000)),
        ((4000, 20_000), (2000, 10_000)),
        ((10_000, 20), (2000, 4)),
        ((0, 0), (1, 1)),
    ] {
        let room = (2000, 1200);
        assert_eq!(zooms(picture, room)[0].size(picture, room), shown);
    }
    let room = (500, 500);
    let long = png(&RgbImage::new(20, 10_000)).unwrap();
    let long = large(&long, Zoom::Width, room).unwrap();
    assert_eq!((long.width, long.height), (20, 10_000));
    let slices: Vec<_> = long.slices.iter().map(|s| (s.y, size(&s.image))).collect();
    assert_eq!(
        slices,
        [(0, (20, 4096)), (4096, (20, 4096)), (8192, (20, 1808))]
    );
    let file = png(&flag(1000, 500).to_rgb8()).unwrap();
    let wide = large(&file, Zoom::Whole, room).unwrap();
    assert_eq!((wide.width, wide.height, wide.slices.len()), (500, 250, 1));
    assert_eq!(wide.real, (1000, 500));
    assert_eq!(drawn(&wide.slices[0].image, 5, 5), [0, 0, 255, 255]);
    let real = large(&file, Zoom::Real, (1, 1)).unwrap();
    assert_eq!((real.width, real.height), (1000, 500));
}

#[test]
fn whatever_a_window_cuts_off_can_be_seen_whole() {
    use Zoom::{Real, Whole, Width};
    let room = (881, 601);
    for (picture, ways) in [
        ((800, 600), &[Whole][..]),
        ((1600, 1000), &[Whole, Real]),
        // The screen of a phone, and one with more pixels.
        ((780, 1688), &[Width, Whole]),
        ((1170, 2532), &[Width, Real, Whole]),
        ((10_000, 20), &[Whole, Real]),
    ] {
        assert_eq!(zooms(picture, room), ways, "{picture:?}");
    }
    assert_eq!(Whole.size((780, 1688), room), (278, 601));
    assert_eq!(Width.size((1170, 2532), room), (881, 1907));
    assert_eq!(Real.size((1170, 2532), room), (1170, 2532));
}

/// The graphics card takes no side of more than 16,384 pixels, whichever side it is.
#[test]
fn every_real_pixel_is_in_one_slice() {
    let picture = RgbImage::from_fn(9000, 4200, |x, y| Rgb([(x / 40) as u8, (y / 20) as u8, 7]));
    let real = large(&png(&picture).unwrap(), Zoom::Real, (1, 1)).unwrap();
    let mut pixels = 0;
    for slice in &real.slices {
        let (width, height) = size(&slice.image);
        assert!(width <= SLICE && height <= SLICE);
        pixels += width * height;
        for (x, y) in [(0, 0), (width - 1, height - 1)] {
            let [red, green, _] = picture.get_pixel(slice.x + x, slice.y + y).0;
            assert_eq!(drawn(&slice.image, x, y), [7, green, red, 255]);
        }
    }
    assert_eq!(pixels, 9000 * 4200);
}

#[test]
fn an_original_gets_a_small_version_once() {
    let noise = RgbImage::from_fn(390, 240, |x, y| {
        Rgb([(x * 7 + y * 13) as u8, (x * y) as u8, (x ^ y) as u8])
    });
    let heavy = png(&noise).unwrap();
    assert!(heavy.len() > LIGHT);
    let large = encoded(&flag(1131, 658), ImageFormat::Jpeg);
    for (file, of) in [(large, (400, 233)), (heavy, (390, 240))] {
        let made = small(&file, true).unwrap();
        assert_eq!(size(&made.image), of);
        let again = small(&made.file.unwrap(), false).unwrap();
        assert_eq!(again.image.as_bytes(0), made.image.as_bytes(0));
        assert!(again.file.is_none());
    }
    let light = encoded(&flag(64, 32), ImageFormat::Png);
    assert!(small(&light, true).unwrap().file.is_none());
}

#[test]
fn others_can_paste_a_png() {
    let png = encoded(&flag(64, 32), ImageFormat::Png);
    assert!(for_others(png.clone()).unwrap() == png);
    for format in [ImageFormat::Jpeg, ImageFormat::WebP, ImageFormat::Gif] {
        let file = for_others(encoded(&flag(64, 32), format)).unwrap();
        let again = image::load_from_memory_with_format(&file, ImageFormat::Png).unwrap();
        assert_eq!((again.width(), again.height()), (64, 32), "{format:?}");
    }
    assert_eq!(for_others(vec![]).err(), Some(Fault::Unknown));
}

/// What an agent's tool may hand over. None of them may take the window with it, or its memory.
#[test]
fn a_strange_file_says_what_is_wrong_with_it() {
    let side = encoded(&image::GrayImage::new(30_000, 1).into(), ImageFormat::Png);
    let sides = [Zoom::Real, Zoom::Whole].map(|zoom| large(&side, zoom, (900, 700)));
    assert_eq!(sides.map(|l| l.unwrap().real), [(30_000, 1); 2]);
    let lies = |width: u32, height: u32| {
        let mut file = encoded(&flag(10, 10), ImageFormat::Png);
        file[16..20].copy_from_slice(&width.to_be_bytes());
        file[20..24].copy_from_slice(&height.to_be_bytes());
        let sum = crc(&file[12..29]);
        file[29..33].copy_from_slice(&sum.to_be_bytes());
        file
    };
    for (file, fault) in [
        (lies(32_000, 32_000), Fault::TooLarge),
        (lies(40_000, 10), Fault::TooLarge),
        (lies(u32::MAX, u32::MAX), Fault::TooLarge),
        (lies(3000, 3000), Fault::Broken),
        (lies(0, 10), Fault::Broken),
        (vec![], Fault::Unknown),
        (b"\x89PNG\r\n\x1a\n".to_vec(), Fault::Broken),
        (b"\xff\xd8\xff".to_vec(), Fault::Broken),
        (b"GIF89a".to_vec(), Fault::Broken),
        (b"RIFF\x04\0\0\0WEBP".to_vec(), Fault::Broken),
        (
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec(),
            Fault::Unknown,
        ),
    ] {
        let start = String::from_utf8_lossy(&file[..file.len().min(12)]).into_owned();
        assert_eq!(small(&file, true).err(), Some(fault), "{start}");
        assert_eq!(
            large(&file, Zoom::Real, (1, 1)).err(),
            Some(fault),
            "{start}"
        );
    }
}

fn crc(data: &[u8]) -> u32 {
    let mut sum = u32::MAX;
    for byte in data {
        sum ^= u32::from(*byte);
        for _ in 0..8 {
            sum = (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg());
        }
    }
    !sum
}

#[test]
fn an_animation_stands_still() {
    let mut file = vec![];
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut file);
        for colour in [[255, 0, 0, 255], [0, 0, 255, 255]] {
            let frame = Frame::new(RgbaImage::from_pixel(50, 50, Rgba(colour)));
            encoder.encode_frame(frame).unwrap();
        }
    }
    // Its last picture may be cut off.
    for part in [file.len(), file.len() - 20] {
        let checked = check(file[..part].to_vec()).unwrap();
        assert!(checked.data.starts_with(b"\x89PNG"));
        assert_eq!(checked.image.frame_count(), 1);
        assert_eq!(drawn(&checked.image, 5, 5), [0, 0, 255, 255]);
    }
}
