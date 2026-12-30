//! Which way a conversion goes: [`open`] says what an input is, by its content
//! before its name, and [`plan`] picks the [`Route`] from there to an output or
//! refuses the pair.

use std::io;
use std::path::Path;
use std::sync::Arc;

use crate::formats::kfx::merge::{MergeMode, merge_kfx_zip_source};
use crate::formats::kfx::pdf_container::source_is_pdf_backed;
use crate::io::{ByteSource, ByteSourceCursor, MemorySource};
use crate::model::Format;

/// What a conversion reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    Epub,
    Azw3,
    Mobi,
    Kfx,
    /// A KFX container around a PDF, whose pages hold no text or pictures of their own.
    PdfBackedKfx,
    /// A bundle of KFX containers making one book.
    KfxZip,
    /// Any other archive, which holds no book kfxconv reads.
    Zip,
    Pdf,
}

impl InputKind {
    /// The kind a file name claims.
    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        let path = path.as_ref();
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "kfx-zip" => Some(Self::KfxZip),
            "zip" => Some(Self::Zip),
            "pdf" => Some(Self::Pdf),
            _ => Format::from_path(path).and_then(Self::from_format),
        }
    }

    /// The kind a format names; `None` for one kfxconv only writes.
    pub fn from_format(format: Format) -> Option<Self> {
        match format {
            Format::Epub => Some(Self::Epub),
            Format::Azw3 => Some(Self::Azw3),
            Format::Mobi => Some(Self::Mobi),
            Format::Kfx => Some(Self::Kfx),
            Format::Markdown => None,
        }
    }

    /// The format an importer reads this kind as.
    pub fn format(self) -> Option<Format> {
        match self {
            Self::Epub => Some(Format::Epub),
            Self::Azw3 => Some(Format::Azw3),
            Self::Mobi => Some(Format::Mobi),
            Self::Kfx | Self::PdfBackedKfx | Self::KfxZip => Some(Format::Kfx),
            Self::Zip | Self::Pdf => None,
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Self::Epub => "an EPUB",
            Self::Azw3 => "an AZW3",
            Self::Mobi => "a MOBI or AZW3",
            Self::Kfx => "a KFX",
            Self::PdfBackedKfx => "a PDF-backed KFX",
            Self::KfxZip => "a KFX bundle",
            Self::Zip => "a zip archive",
            Self::Pdf => "a PDF",
        }
    }
}

/// What a conversion writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Book(Format),
    /// The PDF inside a PDF-backed KFX.
    Pdf,
}

/// How an input becomes an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Import as [`InputKind::format`], export as this format.
    Export(Format),
    /// The source's own bytes: the IR holds less than a store book's layout.
    Copy,
    /// Merge a KFX bundle's containers without the IR.
    MergeKfxZip,
    /// Wrap a PDF in a fixed-layout KFX.
    WrapPdf,
    /// Take the PDF back out of a PDF-backed KFX.
    ExtractPdf,
}

/// Say what `source` is. `stated` is the format the user named and must agree
/// with the content; `path` settles only what the content leaves open.
pub fn detect(
    source: &Arc<dyn ByteSource>,
    stated: Option<Format>,
    path: Option<&Path>,
) -> Result<InputKind, String> {
    let stated = match stated {
        Some(format) => Some(
            InputKind::from_format(format)
                .ok_or_else(|| format!("{format:?} cannot be used as input format"))?,
        ),
        None => None,
    };
    let hint = stated.or_else(|| path.and_then(InputKind::from_path));
    match (sniff(source, hint), stated) {
        (Some(found), Some(stated)) if !same_family(found, stated) => Err(format!(
            "the input is {}, not {}",
            found.describe(),
            stated.describe()
        )),
        (Some(found), _) => Ok(found),
        // The importer of the named format says what is wrong with it.
        (None, _) => {
            hint.ok_or_else(|| "unknown input format. Supported: epub, azw3, mobi, kfx".to_string())
        }
    }
}

/// [`detect`], with a KFX bundle on its way to anything but a KFX merged into the
/// one container the other routes read.
pub fn open(
    source: Arc<dyn ByteSource>,
    stated: Option<Format>,
    path: Option<&Path>,
    output: Output,
) -> Result<(Arc<dyn ByteSource>, InputKind), String> {
    let kind = detect(&source, stated, path)?;
    if kind != InputKind::KfxZip || output == Output::Book(Format::Kfx) {
        return Ok((source, kind));
    }
    let merged = merge_kfx_zip_source(source, MergeMode::default(), false)
        .map_err(|e| format!("Failed to open input: {e}"))?;
    let merged: Arc<dyn ByteSource> = Arc::new(MemorySource::new(merged));
    let kind = detect(&merged, Some(Format::Kfx), None)?;
    Ok((merged, kind))
}

/// Pick the route from `kind` to `output`, or say why there is none. On the way
/// color pictures turn black-and-white under `grayscale`, and pictures are
/// compressed to a size or quality the user named under `compress`.
pub fn plan(
    kind: InputKind,
    output: Output,
    grayscale: bool,
    compress: bool,
) -> Result<Route, String> {
    use InputKind as In;

    let route = match (kind, output) {
        (_, Output::Book(Format::Mobi)) => {
            return Err(
                "Mobi cannot be used as output format. Supported: epub, kfx, azw3, md/txt".into(),
            );
        }
        (In::PdfBackedKfx, Output::Pdf) => Route::ExtractPdf,
        (_, Output::Pdf) => {
            return Err(format!(
                "PDF output takes a PDF-backed KFX, and the input is {}",
                kind.describe()
            ));
        }
        (In::PdfBackedKfx, Output::Book(Format::Kfx)) if !grayscale && !compress => Route::Copy,
        (In::PdfBackedKfx, _) => {
            return Err(
                "this KFX is a PDF-backed container, with no book text to convert; extract \
                 its PDF with a .pdf output (e.g. `kfxconv convert in.kfx out.pdf`)"
                    .into(),
            );
        }
        (In::Pdf, Output::Book(Format::Kfx)) if cfg!(feature = "pdf") => Route::WrapPdf,
        (In::Pdf, _) if cfg!(feature = "pdf") => return Err("a PDF converts to .kfx only".into()),
        (In::Pdf, _) => return Err("this build does not read PDF".into()),
        (In::Zip, _) => return Err("the .zip holds no EPUB or KFX".into()),
        (In::KfxZip, Output::Book(Format::Kfx)) => Route::MergeKfxZip,
        (In::Kfx, Output::Book(Format::Kfx)) if !grayscale && !compress => Route::Copy,
        // An export rebuilds the package from the IR, which holds less than it does.
        (In::Epub, Output::Book(Format::Epub)) => {
            return Err(
                "the input is an EPUB already; `kfxconv upgrade` turns an EPUB 2 into an EPUB 3"
                    .into(),
            );
        }
        (_, Output::Book(format)) => Route::Export(format),
    };

    // A merge and a wrapped PDF carry their pictures over as they are.
    if grayscale && route != Route::Export(Format::Kfx) {
        return Err(
            "--grayscale applies to KFX output from an ebook (epub, azw3, mobi, kfx)".into(),
        );
    }
    if compress && !matches!(route, Route::Export(Format::Kfx | Format::Azw3)) {
        return Err(
            "--image-size and --image-quality apply to KFX and AZW3 output from an ebook \
             (epub, azw3, mobi, kfx)"
                .into(),
        );
    }
    Ok(route)
}

/// A MOBI and an AZW3 are one container, as are the shapes of a KFX.
fn same_family(a: InputKind, b: InputKind) -> bool {
    let family = |kind: InputKind| match kind.format() {
        Some(Format::Azw3) => Some(Format::Mobi),
        other => other,
    };
    a == b || (family(a).is_some() && family(a) == family(b))
}

/// The kind `source`'s content shows; `None` where it shows none.
fn sniff(source: &Arc<dyn ByteSource>, hint: Option<InputKind>) -> Option<InputKind> {
    let head = source
        .read_at(0, source.len().min(68) as usize)
        .unwrap_or_default();
    if head.starts_with(b"CONT") {
        return Some(if source_is_pdf_backed(&**source) {
            InputKind::PdfBackedKfx
        } else {
            InputKind::Kfx
        });
    }
    if head.starts_with(b"%PDF-") {
        return Some(InputKind::Pdf);
    }
    if head.get(60..68) == Some(b"BOOKMOBI") {
        // `Mobi` opens either container; `Azw3` holds the reader to a KF8.
        return Some(match hint {
            Some(InputKind::Azw3) => InputKind::Azw3,
            _ => InputKind::Mobi,
        });
    }
    if head.starts_with(b"PK\x03\x04") {
        return match sniff_zip(source) {
            Ok(Some(kind)) => Some(kind),
            // A damaged EPUB or bundle keeps the name it goes by.
            _ if hint.is_some_and(|k| k.format().is_some()) => None,
            _ => Some(InputKind::Zip),
        };
    }
    None
}

fn sniff_zip(source: &Arc<dyn ByteSource>) -> io::Result<Option<InputKind>> {
    let mut archive = zip::ZipArchive::new(ByteSourceCursor::new(source.clone()))?;
    if archive.index_for_name("META-INF/container.xml").is_some() {
        return Ok(Some(InputKind::Epub));
    }
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        if entry.is_file()
            && let Ok(name) = entry.name()
            && Path::new(&*name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("kfx"))
        {
            return Ok(Some(InputKind::KfxZip));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every kind against every output, in color and in grayscale.
    #[test]
    fn plan_routes_each_kind_or_refuses_it() {
        use InputKind as In;
        const EPUB: Output = Output::Book(Format::Epub);
        const KFX: Output = Output::Book(Format::Kfx);
        const AZW3: Output = Output::Book(Format::Azw3);
        const MD: Output = Output::Book(Format::Markdown);
        const NONE: bool = false;
        const GRAY: bool = true;
        let pdf = cfg!(feature = "pdf").then_some(Route::WrapPdf);
        let to = |format| Some(Route::Export(format));

        for (kind, output, grayscale, want) in [
            (In::Epub, KFX, NONE, to(Format::Kfx)),
            (In::Epub, KFX, GRAY, to(Format::Kfx)),
            (In::Epub, EPUB, NONE, None),
            (In::Azw3, EPUB, NONE, to(Format::Epub)),
            (In::Epub, AZW3, GRAY, None),
            (In::Mobi, Output::Book(Format::Mobi), NONE, None),
            (In::Epub, Output::Pdf, NONE, None),
            (In::Kfx, KFX, NONE, Some(Route::Copy)),
            (In::Kfx, KFX, GRAY, to(Format::Kfx)),
            (In::Kfx, EPUB, NONE, to(Format::Epub)),
            (In::Kfx, Output::Pdf, NONE, None),
            (In::PdfBackedKfx, Output::Pdf, NONE, Some(Route::ExtractPdf)),
            (In::PdfBackedKfx, KFX, NONE, Some(Route::Copy)),
            (In::PdfBackedKfx, KFX, GRAY, None),
            (In::PdfBackedKfx, EPUB, NONE, None),
            (In::PdfBackedKfx, AZW3, NONE, None),
            (In::PdfBackedKfx, MD, NONE, None),
            (In::KfxZip, KFX, NONE, Some(Route::MergeKfxZip)),
            (In::KfxZip, KFX, GRAY, None),
            (In::Pdf, KFX, NONE, pdf),
            (In::Pdf, KFX, GRAY, None),
            (In::Pdf, EPUB, NONE, None),
            (In::Zip, EPUB, NONE, None),
            (In::Zip, KFX, NONE, None),
        ] {
            assert_eq!(
                plan(kind, output, grayscale, false).ok(),
                want,
                "{kind:?} -> {output:?}, grayscale {grayscale}"
            );
        }
        // A named size or quality rebuilds a KFX, and is refused where pictures
        // go through untouched.
        for (kind, output, want) in [
            (In::Epub, AZW3, to(Format::Azw3)),
            (In::Kfx, KFX, to(Format::Kfx)),
            (In::Kfx, EPUB, None),
            (In::PdfBackedKfx, KFX, None),
            (In::KfxZip, KFX, None),
        ] {
            assert_eq!(
                plan(kind, output, false, true).ok(),
                want,
                "{kind:?} -> {output:?}, compress"
            );
        }
    }

    /// Content outranks a file name, and a stated format has to agree with it.
    #[test]
    fn detect_reads_the_content_before_the_name() {
        let zip = |name: &str| {
            let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.finish().unwrap().into_inner()
        };
        let epub = zip("META-INF/container.xml");
        let bundle = zip("CR!0/book.kfx");
        let other = zip("text.txt");
        let mut mobi = vec![0; 60];
        mobi.extend_from_slice(b"BOOKMOBI");

        for (data, stated, path, want) in [
            (&epub, None, "a.kfx", Some(InputKind::Epub)),
            (&epub, Some(Format::Kfx), "a.epub", None),
            (&bundle, Some(Format::Kfx), "a.bin", Some(InputKind::KfxZip)),
            (&bundle, None, "a.zip", Some(InputKind::KfxZip)),
            (&other, None, "a.zip", Some(InputKind::Zip)),
            (&other, None, "a.epub", Some(InputKind::Epub)),
            (&mobi, None, "a.azw3", Some(InputKind::Azw3)),
            (&mobi, Some(Format::Mobi), "a.azw3", Some(InputKind::Mobi)),
            (&b"%PDF-1.4".to_vec(), None, "a", Some(InputKind::Pdf)),
            (&b"CONT".to_vec(), None, "a.epub", Some(InputKind::Kfx)),
            (&b"CONT".to_vec(), Some(Format::Epub), "a.kfx", None),
            (&b"text".to_vec(), None, "a.txt", None),
            (&b"text".to_vec(), Some(Format::Markdown), "a", None),
        ] {
            let source: Arc<dyn ByteSource> = Arc::new(MemorySource::new(data.clone()));
            assert_eq!(
                detect(&source, stated, Some(Path::new(path))).ok(),
                want,
                "{path}, stated {stated:?}"
            );
        }
    }
}
