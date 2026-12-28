//! `.kfx-zip` → `.kfx` merge dispatcher.

mod catalog;
mod common;
mod container;
mod fast;
mod fragment;
mod mechanical;
mod node;
mod structure;
mod symtab;

use std::io;
use std::path::Path;
use std::sync::Arc;

use crate::io::{ByteSource, ByteSourceCursor, FileSource};

/// Which merge implementation to use.
#[derive(Debug, Clone, Copy, Default)]
pub enum MergeMode {
    /// Byte-passthrough merge.
    #[default]
    Fast,
    /// Faithful port of calibre's `convert_to_single_kfx` pipeline. Slower,
    /// full Ion roundtrip on every entity. Kept as the correctness reference
    /// — any change to the fast path is validated against this baseline.
    Mechanical,
}

/// Merge a `.kfx-zip` bundle into a single `.kfx` container payload (bytes).
/// Uses the default [`MergeMode`] (currently [`MergeMode::Fast`]). For
/// explicit control, call [`merge_kfx_zip_with_mode`].
pub fn merge_kfx_zip(path: &Path) -> io::Result<Vec<u8>> {
    merge_kfx_zip_with_mode(path, MergeMode::default(), false)
}

/// Merge in-memory `.kfx-zip` bytes into a single `.kfx` payload, no filesystem.
/// Always the thread-free [`MergeMode::Mechanical`] path.
pub fn merge_kfx_zip_bytes(data: &[u8]) -> io::Result<Vec<u8>> {
    mechanical::merge_kfx_zip_reader(io::Cursor::new(data), false)
}

/// Merge using the specified mode. `keep_ebook` leaves a store book typed
/// `EBOK`; otherwise the merged file is a personal document.
pub fn merge_kfx_zip_with_mode(
    path: &Path,
    mode: MergeMode,
    keep_ebook: bool,
) -> io::Result<Vec<u8>> {
    let source = Arc::new(FileSource::new(std::fs::File::open(path)?)?);
    merge_kfx_zip_source(source, mode, keep_ebook)
}

/// [`merge_kfx_zip_with_mode`] over a bundle read from any byte source.
pub fn merge_kfx_zip_source(
    source: Arc<dyn ByteSource>,
    mode: MergeMode,
    keep_ebook: bool,
) -> io::Result<Vec<u8>> {
    match mode {
        MergeMode::Mechanical => {
            mechanical::merge_kfx_zip_reader(ByteSourceCursor::new(source), keep_ebook)
        }
        MergeMode::Fast => fast::merge_kfx_zip(source, keep_ebook),
    }
}
