//! Pictures for the model: a picture file the agent reads (`read` on a
//! PNG or JPEG, harness.rs) or one an MCP tool returns travels to the model
//! as an image, the way a `computer` screenshot does, instead of as
//! "binary file, N bytes". Before this an agent that had to judge a
//! screenshot it had just taken ran another vendor's command-line agent
//! on the file and read its answer: 37 such calls in 12 sessions over two
//! days, 36 seconds each on average and one of 414.
//!
//! Every picture is decoded here before it goes: a file that only looks
//! like a picture would have the provider refuse the whole request. A GIF
//! or WebP is named and not sent, for the same reason: nothing here can
//! check it.
//!
//! A picture costs bytes, not tokens: a request the gateway takes holds
//! about a megabyte (`provider.max_request_mb`), and a full-page
//! screenshot is four. So a picture goes as it is only when it is small;
//! otherwise it is scaled to the long side a vision model reads anyway
//! and written as a JPEG whose quality, then size, steps down until it
//! fits the bytes it was given ([`fit`]). The pictures attached at one
//! time share half of what a request may hold: those of one reply split
//! it, older ones leave where newer ones need the room, and every picture
//! leaves after three replies (harness.rs, `flush_pictures` and
//! `age_pictures`). A model the provider's list does not show as taking
//! pictures gets none: a message says so instead.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hive_provider::{ImageContent, Message, Role};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, Limits, RgbImage};
use std::io::Cursor;

/// The first word of the message that hands a picture to the model.
pub const PICTURE_NOTE: &str = "[picture]";

/// What follows the picture's name and size in that message. Part of how
/// the message is told from one the owner wrote ([`is_picture_note`]).
const ATTACHED: &str =
    ", is attached for your next three replies, or until newer pictures need the room.";

/// What stands in for a picture's bytes once they left the conversation.
pub const PICTURE_DROPPED: &str =
    "This picture is no longer attached; get it again if you need to see it.";

/// What follows the name of a picture that was read but could not be made
/// ready for the model, in the message that says so.
const NOT_SHOWN: &str = " was not shown: ";

/// What the line of a picture in a tool result ends with: the picture is
/// made ready once every call of the reply has run, so only the message
/// that follows the results knows whether it fitted.
pub const PICTURE_FOLLOWS: &str = "a message after these results shows it to you, or says why not";

/// Model calls a picture stays attached for (the "three" of [`ATTACHED`]):
/// the reply that looks at it, and two more for a second look while the
/// agent acts on what it saw. After that the agent has written down what
/// matters, and a picture that stayed would ride in every request to the
/// end of the session.
pub const PICTURE_KEEP_CALLS: i32 = 3;

/// Pictures one reply may show. Four is two before/after pairs; more would
/// leave each too few bytes to read ([`PICTURES_TOTAL_BYTES`]).
pub const PICTURES_PER_REPLY: usize = 4;

/// The most bytes one picture travels with: what a `computer` screenshot
/// is held to (`maxJPEGBytes` in the helper). A 1440x900 console page is
/// 170 to 240 kB as a PNG, so the usual report picture goes untouched.
pub const PICTURE_MAX_BYTES: usize = 240_000;

/// The fewest bytes a picture is squeezed to when the request is nearly
/// full: under this a page of text is not worth sending.
pub const PICTURE_MIN_BYTES: usize = 60_000;

/// The most bytes the pictures attached at one time travel with
/// together, also where no request budget is set: base64 makes 640 kB of
/// it, and the gateway times out reading a body of about 1.5 MiB. Under
/// the usual budget of 1 MiB a request the harness keeps half for its
/// text, which leaves the pictures 393 kB.
pub const PICTURES_TOTAL_BYTES: usize = 480_000;

/// The longest side a picture is sent with. A vision model scales a
/// larger picture down before it reads it (Anthropic documents a long
/// edge of 1568 pixels for most of its models), so more pixels would be
/// bytes few models read.
pub const PICTURE_MAX_SIDE: u32 = 1568;

/// The side below which a picture is not scaled further to fit.
const PICTURE_MIN_SIDE: u32 = 256;

/// The largest picture file that is read at all.
pub const PICTURE_MAX_FILE_BYTES: usize = 32 * 1024 * 1024;

/// The most pixels a picture may hold to be decoded (1440 pixels wide and
/// 22,000 tall): past it the decoded picture alone is over 100 MB.
pub const PICTURE_MAX_PIXELS: u64 = 32_000_000;

/// The media type of a picture file, told from its first bytes; None for
/// anything else. The name of the file does not count.
pub fn kind(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// A picture file a tool call brought back, on its way to the model.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PictureFile {
    /// What the model knows it by: the path it read, or the tool that
    /// returned it.
    pub name: String,
    /// The file's bytes.
    pub data: Vec<u8>,
    /// The rows of pixels asked for (1-based, inclusive), if a range was.
    pub rows: Option<(usize, usize)>,
}

impl std::fmt::Debug for PictureFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "PictureFile({}, {} bytes, rows {:?})",
            self.name,
            self.data.len(),
            self.rows
        )
    }
}

/// The message that stands in for a picture that was read but could not
/// be made ready for the model.
pub fn not_shown(name: &str, why: &str) -> String {
    format!("{PICTURE_NOTE} {name}{NOT_SHOWN}{why}")
}

/// A picture ready for the model.
#[derive(Clone, Debug)]
pub struct Picture {
    pub image: ImageContent,
    /// The file's own width and height.
    pub size: (u32, u32),
    /// The rows of the file that were cut out, 1-based and inclusive.
    pub rows: Option<(u32, u32)>,
    /// The width and height it was scaled down to; None when its pixels
    /// are the file's.
    pub scaled: Option<(u32, u32)>,
    /// Whether it travels as the file's own bytes; otherwise as a JPEG
    /// written here.
    pub as_file: bool,
    /// The bytes it travels with, before base64.
    pub bytes: usize,
}

impl Picture {
    /// The message that hands the picture to the model.
    pub fn caption(&self, name: &str) -> String {
        let (w, h) = self.size;
        let what = match self.rows {
            Some((a, b)) => format!("rows {a}-{b} of {w}x{h} pixels"),
            None => format!("{w}x{h} pixels"),
        };
        let mut text = format!("{PICTURE_NOTE} {name}, {what}{ATTACHED}");
        if let Some((w, h)) = self.scaled {
            let how = if self.size.0 > PICTURE_MAX_SIDE {
                format!(
                    "it is wider than the {PICTURE_MAX_SIDE} pixels a picture is sent with, so to see a part of it at full size cut that part into a file of its own and read that"
                )
            } else if self.rows.is_some() {
                "read fewer rows at a time to get them at full size".to_string()
            } else {
                format!(
                    "the read tool shows a part of a picture file at full size (start and end are rows of pixels, up to {PICTURE_MAX_SIDE} at a time)"
                )
            };
            text.push_str(&format!(
                " It was scaled down to {w}x{h} and recompressed to fit the request, so small text may not be readable and blur around fine detail is not in the file: {how}."
            ));
        } else if !self.as_file {
            // A model that judges a screen by this picture must not report
            // the JPEG's marks as a defect of the screen.
            text.push_str(
                " It was recompressed as a JPEG to fit the request: blur or blocks around fine detail are not in the file.",
            );
        }
        text
    }

    /// One line for the owner's transcript: what went to the model.
    pub fn sent_as(&self) -> String {
        let kb = self.bytes.div_ceil(1000);
        match (self.as_file, self.scaled) {
            (true, _) => format!("as it is, {kb} kB"),
            (false, Some((w, h))) => format!("scaled to {w}x{h}, as a JPEG of {kb} kB"),
            (false, None) => format!("as a JPEG of {kb} kB"),
        }
    }
}

/// Whether `content` is a message this file writes to hand a picture to
/// the model, or what is left of one once the picture left. A message of
/// the owner's that only begins with the same word is not.
pub fn is_picture_note(content: &str) -> bool {
    content
        .strip_prefix(PICTURE_NOTE)
        .is_some_and(|rest| rest.starts_with(' '))
        && (content.contains(ATTACHED)
            || content.ends_with(PICTURE_DROPPED)
            || content.contains(NOT_SHOWN))
}

/// The bytes a message's attached picture travels with, before base64;
/// 0 for a message that is not one of this file's or has given its
/// picture up.
pub fn attached_bytes(m: &Message) -> usize {
    if m.role != Role::User || m.images.is_empty() || !is_picture_note(&m.content) {
        return 0;
    }
    m.images
        .iter()
        .map(|i| {
            let padding = i.data.bytes().rev().take_while(|b| *b == b'=').count();
            (i.data.len() / 4 * 3).saturating_sub(padding)
        })
        .sum()
}

/// Takes the bytes off a message that carried a picture to the model and
/// says so in its text; any other message is left alone. True when it
/// changed something.
pub fn drop_picture_bytes(m: &mut Message) -> bool {
    take_bytes(m, &format!(". {PICTURE_DROPPED}"))
}

/// The same after the provider refused the request that carried the
/// picture: `why` is its answer, and `too_large` whether that was about
/// the request's size, which a second, smaller look can get past.
pub fn refused_picture_bytes(m: &mut Message, why: &str, too_large: bool) -> bool {
    let advice = if too_large {
        "it was taken out; read it again for a smaller one, or read a part of it"
    } else {
        "it was taken out; do not read it again as it is"
    };
    take_bytes(
        m,
        &format!(
            "{NOT_SHOWN}the provider refused the request that carried it ({why}), so {advice}"
        ),
    )
}

fn take_bytes(m: &mut Message, tail: &str) -> bool {
    if attached_bytes(m) == 0 {
        return false;
    }
    m.images.clear();
    let named = m
        .content
        .split_once(ATTACHED)
        .map_or(m.content.as_str(), |(head, _)| head)
        .to_string();
    m.content = format!("{named}{tail}");
    true
}

/// Why a picture of this size is not decoded, or None when it is.
pub fn too_large(width: u32, height: u32) -> Option<String> {
    (u64::from(width) * u64::from(height) > PICTURE_MAX_PIXELS).then(|| {
        format!(
            "{width}x{height} pixels is more than is decoded here ({PICTURE_MAX_PIXELS} at most); cut or scale it into a smaller file first"
        )
    })
}

/// What can be said of a picture without decoding it: its media type and
/// its width and height. An error is why the picture cannot be shown at
/// all.
pub fn inspect(data: &[u8]) -> Result<(&'static str, (u32, u32)), String> {
    let Some(kind) = kind(data) else {
        return Err("it is not a PNG or JPEG picture".into());
    };
    let Some(format) = decodable(kind) else {
        return Err(format!(
            "{kind} is not decoded here; convert it to PNG or JPEG and read that (on a Mac: sips -s format png FILE --out FILE.png)"
        ));
    };
    let (w, h) = ImageReader::with_format(Cursor::new(data), format)
        .into_dimensions()
        .map_err(|e| format!("its header cannot be read ({e})"))?;
    if w == 0 || h == 0 {
        return Err("it has no pixels".into());
    }
    match too_large(w, h) {
        Some(why) => Err(why),
        None => Ok((kind, (w, h))),
    }
}

/// The format this file decodes for a media type; None for the kinds it
/// only names.
fn decodable(kind: &str) -> Option<ImageFormat> {
    match kind {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" => Some(ImageFormat::Jpeg),
        _ => None,
    }
}

/// The picture in `data` as the model gets it, in at most `limit` bytes.
/// `rows` (1-based, inclusive, the end clamped to the picture) cuts a
/// range of pixel rows out first: a full-page screenshot scaled to fit is
/// too small to read, a screenful of it is not. The picture is decoded
/// first, whatever happens to it then: one that does not decode is not
/// sent. A whole picture that is small enough goes as the file it is;
/// anything else is scaled to [`PICTURE_MAX_SIDE`] and written as a JPEG
/// on white, its quality and then its size stepped down until it fits.
/// An error is why not, in words for the agent.
pub fn fit(data: &[u8], rows: Option<(usize, usize)>, limit: usize) -> Result<Picture, String> {
    let (kind, size) = inspect(data)?;
    let format = decodable(kind).expect("inspect passes what is decoded only");
    let (width, height) = size;
    let rows = match rows {
        None => None,
        Some((start, _)) if start > height as usize => {
            return Err(format!(
                "it has {height} rows of pixels; start {start} is past the last"
            ));
        }
        Some((start, end)) => Some((start.max(1) as u32, end.min(height as usize) as u32)),
    };
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(PICTURE_MAX_PIXELS * 8);
    reader.limits(limits);
    let mut decoded = reader
        .decode()
        .map_err(|e| format!("it cannot be decoded ({e})"))?;
    if rows.is_none() && data.len() <= limit && width.max(height) <= PICTURE_MAX_SIDE {
        return Ok(Picture {
            image: ImageContent {
                media_type: kind.to_string(),
                data: STANDARD.encode(data),
            },
            size,
            rows: None,
            scaled: None,
            as_file: true,
            bytes: data.len(),
        });
    }
    if let Some((first, last)) = rows {
        decoded = decoded.crop_imm(0, first - 1, width, last - first + 1);
    }
    let full = on_white(decoded);
    let (full_w, full_h) = full.dimensions();
    let long = full_w.max(full_h);
    let mut scale = f64::from(PICTURE_MAX_SIDE.min(long)) / f64::from(long);
    loop {
        let w = ((f64::from(full_w) * scale).round() as u32).max(1);
        let h = ((f64::from(full_h) * scale).round() as u32).max(1);
        let scaled = (w, h) != (full_w, full_h);
        let resized;
        let pixels = if scaled {
            resized = image::imageops::resize(&full, w, h, FilterType::CatmullRom);
            &resized
        } else {
            &full
        };
        for quality in [80, 60, 45, 30] {
            let mut out = Vec::new();
            JpegEncoder::new_with_quality(&mut out, quality)
                .encode_image(pixels)
                .map_err(|e| format!("it cannot be written as a JPEG ({e})"))?;
            if out.len() <= limit {
                return Ok(Picture {
                    image: ImageContent {
                        media_type: "image/jpeg".into(),
                        data: STANDARD.encode(&out),
                    },
                    size,
                    rows,
                    scaled: scaled.then_some((w, h)),
                    as_file: false,
                    bytes: out.len(),
                });
            }
        }
        if w.max(h) <= PICTURE_MIN_SIDE {
            return Err(format!("it could not be made to fit {limit} bytes"));
        }
        scale *= 0.8;
    }
}

/// The picture without its transparency, on white: a JPEG has none, and a
/// transparent screenshot is looked at on a white page.
fn on_white(img: DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.into_rgb8();
    }
    let rgba = img.into_rgba8();
    let mut out = RgbImage::new(rgba.width(), rgba.height());
    for (to, from) in out.pixels_mut().zip(rgba.pixels()) {
        let alpha = u32::from(from[3]);
        for (to, from) in to.0.iter_mut().zip(&from.0[..3]) {
            *to = ((u32::from(*from) * alpha + 255 * (255 - alpha)) / 255) as u8;
        }
    }
    out
}

/// Pictures for tests, here and in harness.rs.
#[cfg(test)]
pub(crate) mod samples {
    use image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
    use std::io::Cursor;

    /// A PNG of one colour: a few hundred bytes whatever its size.
    pub fn flat_png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        png(&RgbImage::from_pixel(width, height, Rgb(rgb)))
    }

    /// A PNG of noise: it does not compress, so it is about three bytes a
    /// pixel as a PNG and large as a JPEG too.
    pub fn noise_png(width: u32, height: u32) -> Vec<u8> {
        let mut seed: u32 = 0x2545_F491;
        png(&RgbImage::from_fn(width, height, |_, _| {
            let mut next = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            };
            Rgb([next(), next(), next()])
        }))
    }

    /// A PNG of one grey with noise in its lowest bits, as a photograph
    /// has: large as a PNG, small as a JPEG of the same size.
    pub fn grainy_png(width: u32, height: u32) -> Vec<u8> {
        let mut seed: u32 = 0x9E37_79B9;
        png(&RgbImage::from_fn(width, height, |_, _| {
            let mut next = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                120 + (seed >> 29) as u8
            };
            Rgb([next(), next(), next()])
        }))
    }

    /// A PNG of horizontal bands, `band` rows each, the n-th of the colour
    /// `[n * 40, 10, 200]`.
    pub fn banded_png(width: u32, height: u32, band: u32) -> Vec<u8> {
        png(&RgbImage::from_fn(width, height, |_, y| {
            Rgb([((y / band) * 40) as u8, 10, 200])
        }))
    }

    /// A PNG that is transparent everywhere.
    pub fn clear_png(width: u32, height: u32) -> Vec<u8> {
        let img = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 0]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// A JPEG of one colour.
    pub fn flat_jpeg(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        RgbImage::from_pixel(width, height, Rgb(rgb))
            .write_to(&mut out, ImageFormat::Jpeg)
            .unwrap();
        out.into_inner()
    }

    fn png(img: &RgbImage) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }
}

#[cfg(test)]
mod tests {
    use super::samples::*;
    use super::*;

    /// What [`attached_bytes`] says of the message that carries `p`.
    fn attached_bytes_of(p: &Picture) -> usize {
        let mut m = Message::new(Role::User);
        m.content = p.caption("x.png");
        m.images = vec![p.image.clone()];
        attached_bytes(&m)
    }

    fn decode(p: &Picture) -> RgbImage {
        let bytes = STANDARD.decode(&p.image.data).unwrap();
        assert_eq!(bytes.len(), p.bytes);
        image::load_from_memory(&bytes).unwrap().into_rgb8()
    }

    #[test]
    fn a_picture_is_told_from_its_first_bytes_not_its_name() {
        assert_eq!(kind(&flat_png(4, 4, [1, 2, 3])), Some("image/png"));
        assert_eq!(kind(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0]), Some("image/jpeg"));
        assert_eq!(kind(b"GIF89a\x01\0\x01\0"), Some("image/gif"));
        assert_eq!(kind(b"RIFF\x10\0\0\0WEBPVP8 "), Some("image/webp"));
        for other in [
            &b"\x89PNG but not one"[..],
            b"RIFF\x10\0\0\0WAVEfmt ",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            b"plain text",
            b"",
        ] {
            assert_eq!(kind(other), None, "{other:?}");
        }
        assert!(inspect(b"plain text").unwrap_err().contains("not a PNG"));
        assert_eq!(
            inspect(&flat_png(30, 20, [0, 0, 0])).unwrap(),
            ("image/png", (30, 20))
        );
        assert_eq!(
            inspect(&flat_jpeg(30, 20, [0, 0, 0])).unwrap(),
            ("image/jpeg", (30, 20))
        );
        // A header that breaks off is an answer, not a panic.
        let cut = &flat_png(30, 20, [0, 0, 0])[..12];
        assert!(inspect(cut).unwrap_err().contains("header cannot be read"));
    }

    #[test]
    fn a_small_picture_goes_as_it_is() {
        let file = flat_png(1440, 900, [250, 250, 250]);
        assert!(file.len() < PICTURE_MAX_BYTES);
        let p = fit(&file, None, PICTURE_MAX_BYTES).unwrap();
        assert_eq!(p.image.media_type, "image/png");
        assert_eq!(STANDARD.decode(&p.image.data).unwrap(), file);
        assert_eq!((p.size, p.rows, p.scaled), ((1440, 900), None, None));
        assert_eq!(p.bytes, file.len());
        assert_eq!(attached_bytes_of(&p), file.len());
        assert_eq!(
            p.caption("web/after-home.png"),
            "[picture] web/after-home.png, 1440x900 pixels, is attached for your next three replies, or until newer pictures need the room."
        );
        assert!(p.sent_as().starts_with("as it is, "), "{}", p.sent_as());
        // A JPEG too.
        let file = flat_jpeg(800, 600, [20, 40, 60]);
        let p = fit(&file, None, PICTURE_MAX_BYTES).unwrap();
        assert_eq!(p.image.media_type, "image/jpeg");
        assert_eq!(STANDARD.decode(&p.image.data).unwrap(), file);
        assert_eq!(attached_bytes_of(&p), file.len());
    }

    #[test]
    fn a_picture_too_large_for_the_request_becomes_a_smaller_jpeg() {
        // Noise is the worst a JPEG gets: quality alone does not bring it
        // under the limit, the size has to come down too.
        let file = noise_png(2000, 1200);
        assert!(file.len() > 5_000_000, "{}", file.len());
        for limit in [PICTURE_MAX_BYTES, PICTURE_MIN_BYTES] {
            let p = fit(&file, None, limit).unwrap();
            assert_eq!(p.image.media_type, "image/jpeg");
            assert!(p.bytes <= limit, "{} over {limit}", p.bytes);
            let (w, h) = p.scaled.expect("scaled");
            assert!(w <= PICTURE_MAX_SIDE, "{w}");
            // The shape is kept.
            assert!((f64::from(w) / f64::from(h) - 2000.0 / 1200.0).abs() < 0.02);
            assert_eq!(decode(&p).dimensions(), (w, h));
            assert_eq!(p.size, (2000, 1200));
            let caption = p.caption("big.png");
            assert!(
                caption.starts_with(
                    "[picture] big.png, 2000x1200 pixels, is attached for your next three replies, or until newer pictures need the room. It was scaled down to "
                ),
                "{caption}"
            );
            assert!(
                caption.ends_with(
                    "it is wider than the 1568 pixels a picture is sent with, so to see a part of it at full size cut that part into a file of its own and read that."
                ),
                "{caption}"
            );
            assert!(
                p.sent_as()
                    .starts_with(&format!("scaled to {w}x{h}, as a JPEG of ")),
                "{}",
                p.sent_as()
            );
        }
        // Rows that do not fit at full size either say to take fewer.
        let p = fit(&noise_png(1200, 900), Some((1, 900)), PICTURE_MIN_BYTES).unwrap();
        assert!(p.scaled.is_some());
        assert!(
            p.caption("n.png")
                .ends_with("read fewer rows at a time to get them at full size."),
            "{}",
            p.caption("n.png")
        );
        // A picture that fits its pixels but not its bytes is written as
        // a JPEG of the same size, and is not called scaled.
        let grainy = grainy_png(1000, 1000);
        assert!(grainy.len() > PICTURE_MAX_BYTES, "{}", grainy.len());
        let p = fit(&grainy, None, PICTURE_MAX_BYTES).unwrap();
        assert_eq!((p.scaled, p.as_file), (None, false));
        assert_eq!(decode(&p).dimensions(), (1000, 1000));
        assert!(p.sent_as().starts_with("as a JPEG of "), "{}", p.sent_as());
        assert!(!p.caption("b.png").contains("scaled"));
        assert!(
            p.caption("b.png")
                .ends_with("blur or blocks around fine detail are not in the file."),
            "{}",
            p.caption("b.png")
        );
        // A picture that is only too wide is scaled, at the first quality.
        let wide = flat_png(3136, 100, [9, 9, 9]);
        let p = fit(&wide, None, PICTURE_MAX_BYTES).unwrap();
        assert_eq!(p.scaled, Some((1568, 50)));
    }

    #[test]
    fn a_range_of_rows_is_cut_out_at_full_size() {
        // A full page: 400 wide, 4000 tall, a new colour every 1000 rows.
        let file = banded_png(400, 4000, 1000);
        // Whole, it is scaled to the longest side sent: 157 pixels wide,
        // which nobody reads. The caption says how to get a part of it.
        let whole = fit(&file, None, PICTURE_MAX_BYTES).unwrap();
        assert_eq!(whole.scaled, Some((157, 1568)));
        assert!(
            whole
                .caption("page.png")
                .contains("start and end are rows of pixels")
        );
        let part = fit(&file, Some((1001, 1400)), PICTURE_MAX_BYTES).unwrap();
        assert_eq!(part.rows, Some((1001, 1400)));
        assert_eq!(part.scaled, None);
        let img = decode(&part);
        assert_eq!(img.dimensions(), (400, 400));
        // The second band, red 40, give or take what a JPEG does.
        let px = img.get_pixel(200, 200);
        assert!(px[0].abs_diff(40) < 8 && px[2].abs_diff(200) < 8, "{px:?}");
        assert_eq!(
            part.caption("page.png"),
            "[picture] page.png, rows 1001-1400 of 400x4000 pixels, is attached for your next three replies, or until newer pictures need the room. It was recompressed as a JPEG to fit the request: blur or blocks around fine detail are not in the file."
        );
        // The end is clamped to the picture; a start past it is refused.
        let tail = fit(&file, Some((3901, usize::MAX)), PICTURE_MAX_BYTES).unwrap();
        assert_eq!(tail.rows, Some((3901, 4000)));
        assert_eq!(decode(&tail).dimensions(), (400, 100));
        let err = fit(&file, Some((4001, 4100)), PICTURE_MAX_BYTES).unwrap_err();
        assert!(err.contains("4000 rows of pixels"), "{err}");
    }

    #[test]
    fn transparency_becomes_white() {
        let p = fit(&clear_png(1600, 40), None, PICTURE_MAX_BYTES).unwrap();
        assert_eq!(p.image.media_type, "image/jpeg");
        let px = *decode(&p).get_pixel(10, 10);
        assert!(px.0.iter().all(|c| *c > 250), "{px:?}");
    }

    #[test]
    fn what_cannot_be_shown_says_why() {
        assert!(
            fit(b"not a picture", None, PICTURE_MAX_BYTES)
                .unwrap_err()
                .contains("not a PNG or JPEG")
        );
        // A GIF or a WebP is named and not sent: nothing here can tell a
        // whole one from a broken one.
        let mut gif = b"GIF89a".to_vec();
        gif.resize(500, 0);
        let err = fit(&gif, None, PICTURE_MAX_BYTES).unwrap_err();
        assert!(
            err.starts_with("image/gif is not decoded here; convert it to PNG or JPEG"),
            "{err}"
        );
        // A PNG that is small and broken is not sent as it is either.
        let mut small = flat_png(600, 400, [1, 2, 3]);
        let end = small.len();
        small[end / 2..end - 12].fill(0x5A);
        let err = fit(&small, None, PICTURE_MAX_BYTES).unwrap_err();
        assert!(err.contains("cannot be decoded"), "{err}");
        // Too many pixels to decode.
        assert_eq!(too_large(1440, 22_000), None);
        let why = too_large(8000, 6000).unwrap();
        assert!(why.contains("8000x6000 pixels is more than"), "{why}");
        // A picture whose body is broken.
        let mut broken = noise_png(1700, 20);
        broken.truncate(400);
        let err = fit(&broken, None, PICTURE_MAX_BYTES).unwrap_err();
        assert!(err.contains("cannot be decoded"), "{err}");
    }

    #[test]
    fn a_picture_message_is_told_from_the_owners_and_gives_its_bytes_up() {
        let p = fit(&flat_png(10, 10, [0, 0, 0]), None, PICTURE_MAX_BYTES).unwrap();
        let caption = p.caption("a, b.png");
        assert!(is_picture_note(&caption));
        assert!(is_picture_note(&not_shown("a.png", "it cannot be decoded")));
        for other in [
            "[picture] of my cat, have a look",
            "[picture]",
            "[pictures] x.png, 10x10 pixels, is attached for your next three replies, or until newer pictures need the room.",
            "see [picture] x.png, 10x10 pixels, is attached for your next three replies, or until newer pictures need the room.",
        ] {
            assert!(!is_picture_note(other), "{other}");
        }
        let mut m = Message::new(Role::User);
        m.content = caption;
        m.images = vec![p.image.clone()];
        // Refused by the provider: the message says why and what to do.
        let mut refused = m.clone();
        assert!(refused_picture_bytes(&mut refused, "HTTP 408", true));
        assert!(refused.images.is_empty());
        assert_eq!(
            refused.content,
            "[picture] a, b.png, 10x10 pixels was not shown: the provider refused the request that carried it (HTTP 408), so it was taken out; read it again for a smaller one, or read a part of it"
        );
        assert!(is_picture_note(&refused.content));
        let mut refused = m.clone();
        assert!(refused_picture_bytes(&mut refused, "HTTP 400", false));
        assert!(refused.content.ends_with("do not read it again as it is"));
        assert!(attached_bytes(&m) > 0);
        assert!(drop_picture_bytes(&mut m));
        assert_eq!(attached_bytes(&m), 0);
        assert!(m.images.is_empty());
        assert_eq!(
            m.content,
            format!("[picture] a, b.png, 10x10 pixels. {PICTURE_DROPPED}")
        );
        assert!(is_picture_note(&m.content));
        // Once is enough, and nobody else's message is touched.
        assert!(!drop_picture_bytes(&mut m));
        let mut owners = Message::new(Role::User);
        owners.content = "[picture] of my cat".into();
        owners.images = vec![p.image];
        assert!(!drop_picture_bytes(&mut owners));
        assert_eq!(owners.images.len(), 1);
    }
}
