//! Image thumbnails, decoded with the `image` crate on a background thread. Windows
//! thumbnail providers are not used since they are third-party shell extensions.
//! Local disks only; the caller decides.

use std::io::Cursor;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::exif::PhotoInfo;

/// Longest thumbnail side in pixels when nothing asks for a particular size (drag images). The
/// grid asks for [`source_size`] of its current icon size instead.
pub const THUMBNAIL_SIZE: u32 = 192;

/// Sizes thumbnails are decoded at. A few fixed steps rather than the exact pixel size, so
/// switching icon sizes or moving between monitors reuses what is cached, and every step is at
/// least as large as what it is drawn at.
pub const SOURCE_SIZES: [u32; 6] = [96, 128, 192, 256, 384, 512];

/// Decode size for a thumbnail drawn `logical` pixels wide on a display scaled by `scale`: the
/// smallest of [`SOURCE_SIZES`] that covers the physical size, so it stays sharp on high DPI.
pub fn source_size(logical: f32, scale: f32) -> u32 {
    let physical = (logical * scale.max(1.)).ceil();
    SOURCE_SIZES
        .into_iter()
        .find(|&s| f64::from(s) >= f64::from(physical))
        .unwrap_or(SOURCE_SIZES[SOURCE_SIZES.len() - 1])
}

/// Decode allocation cap, to reject tiny files that expand into huge images (malicious or corrupt).
const MAX_DECODE_ALLOC: u64 = 512 * 1024 * 1024;

/// Why an image could not be decoded. Display is the `image` crate's message.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    /// Reading the header to detect the format failed.
    #[error("{source}")]
    Sniff {
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// Unknown format, or the decoder could not be set up (bad header, size over the limit).
    #[error("{source}")]
    Format {
        /// Underlying error.
        #[source]
        source: image::ImageError,
    },
    /// The pixel data could not be decoded (truncated or corrupt).
    #[error("{source}")]
    Pixels {
        /// Underlying error.
        #[source]
        source: image::ImageError,
    },
    /// The decoded image would take more memory than [`MAX_DECODE_ALLOC`] allows.
    #[error("the image decodes to {bytes} bytes, over the decode limit")]
    TooLarge {
        /// Size of the decoded pixels.
        bytes: u64,
    },
}

/// Decoded, downscaled image ready for display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumbnail {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// RGBA8, straight alpha, rows top to bottom.
    pub rgba: Vec<u8>,
}

impl Thumbnail {
    /// Whether the pixel buffer is as long as the size says.
    fn is_whole(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.rgba.len() as u64 == u64::from(self.width) * u64::from(self.height) * 4
    }

    /// Draws `overlay` (RGBA, straight alpha) over the bottom-left square of this picture, `side`
    /// pixels wide (at most the whole picture), stretched or shrunk to it: each pixel takes the
    /// average of the overlay pixels it covers, weighted by their alpha, so the edges of a 256 px
    /// overlay stay smooth at 64 px. For the shortcut arrow on a link's icon
    /// ([`link_overlay_side`]). Does nothing when either picture is empty or its buffer is the
    /// wrong length.
    pub fn draw_overlay(&mut self, overlay: &Self, side: u32) {
        if !self.is_whole() || !overlay.is_whole() {
            return;
        }
        let width = self.width as usize;
        let side = side.max(1) as usize;
        let (w, h) = (width.min(side), (self.height as usize).min(side));
        let top = self.height as usize - h;
        let (ow, oh) = (overlay.width as usize, overlay.height as usize);
        for y in 0..h {
            let (y0, y1) = (y * oh / h, ((y + 1) * oh / h).max(y * oh / h + 1).min(oh));
            for x in 0..w {
                let (x0, x1) = (x * ow / w, ((x + 1) * ow / w).max(x * ow / w + 1).min(ow));
                // Sums of alpha and of colour times alpha over the covered overlay pixels.
                let (mut alpha, mut red, mut green, mut blue) = (0u64, 0u64, 0u64, 0u64);
                for oy in y0..y1 {
                    for p in overlay.rgba[(oy * ow + x0) * 4..(oy * ow + x1) * 4]
                        .as_chunks::<4>()
                        .0
                    {
                        let a = u64::from(p[3]);
                        alpha += a;
                        red += u64::from(p[0]) * a;
                        green += u64::from(p[1]) * a;
                        blue += u64::from(p[2]) * a;
                    }
                }
                let count = ((y1 - y0) * (x1 - x0)) as u64;
                let top_a = alpha / count;
                if top_a == 0 {
                    continue;
                }
                // The overlay's colour times its alpha, 0 to 255 * 255.
                let ink = [red, green, blue].map(|c| c / count);
                let at = ((top + y) * width + x) * 4;
                let px = &mut self.rgba[at..at + 4];
                let base_a = u64::from(px[3]);
                let keep = 255 - top_a;
                let out_a = top_a + base_a * keep / 255;
                for (c, over) in px[..3].iter_mut().zip(ink) {
                    let under = u64::from(*c) * base_a;
                    let weighted = over + under * keep / 255;
                    *c = u8::try_from((weighted / out_a).min(255)).unwrap_or(255);
                }
                px[3] = u8::try_from(out_a.min(255)).unwrap_or(255);
            }
        }
    }
}

/// How wide Windows' shortcut overlay is drawn on an icon drawn `icon` wide, both in pixels at
/// 100% (#851). The arrow takes up the overlay's bottom-left two fifths. As File Explorer has it:
/// a small icon's overlay is the icon's size, a medium icon's (48) is 32, and from large icons
/// (96) up it stays 48, so the arrow doesn't grow with the picture.
pub fn link_overlay_side(icon: f32) -> f32 {
    icon.min(24. + (icon - 24.) / 3.).min(48.)
}

/// Photo for the preview: downscaled image, original size (after EXIF rotation), capture info.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Photo {
    /// Downscaled, upright image for display.
    pub image: Thumbnail,
    /// Original width in pixels, after EXIF rotation.
    pub width: u32,
    /// Original height in pixels, after EXIF rotation.
    pub height: u32,
    /// Capture info from EXIF; `None` if there is none.
    pub info: Option<PhotoInfo>,
}

/// Thumbnail from file content (format sniffed from content, not extension). Phone photos are
/// rotated upright per EXIF.
pub fn decode_thumbnail(bytes: &[u8], max_side: u32) -> Result<Thumbnail, DecodeError> {
    decode_photo(bytes, max_side).map(|p| p.image)
}

/// Decodes a whole picture of a known format that Arke or Windows made. For the user's own files
/// use [`decode_photo`], which limits memory.
///
/// The other crates call this rather than the `image` crate: each crate that decodes a picture
/// gets its own copy of every decoder in the exe, and the linker can't tell they are the same.
#[inline(never)]
pub fn load_image(bytes: &[u8], format: ImageFormat) -> image::ImageResult<DynamicImage> {
    image::load_from_memory_with_format(bytes, format)
}

/// Like [`decode_thumbnail`], plus original size and capture info for the preview pane.
///
/// Memory stays low however big the image: a JPEG is decoded straight at a reduced size where
/// that still covers `max_side`, and the image is shrunk before it is turned upright, so no
/// second full-size copy is made. What must be decoded at full size and is big takes turns with
/// other such decodes (thumbnail threads run side by side).
pub fn decode_photo(bytes: &[u8], max_side: u32) -> Result<Photo, DecodeError> {
    decode_photo_with(bytes, max_side, None)
}

/// [`decode_photo`], turned by `fallback` (an EXIF orientation, 1 to 8) when the picture doesn't
/// say how itself: a camera's raw file says how its preview is to be turned (#333).
pub fn decode_photo_with(
    bytes: &[u8],
    max_side: u32,
    fallback: Option<u16>,
) -> Result<Photo, DecodeError> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|source| DecodeError::Sniff { source })?;
    let format = reader.format();
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|source| DecodeError::Format { source })?;
    let orientation = decoder
        .orientation()
        .ok()
        .filter(|o| *o != Orientation::NoTransforms)
        .or_else(|| {
            fallback
                .and_then(|v| u8::try_from(v).ok())
                .and_then(Orientation::from_exif)
        });
    let info = decoder
        .exif_metadata()
        .ok()
        .flatten()
        .and_then(|raw| crate::exif::parse(&raw));
    let (raw_width, raw_height) = decoder.dimensions();
    let (width, height) = if orientation.is_some_and(turns_sideways) {
        (raw_height, raw_width)
    } else {
        (raw_width, raw_height)
    };
    let scaled = (format == Some(ImageFormat::Jpeg)
        && (raw_width > max_side || raw_height > max_side))
        .then(|| jpeg_scaled(bytes, raw_width, raw_height, max_side))
        .flatten();
    let mut small = if let Some(image) = scaled {
        fit(image, max_side)
    } else {
        let bytes = decoder.total_bytes();
        if bytes > MAX_DECODE_ALLOC {
            return Err(DecodeError::TooLarge { bytes });
        }
        let big = bytes > BIG_DECODE;
        let _turn = big.then(|| BIG_DECODES.lock());
        #[cfg(test)]
        let _probe = big.then(probe::enter);
        let image =
            DynamicImage::from_decoder(decoder).map_err(|source| DecodeError::Pixels { source })?;
        // Shrunk before the turn ends, so only one full-size image is held at a time.
        fit(image, max_side)
    };
    if let Some(orientation) = orientation {
        small.apply_orientation(orientation);
    }
    let rgba = small.to_rgba8();
    Ok(Photo {
        image: Thumbnail {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        },
        width,
        height,
        info,
    })
}

/// How much of the start of an Illustrator file is searched for its XMP thumbnail: Illustrator
/// writes the metadata among the first objects, and most files are smaller than this anyway.
pub const DESIGN_HEAD: u64 = 8 * 1024 * 1024;

/// The thumbnail a design file carries (#365; an EPUB's cover, #748), fitted within `max_side`: Photoshop's from its
/// image resources (a few small reads at the start, whatever the file's size), Illustrator's from
/// the XMP in the first [`DESIGN_HEAD`] bytes. `None` when it carries none or it doesn't decode.
/// Background thread.
pub fn design_thumbnail(
    fs: &dyn crate::Fs,
    path: &std::path::Path,
    design: crate::filetype::DesignFile,
    max_side: u32,
) -> Option<Thumbnail> {
    let embedded = match design {
        crate::filetype::DesignFile::Photoshop => {
            let mut reader = fs.open(path).ok()?;
            crate::design::psd_thumbnail(&mut reader)?
        }
        crate::filetype::DesignFile::Epub => crate::epub::epub_cover(fs.open(path).ok()?)?,
        crate::filetype::DesignFile::Illustrator => {
            crate::design::xmp_thumbnail(&fs.read_head(path, DESIGN_HEAD).ok()?)?
        }
    };
    embedded_thumbnail(&embedded, max_side)
}

/// A camera raw file's own preview (#333) as a photo for the preview pane and Quick Look: the
/// JPEG it carries ([`crate::raw`]), fitted within `max_side` and turned as the raw file says,
/// with the raw file's size and capture info where it gives them. Reads only the file's start
/// and the preview itself. `None` when it carries none this can show. Background thread.
pub fn raw_photo(fs: &dyn crate::Fs, path: &std::path::Path, max_side: u32) -> Option<Photo> {
    let mut file = fs.open(path).ok()?;
    let preview = crate::raw::embedded_preview(&mut *file)?;
    let mut photo = decode_photo_with(&preview.jpeg, max_side, preview.orientation).ok()?;
    let sideways = matches!(preview.orientation, Some(5..=8));
    if let Some((w, h)) = preview.size {
        (photo.width, photo.height) = if sideways { (h, w) } else { (w, h) };
    }
    if preview.info.is_some() {
        photo.info = preview.info;
    }
    Some(photo)
}

/// A camera raw file's thumbnail: [`raw_photo`]'s picture. Background thread.
pub fn raw_thumbnail(
    fs: &dyn crate::Fs,
    path: &std::path::Path,
    max_side: u32,
) -> Option<Thumbnail> {
    raw_photo(fs, path, max_side).map(|photo| photo.image)
}

/// An embedded JPEG decoded and fitted within `max_side`, red and blue put back where they were
/// swapped.
fn embedded_thumbnail(embedded: &crate::design::Embedded, max_side: u32) -> Option<Thumbnail> {
    let mut thumb = decode_thumbnail(&embedded.jpeg, max_side).ok()?;
    if embedded.bgr {
        for p in thumb.rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
    }
    Some(thumb)
}

/// `image` shrunk to fit in `max_side` × `max_side`; never enlarged.
fn fit(image: DynamicImage, max_side: u32) -> DynamicImage {
    // thumbnail() uses a faster downscaler than resize(), better for many thumbnails.
    if image.width() > max_side || image.height() > max_side {
        image.thumbnail(max_side, max_side)
    } else {
        image
    }
}

/// An orientation that swaps width and height.
const fn turns_sideways(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

/// A `width`×`height` JPEG decoded at 1/2, 1/4 or 1/8 of its size (scaled in the DCT, so the
/// full-size pixels never exist), the smallest of those that still covers the thumbnail fitting
/// `max_side`. `None` when no reduction covers it, or that decoder can't (CMYK, 12-bit, or a
/// file it rejects); the full-size decoder does it then.
fn jpeg_scaled(bytes: &[u8], width: u32, height: u32, max_side: u32) -> Option<DynamicImage> {
    let fit = f64::from(max_side) / f64::from(width.max(height));
    let want = |side: u32| ((f64::from(side) * fit).ceil() as u16).max(1);
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.set_max_decoding_buffer_size(MAX_DECODE_ALLOC as usize);
    decoder.read_info().ok()?;
    let (w, h) = decoder.scale(want(width), want(height)).ok()?;
    // Not reduced at all: the usual decoder is faster for that.
    if u32::from(w) >= width {
        return None;
    }
    let pixels = decoder.decode().ok()?;
    let (w, h) = (u32::from(w), u32::from(h));
    match decoder.info()?.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            image::RgbImage::from_raw(w, h, pixels).map(DynamicImage::ImageRgb8)
        }
        jpeg_decoder::PixelFormat::L8 => {
            image::GrayImage::from_raw(w, h, pixels).map(DynamicImage::ImageLuma8)
        }
        _ => None,
    }
}

/// Full-size decodes at least this large (decoded bytes, about 8 megapixels of RGB) take turns.
const BIG_DECODE: u64 = 24 * 1024 * 1024;

/// Held by a big full-size decode, until its image is shrunk.
static BIG_DECODES: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Counts full-size decodes of big images running at once (tests check they take turns).
#[cfg(test)]
mod probe {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NOW: AtomicUsize = AtomicUsize::new(0);
    pub(super) static MOST: AtomicUsize = AtomicUsize::new(0);

    pub(super) struct Running;

    pub(super) fn enter() -> Running {
        let now = NOW.fetch_add(1, Ordering::SeqCst) + 1;
        MOST.fetch_max(now, Ordering::SeqCst);
        Running
    }

    impl Drop for Running {
        fn drop(&mut self) {
            NOW.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};

    /// Tests that decode big images take turns, so the allocation peak measured is one test's.
    static BIG: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

    fn solid(side: u32, rgba: [u8; 4]) -> Thumbnail {
        Thumbnail {
            width: side,
            height: side,
            rgba: rgba.repeat((side * side) as usize),
        }
    }

    #[test]
    fn an_overlay_covers_only_its_own_corner_at_any_size() {
        // An 8 px overlay, opaque blue in its bottom-left quarter, over a 4 px red icon.
        let mut arrow = solid(8, [0; 4]);
        for y in 4..8usize {
            for x in 0..4usize {
                let at = (y * 8 + x) * 4;
                arrow.rgba[at..at + 4].copy_from_slice(&[0, 0, 255, 255]);
            }
        }
        let mut icon = solid(4, [255, 0, 0, 255]);
        // In the bottom-left half: the arrow is that half's bottom-left quarter, one pixel.
        let mut small = icon.clone();
        small.draw_overlay(&arrow, 2);
        let drawn = |t: &Thumbnail| -> Vec<usize> {
            let pixels = t.rgba.as_chunks::<4>().0.iter().enumerate();
            pixels.filter(|(_, p)| p[2] > 0).map(|(i, _)| i).collect()
        };
        assert_eq!(drawn(&small), [12]);
        icon.draw_overlay(&arrow, 4);
        let pixel = |x: usize, y: usize| icon.rgba[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4].to_vec();
        for (x, y) in [(0, 2), (1, 2), (0, 3), (1, 3)] {
            assert_eq!(pixel(x, y), [0, 0, 255, 255], "arrow at {x},{y}");
        }
        for (x, y) in [(0, 0), (3, 0), (2, 2), (3, 3), (1, 1)] {
            assert_eq!(pixel(x, y), [255, 0, 0, 255], "icon at {x},{y}");
        }
    }

    #[test]
    fn a_half_clear_overlay_blends_and_a_clear_one_changes_nothing() {
        let mut icon = solid(2, [200, 200, 200, 255]);
        icon.draw_overlay(&solid(2, [0, 0, 0, 0]), 2);
        assert_eq!(icon, solid(2, [200, 200, 200, 255]));
        icon.draw_overlay(&solid(2, [0, 0, 0, 128]), 2);
        let [r, g, b, a] = [icon.rgba[0], icon.rgba[1], icon.rgba[2], icon.rgba[3]];
        assert_eq!((r, g, b, a), (r, r, r, 255));
        assert!((98..=102).contains(&r), "about half as dark: {r}");
    }

    #[test]
    fn an_overlay_over_a_clear_icon_keeps_its_colour() {
        let mut icon = solid(2, [0; 4]);
        icon.draw_overlay(&solid(2, [10, 20, 30, 128]), 9);
        assert_eq!(&icon.rgba[..4], &[10, 20, 30, 128]);
    }

    #[test]
    fn the_shortcut_overlay_stops_growing_with_the_icon() {
        let sides = [16., 24., 48., 96., 256.].map(link_overlay_side);
        assert_eq!(sides, [16., 24., 32., 48., 48.]);
    }

    #[test]
    fn a_broken_overlay_is_ignored() {
        let mut icon = solid(2, [1, 2, 3, 255]);
        let broken = Thumbnail {
            width: 4,
            height: 4,
            rgba: vec![9; 8],
        };
        icon.draw_overlay(&broken, 2);
        assert_eq!(icon, solid(2, [1, 2, 3, 255]));
    }

    /// A `w`×`h` JPEG of a gradient, with an EXIF orientation when given.
    fn jpeg_bytes(w: u32, h: u32, orientation: Option<u16>) -> Vec<u8> {
        use image::codecs::jpeg::JpegEncoder;
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
        });
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 80)
            .encode_image(&img)
            .unwrap();
        let Some(orientation) = orientation else {
            return jpeg;
        };
        // APP1 with a little-endian TIFF holding only IFD0's orientation.
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&orientation.to_le_bytes());
        tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(tiff);
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend_from_slice(&u16::try_from(app1.len() + 2).unwrap().to_be_bytes());
        out.extend(app1);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    /// A portrait phone photo (landscape pixels, EXIF says turn it): the thumbnail comes out
    /// upright, and decoding it never holds anything near the full-size image.
    #[test]
    fn a_large_portrait_photo_is_shrunk_before_it_is_turned() {
        let _turn = BIG.lock();
        let bytes = jpeg_bytes(4000, 3000, Some(6));
        let full = 4000 * 3000 * 3;
        let (photo, peak) = crate::alloc_peak::during(|| decode_photo(&bytes, 512).unwrap());
        assert_eq!((photo.width, photo.height), (3000, 4000), "upright size");
        assert_eq!((photo.image.width, photo.image.height), (384, 512));
        assert!(
            peak < full / 4,
            "peak {} MB while decoding a {} MB image",
            peak >> 20,
            full >> 20
        );
    }

    /// A big JPEG is decoded at a quarter of its size here, the smallest reduction that still
    /// covers a 512 px thumbnail.
    #[test]
    fn large_jpegs_decode_at_a_reduced_size() {
        let _turn = BIG.lock();
        let bytes = jpeg_bytes(4000, 3000, Some(6));
        let image = jpeg_scaled(&bytes, 4000, 3000, 512).expect("a reduced decode");
        assert_eq!((image.width(), image.height()), (1000, 750));
    }

    /// The pixels turn too: the top-left of the upright thumbnail is the original's bottom-left.
    #[test]
    fn a_shrunk_photo_is_turned_the_right_way() {
        let mut img = image::RgbImage::from_pixel(1200, 800, image::Rgb([0, 0, 255]));
        for y in 600..800 {
            for x in 0..300 {
                img.put_pixel(x, y, image::Rgb([255, 0, 0]));
            }
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode_image(&img)
            .unwrap();
        let mut tagged = jpeg_bytes(8, 8, Some(6));
        // Same EXIF header, this image's data.
        let header = 4 + usize::from(u16::from_be_bytes([tagged[4], tagged[5]]));
        tagged.truncate(header);
        tagged.extend_from_slice(&jpeg[2..]);
        let t = decode_thumbnail(&tagged, 120).unwrap();
        assert_eq!((t.width, t.height), (80, 120));
        let px = &t.rgba[..4];
        assert!(px[0] > 200 && px[2] < 60, "top-left is red: {px:?}");
    }

    /// Big images that must be decoded at full size take turns instead of all being held at once.
    #[test]
    fn large_images_decode_one_at_a_time() {
        let _turn = BIG.lock();
        let bytes = png_bytes(3000, 2500);
        let start = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    start.wait();
                    decode_thumbnail(&bytes, 256).unwrap();
                });
            }
        });
        assert_eq!(probe::MOST.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// A PNG that is nothing but a header claiming `w`×`h` RGBA pixels.
    fn png_claiming(w: u32, h: u32) -> Vec<u8> {
        fn crc(data: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &byte in data {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = if crc & 1 == 1 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(&ihdr);
        out.extend_from_slice(&crc(&ihdr).to_be_bytes());
        // The decoder reads the header up to the first image data, so there must be some.
        for chunk in [&b"IDAT"[..], &b"IEND"[..]] {
            out.extend_from_slice(&0u32.to_be_bytes());
            out.extend_from_slice(chunk);
            out.extend_from_slice(&crc(chunk).to_be_bytes());
        }
        out
    }

    /// An image too big to decode is refused before its pixels take any memory.
    #[test]
    fn an_image_claiming_huge_dimensions_is_refused() {
        assert!(decode_thumbnail(&png_claiming(40_000, 40_000), 256).is_err());
    }

    pub(crate) fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_fn(w, h, |x, _| Rgba([(x % 256) as u8, 10, 200, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn shrinks_keeping_aspect_ratio() {
        let t = decode_thumbnail(&png_bytes(800, 400), THUMBNAIL_SIZE).unwrap();
        assert_eq!((t.width, t.height), (192, 96));
        assert_eq!(t.rgba.len(), 192 * 96 * 4);
    }

    #[test]
    fn photo_keeps_the_original_size() {
        let p = decode_photo(&png_bytes(800, 400), THUMBNAIL_SIZE).unwrap();
        assert_eq!((p.width, p.height), (800, 400));
        assert_eq!((p.image.width, p.image.height), (192, 96));
        assert_eq!(p.info, None);
    }

    /// Portrait phone photo: pixels are landscape and EXIF says rotate 90 degrees.
    #[test]
    fn jpeg_is_turned_upright_and_exif_is_read() {
        use image::codecs::jpeg::JpegEncoder;
        let img = RgbaImage::from_pixel(40, 20, Rgba([200, 30, 30, 255]));
        let mut jpeg = Vec::new();
        JpegEncoder::new(&mut jpeg)
            .encode_image(&DynamicImage::ImageRgba8(img).to_rgb8())
            .unwrap();
        // Insert APP1 (Exif) after SOI: orientation 6 = rotate 90 clockwise, plus camera info.
        let mut exif = crate::exif::fixtures::sample();
        let tiff = exif.split_off(6);
        let mut tiff = with_orientation(&tiff, 6);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.append(&mut tiff);
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend_from_slice(&u16::try_from(app1.len() + 2).unwrap().to_be_bytes());
        out.extend(app1);
        out.extend_from_slice(&jpeg[2..]);
        let p = decode_photo(&out, 1000).unwrap();
        assert_eq!((p.width, p.height), (20, 40), "portrait after rotation");
        assert_eq!(
            p.info.and_then(|i| i.camera).as_deref(),
            Some("Canon EOS R6")
        );
    }

    /// Adds an orientation field to IFD0 of the sample EXIF (big-endian).
    fn with_orientation(tiff: &[u8], orientation: u16) -> Vec<u8> {
        // The sample IFD0 is at offset 8 with 3 entries; making it 4 inserts 12 bytes, shifting
        // every later offset by 12.
        let mut out = tiff[..8].to_vec();
        out.extend_from_slice(&4u16.to_be_bytes());
        let shift = 12u32;
        for i in 0..3 {
            let entry = &tiff[10 + i * 12..22 + i * 12];
            let mut e = entry.to_vec();
            let kind = u16::from_be_bytes([e[2], e[3]]);
            let count = u32::from_be_bytes([e[4], e[5], e[6], e[7]]);
            let inline = kind == 2 && count <= 4;
            if !inline {
                let v = u32::from_be_bytes([e[8], e[9], e[10], e[11]]) + shift;
                e[8..12].copy_from_slice(&v.to_be_bytes());
            }
            out.extend(e);
        }
        out.extend_from_slice(&0x0112u16.to_be_bytes());
        out.extend_from_slice(&3u16.to_be_bytes());
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(&orientation.to_be_bytes());
        out.extend_from_slice(&[0, 0]);
        // IFD0's next-IFD pointer and the data after it; offsets inside the Exif IFD shift too.
        out.extend_from_slice(&tiff[46..50]);
        let exif_at = 50usize;
        let count = u16::from_be_bytes([tiff[exif_at], tiff[exif_at + 1]]);
        out.extend_from_slice(&tiff[exif_at..exif_at + 2]);
        for i in 0..usize::from(count) {
            let start = exif_at + 2 + i * 12;
            let mut e = tiff[start..start + 12].to_vec();
            let kind = u16::from_be_bytes([e[2], e[3]]);
            let count = u32::from_be_bytes([e[4], e[5], e[6], e[7]]);
            let size = match kind {
                2 => count,
                3 => count * 2,
                _ => count * 8,
            };
            if size > 4 {
                let v = u32::from_be_bytes([e[8], e[9], e[10], e[11]]) + shift;
                e[8..12].copy_from_slice(&v.to_be_bytes());
            }
            out.extend(e);
        }
        out.extend_from_slice(&tiff[exif_at + 2 + usize::from(count) * 12..]);
        out
    }

    /// A camera raw file (#333) shows the JPEG it carries, turned as the raw file says (its
    /// preview is stored the way the sensor was), with the raw picture's size.
    #[test]
    fn a_raw_file_shows_its_own_preview_turned_upright() {
        let fs = crate::fake::FakeFs::new();
        let jpeg = jpeg_bytes(300, 200, None);
        // A lossless "sensor" JPEG beside it, which must not be taken.
        let mut sensor = jpeg_bytes(64, 64, None);
        let sof = sensor.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        sensor[sof + 1] = 0xC3;
        let raw = crate::raw::fixtures::tiff_raw(6, &[], &jpeg, &sensor);
        fs.set_content(r"C:\shots\a.nef", raw);
        let photo = raw_photo(fs.as_ref(), std::path::Path::new(r"C:\shots\a.nef"), 120).unwrap();
        assert_eq!(
            (photo.image.width, photo.image.height),
            (80, 120),
            "upright"
        );
        assert_eq!((photo.width, photo.height), (200, 300));
        assert!(
            raw_thumbnail(fs.as_ref(), std::path::Path::new(r"C:\shots\none.nef"), 96).is_none()
        );
    }

    /// A design file's embedded JPEG decodes like any thumbnail; Photoshop 4's has red and blue
    /// the other way round, and is put right.
    #[test]
    fn embedded_pictures_decode_and_bgr_ones_are_put_right() {
        let red = image::RgbImage::from_pixel(160, 90, image::Rgb([230, 20, 20]));
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode_image(&red)
            .unwrap();
        let rgb = crate::design::Embedded {
            jpeg: jpeg.clone(),
            bgr: false,
        };
        let t = embedded_thumbnail(&rgb, 96).unwrap();
        assert_eq!((t.width, t.height), (96, 54));
        assert!(t.rgba[0] > 200 && t.rgba[2] < 60, "red: {:?}", &t.rgba[..4]);
        let bgr = crate::design::Embedded { jpeg, bgr: true };
        let t = embedded_thumbnail(&bgr, 256).unwrap();
        assert_eq!((t.width, t.height), (160, 90), "never enlarged");
        assert!(
            t.rgba[2] > 200 && t.rgba[0] < 60,
            "swapped: {:?}",
            &t.rgba[..4]
        );
        let broken = crate::design::Embedded {
            jpeg: vec![0xFF, 0xD8, 0xFF],
            bgr: false,
        };
        assert!(embedded_thumbnail(&broken, 96).is_none());
    }

    #[test]
    fn source_size_covers_the_physical_size() {
        assert_eq!(source_size(48., 1.), 96, "never below the smallest step");
        assert_eq!(source_size(88., 1.), 96);
        assert_eq!(source_size(88., 1.5), 192);
        assert_eq!(source_size(88., 2.), 192);
        assert_eq!(source_size(192., 1.), 192);
        assert_eq!(source_size(192., 1.25), 256);
        assert_eq!(source_size(192., 2.), 384);
        assert_eq!(source_size(256., 3.), 512, "capped at the largest step");
        // A scale below 1 still decodes at least the logical size.
        assert_eq!(source_size(120., 0.5), 128);
    }

    #[test]
    fn small_images_are_not_enlarged() {
        let t = decode_thumbnail(&png_bytes(16, 8), THUMBNAIL_SIZE).unwrap();
        assert_eq!((t.width, t.height), (16, 8));
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(matches!(
            decode_thumbnail(b"not an image", THUMBNAIL_SIZE),
            Err(DecodeError::Format { .. })
        ));
        // Garbage after the PNG header.
        let mut bytes = png_bytes(4, 4);
        bytes.truncate(40);
        assert!(decode_thumbnail(&bytes, THUMBNAIL_SIZE).is_err());
    }

    /// Peak memory while three threads (as many as the thumbnail loader runs) make 256 px grid
    /// thumbnails of the JPEGs in `ARKE_PHOTOS` (default `%TEMP%\arke-test-d1-photos`). Run with
    /// `cargo nextest run -p arke-core --run-ignored only --no-capture -E 'test(thumbnail_peak_memory)'`.
    #[cfg(windows)]
    #[test]
    #[ignore = "benchmark: decodes a folder of photos of your own"]
    #[expect(
        clippy::print_stderr,
        reason = "a benchmark run by hand prints its numbers"
    )]
    fn thumbnail_peak_memory() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = std::env::var_os("ARKE_PHOTOS").map_or_else(
            || std::env::temp_dir().join("arke-test-d1-photos"),
            std::path::PathBuf::from,
        );
        let files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")))
            .collect();
        assert!(!files.is_empty(), "no photos in {}", dir.display());
        let (_, private_before) = process_memory();
        let next = AtomicUsize::new(0);
        let started = std::time::Instant::now();
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let bytes = std::fs::read(path).unwrap();
                        decode_thumbnail(&bytes, 256).unwrap();
                    }
                });
            }
        });
        let took = started.elapsed();
        let (peak_private, _) = process_memory();
        eprintln!(
            "{} photos, 3 threads, 256 px: {took:?}; peak private {} MB (private {} MB before)",
            files.len(),
            peak_private >> 20,
            private_before >> 20
        );
    }

    /// Peak private bytes and private bytes of this process.
    #[cfg(windows)]
    fn process_memory() -> (u64, u64) {
        use windows::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows::Win32::System::Threading::GetCurrentProcess;
        let cb = u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS>()).unwrap();
        let mut counters = PROCESS_MEMORY_COUNTERS {
            cb,
            ..Default::default()
        };
        // SAFETY: GetCurrentProcess returns a pseudo handle that needs no closing.
        let process = unsafe { GetCurrentProcess() };
        // SAFETY: `process` is this process's pseudo handle; `counters` has the size given.
        unsafe { GetProcessMemoryInfo(process, &raw mut counters, cb) }.unwrap();
        (
            counters.PeakPagefileUsage as u64,
            counters.PagefileUsage as u64,
        )
    }
}
