//! The style a block element exports with: its own, and what its role, its
//! children and its place on the page add to it or take away.
//!
//! `style_export` converts a style; what one element's style must say beyond
//! that is settled here.

use super::image_size::image_size;
use super::list_format::markerless_padding;
use super::*;
use crate::formats::kfx::collapse::MarginAdjust;
use crate::formats::kfx::style_export::KfxProperty;
use crate::formats::kfx::style_schema::KfxValue;
use crate::style::StyleId;

pub(super) struct StyledBlock {
    /// The registered style; `None` for a node that is not in the chapter.
    pub(super) symbol: Option<u64>,
    /// `render: inline`: an image set in a line, like a glyph.
    pub(super) render_inline: bool,
    /// A run whose style the block took over, and that style.
    pub(super) folded_run: Option<(NodeId, StyleId)>,
}

/// Register the style of the block `id`, inheriting from `parent` and placed
/// by `adjust`. `markerless` is `list_format::is_markerless` of it.
pub(super) fn style_block(
    chapter: &Chapter,
    id: NodeId,
    markerless: bool,
    parent: StyleId,
    adjust: MarginAdjust,
    ctx: &mut ExportContext,
) -> StyledBlock {
    let Some(node) = chapter.node(id) else {
        return StyledBlock {
            symbol: None,
            render_inline: false,
            folded_run: None,
        };
    };
    // Later properties win over earlier ones.
    let mut extras = cell_span_properties(chapter, id);
    if node.role == Role::Table
        && let Some(style) = chapter.styles.get(node.style)
    {
        extras.extend(ctx.table_borders(style));
    }
    if let Some((chars, lines)) = drop_cap_of(chapter, id) {
        extras.push((KfxSymbol::DropcapChars, KfxValue::Integer(chars)));
        extras.push((KfxSymbol::DropcapLines, KfxValue::Integer(lines)));
    }
    // A run spanning the whole block styles the block, as Send to Kindle
    // writes it: its properties join the block's style and it takes no
    // style_event, walked with its own style as its parent's.
    let folded_run = (node.role != Role::TableCell)
        .then(|| whole_block_run(chapter, id))
        .flatten()
        .and_then(|run| {
            let run_style = chapter.node(run)?.style;
            extras.extend(ctx.inline_style_delta(run_style, node.style, &chapter.styles)?);
            Some((run, run_style))
        });
    if markerless && ctx.survey.html_source {
        extras.extend(markerless_padding(
            chapter,
            id,
            adjust.inline,
            ctx.page_em(),
        ));
    }
    let sized = chapter
        .semantics
        .src(id)
        .filter(|_| node.role == Role::Image)
        .and_then(|src| ctx.survey.image_dimensions.get(src))
        .and_then(|natural| {
            let wm = chapter.styles.get(node.style)?.writing_mode;
            let wm = ctx.rendered_writing_mode(wm);
            image_size(chapter, id, *natural, wm, adjust.inline, ctx.page_em())
        });
    // An image shares its line, or, where its pixels are unknown, is sized in
    // `em` or `rem`.
    let render_inline = match &sized {
        Some(image) => image.in_line,
        None => {
            node.role == Role::Image
                && chapter
                    .styles
                    .get(node.style)
                    .is_some_and(|style| sized_by_font(style.width) || sized_by_font(style.height))
        }
    };
    let image = sized.unwrap_or_default();
    extras.extend(image.set);
    let symbol = ctx.register_block_style(
        BlockStyle {
            style: node.style,
            parent,
            // "bold", "vrtl" over an `s<N>`.
            class_hint: chapter.semantics.class(id),
            strip: role_strip(node.role, markerless),
            drop: image.drop,
            extras,
            adjust,
        },
        &chapter.styles,
    );
    StyledBlock {
        symbol: Some(symbol),
        render_inline,
        folded_run,
    }
}

/// Lists shed the padding their items take as an indent, and table cells shed
/// authored widths (column_format carries them).
fn role_strip(role: Role, markerless: bool) -> RoleStrip {
    match role {
        _ if markerless => RoleStrip::ListMarker,
        Role::UnorderedList | Role::OrderedList => RoleStrip::ListIndent,
        Role::ListItem => RoleStrip::ListMarker,
        Role::TableCell => RoleStrip::CellWidth,
        Role::TableRow | Role::TableHead | Role::TableBody | Role::TableFoot => RoleStrip::RowAlign,
        _ => RoleStrip::None,
    }
}

/// A cell's span as KFX style properties, empty for a node that spans one.
fn cell_span_properties(chapter: &Chapter, node_id: NodeId) -> Vec<KfxProperty> {
    let mut out = Vec::new();
    if let Some(n) = chapter.semantics.col_span(node_id).filter(|n| *n > 1) {
        out.push((KfxSymbol::TableColumnSpan, KfxValue::Integer(n as i64)));
    }
    if let Some(n) = chapter.semantics.row_span(node_id).filter(|n| *n > 1) {
        out.push((KfxSymbol::TableRowSpan, KfxValue::Integer(n as i64)));
    }
    out
}

/// The block's one child, when it is a plain styled run over all the block's
/// text: an `Inline` holding only text, with no `id`, `href` or `epub:type` a
/// link or note could reach it by, and no tate-chu-yoko, which combines
/// glyphs inside a line and cannot style a block.
fn whole_block_run(chapter: &Chapter, block: NodeId) -> Option<NodeId> {
    let node = chapter.node(block)?;
    if !node.text.is_empty() && !chapter.text(node.text).is_empty() {
        return None;
    }
    let mut children = chapter.children(block);
    let run = children.next()?;
    if children.next().is_some() {
        return None;
    }
    let run_node = chapter.node(run)?;
    let reachable = chapter.semantics.id(run).is_some()
        || chapter.semantics.href(run).is_some()
        || chapter.semantics.epub_type(run).is_some();
    let combines = chapter
        .styles
        .get(run_node.style)
        .is_some_and(|s| s.text_combine_upright == crate::style::TextCombineUpright::All);
    let text_only = chapter.children(run).all(|c| {
        chapter
            .node(c)
            .is_some_and(|n| n.role == Role::Text && chapter.children(c).next().is_none())
    });
    (run_node.role == Role::Inline
        && run_node.style != node.style
        && !reachable
        && !combines
        && text_only
        && chapter.children(run).next().is_some())
    .then_some(run)
}

/// True when `length` is relative to a font size (`em`, `rem`).
fn sized_by_font(length: crate::style::Length) -> bool {
    matches!(
        length,
        crate::style::Length::Em(_) | crate::style::Length::Rem(_)
    )
}
