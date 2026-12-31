//! Where the blocks of horizontal text sit across the page.
//!
//! Kindle Previewer writes a side margin, a padding and an indent in percent
//! of the containing block, so each block needs to know how much of the page
//! its ancestors leave it.

use std::collections::HashMap;

use super::collapse::{font_size_abs_em, rendered_wm};
use crate::kfx_metrics::{inline_length_root_em, page_line_em};
use crate::model::{Chapter, NodeId, Role};
use crate::style::{BoxSizing, ComputedStyle, Display, Length, WritingMode};

/// Where a block of horizontal text sits across the page, which Kindle
/// Previewer's percentages of a margin and an indent depend on.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InlineBox {
    /// The share of the page width the block's ancestors take up with their
    /// exported side margins and padding: its percentages are of what is left.
    pub inset: f32,
    /// An ancestor, the body's own included, indents the left edge: an
    /// indent then counts in percent like the margin it lines up with.
    pub left_inset: bool,
}

struct Placer<'a> {
    chapter: &'a Chapter,
    baseline_wm: WritingMode,
    doc_wm: WritingMode,
    boxes: HashMap<NodeId, InlineBox>,
}

/// The [`InlineBox`] of each block, image and table cell of `chapter`; one
/// left out has the whole page.
pub(super) fn inline_boxes(
    chapter: &Chapter,
    baseline_wm: WritingMode,
    doc_wm: WritingMode,
) -> HashMap<NodeId, InlineBox> {
    let root = chapter.root();
    let style = chapter
        .node(root)
        .and_then(|node| chapter.styles.get(node.style));
    let left_inset = rendered_wm(style, baseline_wm, doc_wm) == WritingMode::HorizontalTb
        && style.is_some_and(has_left_inset);
    let mut placer = Placer {
        chapter,
        baseline_wm,
        doc_wm,
        boxes: HashMap::new(),
    };
    placer.place_inline(
        root,
        InlineBox {
            inset: 0.0,
            left_inset,
        },
    );
    placer.boxes
}

fn is_nonzero(len: Length) -> bool {
    match len {
        Length::Auto => false,
        Length::Px(x)
        | Length::Pt(x)
        | Length::Em(x)
        | Length::Rem(x)
        | Length::Percent(x)
        | Length::Viewport(x, _) => x != 0.0,
    }
}

fn has_left_inset(style: &ComputedStyle) -> bool {
    is_nonzero(style.margin_left) || is_nonzero(style.padding_left)
}

/// The share of the page outside a table's content box, for a table in a
/// block that leaves `inset` outside its own: a percentage width, else its
/// side margins and padding, and then its side borders.
fn table_content_inset(style: &ComputedStyle, inset: f32, page_em: f32) -> f32 {
    let abs = font_size_abs_em(style);
    let available = 1.0 - inset;
    let share = |len: Length| match len {
        Length::Percent(p) => available * p / 100.0,
        other => inline_length_root_em(other, abs).map_or(0.0, |em| em / page_em),
    };
    let mut width = match style.width {
        Length::Percent(p) if p > 0.0 => available * p / 100.0,
        _ => {
            available
                - share(style.margin_left)
                - share(style.margin_right)
                - share(style.padding_left)
                - share(style.padding_right)
        }
    };
    for (border, weight) in [
        (style.border_style_left, style.border_width_left),
        (style.border_style_right, style.border_width_right),
    ] {
        if border.draws() {
            width -= share(weight);
        }
    }
    (1.0 - width).clamp(0.0, 0.9)
}

impl Placer<'_> {
    /// Record where each block below `id` sits across the page, given where
    /// `id`'s own content box does. Vertical text has no place across the page,
    /// and horizontal text inside it starts from the whole page. A table's
    /// cells count against the table's content box; their widths come from its
    /// columns, so nothing passes into one.
    fn place_inline(&mut self, id: NodeId, inner: InlineBox) {
        if inner != InlineBox::default() {
            self.place_images(id, inner);
        }
        let page_em = page_line_em(self.doc_wm);
        let kids: Vec<NodeId> = self.chapter.children(id).collect();
        for child in kids {
            let Some(node) = self.chapter.node(child) else {
                continue;
            };
            let Some(style) = self.chapter.styles.get(node.style) else {
                continue;
            };
            if style.display == Display::Inline
                || matches!(
                    node.role,
                    Role::Text | Role::Break | Role::Inline | Role::Link | Role::Ruby | Role::Math
                )
            {
                continue;
            }
            if rendered_wm(Some(style), self.baseline_wm, self.doc_wm) != WritingMode::HorizontalTb
            {
                self.place_inline(child, InlineBox::default());
                continue;
            }
            if inner != InlineBox::default() {
                self.boxes.insert(child, inner);
            }
            if node.role == Role::Table {
                let table = InlineBox {
                    inset: table_content_inset(style, inner.inset, page_em),
                    left_inset: false,
                };
                self.place_cells(child, table);
                continue;
            }
            if matches!(node.role, Role::Image | Role::Rule) {
                continue;
            }
            // A list's start margin is not exported.
            let is_list = matches!(node.role, Role::UnorderedList | Role::OrderedList);
            let abs = font_size_abs_em(style);
            let width = 1.0 - inner.inset;
            let share = |len: Length| match len {
                Length::Percent(p) => Some(width * p / 100.0),
                other => inline_length_root_em(other, abs).map(|em| em / page_em),
            };
            let mut inset = inner.inset;
            let mut left = inner.left_inset;
            let margin_left = if is_list {
                Length::Auto
            } else {
                style.margin_left
            };
            for (len, start) in [
                (margin_left, true),
                (style.padding_left, true),
                (style.margin_right, false),
                (style.padding_right, false),
            ] {
                let share = share(len).unwrap_or(0.0);
                inset += share;
                left |= start && share != 0.0;
            }
            // A box that states its width leaves that much, page permitting.
            let padding = match style.box_sizing {
                BoxSizing::BorderBox => [style.padding_left, style.padding_right]
                    .into_iter()
                    .filter_map(share)
                    .sum(),
                BoxSizing::ContentBox => 0.0,
            };
            for len in [style.width, style.max_width] {
                if let Some(content) = share(len).filter(|w| *w > 0.0) {
                    inset = inset.max(1.0 - (content - padding));
                }
            }
            let inset = inset.clamp(0.0, 0.99);
            self.place_inline(
                child,
                InlineBox {
                    inset,
                    left_inset: left,
                },
            );
        }
    }

    /// Record `inner` on the images among `id`'s inline content.
    fn place_images(&mut self, id: NodeId, inner: InlineBox) {
        for child in self.chapter.children(id).collect::<Vec<_>>() {
            match self.chapter.node(child).map(|n| n.role) {
                Some(Role::Image) => {
                    self.boxes.insert(child, inner);
                }
                Some(Role::Inline | Role::Link) => self.place_images(child, inner),
                _ => {}
            }
        }
    }

    /// Record `table`, the table's content box, on each cell below `id`.
    fn place_cells(&mut self, id: NodeId, table: InlineBox) {
        for child in self.chapter.children(id).collect::<Vec<_>>() {
            match self.chapter.node(child).map(|n| n.role) {
                Some(Role::TableCell) => {
                    self.boxes.insert(child, table);
                }
                Some(Role::TableHead | Role::TableBody | Role::TableFoot | Role::TableRow) => {
                    self.place_cells(child, table);
                }
                _ => {}
            }
        }
    }
}
