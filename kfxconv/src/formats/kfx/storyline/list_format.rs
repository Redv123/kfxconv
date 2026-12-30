//! The marker and indent of a list, as Kindle Previewer writes them: on the
//! list element, with an item stating a marker only where it departs from its
//! list's, and the list's start padding as each item's `list_indent`.

use super::collapse::{InlineBox, font_size_abs_em, inline_length_root_em};
use super::*;
use crate::formats::kfx::style_export::KfxProperty;
use crate::formats::kfx::style_schema::{KfxValue, list_marker_symbol};
use crate::formats::kfx::tokens::ListFormat;
use crate::style::{ListStylePosition, ListStyleType, WritingMode};

/// How much of a list's start padding Previewer turns into `list_indent`.
const INDENT_PER_PADDING: f32 = 0.8;

fn is_list(role: Role) -> bool {
    matches!(role, Role::OrderedList | Role::UnorderedList)
}

fn style_of(chapter: &Chapter, id: NodeId) -> Option<&ComputedStyle> {
    chapter.styles.get(chapter.node(id)?.style)
}

/// The marker a list or an item of `ordered` numbering draws. A numbered list
/// whose style names no marker, as one read from a KFX does, counts in decimal.
fn marker(style: &ComputedStyle, ordered: bool) -> KfxSymbol {
    match style.list_style_type {
        ListStyleType::Disc if ordered => KfxSymbol::Numeric,
        marker => list_marker_symbol(marker),
    }
}

fn position(style: &ComputedStyle) -> KfxSymbol {
    match style.list_style_position {
        ListStylePosition::Inside => KfxSymbol::Inside,
        _ => KfxSymbol::Outside,
    }
}

/// The format `id`, a list or an item of one, states. `None` for any other
/// node, and for an item outside a list.
pub(super) fn list_format(chapter: &Chapter, id: NodeId, wm: WritingMode) -> Option<ListFormat> {
    let node = chapter.node(id)?;
    let style = style_of(chapter, id)?;
    if is_list(node.role) {
        return Some(ListFormat {
            marker: Some(marker(style, node.role == Role::OrderedList)),
            position: Some(position(style)),
            indent_em: None,
        });
    }
    if node.role != Role::ListItem {
        return None;
    }
    let list = chapter
        .node(node.parent?)
        .filter(|n| is_list(n.role))
        .and_then(|n| Some((n.role == Role::OrderedList, chapter.styles.get(n.style)?)));
    let (ordered, list) = list?;
    let own = marker(style, ordered);
    let indent = match (wm, list.padding_left) {
        (WritingMode::HorizontalTb, Length::Percent(p)) => p * 0.32,
        (WritingMode::HorizontalTb, padding) => {
            inline_length_root_em(padding, font_size_abs_em(list)).unwrap_or(0.0)
        }
        _ => 0.0,
    } * INDENT_PER_PADDING;
    Some(ListFormat {
        marker: (own != marker(list, ordered)).then_some(own),
        position: (style.list_style_position != list.list_style_position).then(|| position(style)),
        indent_em: (indent > 0.0).then(|| (indent as f64 * 1e3).round() / 1e3),
    })
}

/// Whether `id` is a list drawing no marker on any item, or an item of one:
/// Previewer writes those as plain blocks.
pub(super) fn is_markerless(chapter: &Chapter, id: NodeId) -> bool {
    let Some(node) = chapter.node(id) else {
        return false;
    };
    let list = match node.role {
        Role::ListItem => match node.parent {
            Some(parent) if chapter.node(parent).is_some_and(|n| is_list(n.role)) => parent,
            _ => return false,
        },
        role if is_list(role) => id,
        _ => return false,
    };
    let unmarked =
        |id| style_of(chapter, id).is_some_and(|s| s.list_style_type == ListStyleType::None);
    unmarked(list)
        && chapter
            .children(list)
            .filter(|c| chapter.node(*c).is_some_and(|n| n.role == Role::ListItem))
            .all(unmarked)
}

/// The start padding, in percent of what `container` leaves of the page, that
/// a list without markers insets its blocks by where it states none: the 40px
/// every browser pads a list by.
pub(super) fn markerless_padding(
    chapter: &Chapter,
    id: NodeId,
    container: InlineBox,
    page_em: f32,
) -> Option<KfxProperty> {
    let style = style_of(chapter, id)?;
    let horizontal = style.writing_mode == WritingMode::HorizontalTb;
    if !is_list(chapter.node(id)?.role) || style.padding_left != Length::Auto || !horizontal {
        return None;
    }
    let inset = inline_length_root_em(Length::Px(40.0), 1.0).unwrap_or(0.0) / page_em;
    let percent = inset as f64 * 100.0 / (1.0 - container.inset as f64);
    Some((
        KfxSymbol::PaddingLeft,
        KfxValue::Dimensioned {
            value: (percent * 1e3 + 0.5).floor() / 1e3,
            unit: KfxSymbol::Percent,
        },
    ))
}
