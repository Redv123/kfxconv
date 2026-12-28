//! `epub`: EPUB container parsers and in-place source editing.

pub(crate) mod edit;
#[cfg(feature = "validate")]
mod flattened_styles;
pub(crate) mod nav_doc;
pub(crate) mod opf_meta;
pub(crate) mod page_shape;
pub(crate) mod parser;
pub mod spine_repair;
pub mod split;
pub(crate) mod structure;
#[cfg(feature = "validate")]
pub(crate) mod text_clusters;
pub mod toc_repair;
mod zip_repair;

pub use edit::{
    Changes, EpubPackage, UnusedRule, beautify, merge_with_next, remove_unused_css, rename_class,
    split_document, unused_css, upgrade_to_epub3,
};
#[cfg(feature = "validate")]
pub(crate) use flattened_styles::flattened_styles;
pub(crate) use parser::{
    OpfData, parse_container_xml, parse_nav_landmarks, parse_nav_page_list, parse_nav_toc,
    parse_ncx, parse_ncx_page_list, parse_opf, parse_opf_guide,
};
#[cfg(feature = "validate")]
pub(crate) use text_clusters::uncovered_clusters;
pub(crate) use zip_repair::neutralize_spurious_zip64;
