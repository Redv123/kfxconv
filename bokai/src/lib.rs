//! # bokai
//!
//! A high-performance, format-agnostic ebook processing engine.

pub mod convert;
pub mod export;
pub(crate) mod font;
/// Format internals, public for the CLI, the KFX tools and the integration
/// tests. No stable API.
#[doc(hidden)]
pub mod formats;
pub(crate) mod html;
pub(crate) mod image;
pub mod import;
pub mod io;
pub(crate) mod math;
pub mod model;
pub mod style;
/// Public for the CLI's dictionary option. No stable API.
#[doc(hidden)]
pub mod text;

/// The `jxr` crate's sources. No stable API here.
#[path = "jxr/src/lib.rs"]
#[doc(hidden)]
pub mod jxr;
// `jxr` names `decode`, `ImageInput` and `encode_typed` as `crate::` paths.
pub(crate) use crate::jxr::decode;
#[allow(unused_imports)]
pub(crate) use crate::jxr::{ImageInput, encode_typed};

#[cfg(feature = "validate")]
pub mod validate;

pub(crate) mod trace;
pub(crate) mod util;

// exports from model
pub use model::{
    Book, Chapter, ContentBlock, Contributor, Format, GlyphPicture, Metadata, Node, NodeId,
    Resource, Role, SectionNode, SectionTree, SemanticMap, TextRange, TocEntry,
    extract_section_tree,
};

// exports from style
pub use style::{ComputedStyle, ListStyleType, Origin, StyleId, StylePool, Stylesheet, ToCss};

// exports from html
pub use html::compile_html;

// exports from other modules
pub use export::{
    Azw3Config, Azw3Exporter, EpubExporter, Exporter, MarkdownConfig, MarkdownExporter,
};
pub use import::{ChapterId, Importer, SpineEntry};
pub use io::{ByteSource, FileSource};
pub use jxr::ColorMode;
