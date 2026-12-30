//! Pictures cut down to what a Kindle's screen shows: scaled to fit it and
//! re-encoded, where that makes the file smaller.

use std::str::FromStr;

use image::DynamicImage;
use image::imageops::FilterType;

use super::jpeg;

/// Quality, on JPEG's scale of 1 to 100, a picture is compressed at by default.
pub const DEFAULT_QUALITY: u8 = 85;

/// Pictures encoded at once, a bound on the decoded ones held in memory.
pub(crate) const MAX_WORKERS: usize = 4;

/// The screen, in pixels, a picture needs no more detail than.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLimit {
    pub width: u32,
    pub height: u32,
}

impl ImageLimit {
    /// The 12th-generation Kindle Paperwhite's.
    pub const PAPERWHITE: Self = Self {
        width: 1264,
        height: 1680,
    };

    /// The size a `width`×`height` picture shrinks to, filling the screen held
    /// upright or sideways, whichever shows it larger. `None` for one that fits.
    fn fit(self, width: u32, height: u32) -> Option<(u32, u32)> {
        let (w, h) = (f64::from(width), f64::from(height));
        let (lw, lh) = (f64::from(self.width), f64::from(self.height));
        let scale = (lw / w).min(lh / h).max((lh / w).min(lw / h));
        let side = |px: f64| ((px * scale).round() as u32).max(1);
        (scale < 1.0).then(|| (side(w), side(h)))
    }

    /// `img`, no larger than the screen shows it.
    pub(crate) fn shrink(self, img: DynamicImage) -> DynamicImage {
        match self.fit(img.width(), img.height()) {
            Some((w, h)) => {
                // Scaled with its alpha, a transparent pixel's color would bleed
                // into its neighbors.
                let img = if img.color().has_alpha() {
                    jpeg::flatten_alpha_over_white(&img)
                } else {
                    img
                };
                img.resize_exact(w, h, FilterType::Lanczos3)
            }
            None => img,
        }
    }
}

/// `WIDTHxHEIGHT`, as `1264x1680`.
impl FromStr for ImageLimit {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let side = |px: &str| px.trim().parse().ok().filter(|&px: &u32| px > 0);
        s.split_once(['x', 'X', '×'])
            .and_then(|(w, h)| {
                Some(Self {
                    width: side(w)?,
                    height: side(h)?,
                })
            })
            .ok_or_else(|| "expected WIDTHxHEIGHT in pixels, such as 1264x1680".to_string())
    }
}

/// Whether `new` saves enough over `old` to pay for another lossy encode.
pub(crate) fn saves(new: &[u8], old: &[u8]) -> bool {
    new.len() as u64 * 10 <= old.len() as u64 * 9
}

/// Encode as JPEG at `quality`, of one component for a picture without color or under `gray`.
pub(crate) fn encode_jpeg(img: &DynamicImage, gray: bool, quality: u8) -> Option<Vec<u8>> {
    if gray || jpeg::is_neutral(img) {
        jpeg::encode_as_gray_jpeg(img, quality)
    } else {
        jpeg::encode_as_small_jpeg(img, quality)
    }
}

/// `data` as a JPEG within `limit`, upright where EXIF turned it. `None` for
/// what is no raster picture and for one this would hardly make smaller.
pub(crate) fn shrink_to_jpeg(data: &[u8], limit: ImageLimit, quality: u8) -> Option<Vec<u8>> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        img.apply_orientation(orientation);
    }
    encode_jpeg(&limit.shrink(img), false, quality).filter(|jpeg| saves(jpeg, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fits_the_screen_either_way_up() {
        let limit = ImageLimit::PAPERWHITE;
        for (size, want) in [
            ((1264, 1680), None),
            ((1680, 1264), None),
            ((10, 10), None),
            ((2528, 3360), Some((1264, 1680))),
            ((3360, 2528), Some((1680, 1264))),
            ((1000, 3360), Some((500, 1680))),
            ((1, 9000), Some((1, 1680))),
        ] {
            assert_eq!(limit.fit(size.0, size.1), want, "{size:?}");
        }
        assert_eq!("1264x1680".parse(), Ok(limit));
        for bad in ["", "1264", "0x1680", "1264x", "-1x5", "1x2x3"] {
            assert!(bad.parse::<ImageLimit>().is_err(), "{bad:?}");
        }
    }
}
