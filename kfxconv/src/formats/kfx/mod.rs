//! KFX (KF10) format reader and writer.
//!
//! KFX is Amazon's latest Kindle format, successor to KF8/AZW3.

pub(crate) mod anchor_table;
pub(crate) mod auxiliary;
pub(crate) use storyline::collapse;
pub mod container;
pub(crate) mod container_edit;
pub(crate) mod context;
pub(crate) mod cover;
pub(crate) mod device_glyphs;
pub mod diff;
pub(crate) mod error;
pub(crate) mod fragment;
pub(crate) mod fxl;
pub mod ion;
pub(crate) mod jxr;
pub mod loader;
pub mod merge;
pub(crate) mod metadata;
pub(crate) mod navigation;
pub mod package;
pub(crate) mod pdf_container;
pub mod position;
#[cfg(feature = "ja-segment")]
pub mod resegment;
pub mod resource_index;
pub(crate) mod schema;
pub(crate) mod serialization;
pub mod set_metadata;
pub(crate) mod storyline;
pub(crate) mod structure;
pub(crate) mod style_export;
pub(crate) mod style_registry;
pub(crate) mod style_schema;
pub mod symbols;
pub mod toc_repair;
pub(crate) mod tokens;
pub(crate) mod transforms;
pub mod writing_mode;
pub(crate) mod yj_properties;

/// Does this KFX still open and convert to EPUB?
#[cfg(test)]
pub(crate) fn converts_to_epub(kfx: &[u8]) -> bool {
    let Ok(mut book) = crate::model::Book::from_bytes(kfx, crate::model::Format::Kfx) else {
        return false;
    };
    let mut sink = std::io::Cursor::new(Vec::new());
    book.export(crate::model::Format::Epub, &mut sink).is_ok()
}
