//! Raster-image transforms shared across conversion directions (EPUB→KFX and
//! KFX→EPUB).

pub mod jpeg;
pub(crate) mod jpeg_luma;
pub mod media_type;
pub(crate) mod shrink;
pub mod svg;

pub use media_type::ImageFormat;
pub use shrink::ImageLimit;
