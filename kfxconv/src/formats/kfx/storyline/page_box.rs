//! The box of `<body>`, and the side margins a page's blocks share.
//!
//! The storyline holds the body's children and never the body, so what the body
//! draws or keeps clear is settled here, on the IR, as Kindle Previewer does:
//!
//! - A body that draws a border or a background, or whose side padding is
//!   kept, becomes a container around the page. Padding is kept in percent, in
//!   any unit beside a border or a background, and always in vertical text;
//!   elsewhere it counts as margin.
//! - The body's side margin moves to the blocks.
//! - In a horizontal book the side margin every block of a page shares is then
//!   dropped, whatever its size and whichever element states it: the reader
//!   sets margins of its own.

use std::borrow::Cow;

use super::collapse::font_size_abs_em;
use super::export::{is_inline_like_role, needs_container_wrapper};
use crate::formats::kfx::context::ExportContext;
use crate::kfx_metrics::inline_length_root_em;
use crate::model::{Chapter, Node, NodeId, Role};
use crate::style::{Color, ComputedStyle, Length, WritingMode};

/// The two ends of a page's lines: left and right, or top and bottom.
#[derive(Clone, Copy)]
struct Axis {
    horizontal: bool,
    /// The page in root-em, which percentages of it are of.
    page_em: f32,
}

/// A share of the page at the start and at the end of its lines.
type Ends = [f32; 2];

/// Below this share of the page a margin is a rounding error.
const NOTHING: f32 = 1e-5;

impl Axis {
    fn margins(self, s: &ComputedStyle) -> [Length; 2] {
        if self.horizontal {
            [s.margin_left, s.margin_right]
        } else {
            [s.margin_top, s.margin_bottom]
        }
    }

    fn margins_mut(self, s: &mut ComputedStyle) -> [&mut Length; 2] {
        if self.horizontal {
            [&mut s.margin_left, &mut s.margin_right]
        } else {
            [&mut s.margin_top, &mut s.margin_bottom]
        }
    }

    fn paddings(self, s: &ComputedStyle) -> [Length; 2] {
        if self.horizontal {
            [s.padding_left, s.padding_right]
        } else {
            [s.padding_top, s.padding_bottom]
        }
    }

    fn paddings_mut(self, s: &mut ComputedStyle) -> [&mut Length; 2] {
        if self.horizontal {
            [&mut s.padding_left, &mut s.padding_right]
        } else {
            [&mut s.padding_top, &mut s.padding_bottom]
        }
    }

    /// `len`, of an element of `style`, as a share of the page, in a block that
    /// is `width` of it wide.
    fn share(self, len: Length, style: &ComputedStyle, width: f32) -> f32 {
        match len {
            Length::Percent(p) => width * p / 100.0,
            other => inline_length_root_em(other, font_size_abs_em(style))
                .map_or(0.0, |em| em / self.page_em),
        }
    }

    /// Whether `style` keeps `padding` as padding rather than as margin.
    fn keeps(self, padding: Length, style: &ComputedStyle) -> bool {
        !self.horizontal || matches!(padding, Length::Percent(_)) || paints(style)
    }

    /// The margins of `style`, with the padding that counts as margin.
    fn outer(self, style: &ComputedStyle, width: f32) -> Ends {
        let (margins, paddings) = (self.margins(style), self.paddings(style));
        [0, 1].map(|end| {
            // A share of the screen stays as it is stated.
            if matches!(margins[end], Length::Viewport(..)) {
                return 0.0;
            }
            let padding = if self.keeps(paddings[end], style) {
                0.0
            } else {
                self.share(paddings[end], style, width)
            };
            self.share(margins[end], style, width) + padding
        })
    }
}

/// White is the page's own colour: Kindle Previewer writes none for it.
fn is_paper(color: Color) -> bool {
    color.a == 0 || (color.r, color.g, color.b) == (255, 255, 255)
}

/// Whether `style` draws a border, a background or a shadow.
fn paints(style: &ComputedStyle) -> bool {
    if style.background_color.is_some_and(is_paper) {
        let mut style = style.clone();
        style.background_color = None;
        return needs_container_wrapper(&style);
    }
    needs_container_wrapper(style)
}

/// Whether `style` rounds a corner.
fn rounds(style: &ComputedStyle) -> bool {
    [
        style.border_radius_top_left,
        style.border_radius_top_right,
        style.border_radius_bottom_left,
        style.border_radius_bottom_right,
    ]
    .into_iter()
    .any(|r| !is_zero(r))
}

fn is_zero(len: Length) -> bool {
    match len {
        Length::Auto => true,
        Length::Px(x)
        | Length::Pt(x)
        | Length::Em(x)
        | Length::Rem(x)
        | Length::Percent(x)
        | Length::Viewport(x, _) => x == 0.0,
    }
}

/// `chapter` with the box of its body, and the side margins its blocks share,
/// settled for export.
pub(super) fn settle_page_box<'a>(chapter: &'a Chapter, ctx: &ExportContext) -> Cow<'a, Chapter> {
    let root = chapter.root();
    let Some(body) = style_of(chapter, root) else {
        return Cow::Borrowed(chapter);
    };
    if !ctx.survey.html_source || ctx.fixed_layout_book {
        return Cow::Borrowed(chapter);
    }
    let axis = Axis {
        horizontal: ctx.rendered_writing_mode(body.writing_mode) == WritingMode::HorizontalTb,
        page_em: ctx.page_em(),
    };
    let drops_shared = axis.horizontal && !ctx.is_vertical_document();
    let outer = axis.outer(body, 1.0);

    let keeps_padding = axis
        .paddings(body)
        .into_iter()
        .any(|p| !is_zero(p) && axis.keeps(p, body));
    if paints(body) || rounds(body) || keeps_padding {
        return Cow::Owned(wrap_page(chapter, body, axis, outer, drops_shared));
    }

    let mut shared = [0.0; 2];
    if drops_shared {
        let mut least = None;
        least_outer(chapter, root, axis, [0.0; 2], &mut least);
        let Some(least) = least else {
            return Cow::Borrowed(chapter);
        };
        shared = [0, 1].map(|end| (outer[end] + least[end]).max(0.0));
    }
    // What the blocks take on of the body's margin, and give up of their own.
    let change = [0, 1].map(|end| match outer[end] {
        body if body > 0.0 => (body - shared[end]).max(0.0),
        negative => negative,
    });
    let give_up = [0, 1].map(|end| (shared[end] - outer[end].max(0.0)).max(0.0));
    if change.iter().chain(&give_up).all(|c| c.abs() < NOTHING) {
        return Cow::Borrowed(chapter);
    }
    let mut page = chapter.clone();
    if change.iter().any(|c| c.abs() >= NOTHING) && has_loose_text(chapter, root) {
        let mut style = without_box(body);
        give(&mut style, body, axis, change);
        wrap_children(&mut page, style);
        return Cow::Owned(page);
    }
    let kids: Vec<NodeId> = chapter.children(root).collect();
    for kid in kids {
        let Some(style) = style_of(chapter, kid) else {
            continue;
        };
        if is_inline_like_role(chapter.node(kid).map_or(Role::Text, |n| n.role)) {
            continue;
        }
        let mut style = style.clone();
        give(&mut style, body, axis, change);
        restyle(&mut page, kid, style);
        take(&mut page, kid, axis, give_up, 1.0, 1.0);
    }
    if give_up[0] >= NOTHING && is_zero(body.margin_left) {
        // The body is not exported; this tells an indent there was a margin.
        let mut style = body.clone();
        style.margin_left = Length::Percent(give_up[0] * 100.0);
        restyle(&mut page, root, style);
    }
    Cow::Owned(page)
}

/// Put a container with the box of `body` around the page.
fn wrap_page(
    chapter: &Chapter,
    body: &ComputedStyle,
    axis: Axis,
    outer: Ends,
    drops_shared: bool,
) -> Chapter {
    let mut style = body.clone();
    (style.width, style.max_width) = (Length::Auto, Length::Auto);
    (style.height, style.min_height) = (Length::Auto, Length::Auto);
    if style.background_color.is_some_and(is_paper) {
        style.background_color = None;
    }
    for end in [0, 1] {
        let padding = axis.paddings(body)[end];
        let folds = !axis.keeps(padding, body) && !is_zero(padding);
        if folds {
            *axis.paddings_mut(&mut style)[end] = Length::Px(0.0);
        }
        if drops_shared {
            *axis.margins_mut(&mut style)[end] = percent(outer[end].min(0.0), 1.0);
        } else if folds {
            *axis.margins_mut(&mut style)[end] = percent(outer[end], 1.0);
        }
    }
    let mut page = chapter.clone();
    let mut bare = without_box(body);
    bare.margin_left = if axis.horizontal {
        body.margin_left
    } else {
        Length::Px(0.0)
    };
    let root = page.root();
    restyle(&mut page, root, bare);
    wrap_children(&mut page, style);
    page
}

/// Move the children of the root into a container of `style`.
fn wrap_children(page: &mut Chapter, style: ComputedStyle) {
    let root = page.root();
    let kids: Vec<NodeId> = page.children(root).collect();
    let mut node = Node::new(Role::Container);
    node.style = page.styles.intern(style);
    let wrapper = page.alloc_node(node);
    for kid in kids {
        page.detach(kid);
        page.append_child(wrapper, kid);
    }
    page.append_child(root, wrapper);
}

/// `style` with no margin, padding, border, background, shadow or size of its own.
fn without_box(style: &ComputedStyle) -> ComputedStyle {
    let none = ComputedStyle::default();
    ComputedStyle {
        margin_top: none.margin_top,
        margin_right: none.margin_right,
        margin_bottom: none.margin_bottom,
        margin_left: none.margin_left,
        padding_top: none.padding_top,
        padding_right: none.padding_right,
        padding_bottom: none.padding_bottom,
        padding_left: none.padding_left,
        border_style_top: none.border_style_top,
        border_style_right: none.border_style_right,
        border_style_bottom: none.border_style_bottom,
        border_style_left: none.border_style_left,
        background_color: none.background_color,
        background_image: none.background_image,
        box_shadow: none.box_shadow,
        width: none.width,
        max_width: none.max_width,
        height: none.height,
        min_height: none.min_height,
        ..style.clone()
    }
}

/// Lower `least` to the least margin a block below `id` has at each end, its
/// ancestors' (`outer`) included. A hanging indent counts from its first line.
fn least_outer(chapter: &Chapter, id: NodeId, axis: Axis, outer: Ends, least: &mut Option<Ends>) {
    let lower = |least: &mut Option<Ends>, ends: Ends| {
        *least = Some(least.map_or(ends, |l| [l[0].min(ends[0]), l[1].min(ends[1])]));
    };
    if has_loose_text(chapter, id) {
        lower(least, outer);
    }
    let width = 1.0 - outer[0] - outer[1];
    for child in chapter.children(id) {
        let (Some(node), Some(style)) = (chapter.node(child), style_of(chapter, child)) else {
            continue;
        };
        if is_inline_like_role(node.role) {
            continue;
        }
        let own = axis.outer(&for_role(node.role, style), width);
        let mut ends = [outer[0] + own[0], outer[1] + own[1]];
        if !is_unit(chapter, child) {
            least_outer(chapter, child, axis, ends, least);
        } else if paints(style) || has_content(chapter, child) {
            if !holds_blocks(chapter, child) {
                ends[0] += axis
                    .share(style.text_indent, style, width - own[0] - own[1])
                    .min(0.0);
            }
            lower(least, ends);
        }
    }
}

/// Take `amount`, shares of the page, off the margins of `id` and then of the
/// blocks inside it. `id` sits in a block `was` wide, which is now `now`.
fn take(page: &mut Chapter, id: NodeId, axis: Axis, amount: Ends, was: f32, now: f32) {
    if amount.iter().all(|&a| a < NOTHING) {
        return;
    }
    let (Some(node), Some(style)) = (page.node(id), style_of(page, id)) else {
        return;
    };
    let role = node.role;
    if is_inline_like_role(role) {
        return;
    }
    let before = axis.outer(&for_role(role, style), was);
    let mut style = style.clone();
    let mut left = amount;
    let mut after = before;
    for end in [0, 1] {
        let taken = left[end].min(before[end].max(0.0));
        if taken < NOTHING {
            continue;
        }
        left[end] -= taken;
        after[end] -= taken;
        let padding = axis.paddings(&style)[end];
        if !axis.keeps(padding, &style) {
            *axis.paddings_mut(&mut style)[end] = Length::Px(0.0);
        }
        *axis.margins_mut(&mut style)[end] = percent(after[end], now);
    }
    let unit = is_unit(page, id);
    restyle(page, id, style);
    if unit {
        return;
    }
    let (was, now) = (was - before[0] - before[1], now - after[0] - after[1]);
    for child in page.children(id).collect::<Vec<_>>() {
        take(page, child, axis, left, was, now);
    }
}

/// Add `change`, what is left of the margin of `body`, to `style`. Two lengths in
/// em stay in em; others meet in percent of the page.
fn give(style: &mut ComputedStyle, body: &ComputedStyle, axis: Axis, change: Ends) {
    let font = font_size_abs_em(style);
    let root_em = |len: Length, s: &ComputedStyle| match len {
        Length::Em(_) | Length::Rem(_) => inline_length_root_em(len, font_size_abs_em(s)),
        other => is_zero(other).then_some(0.0),
    };
    for end in [0, 1] {
        let own = axis.margins(style)[end];
        if change[end].abs() < NOTHING || own == Length::Auto {
            continue;
        }
        let whole = (axis.outer(body, 1.0)[end] - change[end]).abs() < NOTHING
            && is_zero(axis.paddings(body)[end]);
        let em = root_em(axis.margins(body)[end], body)
            .zip(root_em(own, style))
            .filter(|_| whole);
        let sum = match em {
            Some((theirs, ours)) => Length::Em((theirs + ours) / font),
            None => percent(change[end] + axis.share(own, style, 1.0), 1.0),
        };
        *axis.margins_mut(style)[end] = sum;
    }
}

/// `share` of the page as a percentage of a block `width` of it wide.
fn percent(share: f32, width: f32) -> Length {
    if share.abs() < NOTHING {
        Length::Px(0.0)
    } else {
        Length::Percent(share / width * 100.0)
    }
}

/// `style` as its margin counts: a list's padding is the room of its markers.
fn for_role(role: Role, style: &ComputedStyle) -> Cow<'_, ComputedStyle> {
    if matches!(role, Role::UnorderedList | Role::OrderedList) {
        let mut style = style.clone();
        (style.padding_left, style.padding_right) = (Length::Px(0.0), Length::Px(0.0));
        return Cow::Owned(style);
    }
    Cow::Borrowed(style)
}

/// Whether the blocks inside `id`, if any, keep their margins: it is a leaf, or
/// has a box of its own.
fn is_unit(chapter: &Chapter, id: NodeId) -> bool {
    let (Some(node), Some(style)) = (chapter.node(id), style_of(chapter, id)) else {
        return true;
    };
    !holds_blocks(chapter, id)
        || matches!(
            node.role,
            Role::UnorderedList | Role::OrderedList | Role::Table
        )
        || paints(style)
        || style.float != crate::style::Float::None
        || [
            style.padding_top,
            style.padding_right,
            style.padding_bottom,
            style.padding_left,
            style.width,
            style.max_width,
        ]
        .into_iter()
        .any(|len| !is_zero(len))
}

fn holds_blocks(chapter: &Chapter, id: NodeId) -> bool {
    chapter.children(id).any(|c| {
        chapter
            .node(c)
            .is_some_and(|n| !is_inline_like_role(n.role) && n.role != Role::Image)
    })
}

/// Whether `id` holds inline content beside its blocks.
fn has_loose_text(chapter: &Chapter, id: NodeId) -> bool {
    chapter.children(id).any(|c| {
        chapter.node(c).is_some_and(|n| is_inline_like_role(n.role)) && has_content(chapter, c)
    })
}

/// Whether `id` shows anything but blank lines, a no-break or an ideographic
/// space being one.
fn has_content(chapter: &Chapter, id: NodeId) -> bool {
    chapter.node(id).is_some_and(|n| {
        matches!(n.role, Role::Image | Role::Rule | Role::Math)
            || !chapter.text(n.text).trim().is_empty()
    }) || chapter.children(id).any(|c| has_content(chapter, c))
}

fn style_of(chapter: &Chapter, id: NodeId) -> Option<&ComputedStyle> {
    chapter.styles.get(chapter.node(id)?.style)
}

fn restyle(chapter: &mut Chapter, id: NodeId, style: ComputedStyle) {
    let style = chapter.styles.intern(style);
    if let Some(node) = chapter.node_mut(id) {
        node.style = style;
    }
}
