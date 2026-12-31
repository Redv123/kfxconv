//! Static block-margin collapsing for KFX export.
//!
//! The Kindle renderer does not collapse adjoining block margins the way CSS
//! engines do. Without this pre-pass, adjacent blocks carrying `margin: 1em 0`
//! (horizontal) or `margin: 0 1em` (vertical-rl) render with double gaps.
//!
//! The pass follows CSS adjoining-margin rules along the element's
//! block-progression axis (`top`/`bottom` for `horizontal-tb`, `right`/`left`
//! for `vertical-rl`, `left`/`right` for `vertical-lr`), resolving magnitudes
//! in root-relative `em` and stopping at borders, padding, inline content, or
//! writing-mode axis boundaries.
//!
//! `<body>` takes part as the outermost box: it is not exported, so its margin
//! and padding go to the first and the last block of the page.
//!
//! A spacer paragraph, one holding nothing but line breaks (`<p><br/></p>`),
//! is not exported: its lines become block-start margin on the block that
//! follows it, in `lh`, as Kindle Previewer's own conversions write it.

use std::collections::{HashMap, HashSet};

use crate::formats::kfx::style_schema::KFX_PT_PER_CSS_PX;
use crate::model::{Chapter, NodeId, Role};
use crate::style::{
    BorderStyle, BoxSizing, BreakValue, ComputedStyle, Display, Float, Length, ViewportUnit,
    WritingMode,
};

/// Margin override for one node along its block-progression axis, in absolute
/// em (multiples of the 16px root size). `Some(0.0)` removes the margin;
/// `None` leaves the authored value intact.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MarginAdjust {
    pub start_abs_em: Option<f32>,
    pub end_abs_em: Option<f32>,
    /// Block-start space, in `lh`, the spacer paragraphs before this node
    /// hand it, on top of its start margin.
    pub start_extra_lh: f32,
    /// An empty paragraph, or a spacer whose lines moved to the next block's
    /// margin: the export writes nothing for it.
    pub dropped: bool,
    /// Horizontal text: where the node sits across the page, for its
    /// inline-axis lengths in percent.
    pub inline: InlineBox,
}

impl MarginAdjust {
    pub fn is_identity(&self) -> bool {
        self.start_abs_em.is_none()
            && self.end_abs_em.is_none()
            && self.start_extra_lh == 0.0
            && !self.dropped
            && self.inline == InlineBox::default()
    }
}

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

/// The block-start space one blank line of a spacer paragraph of `style`
/// takes, in root-em, as Kindle Previewer's conversions of `<p><br/></p>`
/// write it: the spacer's line height in whole CSS px, rounded down, each
/// counted as [`px_root_em`] does. `normal` counts `normal_em` of 16px, 19px
/// or a Japanese book's 28px, whatever the spacer's font size. Before a block
/// of 1.2em lines, 19px come to 0.59375lh and 28px to 0.875lh.
fn spacer_line_abs_em(style: Option<&ComputedStyle>, normal_em: f32) -> f32 {
    let px = match style {
        Some(s) if states_line_height(s) => {
            16.0 * font_size_abs_em(s) * own_line_height_em(s, normal_em)
        }
        _ => 16.0 * normal_em,
    };
    // Whole px, cut down: 25.6px counts 25. The epsilon keeps a product
    // that should be whole (1.75 x 16) from falling just short of it.
    px_root_em((px + 1e-3).floor())
}

/// CSS px in root-em, as Kindle Previewer counts them: 0.45pt each, 12pt to
/// the em. CSS has 16px to the em, so an em that Previewer resolves to px
/// first, as it does a spacer's, comes to 0.6 of one it keeps in em.
fn px_root_em(px: f32) -> f32 {
    px * KFX_PT_PER_CSS_PX as f32 / 12.0
}

/// Whether `s` is only whitespace CSS collapses away: an ideographic space
/// or a no-break space renders, so a paragraph of them has a line.
pub(super) fn css_collapsible_blank(s: &str) -> bool {
    s.chars()
        .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}'))
}

/// Per-node margin overrides produced by [`compute_margin_collapse`].
pub type MarginAdjustMap = HashMap<NodeId, MarginAdjust>;

/// Which block-axis edge of a node participates in an adjoining set.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Start,
    End,
}

struct Collapser<'a> {
    chapter: &'a Chapter,
    baseline_wm: WritingMode,
    doc_wm: WritingMode,
    normal_line_em: f32,
    map: MarginAdjustMap,
    /// Margins already consumed by a collapse (never touched twice).
    done: HashSet<(NodeId, u8)>,
}

/// Compute static block-margin collapse overrides for a chapter, in a book
/// whose `line-height: normal` is `normal_line_em`.
pub fn compute_margin_collapse(
    chapter: &Chapter,
    baseline_wm: WritingMode,
    doc_wm: WritingMode,
    normal_line_em: f32,
) -> MarginAdjustMap {
    let mut c = Collapser {
        chapter,
        baseline_wm,
        doc_wm,
        normal_line_em,
        map: MarginAdjustMap::new(),
        done: HashSet::new(),
    };
    c.process_container(chapter.root());
    let root = chapter.root();
    let left_inset = c.rendered_wm(root) == WritingMode::HorizontalTb
        && c.style(root).is_some_and(has_left_inset);
    c.place_inline(
        root,
        InlineBox {
            inset: 0.0,
            left_inset,
        },
    );
    c.map.retain(|_, adj| !adj.is_identity());
    c.map
}

/// A side margin or padding in root-em, as Kindle Previewer counts it toward
/// a percentage of the page: px as [`px_root_em`], 12pt to the em; `None` for a
/// percentage or `auto`. A share of the screen is estimated, for a page 32em
/// wide and a third higher.
pub(super) fn inline_length_root_em(len: Length, abs_font: f32) -> Option<f32> {
    match len {
        Length::Em(x) => Some(x * abs_font),
        Length::Rem(x) => Some(x),
        Length::Pt(x) => Some(x / 12.0),
        Length::Px(x) => Some(px_root_em(x)),
        Length::Viewport(x, ViewportUnit::Vw | ViewportUnit::Vmin) => Some(x * 0.32),
        Length::Viewport(x, ViewportUnit::Vh | ViewportUnit::Vmax) => Some(x * 0.32 * 4.0 / 3.0),
        Length::Auto | Length::Percent(_) => None,
    }
}

/// The length in root-em that Kindle Previewer's percentages of the page are
/// of, on both axes: 32em in a horizontal book, 40em in a vertical one. The
/// book decides, not the text: a horizontal page of a vertical book counts 40em.
pub(crate) fn page_line_em(doc_wm: WritingMode) -> f32 {
    match doc_wm {
        WritingMode::HorizontalTb => 32.0,
        WritingMode::VerticalRl | WritingMode::VerticalLr => 40.0,
    }
}

/// A block-axis margin or padding in root-em, in a book written along
/// `doc_wm`; `None` for `auto`.
fn block_length_root_em(len: Length, abs_font: f32, doc_wm: WritingMode) -> Option<f32> {
    match len {
        Length::Percent(p) => Some(p / 100.0 * page_line_em(doc_wm)),
        other => inline_length_root_em(other, abs_font),
    }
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

/// Resolve a style's `font_size` into a multiple of the 16px root default.
pub(crate) fn font_size_abs_em(style: &ComputedStyle) -> f32 {
    match style.font_size {
        Length::Px(px) if px > 0.0 => px / 16.0,
        Length::Rem(r) | Length::Em(r) if r > 0.0 => r,
        Length::Percent(p) if p > 0.0 => p / 100.0,
        _ => 1.0,
    }
}

/// CSS `line-height: normal` in em, as browsers lay it.
pub(crate) const NORMAL_LINE_EM: f32 = 1.2;

/// `line-height: normal` in em in a Japanese book, as Kindle Previewer lays it.
pub(crate) const JAPANESE_NORMAL_LINE_EM: f32 = 1.75;

/// Whether `style` has a line height other than `normal`.
fn states_line_height(style: &ComputedStyle) -> bool {
    match style.line_height {
        Length::Auto | Length::Viewport(..) => false,
        Length::Em(x) | Length::Rem(x) | Length::Percent(x) | Length::Px(x) | Length::Pt(x) => {
            x.is_finite() && x > 0.0
        }
    }
}

/// A style's line height in its own em, `normal` being `normal_em`.
pub(crate) fn own_line_height_em(style: &ComputedStyle, normal_em: f32) -> f32 {
    if !states_line_height(style) {
        return normal_em;
    }
    let font_px = font_size_abs_em(style) * 16.0;
    match style.line_height {
        Length::Em(x) => x,
        Length::Percent(p) => p / 100.0,
        Length::Px(v) => v / font_px,
        Length::Pt(v) => v * 96.0 / 72.0 / font_px,
        Length::Rem(r) => r * 16.0 / font_px,
        Length::Auto | Length::Viewport(..) => normal_em,
    }
}

/// The height of one line of `style`, in root-em.
fn line_box_abs_em(style: Option<&ComputedStyle>, normal_em: f32) -> f32 {
    style.map_or(normal_em, |s| {
        font_size_abs_em(s) * own_line_height_em(s, normal_em)
    })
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

impl<'a> Collapser<'a> {
    fn style(&self, id: NodeId) -> Option<&'a ComputedStyle> {
        let node = self.chapter.node(id)?;
        self.chapter.styles.get(node.style)
    }

    fn rendered_wm(&self, id: NodeId) -> WritingMode {
        let authored = self.style(id).map_or(self.baseline_wm, |s| s.writing_mode);
        if authored == self.baseline_wm {
            self.doc_wm
        } else {
            authored
        }
    }

    fn mark(&mut self, id: NodeId, side: Side) {
        self.done.insert((id, side as u8));
    }

    fn is_done(&self, id: NodeId, side: Side) -> bool {
        self.done.contains(&(id, side as u8))
    }

    /// The authored margin on the block-axis `side` of `style`.
    fn margin_length(style: &ComputedStyle, side: Side) -> Length {
        match (style.writing_mode, side) {
            (WritingMode::HorizontalTb, Side::Start) => style.margin_top,
            (WritingMode::HorizontalTb, Side::End) => style.margin_bottom,
            (WritingMode::VerticalRl, Side::Start) => style.margin_right,
            (WritingMode::VerticalRl, Side::End) => style.margin_left,
            (WritingMode::VerticalLr, Side::Start) => style.margin_left,
            (WritingMode::VerticalLr, Side::End) => style.margin_right,
        }
    }

    /// The resolvable absolute margin (root-em) on the node's block-axis `side`,
    /// `None` when the margin is `auto` or the style is missing.
    fn abs_margin(&self, id: NodeId, side: Side) -> Option<f32> {
        let style = self.style(id)?;
        block_length_root_em(
            Self::margin_length(style, side),
            font_size_abs_em(style),
            self.doc_wm,
        )
    }

    /// The root's padding on `side`, in root-em.
    fn root_padding(&self, side: Side) -> f32 {
        let root = self.chapter.root();
        self.style(root)
            .and_then(|s| {
                block_length_root_em(
                    Self::padding_length(s, side),
                    font_size_abs_em(s),
                    self.doc_wm,
                )
            })
            .unwrap_or(0.0)
    }

    /// The authored padding on the block-axis `side` of `style`.
    fn padding_length(style: &ComputedStyle, side: Side) -> Length {
        match (style.writing_mode, side) {
            (WritingMode::HorizontalTb, Side::Start) => style.padding_top,
            (WritingMode::HorizontalTb, Side::End) => style.padding_bottom,
            (WritingMode::VerticalRl, Side::Start) => style.padding_right,
            (WritingMode::VerticalRl, Side::End) => style.padding_left,
            (WritingMode::VerticalLr, Side::Start) => style.padding_left,
            (WritingMode::VerticalLr, Side::End) => style.padding_right,
        }
    }

    /// Whether a node participates in block flow at all.
    fn is_flow_block(&self, id: NodeId) -> bool {
        let Some(node) = self.chapter.node(id) else {
            return false;
        };
        let block = matches!(
            node.role,
            Role::Paragraph
                | Role::Heading(_)
                | Role::Container
                | Role::BlockQuote
                | Role::OrderedList
                | Role::UnorderedList
                | Role::ListItem
                | Role::Table
                | Role::Image
                | Role::Figure
                | Role::Sidebar
                | Role::Footnote
                | Role::DefinitionList
                | Role::DefinitionTerm
                | Role::DefinitionDescription
                | Role::CodeBlock
                | Role::Caption
                | Role::Rule
        );
        if !block {
            return false;
        }
        match self.style(id) {
            Some(s) => s.display != Display::None && s.float == Float::None,
            None => true,
        }
    }

    /// Inline flow with visible content breaks margin adjacency. Empty
    /// inline anchors (`<a id="..."/>`) render nothing and do not break it.
    fn is_blocking_inline(&self, id: NodeId) -> bool {
        let Some(node) = self.chapter.node(id) else {
            return false;
        };
        match node.role {
            Role::Text => !css_collapsible_blank(self.chapter.text(node.text)),
            Role::Break | Role::Math => true,
            Role::Link | Role::Inline => self.has_visible_content(id),
            _ => false,
        }
    }

    /// An empty plain block: no visible content at all. Its margins vanish.
    fn is_empty_block(&self, id: NodeId) -> bool {
        let Some(node) = self.chapter.node(id) else {
            return false;
        };
        matches!(
            node.role,
            Role::Paragraph | Role::Container | Role::Heading(_) | Role::BlockQuote
        ) && !self.has_visible_content(id)
    }

    /// Whether nothing would change without the empty block `id`: neither it nor
    /// an element in it can be linked to, draws, takes up space or breaks the
    /// page. Kindle Previewer writes no such `<p></p>`.
    fn is_inert(&self, id: NodeId) -> bool {
        let Some(node) = self.chapter.node(id) else {
            return false;
        };
        let semantics = &self.chapter.semantics;
        let plain = match node.role {
            Role::Text => return true,
            Role::Paragraph | Role::Container | Role::Inline => self.style(id).is_none_or(|s| {
                let auto = |l: Length| matches!(l, Length::Auto | Length::Px(0.0));
                let flows = |b: BreakValue| matches!(b, BreakValue::Auto | BreakValue::Avoid);
                let sizes = [
                    s.height,
                    s.min_height,
                    s.padding_top,
                    s.padding_right,
                    s.padding_bottom,
                    s.padding_left,
                ];
                sizes.into_iter().all(auto)
                    && flows(s.break_before)
                    && flows(s.break_after)
                    && s.float == Float::None
            }),
            _ => false,
        };
        plain
            && !self.paints(id)
            && semantics.id(id).is_none()
            && semantics.source_element(id).is_none()
            && semantics.epub_type(id).is_none()
            && self.chapter.children(id).all(|c| self.is_inert(c))
    }

    /// Whether the subtree renders anything visible.
    fn has_visible_content(&self, id: NodeId) -> bool {
        let Some(node) = self.chapter.node(id) else {
            return false;
        };
        match node.role {
            Role::Break | Role::Image | Role::Math | Role::Rule | Role::Table => return true,
            Role::Text => return !css_collapsible_blank(self.chapter.text(node.text)),
            _ => {}
        }
        if !css_collapsible_blank(self.chapter.text(node.text)) {
            return true;
        }
        self.chapter
            .children(id)
            .any(|c| self.has_visible_content(c))
    }

    /// Whether collapsing may reach from `id` into its first/last child's
    /// margins: plain grouping containers only, without an intervening barrier,
    /// own text, or writing-mode axis change.
    fn extends_into_children(&self, id: NodeId, side: Side) -> bool {
        let Some(node) = self.chapter.node(id) else {
            return false;
        };
        let grouping = matches!(
            node.role,
            Role::Container
                | Role::BlockQuote
                | Role::Figure
                | Role::Sidebar
                | Role::Footnote
                | Role::DefinitionList
                | Role::OrderedList
                | Role::UnorderedList
                | Role::ListItem
                | Role::DefinitionDescription
        );
        if !grouping || !self.chapter.text(node.text).is_empty() {
            return false;
        }
        let Some(style) = self.style(id) else {
            return true;
        };
        let (border_style, border_width, padding) = match (style.writing_mode, side) {
            (WritingMode::HorizontalTb, Side::Start) => (
                style.border_style_top,
                style.border_width_top,
                style.padding_top,
            ),
            (WritingMode::HorizontalTb, Side::End) => (
                style.border_style_bottom,
                style.border_width_bottom,
                style.padding_bottom,
            ),
            (WritingMode::VerticalRl, Side::Start) => (
                style.border_style_right,
                style.border_width_right,
                style.padding_right,
            ),
            (WritingMode::VerticalRl, Side::End) => (
                style.border_style_left,
                style.border_width_left,
                style.padding_left,
            ),
            (WritingMode::VerticalLr, Side::Start) => (
                style.border_style_left,
                style.border_width_left,
                style.padding_left,
            ),
            (WritingMode::VerticalLr, Side::End) => (
                style.border_style_right,
                style.border_width_right,
                style.padding_right,
            ),
        };
        let has_border = border_style != BorderStyle::None
            && !matches!(border_width, Length::Auto | Length::Px(0.0));
        let has_padding = !matches!(padding, Length::Auto | Length::Px(0.0));
        !(has_border || has_padding)
    }

    /// The blank lines a spacer paragraph holds: a paragraph or plain
    /// container whose only content is line breaks (`<p><br/></p>`), with no
    /// id, border or background. `None` for any other node, and for one read
    /// from a KFX: there the encoder has folded its spacers already, and what
    /// is left is a line of its own.
    fn spacer_lines(&self, id: NodeId) -> Option<usize> {
        let node = self.chapter.node(id)?;
        if !matches!(node.role, Role::Paragraph | Role::Container)
            || self.chapter.semantics.id(id).is_some()
            || self.chapter.semantics.source_element(id).is_some()
            || !self.chapter.text(node.text).trim().is_empty()
        {
            return None;
        }
        if self.paints(id) {
            return None;
        }
        // Each break ends a line; space CSS keeps after the last one, or with
        // no break at all, is one more.
        let mut breaks = 0;
        let mut open_line = false;
        self.spacer_line_breaks(id, &mut breaks, &mut open_line)?;
        let lines = breaks + usize::from(open_line);
        (lines > 0).then_some(lines)
    }

    /// Walk a spacer's inline content, counting its breaks and whether a line
    /// is left open after the last; `None` when it holds anything but breaks,
    /// whitespace and plain inline wrappers of them.
    fn spacer_line_breaks(
        &self,
        id: NodeId,
        breaks: &mut usize,
        open_line: &mut bool,
    ) -> Option<()> {
        for c in self.chapter.children(id) {
            let child = self.chapter.node(c)?;
            if self.chapter.semantics.id(c).is_some() {
                return None;
            }
            match child.role {
                Role::Break => {
                    *breaks += 1;
                    *open_line = false;
                }
                Role::Text => {
                    let text = self.chapter.text(child.text);
                    if !text.trim().is_empty() {
                        return None;
                    }
                    if !css_collapsible_blank(text) {
                        *open_line = true;
                    }
                }
                Role::Inline if !self.paints(c) => self.spacer_line_breaks(c, breaks, open_line)?,
                _ => return None,
            }
        }
        Some(())
    }

    /// Whether the node draws a border, a background or a shadow of its own.
    fn paints(&self, id: NodeId) -> bool {
        self.style(id).is_some_and(|s| {
            [
                s.border_style_top,
                s.border_style_right,
                s.border_style_bottom,
                s.border_style_left,
            ]
            .iter()
            .any(|b| !matches!(b, BorderStyle::Unset | BorderStyle::None))
                || s.background_color.is_some()
                || s.background_image.is_some()
                || !s.box_shadow.is_empty()
        })
    }

    /// Whether the spacer `kids[at]` has a block after it, in the same writing
    /// mode and with no inline content between, to hand its lines to.
    fn spacer_has_successor(&self, kids: &[NodeId], at: usize) -> bool {
        let wm = self.rendered_wm(kids[at]);
        for &k in &kids[at + 1..] {
            if self.is_blocking_inline(k) {
                return false;
            }
            if !self.is_flow_block(k) || self.is_empty_block(k) || self.spacer_lines(k).is_some() {
                continue;
            }
            return self.rendered_wm(k) == wm;
        }
        false
    }

    /// Chain of adjoining margins entering `id` from `side`.
    fn margin_chain(&self, id: NodeId, side: Side, out: &mut Vec<NodeId>) {
        out.push(id);
        if !self.extends_into_children(id, side) {
            return;
        }
        let flow = self.flow_children(id);
        let next = match side {
            Side::Start => flow.first(),
            Side::End => flow.last(),
        };
        let kids: Vec<NodeId> = self.chapter.children(id).collect();
        let edge_clear = match (side, next) {
            (_, None) => false,
            (Side::Start, Some(&f)) => kids
                .iter()
                .take_while(|&&k| k != f)
                .all(|&k| !self.is_blocking_inline(k)),
            (Side::End, Some(&l)) => kids
                .iter()
                .skip_while(|&&k| k != l)
                .skip(1)
                .all(|&k| !self.is_blocking_inline(k)),
        };
        if let Some(&child) = next
            && edge_clear
            && self.rendered_wm(child) == self.rendered_wm(id)
        {
            self.margin_chain(child, side, out);
        }
    }

    fn flow_children(&self, id: NodeId) -> Vec<NodeId> {
        self.chapter
            .children(id)
            .filter(|&c| self.is_flow_block(c))
            .collect()
    }

    /// CSS adjoining-margin value: largest positive plus smallest negative.
    /// A dropped spacer's own margin in em counts through px, as its lines do
    /// (see [`px_root_em`]) and as Kindle Previewer writes it: 3em of a 2em
    /// spacer is 96px, 3lh and not 5lh. The other units keep their size.
    fn collapse_value(&self, set: &[(NodeId, Side)]) -> f32 {
        let mut max_pos = 0.0f32;
        let mut min_neg = 0.0f32;
        for &(id, side) in set {
            if let Some(mut v) = self.abs_margin(id, side) {
                if self.map.get(&id).is_some_and(|a| a.dropped)
                    && self.style(id).is_some_and(|s| {
                        matches!(Self::margin_length(s, side), Length::Em(_) | Length::Rem(_))
                    })
                {
                    v = px_root_em(v * 16.0);
                }
                if v > max_pos {
                    max_pos = v;
                }
                if v < min_neg {
                    min_neg = v;
                }
            }
        }
        max_pos + min_neg
    }

    fn zero(&mut self, id: NodeId, side: Side) {
        if self.is_done(id, side) {
            return;
        }
        self.mark(id, side);
        if self.abs_margin(id, side).is_some_and(|v| v != 0.0) {
            let adj = self.map.entry(id).or_default();
            match side {
                Side::Start => adj.start_abs_em = Some(0.0),
                Side::End => adj.end_abs_em = Some(0.0),
            }
        }
    }

    fn assign(&mut self, id: NodeId, side: Side, value: f32) {
        if self.is_done(id, side) {
            return;
        }
        self.mark(id, side);
        let authored = self.abs_margin(id, side).unwrap_or(0.0);
        if (authored - value).abs() > 1e-4 {
            let adj = self.map.entry(id).or_default();
            match side {
                Side::Start => adj.start_abs_em = Some(value),
                Side::End => adj.end_abs_em = Some(value),
            }
        }
    }

    fn collapse_set(&mut self, set: Vec<(NodeId, Side)>, carrier: (NodeId, Side), extra_em: f32) {
        if set.iter().any(|&(id, side)| self.is_done(id, side)) {
            return;
        }
        let value = self.collapse_value(&set) + extra_em;
        // A share of the screen that wins stays where it is stated: moved, it
        // would be an estimate in em.
        let carrier = set
            .iter()
            .copied()
            .find(|&(id, side)| {
                id != self.chapter.root()
                    && self.style(id).is_some_and(|s| {
                        matches!(Self::margin_length(s, side), Length::Viewport(..))
                    })
                    && self
                        .abs_margin(id, side)
                        .is_some_and(|v| (v - value).abs() <= 1e-4)
            })
            .unwrap_or(carrier);
        for &(id, side) in &set {
            if (id, side) != carrier {
                self.zero(id, side);
            }
        }
        self.assign(carrier.0, carrier.1, value);
    }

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
            if self.rendered_wm(child) != WritingMode::HorizontalTb {
                self.place_inline(child, InlineBox::default());
                continue;
            }
            if inner != InlineBox::default() {
                self.map.entry(child).or_default().inline = inner;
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
                Some(Role::Image) => self.map.entry(child).or_default().inline = inner,
                Some(Role::Inline | Role::Link) => self.place_images(child, inner),
                _ => {}
            }
        }
    }

    /// Record `table`, the table's content box, on each cell below `id`.
    fn place_cells(&mut self, id: NodeId, table: InlineBox) {
        for child in self.chapter.children(id).collect::<Vec<_>>() {
            match self.chapter.node(child).map(|n| n.role) {
                Some(Role::TableCell) => self.map.entry(child).or_default().inline = table,
                Some(Role::TableHead | Role::TableBody | Role::TableFoot | Role::TableRow) => {
                    self.place_cells(child, table);
                }
                _ => {}
            }
        }
    }

    fn process_container(&mut self, id: NodeId) {
        let Some(node) = self.chapter.node(id) else {
            return;
        };
        if matches!(node.role, Role::Image | Role::Rule) {
            return;
        }

        let kids: Vec<NodeId> = self.chapter.children(id).collect();
        let has_blocks = kids.iter().any(|&k| self.is_flow_block(k));
        if has_blocks {
            let mut pending: Vec<(NodeId, Side)> = Vec::new();
            let mut pending_wm: Option<WritingMode> = None;
            let mut first_at_level = true;
            // Space the dropped spacers before the next block hand it: their
            // margins and their lines, both in root-em.
            let mut carry_em = 0.0f32;
            let mut carry_line_em = 0.0f32;
            // `<body>` is not exported: its margin adjoins the first block's,
            // or, with padding between, both add up.
            let is_root = id == self.chapter.root();
            if is_root {
                let padding = self.root_padding(Side::Start);
                if padding > 0.0 {
                    carry_em = padding + self.abs_margin(id, Side::Start).unwrap_or(0.0);
                } else {
                    pending.push((id, Side::Start));
                    pending_wm = Some(self.rendered_wm(id));
                }
            }

            for (at, &child) in kids.iter().enumerate() {
                if self.is_blocking_inline(child) {
                    self.flush_pending(&mut pending);
                    pending_wm = None;
                    first_at_level = true;
                    carry_em = 0.0;
                    continue;
                }
                if !self.is_flow_block(child) {
                    continue;
                }
                if self.is_empty_block(child) {
                    self.zero(child, Side::Start);
                    self.zero(child, Side::End);
                    // A box or a page with nothing else keeps it.
                    if self.is_inert(child) && self.has_visible_content(id) {
                        self.map.entry(child).or_default().dropped = true;
                    }
                    continue;
                }
                if let Some(lines) = self.spacer_lines(child)
                    && self.spacer_has_successor(&kids, at)
                {
                    // Its start margin collapses with what came before; its
                    // end margin waits for the next block's start.
                    self.map.entry(child).or_default().dropped = true;
                    let mut set = std::mem::take(&mut pending);
                    set.push((child, Side::Start));
                    carry_em += self.collapse_value(&set);
                    for (id, side) in set {
                        self.zero(id, side);
                    }
                    // Made relative to the next block's line when it takes them.
                    carry_line_em +=
                        lines as f32 * spacer_line_abs_em(self.style(child), self.normal_line_em);
                    pending = vec![(child, Side::End)];
                    pending_wm = Some(self.rendered_wm(child));
                    first_at_level = false;
                    continue;
                }

                let child_wm = self.rendered_wm(child);
                if pending_wm.is_some_and(|wm| wm != child_wm) {
                    self.flush_pending(&mut pending);
                    first_at_level = true;
                }

                let mut leading = Vec::new();
                self.margin_chain(child, Side::Start, &mut leading);
                if !pending.is_empty() {
                    let mut set = std::mem::take(&mut pending);
                    set.extend(leading.iter().map(|&n| (n, Side::Start)));
                    self.collapse_set(set, (child, Side::Start), carry_em);
                } else if first_at_level && (leading.len() > 1 || carry_em != 0.0) {
                    let set: Vec<_> = leading.iter().map(|&n| (n, Side::Start)).collect();
                    self.collapse_set(set, (child, Side::Start), carry_em);
                }
                carry_em = 0.0;
                if carry_line_em > 0.0 {
                    let lh =
                        carry_line_em / line_box_abs_em(self.style(child), self.normal_line_em);
                    self.map.entry(child).or_default().start_extra_lh = lh;
                    carry_line_em = 0.0;
                }
                first_at_level = false;

                let mut trailing = Vec::new();
                self.margin_chain(child, Side::End, &mut trailing);
                pending = trailing.into_iter().map(|n| (n, Side::End)).collect();
                pending_wm = Some(child_wm);
            }
            if is_root && let Some(&carrier) = pending.first() {
                let padding = self.root_padding(Side::End);
                let mut extra_em = 0.0;
                if padding > 0.0 {
                    extra_em = padding + self.abs_margin(id, Side::End).unwrap_or(0.0);
                } else {
                    pending.push((id, Side::End));
                }
                self.collapse_set(std::mem::take(&mut pending), carrier, extra_em);
            }
            self.flush_pending(&mut pending);
        }

        for &child in &kids {
            self.process_container(child);
        }
    }

    fn flush_pending(&mut self, pending: &mut Vec<(NodeId, Side)>) {
        let set = std::mem::take(pending);
        if set.len() < 2 {
            return;
        }
        let carrier = set[0];
        self.collapse_set(set, carrier, 0.0);
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::formats::kfx::context::ExportContext;
    use crate::formats::kfx::storyline::build_storyline_ion;
    use crate::formats::kfx::style_schema::KfxValue;
    use crate::formats::kfx::symbols::KfxSymbol;
    use crate::model::Node;

    fn add_para(chapter: &mut Chapter, parent: NodeId, style: ComputedStyle, text: &str) -> NodeId {
        let sid = chapter.styles.intern(style);
        let mut p = Node::new(Role::Paragraph);
        p.style = sid;
        let pid = chapter.alloc_node(p);
        chapter.append_child(parent, pid);
        let tr = chapter.append_text(text);
        let mut tn = Node::new(Role::Text);
        tn.text = tr;
        let tid = chapter.alloc_node(tn);
        chapter.append_child(pid, tid);
        pid
    }

    #[test]
    fn horizontal_sibling_margins_collapse_to_larger_top() {
        let mut chapter = Chapter::new();
        let mut s1 = ComputedStyle::default();
        s1.margin_top = Length::Em(1.0);
        s1.margin_bottom = Length::Em(2.0);
        let mut s2 = ComputedStyle::default();
        s2.margin_top = Length::Em(1.0);
        s2.margin_bottom = Length::Em(1.0);

        let root = chapter.root();
        let p1 = add_para(&mut chapter, root, s1, "one");
        let p2 = add_para(&mut chapter, root, s2, "two");

        let map = compute_margin_collapse(
            &chapter,
            WritingMode::HorizontalTb,
            WritingMode::HorizontalTb,
            NORMAL_LINE_EM,
        );
        assert_eq!(
            map.get(&p1),
            Some(&MarginAdjust {
                start_abs_em: None,
                end_abs_em: Some(0.0),
                ..Default::default()
            })
        );
        assert_eq!(
            map.get(&p2),
            Some(&MarginAdjust {
                start_abs_em: Some(2.0),
                end_abs_em: None,
                ..Default::default()
            })
        );
    }

    #[test]
    fn vertical_rl_sibling_margins_collapse_along_horizontal_block_axis() {
        let mut chapter = Chapter::new();
        let mut s1 = ComputedStyle::default();
        s1.writing_mode = WritingMode::VerticalRl;
        s1.margin_right = Length::Em(1.0);
        s1.margin_left = Length::Em(2.0);
        let mut s2 = ComputedStyle::default();
        s2.writing_mode = WritingMode::VerticalRl;
        s2.margin_right = Length::Em(1.0);
        s2.margin_left = Length::Em(1.0);

        let root = chapter.root();
        let p1 = add_para(&mut chapter, root, s1, "一");
        let p2 = add_para(&mut chapter, root, s2, "二");

        let mut ctx = ExportContext::new();
        ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
        ctx.survey.style_writing_mode_baseline = KfxSymbol::VerticalRl;
        let ion = build_storyline_ion(&chapter, &mut ctx);
        let items = ion.as_list().unwrap();
        let style_of = |i: usize| -> u64 {
            items[i]
                .as_struct()
                .unwrap()
                .iter()
                .find(|(k, _)| *k == KfxSymbol::Style as u64)
                .and_then(|(_, v)| v.as_symbol())
                .unwrap()
        };

        let k1 = ctx.style_registry.style_by_symbol(style_of(0)).unwrap();
        assert!(k1.get(KfxSymbol::MarginLeft).is_none());
        assert_eq!(
            k1.get(KfxSymbol::MarginRight),
            Some(&KfxValue::Dimensioned {
                value: 0.83333,
                unit: KfxSymbol::Lh,
            })
        );
        let k2 = ctx.style_registry.style_by_symbol(style_of(1)).unwrap();
        assert_eq!(
            k2.get(KfxSymbol::MarginRight),
            Some(&KfxValue::Dimensioned {
                value: 1.66667,
                unit: KfxSymbol::Lh,
            })
        );
        let _ = (p1, p2);
    }

    fn add_spacer(chapter: &mut Chapter, parent: NodeId, style: ComputedStyle) -> NodeId {
        let sid = chapter.styles.intern(style);
        let mut p = Node::new(Role::Paragraph);
        p.style = sid;
        let pid = chapter.alloc_node(p);
        chapter.append_child(parent, pid);
        let br = chapter.alloc_node(Node::new(Role::Break));
        chapter.append_child(pid, br);
        pid
    }

    /// Two `<p><br/></p>` between paragraphs drop, handing the paragraph after
    /// them two blank lines of start margin; one at the end, with no block to
    /// hand its line to, stays.
    #[test]
    fn spacer_paragraphs_hand_their_lines_to_the_next_block() {
        let mut chapter = Chapter::new();
        let root = chapter.root();
        let style = ComputedStyle::default();
        let p1 = add_para(&mut chapter, root, style.clone(), "一");
        let s1 = add_spacer(&mut chapter, root, style.clone());
        let s2 = add_spacer(&mut chapter, root, style.clone());
        let p2 = add_para(&mut chapter, root, style.clone(), "二");
        let s3 = add_spacer(&mut chapter, root, style);

        let map = compute_margin_collapse(
            &chapter,
            WritingMode::VerticalRl,
            WritingMode::VerticalRl,
            NORMAL_LINE_EM,
        );
        assert!(map[&s1].dropped && map[&s2].dropped);
        // Two lines of 19px each (`normal`), against the next line's 1.2em.
        assert_eq!(map[&p2].start_extra_lh, 2.0 * 19.0 / 32.0);
        assert!(
            map.get(&p1)
                .is_none_or(|a| !a.dropped && a.start_extra_lh == 0.0)
        );
        assert!(map.get(&s3).is_none_or(|a| !a.dropped));
    }

    /// Kindle Previewer writes a spacer line as the spacer's own line height
    /// in whole px of 0.45pt, in `lh` of the next block. A 1.2em line is
    /// 14.4pt, 32 of those px: 19/32 for `normal` whatever the font size,
    /// 24/32 at `line-height: 1.5`, divided by the next block's line box over
    /// 1.2em.
    #[test]
    fn a_spacer_line_counts_its_own_line_height_in_px() {
        let lh = |x: f32| {
            let mut s = ComputedStyle::default();
            s.line_height = Length::Em(x);
            s
        };
        let mut big = ComputedStyle::default();
        big.font_size = Length::Em(2.0);
        let mut big15 = lh(1.5);
        big15.font_size = Length::Em(1.5);
        let cases = [
            (
                ComputedStyle::default(),
                ComputedStyle::default(),
                19.0 / 32.0,
            ),
            (lh(2.0), ComputedStyle::default(), 1.0),
            (ComputedStyle::default(), lh(2.0), 0.35625),
            (big.clone(), ComputedStyle::default(), 19.0 / 32.0),
            (ComputedStyle::default(), big, 19.0 / 64.0),
            (lh(1.5), lh(1.5), 0.6),
            (big15.clone(), big15, 0.6),
            (lh(1.7), lh(1.7), 27.0 * 1.2 / 32.0 / 1.7),
            // 25.6px rounds down to 25.
            (lh(1.6), lh(1.6), 0.5859375),
        ];
        for (spacer, next, want) in cases {
            let mut chapter = Chapter::new();
            let root = chapter.root();
            add_para(&mut chapter, root, ComputedStyle::default(), "一");
            add_spacer(&mut chapter, root, spacer.clone());
            let p = add_para(&mut chapter, root, next.clone(), "二");
            let map = compute_margin_collapse(
                &chapter,
                WritingMode::HorizontalTb,
                WritingMode::HorizontalTb,
                NORMAL_LINE_EM,
            );
            let got = map[&p].start_extra_lh;
            assert!(
                (got - want).abs() < 1e-5,
                "spacer {:?}/{:?}, next {:?}/{:?}: {got} != {want}",
                spacer.font_size,
                spacer.line_height,
                next.font_size,
                next.line_height
            );
        }

        // The spacer's own margins count in those px too, before they collapse
        // with the margins around it, which keep their size. Probed as
        // (spacer font size, its margins, end margin before, start margin
        // after, the lh Previewer writes less the 19/32 line).
        let em = Length::Em;
        let cases = [
            (2.0, em(3.0), em(2.5), 0.0, 0.0, 5.5),
            (1.0, em(3.0), em(2.5), 0.0, 0.0, 2.75),
            (0.5, em(3.0), em(2.0), 0.0, 0.0, 1.25),
            (2.0, Length::Px(24.0), Length::Px(36.0), 0.0, 0.0, 1.875),
            (2.0, em(3.0), em(2.5), 0.0, 4.0, 3.0 + 4.0 / 1.2),
            (2.0, em(1.0), em(2.0), 3.0, 0.0, 2.5 + 2.0),
            (1.0, em(2.0), em(-1.0), 0.0, 0.0, 0.5),
        ];
        for (size, start, end, before, after, want) in cases {
            let mut chapter = Chapter::new();
            let root = chapter.root();
            let mut prev = ComputedStyle::default();
            prev.margin_bottom = em(before);
            let mut spacer = ComputedStyle::default();
            spacer.font_size = em(size);
            spacer.margin_top = start;
            spacer.margin_bottom = end;
            let mut next = ComputedStyle::default();
            next.margin_top = em(after);
            add_para(&mut chapter, root, prev, "一");
            add_spacer(&mut chapter, root, spacer);
            let p = add_para(&mut chapter, root, next, "二");
            let map = compute_margin_collapse(
                &chapter,
                WritingMode::HorizontalTb,
                WritingMode::HorizontalTb,
                NORMAL_LINE_EM,
            );
            let got = map[&p].start_abs_em.unwrap_or(after) / 1.2;
            assert!(
                (got - want).abs() < 1e-4,
                "spacer {size}em {start:?}/{end:?}, around {before}/{after}: {got} != {want}"
            );
        }
    }

    /// A paragraph of only ideographic spaces or no-break spaces renders a
    /// line, as `<p><br/></p>` does, and drops as a spacer the same way; each
    /// `<br/>` ends a line, and space after the last one makes one more.
    #[test]
    fn whitespace_css_keeps_makes_spacer_lines() {
        let lines_of = |build: &dyn Fn(&mut Chapter, NodeId)| {
            let mut chapter = Chapter::new();
            let root = chapter.root();
            add_para(&mut chapter, root, ComputedStyle::default(), "一");
            let mut sp = Node::new(Role::Paragraph);
            sp.style = chapter.styles.intern(ComputedStyle::default());
            let sp = chapter.alloc_node(sp);
            chapter.append_child(root, sp);
            build(&mut chapter, sp);
            let p = add_para(&mut chapter, root, ComputedStyle::default(), "二");
            let map = compute_margin_collapse(
                &chapter,
                WritingMode::HorizontalTb,
                WritingMode::HorizontalTb,
                NORMAL_LINE_EM,
            );
            let dropped = map.get(&sp).is_some_and(|a| a.dropped);
            let extra = map.get(&p).map_or(0.0, |a| a.start_extra_lh);
            (dropped, (extra / (19.0 / 32.0)).round() as usize)
        };
        let text = |c: &mut Chapter, parent: NodeId, s: &str| {
            let tr = c.append_text(s);
            let mut tn = Node::new(Role::Text);
            tn.text = tr;
            let t = c.alloc_node(tn);
            c.append_child(parent, t);
        };
        let br = |c: &mut Chapter, parent: NodeId| {
            let b = c.alloc_node(Node::new(Role::Break));
            c.append_child(parent, b);
        };
        assert_eq!(lines_of(&|c, p| text(c, p, "\u{3000}")), (true, 1));
        assert_eq!(lines_of(&|c, p| text(c, p, "\u{a0}")), (true, 1));
        // One a KFX still has is a line its encoder kept.
        assert_eq!(
            lines_of(&|c, p| {
                text(c, p, "\u{3000}");
                c.semantics.set_source_element(p, 9);
            }),
            (false, 0)
        );
        assert_eq!(lines_of(&|c, p| text(c, p, "\u{3000}\u{3000}")), (true, 1));
        assert_eq!(
            lines_of(&|c, p| {
                text(c, p, "\u{3000}");
                br(c, p);
            }),
            (true, 1)
        );
        assert_eq!(
            lines_of(&|c, p| {
                text(c, p, "\u{3000}");
                br(c, p);
                br(c, p);
            }),
            (true, 2)
        );
        assert_eq!(
            lines_of(&|c, p| {
                br(c, p);
                text(c, p, "\u{3000}");
            }),
            (true, 2)
        );
        assert_eq!(
            lines_of(&|c, p| {
                let span = c.alloc_node(Node::new(Role::Inline));
                c.append_child(p, span);
                text(c, span, "\u{3000}");
            }),
            (true, 1)
        );
        // Spaces CSS collapses make no line: the paragraph is empty, and goes.
        assert_eq!(lines_of(&|c, p| text(c, p, " ")), (true, 0));
    }

    #[test]
    fn padding_barrier_prevents_parent_child_collapse() {
        let mut chapter = Chapter::new();
        let mut div_style = ComputedStyle::default();
        div_style.margin_top = Length::Em(1.0);
        div_style.padding_top = Length::Px(8.0);
        let div_sid = chapter.styles.intern(div_style);
        let mut div = Node::new(Role::Container);
        div.style = div_sid;
        let div_id = chapter.alloc_node(div);
        chapter.append_child(chapter.root(), div_id);

        let mut child_style = ComputedStyle::default();
        child_style.margin_top = Length::Em(2.0);
        let p_id = add_para(&mut chapter, div_id, child_style, "inner");

        let map = compute_margin_collapse(
            &chapter,
            WritingMode::HorizontalTb,
            WritingMode::HorizontalTb,
            NORMAL_LINE_EM,
        );
        assert!(!map.contains_key(&div_id));
        assert!(!map.contains_key(&p_id));
    }
}
