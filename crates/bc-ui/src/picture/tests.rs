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
            let again = super::small(&file).unwrap();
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
            assert_eq!(error.as_deref(), Some(BROKEN), "{format:?} {part}");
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
    assert_eq!(check(file.clone()).err().unwrap(), BROKEN);
    assert!(small(&file).is_none());
    assert!(large(&file, 100, 100).is_none());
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
    assert_eq!(check(file).err().unwrap(), UNSUPPORTED);
}

#[test]
fn the_end_of_a_photo_is_not_that_of_its_preview() {
    let preview = encoded(&flag(16, 16), ImageFormat::Jpeg);
    let photo = encoded(&flag(200, 100), ImageFormat::Jpeg);
    let length = (preview.len() as u16 + 2).to_be_bytes();
    let file = [&photo[..2], b"\xff\xe1", &length, &preview, &photo[2..]].concat();
    assert!(check(file.clone()).is_ok());
    let cut = file[..file.len() - 40].to_vec();
    assert_eq!(check(cut).err().as_deref(), Some(BROKEN));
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
        assert_eq!(check(file.to_vec()).err().as_deref(), Some(UNKNOWN));
    }
    // It says 100,000 x 100,000 and has no more than that.
    let mut huge = encoded(&flag(1, 1), ImageFormat::Bmp);
    huge[18..22].copy_from_slice(&100_000_u32.to_le_bytes());
    huge[22..26].copy_from_slice(&100_000_u32.to_le_bytes());
    assert!(check(huge).is_err());
    let grey = image::GrayImage::new(8001, 8001);
    let file = encoded(&grey.into(), ImageFormat::Png);
    assert_eq!(check(file).err(), Some(too_large()));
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
        assert_eq!(large_size(picture.0, picture.1, 2000, 1200), shown);
    }
    let long = large(&png(&RgbImage::new(20, 10_000)).unwrap(), 500, 500).unwrap();
    assert_eq!((long.width, long.height), (20, 10_000));
    let slices: Vec<_> = long.slices.iter().map(|s| size(s)).collect();
    assert_eq!(slices, [(20, 4096), (20, 4096), (20, 1808)]);
    let wide = large(&png(&flag(1000, 500).to_rgb8()).unwrap(), 500, 500).unwrap();
    assert_eq!((wide.width, wide.height, wide.slices.len()), (500, 250, 1));
    assert_eq!(drawn(&wide.slices[0], 5, 5), [0, 0, 255, 255]);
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
