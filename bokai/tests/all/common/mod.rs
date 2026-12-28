//! Shared helpers for the KFX substrate tests.

use std::io::Write;

/// FNV-1a, 64-bit.
///
/// Chosen over `DefaultHasher` because the value is checked into a test:
/// `DefaultHasher`'s output is explicitly not stable across Rust releases, so
/// pinning it would turn a toolchain upgrade into a test failure.
pub fn digest(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    h
}

/// Digest a sequence of already-canonical lines.
pub fn digest_lines(lines: impl IntoIterator<Item = String>) -> u64 {
    digest(&lines.into_iter().collect::<Vec<_>>().join("\n"))
}

/// An EPUB package holding `members` beside its `mimetype` and container.
pub fn build_epub(members: &[(&str, &[u8])]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("create tempdir");
    let file = std::fs::File::create(dir.path().join("book.epub")).expect("create epub");
    let mut zip = zip::ZipWriter::new(file);
    let stored: zip::write::SimpleFileOptions =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let container: &[u8] = br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;
    let head: [(&str, &[u8]); 2] = [
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", container),
    ];
    for (name, bytes) in head.iter().chain(members) {
        zip.start_file(*name, stored).expect("start_file");
        zip.write_all(bytes).expect("write entry");
    }
    zip.finish().expect("finish zip");
    dir
}
