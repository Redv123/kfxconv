//! PDF format support: the document model, loading and page rendering.

#[cfg(feature = "pdf")]
pub(crate) mod doc;
#[cfg(feature = "pdf")]
pub mod render;
pub(crate) mod structure;

#[cfg(feature = "pdf")]
pub use doc::load_pdf;
pub use structure::{PdfDoc, PdfOutlineItem, PdfPage};
