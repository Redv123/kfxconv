//! Style, metadata, book_metadata, content_features and document_data fragments.

use super::*;

/// Build style fragments from the registry, the default included. Every KFX
/// storyline element carries a style reference.
pub(super) fn build_style_fragments(ctx: &mut ExportContext) -> Vec<KfxFragment> {
    // The body's line height becomes 1lh, the reader's own spacing.
    let floor = if ctx.survey.html_source { 0.6 } else { 0.0 };
    ctx.style_registry
        .normalize_line_heights_to_lh(ctx.survey.body_line_height_lh, floor);

    // Drain the registry into Ion fragments, stamping the book's content
    // language on each. Cloned first to free the second `ctx` borrow.
    let lang = ctx.survey.content_language.clone();
    let style_pairs = ctx.style_registry.drain_to_ion(&lang);

    style_pairs
        .into_iter()
        .map(|(name, ion)| KfxFragment::new(KfxSymbol::Style, &name, ion))
        .collect()
}

/// Build the metadata fragment ($258) - contains reading_orders.
pub(super) fn build_metadata_fragment(
    meta: &crate::model::Metadata,
    ctx: &ExportContext,
) -> KfxFragment {
    // Build section list from context's registered sections
    let sections: Vec<IonValue> = ctx
        .section_ids
        .iter()
        .map(|&id| IonValue::Symbol(id))
        .collect();

    // `reading_order_name` takes an Ion string, not a symbol.
    let mut order_fields = vec![
        (
            KfxSymbol::ReadingOrderName as u64,
            IonValue::Symbol(KfxSymbol::Default as u64),
        ),
        (KfxSymbol::Sections as u64, IonValue::List(sections)),
    ];

    // Page progression direction (from OPF <spine page-progression-direction="...">).
    // KFX encodes this as a symbol: $rtl (375), $ltr (376), or omitted for default.
    if let Some(ppd) = &meta.page_progression_direction {
        let dir_sym = match ppd.as_str() {
            "rtl" => Some(KfxSymbol::Rtl),
            "ltr" => Some(KfxSymbol::Ltr),
            _ => None, // "default" or unrecognised — omit field
        };
        if let Some(sym) = dir_sym {
            order_fields.push((
                KfxSymbol::PageProgressionDirection as u64,
                IonValue::Symbol(sym as u64),
            ));
        }
    }

    let reading_order = IonValue::Struct(order_fields);
    let reading_orders = IonValue::List(vec![reading_order]);

    // $258 (metadata) contains reading_orders directly
    let metadata = IonValue::Struct(vec![(KfxSymbol::ReadingOrders as u64, reading_orders)]);

    KfxFragment::nameless(KfxSymbol::Metadata, metadata)
}

/// Whether the book ships a typeface of its own, outside `silent`, AND
/// references it.
pub(super) fn has_publisher_fonts(book: &mut Book, silent: &HashSet<std::path::PathBuf>) -> bool {
    if book.font_faces().is_empty() {
        return false;
    }
    book.list_assets()
        .iter()
        .any(|p| is_font_asset(p) && !silent.contains(p))
}

/// The book's font assets a Kindle draws nothing from
/// ([`device_glyphs::draws_from`](crate::formats::kfx::device_glyphs::draws_from)),
/// which the export leaves out with the `font` entities naming them.
pub(super) fn fonts_drawing_nothing(book: &mut Book) -> HashSet<std::path::PathBuf> {
    let fonts: Vec<std::path::PathBuf> = book
        .list_assets()
        .iter()
        .filter(|p| is_font_asset(p))
        .cloned()
        .collect();
    let loaded = book.load_assets(&fonts);
    fonts
        .into_iter()
        .zip(loaded)
        .filter(|(_, data)| {
            data.as_ref()
                .is_ok_and(|d| !crate::formats::kfx::device_glyphs::draws_from(d))
        })
        .map(|(path, _)| path)
        .collect()
}

pub(super) fn build_book_metadata_fragment(
    book: &Book,
    container_id: &str,
    ctx: &ExportContext,
) -> KfxFragment {
    use crate::formats::kfx::metadata::MetadataValue;

    let meta = book.metadata();

    // Build metadata context with transformed values
    // Cover path in metadata may not match the registered resource path exactly.
    // Try common path variations (with/without epub/ prefix, etc.)
    let cover_resource_name = meta.cover_image.as_ref().and_then(|path| {
        // Try exact path first
        if let Some(name) = ctx.resource_registry.get_name(path) {
            return Some(name);
        }
        // Try with epub/ prefix
        let with_prefix = format!("epub/{}", path);
        if let Some(name) = ctx.resource_registry.get_name(&with_prefix) {
            return Some(name);
        }
        // Try stripping leading path components to match filename
        let filename = std::path::Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())?;
        // A resource ending with this filename, lexicographically smallest of
        // the matches — a deterministic pick, not HashMap order.
        ctx.resource_registry
            .iter()
            .map(|(href, _)| href)
            .filter(|href| href.ends_with(filename))
            .min()
            .and_then(|href| ctx.resource_registry.get_name(href))
    });

    // book_id: reuse `meta.identifier` with the KFX shape (23-char URL-safe
    // Base64), else derive deterministically. Stable across a round trip.
    let book_id = if looks_like_kfx_book_id(&meta.identifier) {
        meta.identifier.clone()
    } else {
        generate_book_id(&meta.identity())
    };

    // `content_id` mirrors the ASIN, the device `.sdr` state key.
    let asin = book.export_asin();

    let meta_ctx = MetadataContext {
        version: Some(env!("CARGO_PKG_VERSION")),
        cover_resource_name,
        asset_id: Some(container_id),
        book_id: Some(book_id),
        asin: Some(asin.clone()),
        content_id: Some(asin),
        is_store_book: book.kept_store_asin().is_some(),
        has_publisher_fonts: ctx.survey.has_publisher_fonts,
    };

    // Category order: ebook → title → audit → capability when reflowable,
    // audit → capability → title when `fixed_layout_book`.
    let mut categories: Vec<MetadataCategory> = if ctx.fixed_layout_book {
        vec![
            MetadataCategory::Audit,
            MetadataCategory::Capability,
            MetadataCategory::Title,
        ]
    } else {
        vec![
            MetadataCategory::Ebook,
            MetadataCategory::Title,
            MetadataCategory::Audit,
            MetadataCategory::Capability,
        ]
    };
    let fixed_layout_lock = ctx
        .fixed_layout_book
        .then_some(meta.orientation_lock)
        .flatten();
    if fixed_layout_lock.is_some() {
        categories.push(MetadataCategory::Ebook);
    }

    let categorised: Vec<IonValue> = categories
        .iter()
        .map(|&cat| {
            // `Ebook` under `fixed_layout_book` holds
            // `book_orientation_lock` alone.
            let mut entries = match (cat, fixed_layout_lock) {
                (MetadataCategory::Ebook, Some(lock)) => vec![(
                    "book_orientation_lock",
                    MetadataValue::Text(lock.kindle_value().to_string()),
                )],
                _ => build_category_entries(cat, meta, &meta_ctx),
            };
            if cat == MetadataCategory::Capability && ctx.fixed_layout_book {
                entries.extend(fixed_layout_capabilities(
                    ctx.double_page_spread,
                    ctx.publisher_panels,
                ));
            }
            let ion_entries: Vec<IonValue> = entries
                .into_iter()
                .map(|(k, v)| metadata_kv(k, &v))
                .collect();

            IonValue::Struct(vec![
                (
                    KfxSymbol::Category as u64,
                    IonValue::String(cat.as_str().to_string()),
                ),
                (KfxSymbol::Metadata as u64, IonValue::List(ion_entries)),
            ])
        })
        .collect();

    let book_metadata = IonValue::Struct(vec![(
        KfxSymbol::CategorisedMetadata as u64,
        IonValue::List(categorised),
    )]);

    KfxFragment::nameless(KfxSymbol::BookMetadata, book_metadata)
}

/// `kindle_capability_metadata` entries for a fixed-layout image book, in the
/// key order and Ion int values Amazon writes.
pub(super) fn fixed_layout_capabilities(
    double_page_spread: bool,
    publisher_panels: bool,
) -> Vec<(&'static str, crate::formats::kfx::metadata::MetadataValue)> {
    use crate::formats::kfx::metadata::MetadataValue;
    let mut entries = vec![("continuous_popup_progression", MetadataValue::Int(0))];
    if double_page_spread {
        entries.push(("yj_double_page_spread", MetadataValue::Int(1)));
    }
    entries.push(("yj_fixed_layout", MetadataValue::Int(1)));
    if publisher_panels {
        entries.push(("yj_publisher_panels", MetadataValue::Int(1)));
    }
    entries
}

/// A metadata key-value struct. `value` may be a string or an Ion boolean,
/// which is what `is_sample` and `override_kindle_font` take.
pub(super) fn metadata_kv(
    key: &str,
    value: &crate::formats::kfx::metadata::MetadataValue,
) -> IonValue {
    let ion_value = match value {
        crate::formats::kfx::metadata::MetadataValue::Text(s) => IonValue::String(s.clone()),
        crate::formats::kfx::metadata::MetadataValue::Bool(b) => IonValue::Bool(*b),
        crate::formats::kfx::metadata::MetadataValue::Int(n) => IonValue::Int(*n),
    };
    IonValue::Struct(vec![
        (KfxSymbol::Key as u64, IonValue::String(key.to_string())),
        (KfxSymbol::Value as u64, ion_value),
    ])
}

// KFX book_id shape: 23 chars, URL-safe Base64 — what `generate_book_id` emits.
pub(super) fn looks_like_kfx_book_id(s: &str) -> bool {
    s.len() == 23
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A `content_features` feature struct `{namespace, key, version_info}`.
pub(super) fn content_feature(namespace: &str, key: &str, major: i64) -> IonValue {
    IonValue::Struct(vec![
        (
            KfxSymbol::Namespace as u64,
            IonValue::String(namespace.to_string()),
        ),
        (KfxSymbol::Key as u64, IonValue::String(key.to_string())),
        (
            KfxSymbol::VersionInfo as u64,
            IonValue::Struct(vec![(
                KfxSymbol::Version as u64,
                IonValue::Struct(vec![
                    (KfxSymbol::MajorVersion as u64, IonValue::Int(major)),
                    (KfxSymbol::MinorVersion as u64, IonValue::Int(0)),
                ]),
            )]),
        ),
    ])
}

/// The `content_features` entries every route owes for the media it actually
/// ships. A book whose plates a reader cannot decode without the declaration
/// is the defect these close, and every route appends them to its own list.
pub(super) fn media_feature_entries(facts: ContentFacts) -> Vec<IonValue> {
    const YJ: &str = "com.amazon.yjconversion";
    let mut entries = Vec::new();
    // JPEG-XR plates, which the image path encodes by default.
    if facts.jxr_image {
        entries.push(content_feature(YJ, "yj_jpegxr_sd", 1));
    }
    // Restart markers let a renderer decode a JPEG in segments.
    if facts.jpeg_restart_markers {
        entries.push(content_feature(YJ, "yj_jpg_rst_marker_present", 1));
    }
    entries
}

/// The content facts a `content_features` declaration has to agree with. Each
/// conditional entry is gated on the fact it asserts, read back off the finished
/// fragments. The mirror-image check lives in [`crate::validate::source::kfx`].
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ContentFacts {
    /// A JPEG-XR plate — `yj_jpegxr_sd`.
    pub(super) jxr_image: bool,
    /// A JPEG payload carrying restart markers — `yj_jpg_rst_marker_present`.
    pub(super) jpeg_restart_markers: bool,
    /// Any storyline holds a `table` ($278) — `yj_table` / `yj_table_viewer`.
    pub(super) has_tables: bool,
    /// Positions in the longest section, for `reflow-section-size`.
    pub(super) max_section_pids: i64,
}

/// Positions a section may hold before large-section support is declared
const SECTION_PID_BOUND: i64 = 65536;

impl ContentFacts {
    /// Read the media facts off the built fragments: every `external_resource`
    /// ($164) for its format, every `bcRawMedia` ($417) JPEG payload for
    /// restart markers (`FF D0`–`FF D7`).
    pub(super) fn from_fragments(fragments: &[KfxFragment]) -> Self {
        let mut facts = Self::default();
        for frag in fragments {
            match (frag.ftype, &frag.data) {
                (t, FragmentData::Ion(ion)) if t == KfxSymbol::ExternalResource as u64 => {
                    let format = ion
                        .as_struct()
                        .and_then(|f| get_field(f, KfxSymbol::Format as u64))
                        .and_then(|v| match v.unwrap_annotated() {
                            IonValue::Symbol(sym) => Some(*sym),
                            _ => None,
                        });
                    if format == Some(KfxSymbol::Jxr as u64) {
                        facts.jxr_image = true;
                    }
                }
                (t, FragmentData::Ion(ion)) if t == KfxSymbol::Storyline as u64 => {
                    if !facts.has_tables && ion_has_table(ion) {
                        facts.has_tables = true;
                    }
                }
                // Only JPEG payloads: `FF D0`-`FF D7` is a marker inside JPEG
                // entropy-coded data, and a font may hold those bytes for
                // unrelated reasons.
                (t, FragmentData::Raw(bytes))
                    if t == KfxSymbol::Bcrawmedia as u64
                        && !facts.jpeg_restart_markers
                        && bytes.starts_with(&[0xFF, 0xD8, 0xFF])
                        && bytes
                            .windows(2)
                            .any(|w| w[0] == 0xFF && (0xD0..=0xD7).contains(&w[1])) =>
                {
                    facts.jpeg_restart_markers = true;
                }
                _ => {}
            }
        }
        facts
    }

    /// The `reflow-section-size` for the longest section, or `None` when no
    /// section is long enough to need one.
    pub(super) fn reflow_section_size(&self) -> Option<i64> {
        (self.max_section_pids > SECTION_PID_BOUND)
            .then(|| (((self.max_section_pids - SECTION_PID_BOUND) / 16384) + 2).min(256))
    }
}

fn ion_has_table(value: &IonValue) -> bool {
    match value.unwrap_annotated() {
        IonValue::Struct(fields) => {
            if get_field(fields, KfxSymbol::Type as u64).and_then(|v| v.as_symbol())
                == Some(KfxSymbol::Table as u64)
            {
                return true;
            }
            fields.iter().any(|(_, v)| ion_has_table(v))
        }
        IonValue::List(items) => items.iter().any(ion_has_table),
        _ => false,
    }
}

/// Build the content features fragment ($585) — the book's content
/// capabilities. Every conditional entry is gated on a [`ContentFacts`] flag.
pub(super) fn build_content_features_fragment(
    ctx: &ExportContext,
    facts: ContentFacts,
) -> KfxFragment {
    // Build feature entries matching reference KFX
    let reflow_style = IonValue::Struct(vec![
        (
            KfxSymbol::Namespace as u64,
            IonValue::String("com.amazon.yjconversion".to_string()),
        ),
        (
            KfxSymbol::Key as u64,
            IonValue::String("reflow-style".to_string()),
        ),
        (
            KfxSymbol::VersionInfo as u64,
            IonValue::Struct(vec![(
                KfxSymbol::Version as u64,
                IonValue::Struct(vec![
                    (KfxSymbol::MajorVersion as u64, IonValue::Int(6)),
                    (KfxSymbol::MinorVersion as u64, IonValue::Int(0)),
                ]),
            )]),
        ),
    ]);

    let canonical_format = IonValue::Struct(vec![
        (
            KfxSymbol::Namespace as u64,
            IonValue::String("SDK.Marker".to_string()),
        ),
        (
            KfxSymbol::Key as u64,
            IonValue::String("CanonicalFormat".to_string()),
        ),
        (
            KfxSymbol::VersionInfo as u64,
            IonValue::Struct(vec![(
                KfxSymbol::Version as u64,
                IonValue::Struct(vec![
                    (KfxSymbol::MajorVersion as u64, IonValue::Int(1)),
                    (KfxSymbol::MinorVersion as u64, IonValue::Int(0)),
                ]),
            )]),
        ),
    ]);

    let mut features = vec![reflow_style, canonical_format];

    // `yj_hdv` is never declared: it covers tiled high-definition imagery.
    features.extend(media_feature_entries(facts));

    // Sections past 65536 positions declare the renderer's large-section
    // support, scaled to the overflow; deep paging reads the declaration.
    if let Some(size) = facts.reflow_section_size() {
        features.push(content_feature(
            "com.amazon.yjconversion",
            "reflow-section-size",
            size,
        ));
    }

    // CJK reflow-language marker, stamped alongside the book `language` for the
    // device's per-script reflow typography. `content_language` is the per-style
    // form (`zh-tw`/`ja`), which the classifier maps back to the marker.
    if let Some((key, major)) =
        crate::formats::kfx::metadata::cjk_reflow_feature(&ctx.survey.content_language)
    {
        features.push(content_feature("com.amazon.yjconversion", key, major));

        // Japanese vertical layout has a dedicated feature; Chinese vertical
        // rides the base marker plus `document_data.writing_mode`. It tracks
        // vertical runs, not the document default.
        if ctx.has_vertical_content() && key == "jp-reflow-language" {
            features.push(content_feature(
                "com.amazon.yjconversion",
                "jpvertical-reflow-language",
                6,
            ));
        }
    }

    // A horizontal document default over vertical content is the one shape
    // needing the axes announced. Inline horizontal spans (tate-chu-yoko) are
    // not mixing.
    if !ctx.is_vertical_document() && ctx.has_vertical_content() {
        features.push(content_feature(
            "com.amazon.yjconversion",
            "yj_mixed_writing_mode",
            1,
        ));
    }

    if facts.has_tables || ctx.has_tables {
        features.push(content_feature("com.amazon.yjconversion", "yj_table", 7));
        features.push(content_feature(
            "com.amazon.yjconversion",
            "yj_table_viewer",
            2,
        ));
    }

    if !ctx.math_paths.is_empty() {
        features.push(content_feature("com.amazon.yjconversion", "yj_mathml", 1));
    }

    let content_features =
        IonValue::Struct(vec![(KfxSymbol::Features as u64, IonValue::List(features))]);

    KfxFragment::nameless(KfxSymbol::ContentFeatures, content_features)
}

/// Build the document data fragment ($538).
///
/// Contains document-level settings like direction, font size, line height, max_id.
pub(super) fn build_document_data_fragment(ctx: &ExportContext) -> KfxFragment {
    // Build section list from context's registered sections
    let sections: Vec<IonValue> = ctx
        .section_ids
        .iter()
        .map(|&id| IonValue::Symbol(id))
        .collect();

    let reading_order = IonValue::Struct(vec![
        (
            KfxSymbol::ReadingOrderName as u64,
            IonValue::Symbol(KfxSymbol::Default as u64),
        ),
        (KfxSymbol::Sections as u64, IonValue::List(sections)),
    ]);

    // Calculate max_id from context (highest EID used)
    let max_id = ctx.max_eid();

    // Picked up by `build_style_fragments` ahead of the registry drain
    let document_writing_mode = ctx.survey.document_writing_mode;

    let mut document_data = vec![
        (
            KfxSymbol::Direction as u64,
            IonValue::Symbol(ctx.survey.document_direction as u64),
        ),
        (
            KfxSymbol::ColumnCount as u64,
            IonValue::Symbol(KfxSymbol::Auto as u64),
        ),
        (
            KfxSymbol::FontSize as u64,
            IonValue::Struct(vec![
                (KfxSymbol::Value as u64, IonValue::Decimal("1".to_string())),
                (
                    KfxSymbol::Unit as u64,
                    IonValue::Symbol(KfxSymbol::Em as u64),
                ),
            ]),
        ),
        (
            KfxSymbol::WritingMode as u64,
            IonValue::Symbol(document_writing_mode as u64),
        ),
        (
            KfxSymbol::Selection as u64,
            IonValue::Symbol(KfxSymbol::Enabled as u64),
        ),
        (KfxSymbol::MaxId as u64, IonValue::Int(max_id as i64)),
        (
            KfxSymbol::LineHeight as u64,
            IonValue::Struct(vec![
                (
                    KfxSymbol::Value as u64,
                    IonValue::Decimal(
                        crate::formats::kfx::style_schema::DOCUMENT_LINE_HEIGHT_EM.to_string(),
                    ),
                ),
                (
                    KfxSymbol::Unit as u64,
                    IonValue::Symbol(KfxSymbol::Em as u64),
                ),
            ]),
        ),
        // `spacing_percent_base` is unstated: `width` pins percentage spacing
        // to the horizontal axis, aiming a vertical-rl book's Layout >
        // Spacing slider at its page margins.
        (
            KfxSymbol::ReadingOrders as u64,
            IonValue::List(vec![reading_order]),
        ),
    ];
    // The face `default` names under "Publisher Font", as Amazon's own books
    // state it, whether the book embeds it or not.
    if let Some(family) = &ctx.survey.publisher_default_font {
        document_data.push((
            KfxSymbol::FontFamily as u64,
            IonValue::String(family.clone()),
        ));
    }

    KfxFragment::nameless(KfxSymbol::DocumentData, IonValue::Struct(document_data))
}
