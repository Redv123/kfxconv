//! KFX storyline parsing and IR building.
//!
//! Both directions pass through a flat `TokenStream`:
//!
//! - Import, `import`: storyline Ion → `TokenStream` (`tokenize_storyline`)
//!   → IR (`build_ir_from_tokens`); `parse_storyline_to_ir` does both.
//! - Export, `export`: IR → `TokenStream` (`ir_to_tokens`), with tate-chu-yoko,
//!   table spans, drop caps and inline flattening.
//! - Export, `ion_synth`: `TokenStream` → storyline Ion (`tokens_to_ion`),
//!   carrying or deriving each text block's word boundaries.
//! - `block_style`: the style export gives one block element.
//! - `image_size`, `list_format`: what export writes for an image's size and a
//!   list's markers.
//! - `math`: an equation's drawing, and its MathML both ways.
//! - `collapse`: the margin-collapsing pre-pass export runs before emitting.
//! - `tests`: both directions' tests.
//!
//! `build_storyline_ion` chains the two export steps.

use crate::formats::kfx::anchor_table::AnchorTable;
use crate::formats::kfx::container::{SymbolTable, get_field};
use crate::formats::kfx::context::ExportContext;
use crate::formats::kfx::ion::IonValue;
use crate::formats::kfx::schema::{SemanticTarget, schema};
use crate::formats::kfx::style_export::{BlockStyle, RoleStrip, RunStyle};
use crate::formats::kfx::symbols::KfxSymbol;
use crate::formats::kfx::tokens::{
    ColumnFormat, ContentRef, ElementStart, InlineElement, KfxToken, MathElement, SpanStart,
    TokenStream,
};
use crate::formats::kfx::transforms::ImportContext;
use crate::formats::kfx::yj_properties::{
    convert_yj_properties, fit_to_page, list_style_numbers_items, partition_image_style,
};
use crate::model::{Chapter, Node, NodeId, NoteRole, Role};
use crate::style::CssDecl;
use crate::style::{ComputedStyle, Length};
use std::collections::HashMap;

/// Shorthand for getting a KfxSymbol as u64.
macro_rules! sym {
    ($variant:ident) => {
        KfxSymbol::$variant as u64
    };
}

mod block_style;
pub(crate) mod collapse;
mod export;
mod image_size;
mod import;
pub(crate) mod inline_box;
mod ion_synth;
mod list_format;
mod math;
mod page_box;
#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests;

use export::*;
pub use export::{ir_to_tokens, page_writing_mode};
use import::*;
pub use import::{SectionTemplate, Styles, apply_section_template, parse_storyline_to_ir};
pub use ion_synth::tokens_to_ion;
#[cfg(test)]
use ion_synth::*;
pub use math::build_path_bundle_fragments;

/// Build a storyline Ion structure from an IR chapter.
#[cfg(test)]
pub fn build_storyline_ion(chapter: &Chapter, ctx: &mut ExportContext) -> IonValue {
    let tokens = ir_to_tokens(chapter, ctx);
    tokens_to_ion(&tokens, ctx)
}
