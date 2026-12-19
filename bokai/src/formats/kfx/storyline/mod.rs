//! KFX storyline parsing and IR building.

use crate::formats::kfx::anchor_table::AnchorTable;
use crate::formats::kfx::container::{SymbolTable, get_field};
use crate::formats::kfx::ion::IonValue;
use crate::formats::kfx::schema::{SemanticTarget, schema};
use crate::formats::kfx::symbols::KfxSymbol;
use crate::formats::kfx::tokens::{
    ColumnFormat, ContentRef, ElementStart, InlineElement, KfxToken, SpanStart, TokenStream,
};
use crate::formats::kfx::transforms::ImportContext;
use crate::formats::kfx::yj_properties::{
    convert_yj_properties, list_style_numbers_items, partition_image_style,
};
use crate::model::{Chapter, Node, NodeId, NoteRole, Role};
use crate::style::CssDecl;
use std::collections::HashMap;
use crate::formats::kfx::context::ExportContext;
use crate::style::{ComputedStyle, Length};

/// Shorthand for getting a KfxSymbol as u64.
macro_rules! sym {
    ($variant:ident) => {
        KfxSymbol::$variant as u64
    };
}

pub(crate) mod collapse;
mod export;
mod import;
mod ion_synth;
#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests;

pub use export::ir_to_tokens;
pub use import::{
    SectionTemplate, Styles, apply_section_template, build_ir_from_tokens,
    build_ir_from_tokens_anchored, parse_storyline_to_ir, tokenize_storyline,
};
pub use ion_synth::tokens_to_ion;
use export::*;
use import::*;
#[cfg(test)]
use ion_synth::*;

/// Build a storyline Ion structure from an IR chapter.
pub fn build_storyline_ion(chapter: &Chapter, ctx: &mut ExportContext) -> IonValue {
    let tokens = ir_to_tokens(chapter, ctx);
    tokens_to_ion(&tokens, ctx)
}
