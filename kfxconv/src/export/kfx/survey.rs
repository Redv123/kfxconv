//! Whole-book surveys ahead of the build: link targets, writing mode, body font and dominant font size.

use super::*;
use crate::formats::kfx::collapse::{JAPANESE_NORMAL_LINE_EM, NORMAL_LINE_EM};

// Pass 1: Survey Functions (NO ION GENERATION)

/// Survey a chapter during Pass 1: assign its fragment ID, build position-map
/// entries for every node, intern text and attribute strings, and track text
/// offsets for link resolution. No Ion generation.
pub(super) fn survey_chapter(
    chapter: &Chapter,
    chapter_id: ChapterId,
    source_path: &str,
    ctx: &mut ExportContext,
) {
    // Every element id the source stated, so Pass 2 can hand them back out and
    // allocate fresh ones past the highest of them.
    ctx.note_source_ids(chapter.source_elements());

    // The section's own page-template element, which the KFX importer stamps
    // on the chapter's root container. Preserving it keeps the section
    // navigable at the coordinate the source's navigation already names.
    let template_element = chapter
        .children(chapter.root())
        .find_map(|n| chapter.semantics.source_element(n));

    // Begin surveying this chapter (with source path for TOC resolution)
    let _fragment_id = ctx.begin_chapter_survey(chapter_id, source_path, template_element);

    // Walk the IR tree
    survey_node(chapter, chapter.root(), ctx);

    // End surveying
    ctx.end_chapter_survey();
}

/// Recursively survey a node and its children.
fn survey_node(chapter: &Chapter, node_id: NodeId, ctx: &mut ExportContext) {
    let node = match chapter.node(node_id) {
        Some(n) => n,
        None => return,
    };

    // Skip root node processing but walk children
    if node.role == Role::Root {
        for child in chapter.children(node_id) {
            survey_node(chapter, child, ctx);
        }
        return;
    }

    // Pass 2 records heading and anchor positions in `tokens_to_ion`, where the
    // content fragment ids exist and offsets are counted in characters — the
    // unit KFX states them in. Pass 1 only needs the resources.

    // Register resources (src attributes) - creates short names like "e0"
    if let Some(src) = chapter.semantics.src(node_id) {
        ctx.resource_registry.register(src, &mut ctx.symbols);
    }

    // Recurse into children
    for child in chapter.children(node_id) {
        survey_node(chapter, child, ctx);
    }
}

/// Register link targets from ResolvedLinks with the AnchorRegistry, mapping
/// each href to its resolved target (GlobalNodeId, ChapterId, or external URL).
pub(super) fn register_link_targets(
    book: &mut Book,
    spine_info: &[(ChapterId, String)],
    resolved: &ResolvedLinks,
    ctx: &mut ExportContext,
) -> io::Result<()> {
    for (chapter_id, _) in spine_info {
        let chapter = book.load_chapter_cached(*chapter_id)?;
        register_chapter_link_targets(&chapter, *chapter_id, resolved, ctx);
    }
    Ok(())
}

/// Register link targets for a single chapter.
fn register_chapter_link_targets(
    chapter: &Chapter,
    chapter_id: ChapterId,
    resolved: &ResolvedLinks,
    ctx: &mut ExportContext,
) {
    for node_id in chapter.iter_dfs() {
        let Some(node) = chapter.node(node_id) else {
            continue;
        };

        // Only process Link nodes
        if node.role != Role::Link {
            continue;
        }

        // Get the href attribute
        let Some(href) = chapter.semantics.href(node_id) else {
            continue;
        };

        let source = GlobalNodeId::new(chapter_id, node_id);

        // Look up the resolved target and register it
        if let Some(target) = resolved.get(source) {
            match target {
                AnchorTarget::Internal(target_node) => {
                    // A body-level id (promoted to NodeId::ROOT by
                    // html::transform) anchors to no element; it registers as a
                    // chapter-level target, landing on the first content fragment.
                    if target_node.node == crate::model::NodeId::ROOT {
                        ctx.anchor_registry
                            .register_chapter_target(target_node.chapter, href);
                    } else {
                        ctx.anchor_registry
                            .register_internal_target(*target_node, href);
                    }
                }
                AnchorTarget::Chapter(target_chapter) => {
                    ctx.anchor_registry
                        .register_chapter_target(*target_chapter, href);
                }
                AnchorTarget::External(url) => {
                    ctx.anchor_registry.register_external(url);
                }
            }
        }
    }
}

/// Resolve `document_data.direction` from the book's page-progression. A
/// `-rl` `writing_mode` carries the rtl turn on device and keeps `direction:
/// ltr`; a horizontal right-to-left book states `rtl` here. Everything else ltr.
pub(super) fn document_direction(book: &Book, writing_mode: KfxSymbol) -> KfxSymbol {
    direction_for_progression(turns_rtl(book), writing_mode)
}

/// Whether the source's spine turns its pages right to left.
pub(super) fn turns_rtl(book: &Book) -> bool {
    book.metadata()
        .page_progression_direction
        .as_deref()
        .is_some_and(|d| d.trim().eq_ignore_ascii_case("rtl"))
}

/// Pure core of [`document_direction`]: `Rtl` only when the book turns rtl and
/// its writing mode cannot signal that turn (anything but `vertical_rl`).
pub(super) fn direction_for_progression(turns_rtl: bool, writing_mode: KfxSymbol) -> KfxSymbol {
    if turns_rtl && writing_mode != KfxSymbol::VerticalRl {
        KfxSymbol::Rtl
    } else {
        KfxSymbol::Ltr
    }
}

/// The writing mode the OPF's `<meta name="primary-writing-mode">` states.
/// Amazon's book-level hint encodes both text axis and page-turn direction — NOT a
/// CSS `writing-mode`. Only the axis maps to KFX `writing_mode`; both
/// `horizontal-*` values collapse.
pub(super) fn stated_writing_mode(book: &Book) -> Option<KfxSymbol> {
    match book.metadata().primary_writing_mode.as_deref()?.trim() {
        "vertical-rl" | "vertical_rl" => Some(KfxSymbol::VerticalRl),
        "vertical-lr" | "vertical_lr" => Some(KfxSymbol::VerticalLr),
        "horizontal-lr" | "horizontal-rl" | "horizontal-tb" | "horizontal_lr" | "horizontal_rl"
        | "horizontal_tb" => Some(KfxSymbol::HorizontalTb),
        _ => None,
    }
}

/// Read the [`BookSurvey`] of a reflowable book, whose fonts but `silent_fonts` go
/// into the export. `media` lists its pictures and fonts.
pub(super) fn survey_book(
    book: &mut Book,
    silent_fonts: &HashSet<std::path::PathBuf>,
    media: &[std::path::PathBuf],
) -> BookSurvey {
    let html_source = !book.requires_normalized_export();
    // A device-recognized tag, Amazon's own shape (`zh-tw`).
    let content_language =
        crate::formats::kfx::metadata::kfx_content_language(&book.metadata().language);
    // A KFX source counts its `lh` in 1.2em, whatever its language.
    let normal_line_em = if html_source && content_language == "ja" {
        JAPANESE_NORMAL_LINE_EM
    } else {
        NORMAL_LINE_EM
    };
    let text = TextTally::of(book, normal_line_em);
    let stated_mode = stated_writing_mode(book);
    let content_mode =
        text.writing_mode(turns_rtl(book) || stated_mode == Some(KfxSymbol::VerticalRl));
    let document_writing_mode = stated_mode.unwrap_or(content_mode);
    let (font_px, body_line_height_lh) = text.body_size();
    let reader_font_family = text.font_stack();
    // A body set in the book's own typeface names it in `document_data`: that is
    // what `default` resolves to under "Publisher Font".
    let publisher_default_font = reader_font_family.as_deref().and_then(|stack| {
        let face = crate::style::preferred_font_face(stack);
        book.font_faces()
            .iter()
            .any(|f| f.font_family.trim_matches('"').eq_ignore_ascii_case(face))
            .then(|| face.to_lowercase())
    });
    BookSurvey {
        document_writing_mode,
        document_direction: document_direction(book, document_writing_mode),
        // The SOURCE's content-derived mode, not the document mode above, which
        // `primary-writing-mode` may force. Unforced, the two coincide.
        style_writing_mode_baseline: content_mode,
        has_vertical_styles: text.has_vertical_styles(),
        font_scale: 16.0 / font_px,
        body_line_height_lh,
        normal_line_em,
        reader_font_family,
        publisher_default_font,
        content_language,
        has_publisher_fonts: has_publisher_fonts(book, silent_fonts),
        html_source,
        page_viewports: book
            .spine()
            .iter()
            .filter_map(|e| Some((e.id, e.viewport?)))
            .collect(),
        image_dimensions: if html_source {
            image_dimensions(book, media)
        } else {
            HashMap::new()
        },
    }
}

/// The size of every picture in `media`, in its own pixels, by href.
fn image_dimensions(book: &mut Book, media: &[std::path::PathBuf]) -> HashMap<String, (u32, u32)> {
    media
        .iter()
        .filter(|p| !is_font_asset(p))
        .filter_map(|p| {
            let bytes = book.load_asset(p).ok()?;
            let dims = crate::util::extract_image_dimensions(&bytes);
            #[cfg(feature = "svg")]
            let dims = dims.or_else(|| crate::image::svg::natural_size(&bytes));
            let dims = dims?;
            Some((p.to_string_lossy().to_string(), dims))
        })
        .collect()
}

/// The font family in effect at `id` — the nearest self-or-ancestor style that
/// names one, mirroring how `font-family` inherits.
fn inherited_font_family(chapter: &Chapter, id: NodeId) -> Option<&str> {
    let mut cur = Some(id);
    while let Some(node_id) = cur {
        let node = chapter.node(node_id)?;
        if let Some(family) = chapter
            .styles
            .get(node.style)
            .and_then(|s| s.font_family.as_deref())
        {
            return Some(family);
        }
        cur = node.parent;
    }
    None
}

/// How the book's text is set, counted over every chapter.
#[derive(Default)]
pub(super) struct TextTally {
    /// Styles stating `vertical-rl`, and `vertical-lr`.
    vertical_rl: usize,
    vertical_lr: usize,
    /// Characters set in vertical lines, and in horizontal ones.
    vertical_chars: usize,
    horizontal_chars: usize,
    /// Characters under each `font-family` stack, and under none.
    families: HashMap<String, usize>,
    reader_governed: usize,
    /// Characters at each font size, in hundredths of a CSS px.
    sizes: HashMap<i64, usize>,
    /// Characters at each line height, by the bits of its `lh`.
    line_heights: HashMap<u64, usize>,
}

impl TextTally {
    /// Read `book`, whose `line-height: normal` is `normal_line_em`.
    pub(super) fn of(book: &mut Book, normal_line_em: f32) -> Self {
        let mut tally = Self::default();
        let chapter_ids: Vec<_> = book.spine().iter().map(|e| e.id).collect();
        for chapter_id in chapter_ids {
            if let Ok(chapter) = book.load_chapter_cached(chapter_id) {
                tally.add(&chapter, normal_line_em);
            }
        }
        tally
    }

    fn add(&mut self, chapter: &Chapter, normal_line_em: f32) {
        use crate::formats::kfx::collapse::font_size_abs_em;
        use crate::formats::kfx::style_export::line_height_lh;
        use crate::style::WritingMode;

        for (_, style) in chapter.styles.iter() {
            match style.writing_mode {
                WritingMode::VerticalRl => self.vertical_rl += 1,
                WritingMode::VerticalLr => self.vertical_lr += 1,
                WritingMode::HorizontalTb => {}
            }
        }

        let default = crate::style::ComputedStyle::default();
        for i in 0..chapter.node_count() {
            let id = NodeId(i as u32);
            let Some(node) = chapter.node(id) else {
                continue;
            };
            if node.role != Role::Text {
                continue;
            }
            let len = chapter.text(node.text).chars().count();
            if len == 0 {
                continue;
            }
            match inherited_font_family(chapter, id) {
                Some(family) => *self.families.entry(family.to_string()).or_default() += len,
                None => self.reader_governed += len,
            }
        }

        for id in chapter.iter_dfs() {
            let Some(node) = chapter.node(id) else {
                continue;
            };
            if node.role != Role::Text || node.text.is_empty() {
                continue;
            }
            let chars = chapter
                .text(node.text)
                .chars()
                .filter(|c| !c.is_whitespace())
                .count();
            let style = node
                .parent
                .and_then(|p| chapter.node(p))
                .and_then(|p| chapter.styles.get(p.style));
            match style.map_or(WritingMode::HorizontalTb, |s| s.writing_mode) {
                WritingMode::HorizontalTb => self.horizontal_chars += chars,
                WritingMode::VerticalRl | WritingMode::VerticalLr => self.vertical_chars += chars,
            }
            let px = style.map_or(16.0, |s| font_size_abs_em(s) as f64 * 16.0);
            *self.sizes.entry((px * 100.0).round() as i64).or_insert(0) += chars;
            let lh = line_height_lh(style.unwrap_or(&default), normal_line_em);
            *self.line_heights.entry(lh.to_bits()).or_insert(0) += chars;
        }
    }

    /// The writing mode the content is set in. A book that turns its pages
    /// right to left is vertical if any of it is, as Kindle Previewer has it;
    /// any other only if no more of its text is horizontal. Previewer calls
    /// that one horizontal however much is vertical, which would turn a
    /// vertical book that leaves its page progression out the wrong way.
    pub(super) fn writing_mode(&self, turns_rtl: bool) -> KfxSymbol {
        if !self.has_vertical_styles()
            || (!turns_rtl && self.horizontal_chars > self.vertical_chars)
        {
            KfxSymbol::HorizontalTb
        } else if self.vertical_rl >= self.vertical_lr {
            KfxSymbol::VerticalRl
        } else {
            KfxSymbol::VerticalLr
        }
    }

    fn has_vertical_styles(&self) -> bool {
        self.vertical_rl + self.vertical_lr > 0
    }

    /// The `font-family` stack carrying the book's body text, handed back as
    /// `default`. Chosen by the share of text it sets, `reader_governed` text
    /// competing as a candidate; `None` where that share wins.
    fn font_stack(&self) -> Option<String> {
        // Ties break by name, keeping the choice reproducible across runs.
        let (body, len) = self
            .families
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))?;
        (*len > self.reader_governed).then(|| body.clone())
    }

    /// The font size, in CSS px, and the line height, in `lh`, most characters are
    /// set in: Kindle Previewer writes them as 1rem and store books as 1lh.
    fn body_size(&self) -> (f64, f64) {
        // Ties keep the larger value: the same pick every run.
        let font_px = self
            .sizes
            .iter()
            .max_by_key(|(px, n)| (**n, **px))
            .map(|(px, _)| *px as f64 / 100.0)
            .filter(|px| *px > 0.0)
            .unwrap_or(16.0);
        let line_height_lh = self
            .line_heights
            .iter()
            .max_by_key(|(bits, n)| (**n, **bits))
            .map_or(1.0, |(bits, _)| f64::from_bits(*bits));
        (font_px, line_height_lh)
    }
}
