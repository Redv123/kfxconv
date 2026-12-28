//! SVG rasterization for KFX bundling (EPUB→KFX).

#[cfg(feature = "svg")]
use std::sync::{LazyLock, OnceLock};

#[cfg(feature = "svg")]
use resvg::tiny_skia;
#[cfg(feature = "svg")]
use resvg::usvg;

/// Upper bound for either raster dimension. Amazon's pipeline keeps non-HDV
/// image resources — which JXR always is — within 1920px; kfxlib flags
/// larger JXR resources as out-of-spec ("HDV dimensions" warning).
#[cfg(feature = "svg")]
const MAX_DIM: f32 = 1920.0;

/// Supersample factor over the SVG's intrinsic CSS-px size. E-ink Kindles
/// are ~300 ppi vs CSS's 96 (~3.1× physical); round up for zoom headroom.
#[cfg(feature = "svg")]
const SCALE: f32 = 4.0;

/// The installed fonts, for drawing the text of a book in `language`. Scanned
/// once, when an SVG's text first needs a font.
///
/// `fontdb` takes `serif` to be Times New Roman and `sans-serif` Arial, and text
/// whose family resolves to nothing is dropped without an error. Where those are
/// missing, as on most Linux systems, [`stand_ins`] names the faces to use.
#[cfg(feature = "svg")]
pub fn system_fonts(language: &str) -> &'static usvg::FontdbResolver {
    use usvg::fontdb::{Database, Family};

    static INSTALLED: LazyLock<Database> = LazyLock::new(|| {
        let mut db = Database::new();
        db.load_system_fonts();
        db
    });
    static BY_REGION: [OnceLock<usvg::FontdbResolver>; 5] = [const { OnceLock::new() }; 5];

    let region = Region::of(language);
    BY_REGION[region as usize].get_or_init(|| {
        usvg::FontdbResolver::new(move || {
            let mut db = INSTALLED.clone();
            let has = |name: &str| {
                INSTALLED
                    .faces()
                    .any(|face| face.families.iter().any(|(family, _)| family == name))
            };
            let [serif, sans, mono] = stand_ins(region);
            let pick = |family: Family, names: &[&'static str]| {
                (!has(INSTALLED.family_name(&family)))
                    .then(|| names.iter().copied().find(|name| has(name)))
                    .flatten()
            };
            if let Some(name) = pick(Family::Serif, serif) {
                db.set_serif_family(name);
            }
            if let Some(name) = pick(Family::SansSerif, sans) {
                db.set_sans_serif_family(name);
            }
            if let Some(name) = pick(Family::Monospace, mono) {
                db.set_monospace_family(name);
            }
            db
        })
    })
}

/// Whose forms the Han characters of a text take: 直 and 骨 are drawn
/// differently in Japan, China and Taiwan.
#[cfg(feature = "svg")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Region {
    Japan,
    China,
    Taiwan,
    Korea,
    Other,
}

#[cfg(feature = "svg")]
impl Region {
    fn of(language: &str) -> Self {
        let tag = language.trim().to_ascii_lowercase().replace('_', "-");
        let mut parts = tag.split('-');
        match parts.next().unwrap_or_default() {
            "ja" | "jpn" => Self::Japan,
            "ko" | "kor" => Self::Korea,
            "zh" | "zho" | "chi" => {
                let mut rest = parts.filter(|p| matches!(*p, "hans" | "hant" | "tw" | "hk" | "mo"));
                match rest.next() {
                    None | Some("hans") => Self::China,
                    Some(_) => Self::Taiwan,
                }
            }
            _ => Self::Other,
        }
    }
}

/// The `serif`, `sans-serif` and `monospace` faces to look for, best first. The
/// Liberation faces have the widths of Times New Roman, Arial and Courier New.
#[cfg(feature = "svg")]
fn stand_ins(region: Region) -> [&'static [&'static str]; 3] {
    match region {
        Region::Japan => [
            &[
                "Noto Serif CJK JP",
                "Noto Serif JP",
                "Source Han Serif",
                "IPAexMincho",
            ],
            &[
                "Noto Sans CJK JP",
                "Noto Sans JP",
                "Source Han Sans",
                "IPAexGothic",
            ],
            &["Noto Sans Mono CJK JP", "Noto Sans CJK JP", "IPAGothic"],
        ],
        Region::China => [
            &["Noto Serif CJK SC", "Noto Serif SC", "Source Han Serif SC"],
            &["Noto Sans CJK SC", "Noto Sans SC", "Source Han Sans SC"],
            &["Noto Sans Mono CJK SC", "Noto Sans CJK SC"],
        ],
        Region::Taiwan => [
            &["Noto Serif CJK TC", "Noto Serif TC", "Source Han Serif TC"],
            &["Noto Sans CJK TC", "Noto Sans TC", "Source Han Sans TC"],
            &["Noto Sans Mono CJK TC", "Noto Sans CJK TC"],
        ],
        Region::Korea => [
            &["Noto Serif CJK KR", "Noto Serif KR", "Source Han Serif K"],
            &["Noto Sans CJK KR", "Noto Sans KR", "Source Han Sans K"],
            &["Noto Sans Mono CJK KR", "Noto Sans CJK KR"],
        ],
        Region::Other => [
            &[
                "Liberation Serif",
                "Noto Serif",
                "DejaVu Serif",
                "Noto Serif CJK JP",
            ],
            &[
                "Liberation Sans",
                "Noto Sans",
                "DejaVu Sans",
                "Noto Sans CJK JP",
            ],
            &["Liberation Mono", "Noto Sans Mono", "DejaVu Sans Mono"],
        ],
    }
}

/// Quick sniff: do these bytes look like an SVG document? Checks for an `<svg`
/// start in the first 1 KiB, so non-SVG assets skip the XML parser.
pub(crate) fn looks_like_svg(data: &[u8]) -> bool {
    let head = &data[..data.len().min(1024)];
    memchr::memmem::find(head, b"<svg").is_some()
}

/// The box Kindle Previewer fills with an SVG picture whose size is a percentage:
/// its 512px page less the 8px margins of an unstyled HTML body.
#[cfg(feature = "svg")]
const PERCENT_BASE: f32 = 496.0;

/// The size in px an SVG picture takes where nothing else sizes it, as Kindle
/// Previewer reads it: the size the root states, or that of its `viewBox` where
/// either side is missing.
///
/// Previewer reads an `em` as about 1px. Such a size is taken as SVG has it.
#[cfg(feature = "svg")]
pub(crate) fn natural_size(data: &[u8]) -> Option<(u32, u32)> {
    if !looks_like_svg(data) {
        return None;
    }
    let tree =
        usvg::Tree::from_data(data, &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    let stated = (tree.size().width(), tree.size().height());
    let text = std::str::from_utf8(data).ok()?;
    let options = usvg::roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = usvg::roxmltree::Document::parse_with_options(text, options).ok()?;
    let root = doc.root_element();
    let view_box = root.attribute("viewBox").and_then(|v| {
        let mut sides = v
            .split([' ', ',', '\t', '\n', '\r'])
            .filter(|n| !n.is_empty())
            .skip(2)
            .map(|n| n.parse::<f32>().ok().filter(|n| *n > 0.0));
        Some((sides.next()??, sides.next()??))
    });
    let (w, h) = match (root.attribute("width"), root.attribute("height"), view_box) {
        (Some(width), Some(_), Some((w, h))) if width.trim_end().ends_with('%') => {
            let share: f32 = width.trim().trim_end_matches('%').parse().ok()?;
            let width = PERCENT_BASE * share / 100.0;
            (width, width * h / w)
        }
        (Some(_), Some(_), _) | (_, _, None) => stated,
        (_, _, Some(view_box)) => view_box,
    };
    Some((w.round().max(1.0) as u32, h.round().max(1.0) as u32))
}

/// Rasterize an SVG to an opaque RGB image, flattened over white. `language` is
/// the book's, which picks the faces its text is drawn in.
#[cfg(feature = "svg")]
pub(crate) fn rasterize(data: &[u8], language: &str) -> Option<image::DynamicImage> {
    if !looks_like_svg(data) {
        return None;
    }
    let resolvers = usvg::Resolvers {
        font: system_fonts(language),
        ..usvg::Resolvers::default()
    };
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &resolvers).ok()?;
    let size = tree.size(); // usvg guarantees finite, > 0
    let scale = SCALE.min(MAX_DIM / size.width().max(size.height()));
    let w = (size.width() * scale).round().max(1.0) as u32;
    let h = (size.height() * scale).round().max(1.0) as u32;

    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );

    // Source-over onto an opaque white base leaves alpha at 255 everywhere,
    // so tiny-skia's premultiplied RGBA equals straight RGBA here.
    let rgba = image::RgbaImage::from_raw(w, h, pixmap.take())?;
    Some(image::DynamicImage::ImageRgb8(
        image::DynamicImage::ImageRgba8(rgba).to_rgb8(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10×10 SVG, left half black, transparent background.
    const HALF_BLACK: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><rect x="0" y="0" width="5" height="10" fill="black"/></svg>"#;

    #[test]
    fn sniff_accepts_svg_rejects_raster() {
        assert!(looks_like_svg(HALF_BLACK.as_bytes()));
        assert!(looks_like_svg(
            "<?xml version='1.0'?>\n<!-- c -->\n<svg/>".as_bytes()
        ));
        assert!(!looks_like_svg(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0]));
        assert!(!looks_like_svg(b""));
    }

    #[cfg(feature = "svg")]
    #[test]
    fn rasterize_supersamples_and_flattens_white() {
        let img = rasterize(HALF_BLACK.as_bytes(), "ja").expect("svg rasterizes");
        // 10 CSS px × SCALE(4) = 40 device px.
        assert_eq!((img.width(), img.height()), (40, 40));
        let rgb = img.to_rgb8();
        // Transparent background → white, not black.
        assert_eq!(rgb.get_pixel(30, 20).0, [255, 255, 255]);
        // Painted rect stays black.
        assert_eq!(rgb.get_pixel(10, 20).0, [0, 0, 0]);
    }

    /// Text in a generic family is drawn, in its language's own glyph forms.
    #[cfg(feature = "svg")]
    #[test]
    fn generic_families_follow_the_book_language() {
        for (language, serif) in [
            ("ja", "Noto Serif CJK JP"),
            ("zh", "Noto Serif CJK SC"),
            ("zh-CN", "Noto Serif CJK SC"),
            ("zh-Hans-HK", "Noto Serif CJK SC"),
            ("zh-TW", "Noto Serif CJK TC"),
            ("zh_Hant", "Noto Serif CJK TC"),
            ("ko-KR", "Noto Serif CJK KR"),
            ("en", "Liberation Serif"),
            ("", "Liberation Serif"),
        ] {
            assert_eq!(stand_ins(Region::of(language))[0][0], serif, "{language:?}");
        }

        // A machine with none of the faces has nothing to draw with.
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        let installed = |name: &&str| {
            db.faces()
                .any(|f| f.families.iter().any(|(family, _)| family == name))
        };
        if stand_ins(Region::Japan)[0].iter().any(installed) {
            let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><text y="30" font-size="30" font-family="serif">本</text></svg>"#;
            let img = rasterize(svg.as_bytes(), "ja").unwrap().to_luma8();
            assert!(img.pixels().any(|p| p.0[0] < 64), "the glyph is drawn");
        }
    }

    /// Kindle Previewer 4.0.6 writes the width of each as a share of 512px.
    #[cfg(feature = "svg")]
    #[test]
    fn natural_size_is_the_stated_one_or_the_view_box() {
        for (attrs, size) in [
            ("width='300' height='200' viewBox='0 0 600 400'", (300, 200)),
            ("width='200' height='100'", (200, 100)),
            ("width='2in' height='1in' viewBox='0 0 200 100'", (192, 96)),
            ("viewBox='0 0 200 100'", (200, 100)),
            ("width='200' viewBox='0,0,400,200'", (400, 200)),
            ("height='100' viewBox='0 0 400 200'", (400, 200)),
            ("width='50%' viewBox='0 0 200 100'", (200, 100)),
            (
                "width='100%' height='100%' viewBox='0 0 200 100'",
                (496, 248),
            ),
        ] {
            let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' {attrs}/>");
            assert_eq!(natural_size(svg.as_bytes()), Some(size), "{attrs}");
        }
        assert_eq!(natural_size(b"GIF89a not svg"), None);
    }

    #[cfg(feature = "svg")]
    #[test]
    fn rasterize_caps_huge_intrinsic_size() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="4000" height="2000"><rect width="4000" height="2000" fill="red"/></svg>"#;
        let img = rasterize(svg.as_bytes(), "ja").expect("svg rasterizes");
        assert_eq!(img.width(), 1920);
        assert_eq!(img.height(), 960);
    }

    #[cfg(feature = "svg")]
    #[test]
    fn rasterize_rejects_non_svg() {
        assert!(rasterize(b"GIF89a not svg", "ja").is_none());
        assert!(rasterize(b"<svg garbage <<<", "ja").is_none());
    }
}
