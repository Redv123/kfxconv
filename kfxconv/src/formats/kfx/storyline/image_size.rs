//! The size an `<img>` exports with, as Kindle Previewer writes it.
//!
//! An image alone on its line is a block image. Horizontal text gives it a
//! width in percent of the page, vertical text a height, the page counting
//! 512px in a horizontal book and 640px in a vertical one, and its natural size stands in for one the book leaves out. An
//! image with text or another image on its line keeps both sides in `em`.
//!
//! Sizes a book states on both sides of a block image reduce to the one side
//! Previewer writes, so the picture keeps its aspect.

use super::export::is_inline_like_role;
use super::inline_box::InlineBox;
use super::*;
use crate::formats::kfx::collapse::{css_collapsible_blank, font_size_abs_em};
use crate::formats::kfx::style_schema::KfxValue;
use crate::kfx_metrics::{PAGE_EM, PT_PER_CSS_PX, PT_PER_EM};
use crate::style::{Display, Float, WritingMode};

/// How an image exports: the properties its size takes, and those it drops
/// from the authored style.
#[derive(Debug, Default, PartialEq)]
pub(super) struct ImageSize {
    /// The image shares its line, and sets in it like a glyph.
    pub(super) in_line: bool,
    pub(super) drop: Vec<KfxSymbol>,
    pub(super) set: Vec<(KfxSymbol, KfxValue)>,
}

/// The size of `image`, whose source file measures `natural` px, in a
/// container leaving `container` of the page, which counts `page_em`.
pub(super) fn image_size(
    chapter: &Chapter,
    image: NodeId,
    natural: (u32, u32),
    wm: WritingMode,
    container: InlineBox,
    page_em: f32,
) -> Option<ImageSize> {
    let (w, h) = (natural.0 as f64, natural.1 as f64);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut style = chapter.styles.get(chapter.node(image)?.style)?.clone();
    if let Some((width, height)) = chapter.semantics.svg_box(image) {
        style.width = width;
        style.height = height;
    }
    let page_em = page_em as f64;
    let in_line = shares_line(chapter, image, &style);
    let vertical = wm != WritingMode::HorizontalTb;
    if in_line {
        return Some(inline_size(&style, w, h, vertical, page_em));
    }
    if in_table_cell(chapter, image) {
        return Some(cell_size(&style, vertical));
    }
    Some(if vertical {
        block_height(&style, w, h, page_em * 16.0)
    } else {
        block_width(
            &style,
            w,
            h,
            (1.0 - container.inset as f64) * page_em * 16.0,
        )
    })
}

fn percent(value: f64) -> KfxValue {
    KfxValue::Dimensioned {
        value: ((value * 1e3).round() / 1e3).min(100.0),
        unit: KfxSymbol::Percent,
    }
}

fn em(value: f64) -> KfxValue {
    KfxValue::Dimensioned {
        value: (value * 1e3).round() / 1e3,
        unit: KfxSymbol::Em,
    }
}

/// A block image's length in page px. An em counts 16px whatever the image's
/// own font size, and a point `pt_px`.
fn page_px(len: Length, pt_px: f64) -> Option<f64> {
    match len {
        Length::Px(v) => Some(v as f64),
        Length::Pt(v) => Some(v as f64 * pt_px),
        Length::Em(v) | Length::Rem(v) => Some(v as f64 * 16.0),
        Length::Auto | Length::Percent(_) | Length::Viewport(..) => None,
    }
}

/// A block image in horizontal text: a width in percent of the
/// `available_px` its container leaves of the page.
fn block_width(style: &ComputedStyle, w: f64, h: f64, available_px: f64) -> ImageSize {
    // Previewer reads an authored point as KFX counts one.
    let px = |len| page_px(len, 1.0 / PT_PER_CSS_PX);
    let mut drop = Vec::new();
    let width_px = match (style.width, style.height) {
        // A percentage stays as authored, the height beside it dropped.
        (Length::Percent(p), height) => {
            if height != Length::Auto {
                drop.push(KfxSymbol::Height);
            }
            return ImageSize {
                drop,
                set: vec![(KfxSymbol::Width, percent(p as f64))],
                ..Default::default()
            };
        }
        // A share of the screen too, whichever side it is stated on.
        (Length::Viewport(..), height) => {
            if height != Length::Auto {
                drop.push(KfxSymbol::Height);
            }
            return ImageSize {
                drop,
                ..Default::default()
            };
        }
        (Length::Auto, Length::Percent(_) | Length::Viewport(..)) => return ImageSize::default(),
        (Length::Auto, Length::Auto) => match style.max_height {
            // Part of a page whose height is unknown here caps the image: the
            // renderer keeps the aspect only while no width is stated.
            Length::Percent(p) | Length::Viewport(p, _) if p < 100.0 => {
                return ImageSize::default();
            }
            max => {
                drop.push(KfxSymbol::MaxHeight);
                px(max).map_or(w, |max| w.min(max * w / h))
            }
        },
        (Length::Auto, height) => px(height).unwrap_or(h) * w / h,
        (width, _) => px(width).unwrap_or(w),
    };
    drop.extend([KfxSymbol::Width, KfxSymbol::Height]);
    ImageSize {
        drop,
        set: vec![(KfxSymbol::Width, percent(width_px / available_px * 100.0))],
        ..Default::default()
    }
}

/// A block image in vertical text: a height in percent of the page. A width
/// in percent stays as authored.
fn block_height(style: &ComputedStyle, w: f64, h: f64, whole_px: f64) -> ImageSize {
    let px = |len| page_px(len, 4.0 / 3.0);
    let mut drop = Vec::new();
    let height_px = match (style.width, style.height) {
        (width, Length::Percent(p)) => {
            if width != Length::Auto {
                drop.push(KfxSymbol::Width);
            }
            return ImageSize {
                drop,
                set: vec![(KfxSymbol::Height, percent(p as f64))],
                ..Default::default()
            };
        }
        (width, Length::Viewport(..)) => {
            if width != Length::Auto {
                drop.push(KfxSymbol::Width);
            }
            return ImageSize {
                drop,
                ..Default::default()
            };
        }
        (Length::Percent(_) | Length::Viewport(..), Length::Auto) => return ImageSize::default(),
        (Length::Auto, Length::Auto) => match style.max_width {
            Length::Percent(p) | Length::Viewport(p, _) if p < 100.0 => {
                return ImageSize::default();
            }
            max => {
                drop.push(KfxSymbol::MaxWidth);
                px(max).map_or(h, |max| h.min(max * h / w))
            }
        },
        (width, Length::Auto) => px(width).unwrap_or(w) * h / w,
        (_, height) => px(height).unwrap_or(h),
    };
    drop.extend([KfxSymbol::Width, KfxSymbol::Height]);
    ImageSize {
        drop,
        set: vec![(KfxSymbol::Height, percent(height_px / whole_px * 100.0))],
        ..Default::default()
    }
}

/// An image alone in a table cell: its column sizes it, so it states no
/// natural size, and an em width fills the column up to that width.
fn cell_size(style: &ComputedStyle, vertical: bool) -> ImageSize {
    match style.width {
        Length::Em(v) | Length::Rem(v) if !vertical => ImageSize {
            drop: vec![KfxSymbol::Width, KfxSymbol::Height],
            set: vec![
                (KfxSymbol::Width, percent(100.0)),
                (KfxSymbol::MaxWidth, em(v as f64)),
            ],
            ..Default::default()
        },
        _ => ImageSize::default(),
    }
}

/// An image in a line of text: both sides in its own em, the one the book
/// leaves out following the other's. A `max-width` or `max-height` counts in,
/// and so does the 32em page, since a renderer clamping one side alone would
/// distort the picture.
fn inline_size(style: &ComputedStyle, w: f64, h: f64, vertical: bool, page_em: f64) -> ImageSize {
    /// The widest an image in a line goes: a screen is no wider in a vertical book.
    const MAX_EM: f64 = PAGE_EM as f64;
    let own = font_size_abs_em(style) as f64;
    let ems = |len: Length| match len {
        Length::Em(v) => Some(v as f64),
        Length::Rem(v) => Some(v as f64 / own),
        Length::Px(v) => Some(v as f64 * PT_PER_CSS_PX / PT_PER_EM / own),
        Length::Pt(v) => Some(v as f64 / PT_PER_EM / own),
        Length::Percent(p) if !vertical => Some(p as f64 / 100.0 * page_em / own),
        Length::Auto | Length::Percent(_) | Length::Viewport(..) => None,
    };
    let unchanged = ImageSize {
        in_line: true,
        ..Default::default()
    };
    let (width, height) = match (style.width, style.height) {
        (Length::Auto, Length::Auto) => (w / 16.0 / own, h / 16.0 / own),
        (_, Length::Percent(_)) => return unchanged,
        (width, Length::Auto) => match ems(width) {
            Some(width) => (width, width * h / w),
            None => return unchanged,
        },
        (Length::Auto, height) => match ems(height) {
            Some(height) => (height * w / h, height),
            None => return unchanged,
        },
        // Both sides stated: the book chose the shape.
        _ => return unchanged,
    };
    let mut scale = (MAX_EM / own / width).min(1.0);
    if let Some(max) = ems(style.max_width) {
        scale = scale.min(max / width);
    }
    if let Some(max) = ems(style.max_height).filter(|_| !is_percent(style.max_height)) {
        scale = scale.min(max / height);
    }
    ImageSize {
        in_line: true,
        drop: vec![
            KfxSymbol::Width,
            KfxSymbol::Height,
            KfxSymbol::MaxWidth,
            KfxSymbol::MaxHeight,
        ],
        set: vec![
            (KfxSymbol::Width, em(width * scale)),
            (KfxSymbol::Height, em(height * scale)),
        ],
    }
}

fn is_percent(len: Length) -> bool {
    matches!(len, Length::Percent(_))
}

fn in_table_cell(chapter: &Chapter, id: NodeId) -> bool {
    let mut at = chapter.node(id).and_then(|n| n.parent);
    while let Some(node) = at.and_then(|id| chapter.node(id)) {
        if node.role == Role::TableCell {
            return true;
        }
        at = node.parent;
    }
    false
}

/// Whether text or another image sits on `image`'s line: its block's inline
/// content between the breaks and blocks on either side of it.
fn shares_line(chapter: &Chapter, image: NodeId, style: &ComputedStyle) -> bool {
    if style.display == Display::Block || style.float != Float::None {
        return false;
    }
    let mut block = image;
    loop {
        let Some(parent) = chapter.node(block).and_then(|n| n.parent) else {
            return false;
        };
        block = parent;
        match chapter.node(block).map(|n| n.role) {
            Some(role) if is_inline_like_role(role) => {}
            // Nothing wraps loose images at the top of a storyline in a line.
            Some(Role::Root) | None => return false,
            Some(_) => break,
        }
    }
    let mut line = Line::default();
    let own_text = chapter.node(block).map(|n| chapter.text(n.text));
    line.shared = own_text.is_some_and(renders);
    walk_line(chapter, block, image, &mut line);
    line.found && line.shared
}

/// The line [`walk_line`] is on: whether it holds the image, and anything
/// else that renders.
#[derive(Default)]
struct Line {
    found: bool,
    shared: bool,
    done: bool,
}

impl Line {
    fn end(&mut self) {
        self.done = self.found;
        if !self.done {
            self.shared = false;
        }
    }
}

fn walk_line(chapter: &Chapter, id: NodeId, image: NodeId, line: &mut Line) {
    for child in chapter.children(id) {
        if line.done {
            return;
        }
        let Some(node) = chapter.node(child) else {
            continue;
        };
        let style = chapter.styles.get(node.style);
        match node.role {
            _ if child == image => line.found = true,
            Role::Text => line.shared |= renders(chapter.text(node.text)),
            Role::Math => line.shared = true,
            Role::Break => line.end(),
            // A floated or block image leaves the line it stands in.
            Role::Image => match style {
                Some(s) if s.float != Float::None => {}
                Some(s) if s.display == Display::Block => line.end(),
                _ => line.shared = true,
            },
            Role::RubyText => {}
            role if is_inline_like_role(role) => walk_line(chapter, child, image, line),
            _ => line.end(),
        }
    }
}

fn renders(text: &str) -> bool {
    !css_collapsible_blank(text)
}
