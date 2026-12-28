//! Whole-book surveys ahead of the build: link targets, writing mode, body font and dominant font size.

use super::*;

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
    let turns_rtl = book
        .metadata()
        .page_progression_direction
        .as_deref()
        .map(str::trim)
        .map(|d| d.eq_ignore_ascii_case("rtl"))
        .unwrap_or(false);
    direction_for_progression(turns_rtl, writing_mode)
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

/// The book-level writing mode for `document_data.writing_mode`: the OPF
/// `<meta name="primary-writing-mode">` hint where present, else recovered from
/// the content by [`dominant_writing_mode_from_ir`].
pub(super) fn book_writing_mode(book: &mut Book) -> KfxSymbol {
    // `primary-writing-mode` is Amazon's book-level hint, encoding both text
    // axis and page-turn direction — NOT a CSS `writing-mode`. Only the axis
    // maps to KFX `writing_mode`; both `horizontal-*` values collapse.
    if let Some(pwm) = book.metadata().primary_writing_mode.as_deref() {
        match pwm.trim() {
            "vertical-rl" | "vertical_rl" => return KfxSymbol::VerticalRl,
            "vertical-lr" | "vertical_lr" => return KfxSymbol::VerticalLr,
            "horizontal-lr" | "horizontal-rl" | "horizontal-tb" | "horizontal_lr"
            | "horizontal_rl" | "horizontal_tb" => return KfxSymbol::HorizontalTb,
            _ => {} // unrecognised value — fall through to content derivation
        }
    }
    dominant_writing_mode_from_ir(book)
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

/// The `font-family` stack carrying the book's body text, handed back as
/// `default`. Chosen by the share of text it sets, `reader_governed` text
/// competing as a candidate; `None` where that share wins.
pub(super) fn body_font_stack(book: &mut Book) -> Option<String> {
    let mut covered: HashMap<String, usize> = HashMap::new();
    let mut reader_governed = 0usize;
    let chapter_ids: Vec<_> = book.spine().iter().map(|e| e.id).collect();
    for chapter_id in chapter_ids {
        let Ok(chapter) = book.load_chapter_cached(chapter_id) else {
            continue;
        };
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
            match inherited_font_family(&chapter, id) {
                Some(family) => *covered.entry(family.to_string()).or_default() += len,
                // `reader_governed` is a rival candidate, not a gap.
                None => reader_governed += len,
            }
        }
    }

    // Ties break by name, keeping the choice reproducible across runs.
    let (body, len) = covered
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))?;
    (len > reader_governed).then_some(body)
}

/// Recover the book-level writing mode from the content when the OPF declares
/// no `primary-writing-mode` (see [`book_writing_mode`]), by scanning every
/// chapter's IR style pool. Runs ahead of Pass 2 style ingest.
pub(super) fn dominant_writing_mode_from_ir(book: &mut Book) -> KfxSymbol {
    use crate::style::WritingMode;
    let mut vrl = 0usize;
    let mut vlr = 0usize;
    let chapter_ids: Vec<_> = book.spine().iter().map(|e| e.id).collect();
    for chapter_id in chapter_ids {
        let Ok(chapter) = book.load_chapter_cached(chapter_id) else {
            continue;
        };
        for (_, style) in chapter.styles.iter() {
            match style.writing_mode {
                WritingMode::VerticalRl => vrl += 1,
                WritingMode::VerticalLr => vlr += 1,
                WritingMode::HorizontalTb => {}
            }
        }
    }
    pick_document_writing_mode(vrl, vlr)
}

/// What most of the book's characters are set in.
pub(super) struct BodyText {
    /// The computed font size in CSS px, which Kindle Previewer writes as 1rem.
    pub font_px: f64,
    /// The line height in `lh`, `line-height: normal` included, which store
    /// books write as 1lh.
    pub line_height_lh: f64,
}

pub(super) fn body_text_from_ir(book: &mut Book) -> BodyText {
    use crate::formats::kfx::collapse::font_size_abs_em;
    use crate::formats::kfx::style_export::line_height_lh;
    use std::collections::HashMap;
    let mut sizes: HashMap<i64, usize> = HashMap::new();
    let mut line_heights: HashMap<u64, usize> = HashMap::new();
    let chapter_ids: Vec<_> = book.spine().iter().map(|e| e.id).collect();
    for chapter_id in chapter_ids {
        let Ok(chapter) = book.load_chapter_cached(chapter_id) else {
            continue;
        };
        for id in chapter.iter_dfs() {
            let Some(node) = chapter.node(id) else {
                continue;
            };
            if node.role != crate::model::Role::Text || node.text.is_empty() {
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
            let px = style.map_or(16.0, |s| font_size_abs_em(s) as f64 * 16.0);
            *sizes.entry((px * 100.0).round() as i64).or_insert(0) += chars;
            let lh = style.map_or(1.0, line_height_lh);
            *line_heights.entry(lh.to_bits()).or_insert(0) += chars;
        }
    }
    // Ties keep the larger value: the same pick every run.
    let font_px = sizes
        .into_iter()
        .max_by_key(|(px, n)| (*n, *px))
        .map(|(px, _)| px as f64 / 100.0)
        .filter(|px| *px > 0.0)
        .unwrap_or(16.0);
    let line_height_lh = line_heights
        .into_iter()
        .max_by_key(|(bits, n)| (*n, *bits))
        .map_or(1.0, |(bits, _)| f64::from_bits(bits));
    BodyText {
        font_px,
        line_height_lh,
    }
}

/// Choose the book-level writing mode from the count of vertical styles. Any
/// vertical writing mode is decisive — `horizontal_tb` is the CSS initial value
/// and floods the tally — picking the more-cited vertical axis.
pub(super) fn pick_document_writing_mode(vrl: usize, vlr: usize) -> KfxSymbol {
    if vrl == 0 && vlr == 0 {
        KfxSymbol::HorizontalTb
    } else if vrl >= vlr {
        KfxSymbol::VerticalRl
    } else {
        KfxSymbol::VerticalLr
    }
}
