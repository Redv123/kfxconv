//! The numbers Kindle Previewer measures a book by, in one place, so that two
//! that come from one rule can be seen to.
//!
//! Each says where it comes from:
//!
//! - *Defined*: the format or CSS fixes it.
//! - *Derived*: it follows from others here.
//! - *Measured*: it reproduces what Previewer writes; the rule behind it is
//!   not known.
//! - *Estimated*: not checked against Previewer.

use crate::style::{Length, ROOT_FONT_SIZE_PX, ViewportUnit, WritingMode};

/// Points per CSS pixel, both directions. Defined: 160px to the inch.
pub(crate) const PT_PER_CSS_PX: f64 = 72.0 / 160.0;

/// Points per root-em. Measured. CSS has 16px to the em, 7.2pt at
/// [`PT_PER_CSS_PX`], so an em that Previewer resolves to px first, as it does
/// a blank line's, comes to 0.6 of one it keeps in em.
pub(crate) const PT_PER_EM: f64 = 12.0;

/// One `lh` in em: the `line_height` `document_data` states, and CSS `normal`.
/// Defined.
pub(crate) const LH_EM: f64 = 1.2;

/// CSS `line-height: normal` in em. Derived: 1lh.
pub(crate) const NORMAL_LINE_EM: f32 = LH_EM as f32;

/// `line-height: normal` in em in a Japanese book. Measured.
pub(crate) const JAPANESE_NORMAL_LINE_EM: f32 = 1.75;

/// The lowest line an EPUB's `line-height` comes to, in `lh`. Measured.
pub(crate) const MIN_LINE_LH: f64 = 0.6;

/// The page of a horizontal book in root-em, 512 CSS px, which its percentages
/// are of on both axes. Measured.
pub(crate) const PAGE_EM: f32 = 32.0;

/// [`PAGE_EM`] of a vertical book, 640 CSS px. Measured.
pub(crate) const VERTICAL_PAGE_EM: f32 = 40.0;

/// One percent of a horizontal book's page, in root-em. Derived.
pub(crate) const PAGE_PERCENT_EM: f32 = PAGE_EM / 100.0;

/// [`PAGE_EM`] in CSS px. Derived.
pub(crate) const PAGE_PX: f32 = PAGE_EM * ROOT_FONT_SIZE_PX;

/// What an SVG picture's percentage is of, in CSS px. Derived: the page less
/// the 8px margins of an unstyled HTML body.
#[cfg(feature = "svg")]
pub(crate) const SVG_PERCENT_PX: f32 = PAGE_PX - 2.0 * 8.0;

/// The page a media query measures, in CSS px. Measured, as bounds only:
/// Previewer applies `(min-width:100px)` and `(max-width:600px)` but not
/// `(min-width:480px)`, and `(min-height:480px)` but not `(max-height:600px)`.
pub(crate) const MEDIA_WIDTH_PX: f32 = 479.0;
pub(crate) const MEDIA_HEIGHT_PX: f32 = 638.0;

/// How much of a list's start padding becomes its items' `list_indent`.
/// Measured.
pub(crate) const LIST_INDENT_PER_PADDING: f32 = 0.8;

/// Positions per virtual page in a Latin-script book with no page-list of its
/// own. Measured, by upstream boko on English books.
pub(crate) const POSITIONS_PER_PAGE: i64 = 1850;

/// Positions per virtual page in a CJK book. A position is one character, and
/// a CJK character carries several Latin ones' worth of text: Japanese store
/// books carrying their print edition's page-list average ~450 positions a
/// page (394–498 across four light novels). Estimated.
pub(crate) const CJK_POSITIONS_PER_PAGE: i64 = 450;

/// CSS px in root-em. Derived from [`PT_PER_CSS_PX`] and [`PT_PER_EM`].
pub(crate) fn px_root_em(px: f32) -> f32 {
    px * PT_PER_CSS_PX as f32 / PT_PER_EM as f32
}

/// The length in root-em that percentages of the page are of, on both axes.
/// The book decides, not the text: a horizontal page of a vertical book counts
/// [`VERTICAL_PAGE_EM`].
pub(crate) fn page_line_em(doc_wm: WritingMode) -> f32 {
    match doc_wm {
        WritingMode::HorizontalTb => PAGE_EM,
        WritingMode::VerticalRl | WritingMode::VerticalLr => VERTICAL_PAGE_EM,
    }
}

/// A side margin or padding in root-em, as it counts toward a percentage of
/// the page, in a font of `abs_font` root-em; `None` for a percentage or
/// `auto`. A share of the screen is estimated, for a page [`PAGE_EM`] wide and
/// a third higher.
pub(crate) fn inline_length_root_em(len: Length, abs_font: f32) -> Option<f32> {
    match len {
        Length::Em(x) => Some(x * abs_font),
        Length::Rem(x) => Some(x),
        Length::Pt(x) => Some(x / PT_PER_EM as f32),
        Length::Px(x) => Some(px_root_em(x)),
        Length::Viewport(x, ViewportUnit::Vw | ViewportUnit::Vmin) => Some(x * PAGE_PERCENT_EM),
        Length::Viewport(x, ViewportUnit::Vh | ViewportUnit::Vmax) => {
            Some(x * PAGE_PERCENT_EM * 4.0 / 3.0)
        }
        Length::Auto | Length::Percent(_) => None,
    }
}

/// The lines a drop cap `ratio` times the body size takes, whatever the line
/// height: 2em to 3.6em take 3, 4em and 5em 4, 6em 5. Measured.
pub(crate) fn drop_cap_lines(ratio: f32) -> i64 {
    let lines = (ratio * 13.0 / 24.0 - 1e-4).ceil() as i64 + 1;
    lines.max(2)
}
