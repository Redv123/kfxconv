//! Aozora Bunko → EPUB conversion.

pub(crate) mod cover;
pub(crate) mod epub_builder;
pub(crate) mod gaiji;
pub mod parser_txt;

pub use cover::render_cover_jpeg;
pub use epub_builder::{EpubInput, build_epub};
pub use parser_txt::{Document, TocEntry, parse_txt};
