//! From a file that another program handed over to what the agent gets and to what is drawn. All of it takes time and
//! belongs on a background thread.

use bc_proto::MAX_PICTURE_BYTES;
use gpui::RenderImage;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{
    DynamicImage, Frame, ImageDecoder as _, ImageError, ImageFormat, ImageReader, Limits, RgbImage,
};
use std::io::Cursor;
use std::sync::Arc;

const MAX_SIDE: u32 = 32_767;
const MAX_PIXELS: u64 = 64_000_000;
/// Of the small version: sharp in a box of 320 by 200 on a screen of scale 1.25.
const SMALL: (u32, u32) = (400, 250);
/// The short side of a long picture keeps this much, and the rest of its length is cut off.
const SHORT: u32 = 100;
/// The graphics card takes no picture with a side of more than 16,384 pixels.
const SLICE: u32 = 4096;
/// Up to this many bytes a picture that is small needs no smaller file for lists.
const LIGHT: usize = 128 * 1024;

/// Why a file is not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Unknown,
    Unsupported,
    Broken,
    TooLarge,
}

impl Fault {
    pub fn says(self) -> String {
        match self {
            Self::Unknown => "This is not a picture that can be shown.".into(),
            Self::Unsupported => "This kind of picture cannot be read.".into(),
            Self::Broken => "The picture is incomplete or damaged.".into(),
            Self::TooLarge => format!(
                "The picture is too large. It can have up to {} million pixels, and {MAX_SIDE} on a side.",
                MAX_PIXELS / 1_000_000
            ),
        }
    }

    /// To somebody who attaches it.
    fn advises(self) -> String {
        match self {
            Self::Unknown => {
                "Only PNG, JPEG, WebP, GIF, BMP and TIFF pictures can be attached.".into()
            }
            Self::Unsupported => format!("{} Take a screenshot of it.", self.says()),
            Self::Broken => format!("{} Copy it again.", self.says()),
            Self::TooLarge => self.says(),
        }
    }
}

pub struct Checked {
    /// What the agent gets.
    pub data: Vec<u8>,
    /// For lists. `None` when the file itself is small.
    pub small: Option<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub image: Arc<RenderImage>,
}

/// For lists.
pub struct Small {
    pub image: Arc<RenderImage>,
    /// Of an original that is not small itself: what lists can have from now on.
    pub file: Option<Vec<u8>>,
}

/// All of a picture.
pub struct Large {
    pub width: u32,
    pub height: u32,
    /// The size of the file.
    pub real: (u32, u32),
    pub slices: Vec<Slice>,
}

pub struct Slice {
    pub x: u32,
    pub y: u32,
    pub image: Arc<RenderImage>,
}

struct Decoded {
    /// Upright, and without anything that shows through.
    picture: DynamicImage,
    format: ImageFormat,
    /// The file shows the same.
    faithful: bool,
}

/// Decodes all of it: a picture that the agent cannot read vanishes there without a word. The file stays as it is,
/// unless the agent would see something else than the person. It ignores that a photo is marked as turned, and it may put
/// a drawing without a ground on black. Of an animation both see the first picture.
pub fn check(file: Vec<u8>) -> Result<Checked, String> {
    let Decoded {
        picture,
        format,
        faithful,
    } = decode(&file).map_err(Fault::advises)?;
    let data = if faithful && file.len() <= MAX_PICTURE_BYTES {
        file
    } else {
        rewrite(&picture.to_rgb8(), format).ok_or_else(|| Fault::TooLarge.advises())?
    };
    let (width, height) = (picture.width(), picture.height());
    let reduced = reduce(&picture);
    let small = light(reduced.as_ref(), &picture, data.len());
    Ok(Checked {
        data,
        small,
        width,
        height,
        image: drawable(reduced.unwrap_or(picture)),
    })
}

/// From the version for lists, or from the original when there is none yet.
pub fn small(file: &[u8], original: bool) -> Result<Small, Fault> {
    let picture = decode(file)?.picture;
    let reduced = reduce(&picture);
    let file = original
        .then(|| light(reduced.as_ref(), &picture, file.len()))
        .flatten();
    let image = drawable(reduced.unwrap_or(picture));
    Ok(Small { image, file })
}

/// The file of the small version. `None` when the picture does without.
fn light(reduced: Option<&DynamicImage>, picture: &DynamicImage, bytes: usize) -> Option<Vec<u8>> {
    match reduced {
        Some(small) => png(&small.to_rgb8()),
        // An animation can be small and heavy.
        None if bytes > LIGHT => png(&picture.to_rgb8()),
        None => None,
    }
}

/// For a window with this much room.
pub fn large(file: &[u8], zoom: Zoom, room: (u32, u32)) -> Result<Large, Fault> {
    let mut picture = decode(file)?.picture;
    let real = (picture.width(), picture.height());
    let (width, height) = zoom.size(real, room);
    if (width, height) != real {
        picture = picture.resize_exact(width, height, FilterType::Triangle);
    }
    let starts = |side: u32| (0..side).step_by(SLICE as usize);
    let slices = starts(height).flat_map(|y| starts(width).map(move |x| (x, y)));
    let slices = slices
        .map(|(x, y)| {
            let part = picture.crop_imm(x, y, SLICE.min(width - x), SLICE.min(height - y));
            let image = drawable(part);
            Slice { x, y, image }
        })
        .collect();
    Ok(Large {
        width,
        height,
        real,
        slices,
    })
}

/// What every program can paste: the file itself if it is a PNG, or one of it.
pub fn for_others(file: Vec<u8>) -> Result<Vec<u8>, Fault> {
    let decoded = decode(&file)?;
    if decoded.format == ImageFormat::Png {
        return Ok(file);
    }
    png(&decoded.picture.to_rgb8()).ok_or(Fault::TooLarge)
}

/// The size of the small version. The start of a long picture says more than a thin strip of all of it.
pub fn small_size(width: u32, height: u32) -> (u32, u32) {
    let scale = small_scale(width, height);
    (
        scaled(width, scale).min(SMALL.0),
        scaled(height, scale).min(SMALL.1),
    )
}

/// How much of the width and of the height the small version shows.
pub fn small_part(width: u32, height: u32) -> (f32, f32) {
    let scale = small_scale(width, height);
    let part = |side, max| (fit(side, max) / scale).min(1.) as f32;
    (part(width, SMALL.0), part(height, SMALL.1))
}

/// How a window shows a picture. None of them enlarges it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zoom {
    /// All of it at once.
    Whole,
    /// It can be higher than the window.
    Width,
    /// Every pixel of it.
    Real,
}

impl Zoom {
    pub fn size(self, (width, height): (u32, u32), room: (u32, u32)) -> (u32, u32) {
        let wide = fit(width, room.0).min(1.);
        let scale = match self {
            Self::Whole => wide.min(fit(height, room.1)),
            Self::Width => wide,
            Self::Real => 1.,
        };
        (scaled(width, scale), scaled(height, scale))
    }
}

/// Those that differ, and the one to begin with. A page that all at once would be a thin strip fills the width at first.
pub fn zooms(picture: (u32, u32), room: (u32, u32)) -> Vec<Zoom> {
    let width = |zoom: Zoom| zoom.size(picture, room).0;
    let mut zooms = match width(Zoom::Whole) * 5 < width(Zoom::Width) * 2 {
        true => vec![Zoom::Width, Zoom::Real, Zoom::Whole],
        false => vec![Zoom::Whole, Zoom::Real],
    };
    zooms.dedup_by_key(|zoom| zoom.size(picture, room));
    zooms
}

fn small_scale(width: u32, height: u32) -> f64 {
    let all = fit(width, SMALL.0).min(fit(height, SMALL.1));
    all.max(fit(width.min(height), SHORT)).min(1.)
}

fn fit(side: u32, max: u32) -> f64 {
    f64::from(max) / f64::from(side.max(1))
}

fn scaled(side: u32, scale: f64) -> u32 {
    ((f64::from(side) * scale).round() as u32).max(1)
}

/// A damaged file can make a decoder panic, and a task that panics takes the whole window with it.
fn decode(file: &[u8]) -> Result<Decoded, Fault> {
    std::panic::catch_unwind(|| decoded(file)).unwrap_or(Err(Fault::Broken))
}

fn decoded(file: &[u8]) -> Result<Decoded, Fault> {
    use ImageFormat::{Bmp, Gif, Jpeg, Png, Tiff, WebP};
    let mut reader = ImageReader::new(Cursor::new(file))
        .with_guessed_format()
        .map_err(|_| Fault::Unknown)?;
    let format = reader
        .format()
        .filter(|f| matches!(f, Png | Jpeg | WebP | Gif | Bmp | Tiff))
        .ok_or(Fault::Unknown)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_PIXELS * 4);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(why)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS || decoder.total_bytes() > MAX_PIXELS * 4 {
        return Err(Fault::TooLarge);
    }
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).map_err(why)?;
    if width == 0 || height == 0 || (format == Jpeg && !has_end(file)) {
        return Err(Fault::Broken);
    }
    // Of several pictures only the first was decoded, and what comes after it may be cut off.
    let whole = match format {
        Png => file.ends_with(b"IEND\xae\x42\x60\x82"),
        WebP => (file.get(4..).and_then(|f| f.first_chunk()))
            .is_some_and(|size| u32::from_le_bytes(*size) as usize + 8 <= file.len()),
        _ => format == Jpeg,
    };
    let mut faithful = whole && turned == Orientation::NoTransforms;
    picture.apply_orientation(turned);
    if picture.has_alpha() {
        let mut pixels = picture.into_rgba8();
        for pixel in pixels.pixels_mut().filter(|p| p.0[3] < 255) {
            faithful = false;
            let alpha = u16::from(pixel.0[3]);
            for part in &mut pixel.0 {
                *part = ((u16::from(*part) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
            }
            pixel.0[3] = 255;
        }
        picture = pixels.into();
    }
    Ok(Decoded {
        picture,
        format,
        faithful,
    })
}

fn why(error: ImageError) -> Fault {
    match error {
        ImageError::Limits(_) => Fault::TooLarge,
        ImageError::Unsupported(_) => Fault::Unsupported,
        _ => Fault::Broken,
    }
}

/// The decoder paints what is missing at the end of a JPEG grey and says nothing. The preview inside the header of a
/// photo has an end of its own, so the parts are walked one by one.
fn has_end(file: &[u8]) -> bool {
    let mut rest = file.get(2..).unwrap_or_default();
    // Inside the picture 0xFF stands before a zero or a mark to start again from.
    while let Some(at) = rest
        .windows(2)
        .position(|w| w[0] == 0xff && !matches!(w[1], 0 | 0xff | 0xd0..=0xd7))
    {
        if rest[at + 1] == 0xd9 {
            return true;
        }
        let Some(&[high, low]) = rest.get(at + 2..).and_then(|r| r.first_chunk()) else {
            return false;
        };
        let length = usize::from(u16::from_be_bytes([high, low]));
        rest = rest.get(at + 2 + length..).unwrap_or_default();
    }
    false
}

fn rewrite(picture: &RgbImage, format: ImageFormat) -> Option<Vec<u8>> {
    let file = (format != ImageFormat::Jpeg)
        .then(|| png(picture))
        .flatten();
    file.filter(|f| f.len() <= MAX_PICTURE_BYTES)
        .or_else(|| jpeg(picture))
        .filter(|f| f.len() <= MAX_PICTURE_BYTES)
}

fn png(picture: &RgbImage) -> Option<Vec<u8>> {
    let mut file = vec![];
    // Its default is fast. Anything better takes 13 to 45 times as long.
    picture
        .write_with_encoder(PngEncoder::new(&mut file))
        .ok()?;
    Some(file)
}

fn jpeg(picture: &RgbImage) -> Option<Vec<u8>> {
    let mut file = vec![];
    picture
        .write_with_encoder(JpegEncoder::new_with_quality(&mut file, 90))
        .ok()?;
    Some(file)
}

/// `None` when it is small already.
fn reduce(picture: &DynamicImage) -> Option<DynamicImage> {
    let (width, height) = (picture.width(), picture.height());
    let to = small_size(width, height);
    if to == (width, height) {
        return None;
    }
    let scale = small_scale(width, height);
    let shown = (
        scaled(to.0, 1. / scale).min(width),
        scaled(to.1, 1. / scale).min(height),
    );
    let start;
    let picture = if shown == (width, height) {
        picture
    } else {
        start = picture.crop_imm(0, 0, shown.0, shown.1);
        &start
    };
    // Averages whole blocks first: as good as a slow filter, in a quarter of the time.
    let halfway = (shown.0 > to.0 * 4 && shown.1 > to.1 * 4)
        .then(|| picture.thumbnail_exact(to.0 * 2, to.1 * 2));
    let picture = halfway.as_ref().unwrap_or(picture);
    Some(picture.resize_exact(to.0, to.1, FilterType::Triangle))
}

pub(crate) fn drawable(picture: DynamicImage) -> Arc<RenderImage> {
    let mut pixels = picture.into_rgba8();
    // GPUI wants blue first.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

#[cfg(test)]
mod tests;
