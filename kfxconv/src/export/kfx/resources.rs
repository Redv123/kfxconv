//! Images, JXR, SVG, fonts and anchors as resource fragments.

use super::*;

/// Build an external_resource fragment ($164) - metadata about a resource.
/// Default per-band quantizer for grayscale-JXR plates: ~Amazon's per-image
/// size on LN content at high fidelity (the `8/16/32` point of a QP sweep).
const JXR_DEFAULT_QP: crate::jxr::QpSet = crate::jxr::QpSet {
    dc: 8,
    lp: 16,
    hp: 32,
};

/// The cover image's bytes as the JPEG §13.3 asks for: an SVG rasterizes and a
/// JPEG-XR decodes through the codec `crate::image` lacks, both landing on the
/// same JFIF path. `ColorMode::Grayscale` drops the color. `None` means the bytes
/// stand as they are. `language` is the book's, for an SVG's text.
#[cfg_attr(not(feature = "svg"), allow(clippy::only_used_in_recursion))]
pub(super) fn cover_jpeg_for_kfx(
    data: &[u8],
    mode: crate::jxr::ColorMode,
    language: &str,
) -> Option<Vec<u8>> {
    if mode == crate::jxr::ColorMode::Grayscale {
        let color = cover_jpeg_for_kfx(data, crate::jxr::ColorMode::Color, language);
        let jpeg = color.as_deref().unwrap_or(data);
        return gray_jpeg(jpeg).or(color);
    }
    #[cfg(feature = "svg")]
    if let Some(img) = crate::image::svg::rasterize(data, language) {
        return crate::image::jpeg::encode_as_jpeg(&img);
    }
    if crate::image::ImageFormat::sniff(data) == Some(crate::image::ImageFormat::Jxr) {
        let (bytes, format, _) = crate::formats::kfx::jxr::transcode(data, "cover").ok()?;
        return (format == "jpg").then_some(bytes);
    }
    crate::image::jpeg::sanitize_for_kfx(data)
}

/// Reject vector art a build without the `svg` feature cannot rasterize. KFX
/// carries no vector resource format: the verbatim bytes reach the device as a
/// resource that draws nothing.
#[cfg(not(feature = "svg"))]
pub(super) fn reject_unrasterizable_svg(href: &str, data: &[u8]) -> io::Result<()> {
    if crate::image::svg::looks_like_svg(data) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("{href}: SVG art needs the `svg` feature — KFX has no vector resource format"),
        ));
    }
    Ok(())
}

#[cfg(feature = "svg")]
pub(super) fn reject_unrasterizable_svg(_href: &str, _data: &[u8]) -> io::Result<()> {
    Ok(())
}

/// Quality of a page re-encoded as a one-component JPEG, that of `encode_as_jpeg`.
pub(super) const GRAY_JPEG_QUALITY: u8 = 90;

/// A JPEG without its color: the luma it already holds, bit for bit, or a
/// re-encode where that can't be cut out (progressive, CMYK).
fn gray_jpeg(data: &[u8]) -> Option<Vec<u8>> {
    use crate::image::jpeg_luma::{Chroma, to_luma};
    to_luma(data, Chroma::Discard).or_else(|| {
        let img = ::image::load_from_memory(data).ok()?;
        crate::image::jpeg::encode_as_gray_jpeg(&img, GRAY_JPEG_QUALITY)
    })
}

/// Encode a decoded page as JPEG: one component for a page without color or in
/// `ColorMode::Grayscale`, at `gray_quality`.
pub(super) fn encode_page_jpeg(
    img: &::image::DynamicImage,
    mode: crate::jxr::ColorMode,
    gray_quality: u8,
) -> Option<Vec<u8>> {
    if mode == crate::jxr::ColorMode::Grayscale || crate::image::jpeg::is_neutral(img) {
        crate::image::jpeg::encode_as_gray_jpeg(img, gray_quality)
    } else {
        crate::image::jpeg::encode_as_jpeg(img)
    }
}

/// Prepare a media asset's bytes for KFX bundling. A JPEG stays JPEG, stripped of
/// APP1–APP15/COM metadata, and of its chroma when that is all zero or `mode` is
/// `ColorMode::Grayscale`. Other rasters encode as JPEG-XR, and an SVG rasterizes
/// onto the same path, its text in the faces of the book's `language`.
#[cfg_attr(not(feature = "svg"), allow(unused_variables))]
pub(super) fn encode_asset_for_kfx(
    data: &[u8],
    mode: crate::jxr::ColorMode,
    language: &str,
) -> Vec<u8> {
    use crate::image::jpeg_luma::{Chroma, to_luma};
    use crate::jxr::ColorMode;
    match crate::image::ImageFormat::sniff(data) {
        Some(crate::image::ImageFormat::Jpeg) => {
            let gray = if mode == ColorMode::Grayscale {
                gray_jpeg(data)
            } else {
                to_luma(data, Chroma::MustBeNeutral).filter(|gray| gray.len() < data.len())
            };
            return gray
                .or_else(|| crate::image::jpeg::sanitize_for_kfx(data))
                .unwrap_or_else(|| data.to_vec());
        }
        // A stored plate: `Grayscale` rewrites a color one, a gray one stands.
        Some(crate::image::ImageFormat::Jxr) => {
            if mode == ColorMode::Grayscale
                && let Ok((jpeg, format, _)) = crate::formats::kfx::jxr::transcode(data, "plate")
                && format == "jpg"
                && ::image::load_from_memory(&jpeg).is_ok_and(|img| img.color().has_color())
                && let Some(gray) = gray_jpeg(&jpeg)
            {
                return gray;
            }
            return data.to_vec();
        }
        _ => {}
    }
    if let Some(jxr) = encode_jxr_asset(data, mode) {
        return jxr;
    }
    #[cfg(feature = "svg")]
    if let Some(img) = crate::image::svg::rasterize(data, language)
        && let Some(jxr) = encode_dynimg_jxr(img, mode)
    {
        return jxr;
    }
    crate::image::jpeg::sanitize_for_kfx(data).unwrap_or_else(|| data.to_vec())
}

/// How a book's pictures go into its KFX.
#[derive(Clone, Copy)]
pub(super) struct Pictures<'a> {
    pub(super) mode: crate::jxr::ColorMode,
    /// The screen they are compressed for; `None` leaves them uncompressed.
    pub(super) limit: Option<crate::image::ImageLimit>,
    /// The quality they are compressed at.
    pub(super) quality: u8,
    /// The book's, for an SVG's text.
    pub(super) language: &'a str,
}

impl Pictures<'_> {
    /// A cover's bytes, [`cover_jpeg_for_kfx`]'s compressed.
    pub(super) fn cover(&self, data: &[u8]) -> Vec<u8> {
        let whole =
            cover_jpeg_for_kfx(data, self.mode, self.language).unwrap_or_else(|| data.to_vec());
        smaller(self.compressed_jpeg(data), whole)
    }

    /// Any other picture's bytes, [`encode_asset_for_kfx`]'s compressed.
    pub(super) fn interior(&self, data: &[u8]) -> Vec<u8> {
        let whole = || encode_asset_for_kfx(data, self.mode, self.language);
        let plate = |limit: crate::image::ImageLimit| {
            encode_jxr_at(limit.shrink(self.decode(data)?), self.mode, self.qp())
        };
        let Some(limit) = self.limit else {
            return whole();
        };
        match crate::image::ImageFormat::sniff(data) {
            Some(crate::image::ImageFormat::Jpeg) => smaller(self.compressed_jpeg(data), whole()),
            Some(crate::image::ImageFormat::Jxr) => smaller(plate(limit), whole()),
            // KFX holds none of the others as it is.
            _ => plate(limit).unwrap_or_else(whole),
        }
    }

    /// One page cut from a decoded picture.
    pub(super) fn page(&self, img: ::image::DynamicImage) -> Option<Vec<u8>> {
        let jpeg = match self.limit {
            Some(_) => crate::image::shrink::encode_jpeg(&img, self.gray(), self.quality),
            None => encode_page_jpeg(&img, self.mode, GRAY_JPEG_QUALITY),
        };
        jpeg.or_else(|| encode_dynimg_jxr(img, self.mode))
    }

    /// The plate quantizers for `quality`: [`JXR_DEFAULT_QP`] at the default one,
    /// eight steps down `quality_to_qp`'s own scale.
    fn qp(&self) -> crate::jxr::QpSet {
        crate::jxr::quality_to_qp(self.quality.saturating_sub(8))
    }

    fn gray(&self) -> bool {
        self.mode == crate::jxr::ColorMode::Grayscale
    }

    fn compressed_jpeg(&self, data: &[u8]) -> Option<Vec<u8>> {
        let img = self.limit?.shrink(self.decode(data)?);
        crate::image::shrink::encode_jpeg(&img, self.gray(), self.quality)
    }

    fn decode(&self, data: &[u8]) -> Option<::image::DynamicImage> {
        if crate::image::ImageFormat::sniff(data) == Some(crate::image::ImageFormat::Jxr) {
            return crate::formats::kfx::jxr::decode(data);
        }
        #[cfg(feature = "svg")]
        if let Some(img) = crate::image::svg::rasterize(data, self.language) {
            return Some(img);
        }
        ::image::load_from_memory(data).ok()
    }
}

/// `small`, or `whole` where that saves too little.
fn smaller(small: Option<Vec<u8>>, whole: Vec<u8>) -> Vec<u8> {
    small
        .filter(|small| crate::image::shrink::saves(small, &whole))
        .unwrap_or(whole)
}

/// Decode a raster image and re-encode it as JPEG-XR in the requested
/// [`ColorMode`][crate::jxr::ColorMode]: `8bppGray` or `24bppRGB`. `None` for bytes that
/// aren't a decodable raster or exceed the encoder's range.
pub(super) fn encode_jxr_asset(data: &[u8], mode: crate::jxr::ColorMode) -> Option<Vec<u8>> {
    let img = ::image::load_from_memory(data).ok()?;
    encode_dynimg_jxr(img, mode)
}

/// Encode a decoded raster as JPEG-XR in the requested
/// [`ColorMode`][crate::jxr::ColorMode]. Shared by [`encode_jxr_asset`] and the
/// fixed-layout manga thumbnailer. Takes the raster to free it before the encode,
/// where memory peaks.
pub(super) fn encode_dynimg_jxr(
    img: ::image::DynamicImage,
    mode: crate::jxr::ColorMode,
) -> Option<Vec<u8>> {
    encode_jxr_at(img, mode, JXR_DEFAULT_QP)
}

fn encode_jxr_at(
    img: ::image::DynamicImage,
    mode: crate::jxr::ColorMode,
    qp: crate::jxr::QpSet,
) -> Option<Vec<u8>> {
    use crate::jxr::{ChromaSampling, ColorMode, EncodeOptions, ImageInput, encode_with_options};
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 || w > (1 << 16) || h > (1 << 16) {
        return None;
    }
    // Flatten alpha over white first, matching the JPEG path's
    // `flatten_to_rgb`: the plate formats here (8bppGray, 24bppRGB) carry none,
    // and `to_luma8`/`to_rgb8` drop the channel without compositing.
    let img = if img.color().has_alpha() {
        crate::image::jpeg::flatten_alpha_over_white(&img)
    } else {
        img
    };
    let planes: Vec<Vec<u8>> = match mode {
        ColorMode::Grayscale => vec![img.to_luma8().into_raw()],
        ColorMode::Color => {
            // De-interleave RGB8 into three planar channels (`ImageInput` layout).
            let raw = img.to_rgb8().into_raw();
            let n = (w * h) as usize;
            let (mut r, mut g, mut b) = (vec![0u8; n], vec![0u8; n], vec![0u8; n]);
            for i in 0..n {
                r[i] = raw[i * 3];
                g[i] = raw[i * 3 + 1];
                b[i] = raw[i * 3 + 2];
            }
            vec![r, g, b]
        }
        // The gray/RGB raster modes are the ones wired here. A new ColorMode
        // reaching this site trips the debug_assert.
        _ => {
            debug_assert!(false, "encode_jxr_asset: unhandled ColorMode {mode:?}");
            return None;
        }
    };
    drop(img);
    let input = ImageInput {
        width: w,
        height: h,
        planes: &planes,
        premultiplied_alpha: false,
    };
    let opts = EncodeOptions {
        qp,
        // Every colour Kindle is a Kaleido panel: colour resolves at 150 ppi
        // against 300 ppi luma, so 4:4:4 stores chroma no device can display.
        // Ignored on the grayscale path, which never reaches the chroma arms.
        chroma: ChromaSampling::Yuv420,
        ..Default::default()
    };
    encode_with_options(&input, mode, opts).ok()
}

pub(super) fn build_external_resource_fragment(
    href: &str,
    data: &[u8],
    ctx: &mut ExportContext,
) -> KfxFragment {
    // Generate a short resource name (e.g., "e0", "e1", etc.)
    let resource_name = generate_resource_name(href, ctx);
    let resource_name_symbol = ctx.symbols.get_or_intern(&resource_name);

    let mut fields = Vec::new();

    // resource_name - the symbolic name for this resource
    fields.push((
        KfxSymbol::ResourceName as u64,
        IonValue::Symbol(resource_name_symbol),
    ));

    // location - path to the bcRawMedia entity
    let location = format!("resource/{}", resource_name);
    fields.push((KfxSymbol::Location as u64, IonValue::String(location)));

    // format - file type symbol
    let format_symbol = detect_format_symbol(href, data);
    fields.push((KfxSymbol::Format as u64, IonValue::Symbol(format_symbol)));

    // For images, try to extract dimensions
    if let Some((width, height)) = crate::util::extract_image_dimensions(data) {
        fields.push((KfxSymbol::ResourceWidth as u64, IonValue::Int(width as i64)));
        fields.push((
            KfxSymbol::ResourceHeight as u64,
            IonValue::Int(height as i64),
        ));
    }

    // mime type for images
    if let Some(mime) = crate::util::detect_mime_type(href, data) {
        fields.push((KfxSymbol::Mime as u64, IonValue::String(mime.to_string())));
    }

    let ion = IonValue::Struct(fields);
    KfxFragment::new(KfxSymbol::ExternalResource, &resource_name, ion)
}

/// Build a resource fragment (bcRawMedia $417) - the actual bytes.
pub(super) fn build_resource_fragment(
    href: &str,
    data: &[u8],
    ctx: &mut ExportContext,
) -> KfxFragment {
    // Use resource/ prefix to distinguish from external_resource fragment
    let resource_name = generate_resource_name(href, ctx);
    let raw_name = format!("resource/{}", resource_name);

    // Register the prefixed name as a symbol
    ctx.symbols.get_or_intern(&raw_name);

    // Create raw fragment for binary resources
    KfxFragment::raw(KfxSymbol::Bcrawmedia as u64, &raw_name, data.to_vec())
}

/// Build a font resource fragment (bcRawFont $418) — a typeface's raw bytes, with
/// no `external_resource` beside it: that fragment describes a picture and KFX's
/// format enum has no font member. Amazon writes bcRawFont plus a `font` ($262).
pub(super) fn build_font_resource_fragment(
    href: &str,
    data: &[u8],
    ctx: &mut ExportContext,
) -> KfxFragment {
    let resource_name = generate_resource_name(href, ctx);
    let raw_name = format!("resource/{}", resource_name);
    ctx.symbols.get_or_intern(&raw_name);
    KfxFragment::raw(KfxSymbol::Bcrawfont as u64, &raw_name, data.to_vec())
}

/// Build font entity fragments ($262) from @font-face rules, linking
/// font_family names to resource locations.
pub(super) fn build_font_fragments(book: &mut Book, ctx: &mut ExportContext) -> Vec<KfxFragment> {
    use crate::style::{FontStyle, FontWeight};

    let mut fragments = Vec::new();
    let font_faces = book.font_faces();

    for font_face in font_faces {
        // Check if the font file exists as a resource
        let resource_name = match ctx.resource_registry.get_name(&font_face.src) {
            Some(name) => name.to_string(),
            None => {
                // Try without leading path components
                let filename = std::path::Path::new(&font_face.src)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&font_face.src);

                // The matching resource, lexicographically smallest of the
                // matches — a deterministic pick, not HashMap order.
                let found = ctx
                    .resource_registry
                    .iter()
                    .map(|(href, _)| href)
                    .filter(|href| href.ends_with(filename))
                    .min()
                    .and_then(|href| ctx.resource_registry.get_name(href))
                    .map(|s| s.to_string());
                match found {
                    Some(name) => name,
                    None => continue, // Skip if font file not found
                }
            }
        };

        // Build location path
        let location = format!("resource/{}", resource_name);

        // The original font family name, as styles reference it
        let font_family = font_face.font_family.clone();

        // Convert font_weight to KFX symbol
        let weight_symbol = match font_face.font_weight {
            FontWeight(w) if w >= 700 => KfxSymbol::Bold,
            _ => KfxSymbol::Normal,
        };

        // Convert font_style to KFX symbol
        let style_symbol = match font_face.font_style {
            FontStyle::Italic | FontStyle::Oblique => KfxSymbol::Italic,
            FontStyle::Normal => KfxSymbol::Normal,
        };

        // Build font entity ION structure
        let ion = IonValue::Struct(vec![
            (
                KfxSymbol::FontFamily as u64,
                IonValue::String(font_family.clone()),
            ),
            (
                KfxSymbol::FontStyle as u64,
                IonValue::Symbol(style_symbol as u64),
            ),
            (KfxSymbol::Location as u64, IonValue::String(location)),
            (
                KfxSymbol::FontWeight as u64,
                IonValue::Symbol(weight_symbol as u64),
            ),
            (
                KfxSymbol::FontStretch as u64,
                IonValue::Symbol(KfxSymbol::Normal as u64),
            ),
        ]);

        // A `font` fragment carries no name of its own: a book holds one per
        // embedded face, each reached through its `location`.
        fragments.push(KfxFragment::nameless(KfxSymbol::Font, ion));
    }

    fragments
}

/// Build anchor fragments ($266) for every recorded anchor. Returns
/// (fragments, anchor_ids_by_fragment), the latter fragment_id → anchor symbol
/// IDs for position_map.
pub(super) fn build_anchor_fragments(
    ctx: &mut ExportContext,
) -> (Vec<KfxFragment>, HashMap<u64, Vec<u64>>) {
    let mut fragments = Vec::new();
    let mut anchor_ids_by_fragment: HashMap<u64, Vec<u64>> = HashMap::new();

    // §9.3 — every `link_to` names an anchor a fragment defines. A target id
    // sitting on a node the export flattens is placed at its chapter's start,
    // where the navigation fallback puts one.
    for (chapter, symbol) in ctx.anchor_registry.stranded_targets() {
        let Some(fragment_id) = ctx.anchor_registry.get_chapter_position(chapter) else {
            continue;
        };
        let section_id = ctx
            .chapter_fragments
            .get(&chapter)
            .copied()
            .unwrap_or(fragment_id);
        ctx.anchor_registry
            .place_anchor(symbol, fragment_id, section_id);
    }

    // Get resolved internal anchors from the AnchorRegistry
    let resolved_anchors = ctx.anchor_registry.drain_anchors();

    for anchor in resolved_anchors {
        // Intern the anchor symbol to get its ID
        let anchor_symbol_id = ctx.symbols.get_or_intern(&anchor.symbol);

        // Track which anchors belong to which SECTION for position_map
        // Key by section_id (page_template ID), not fragment_id (content ID)
        anchor_ids_by_fragment
            .entry(anchor.section_id)
            .or_default()
            .push(anchor_symbol_id);

        // Build position struct - uses content fragment_id for navigation target
        let mut pos_fields = Vec::new();
        pos_fields.push((
            KfxSymbol::Id as u64,
            IonValue::Int(anchor.fragment_id as i64),
        ));
        // Only include offset when non-zero - reference KFX omits offset for fragment-only positions
        if anchor.offset > 0 {
            pos_fields.push((
                KfxSymbol::Offset as u64,
                IonValue::Int(anchor.offset as i64),
            ));
        }

        let ion = IonValue::Struct(vec![
            (
                KfxSymbol::AnchorName as u64,
                IonValue::Symbol(anchor_symbol_id),
            ),
            (KfxSymbol::Position as u64, IonValue::Struct(pos_fields)),
        ]);

        fragments.push(KfxFragment::new(KfxSymbol::Anchor, &anchor.symbol, ion));
    }

    // Get external anchors (http/https links) from the AnchorRegistry
    let external_anchors = ctx.anchor_registry.drain_external_anchors();

    for anchor in external_anchors {
        // Intern the anchor symbol to get its ID
        let anchor_symbol_id = ctx.symbols.get_or_intern(&anchor.symbol);

        // An external anchor carries uri, not position
        let ion = IonValue::Struct(vec![
            (KfxSymbol::Uri as u64, IonValue::String(anchor.uri.clone())),
            (
                KfxSymbol::AnchorName as u64,
                IonValue::Symbol(anchor_symbol_id),
            ),
        ]);

        fragments.push(KfxFragment::new(KfxSymbol::Anchor, &anchor.symbol, ion));
    }

    (fragments, anchor_ids_by_fragment)
}

/// Generate a short resource name for a given href.
fn generate_resource_name(href: &str, ctx: &mut ExportContext) -> String {
    ctx.resource_registry.get_or_create_name(href)
}

/// Build resource_path fragment ($395), listing additional resource paths. A
/// simple conversion leaves the entries array empty.
pub(super) fn build_resource_path_fragment() -> KfxFragment {
    let ion = IonValue::Struct(vec![(KfxSymbol::Entries as u64, IonValue::List(vec![]))]);
    KfxFragment::nameless(KfxSymbol::ResourcePath, ion)
}

/// Detect format symbol from file extension/magic bytes.
///
/// Delegates to the pure `detect_media_format()` utility and maps to KFX symbol.
pub(super) fn detect_format_symbol(href: &str, data: &[u8]) -> u64 {
    let format = detect_media_format(href, data);
    format_to_kfx_symbol(format)
}

/// The pictures and fonts of `book`. A file whose extension says nothing is read
/// and judged by its bytes: left out, the picture a page shows is lost in silence.
pub(super) fn media_assets(book: &mut Book) -> Vec<std::path::PathBuf> {
    let mut assets = book.list_assets().to_vec();
    assets.retain(|path| {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        match ext.to_lowercase().as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "bmp" | "svg" | "webp" => true,
            "ttf" | "otf" | "woff" | "woff2" => true,
            "html" | "htm" | "xhtml" | "xml" | "opf" | "ncx" | "css" | "js" | "json" | "txt"
            | "smil" | "pls" | "mp3" | "m4a" | "mp4" | "m4v" => false,
            _ => book.load_asset(path).is_ok_and(|data| {
                crate::image::ImageFormat::sniff(&data).is_some()
                    || crate::image::svg::looks_like_svg(&data)
            }),
        }
    });
    assets
}

/// Check if a path is a font asset. Fonts are always bundled: `@font-face`
/// matching in `build_font_fragments` reaches them, section image refs do not.
pub(super) fn is_font_asset(path: &std::path::Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    matches!(
        ext.to_lowercase().as_str(),
        "ttf" | "otf" | "woff" | "woff2"
    )
}
