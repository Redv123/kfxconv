//! What each format keeps of a MathML equation.

use kfxconv::Book;
use kfxconv::model::Format;

use super::common::build_epub;

const OPF: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Equations</dc:title>
    <dc:identifier id="id">urn:uuid:11111111-2222-3333-4444-555555555555</dc:identifier>
    <dc:language>en</dc:language>
    <meta property="dcterms:modified">2024-01-01T00:00:00Z</meta>
  </metadata>
  <manifest>
    <item id="a" href="a.xhtml" media-type="application/xhtml+xml" properties="mathml"/>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
  </manifest>
  <spine><itemref idref="a"/></spine>
</package>"#;

const NAV: &[u8] = br#"<?xml version="1.0"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>N</title></head>
<body><nav epub:type="toc"><ol><li><a href="a.xhtml">Chapter</a></li></ol></nav></body></html>"#;

/// An equation in a line, one written with a prefix, and one whose Chinese
/// text the equation font has no glyphs for.
const CHAPTER: &str = r##"<?xml version="1.0"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:m="http://www.w3.org/1998/Math/MathML"><head><title>T</title></head><body>
<p>Area <math xmlns="http://www.w3.org/1998/Math/MathML"><msup><mi>r</mi><mn>2</mn></msup></math> here, see <a href="#eq">one</a>.</p>
<m:math display="block" id="eq"><m:mfrac><m:mi>a</m:mi><m:mn>2</m:mn></m:mfrac></m:math>
<p>Then <math xmlns="http://www.w3.org/1998/Math/MathML"><mtext>速度</mtext><mo>=</mo><mi>v</mi></math> last.</p>
</body></html>"##;

const SQUARE: &str = "<msup><mi>r</mi><mn>2</mn></msup></math>";
const HALF: &str = "<mfrac><mi>a</mi><mn>2</mn></mfrac></math>";

fn export(book: &mut Book, format: Format) -> Vec<u8> {
    let mut sink = std::io::Cursor::new(Vec::new());
    book.export(format, &mut sink).expect("export");
    sink.into_inner()
}

/// Every chapter of an EPUB, in one string.
fn documents(epub: &[u8]) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(epub)).expect("open epub");
    let mut out = String::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).expect("entry");
        if entry.name().expect("name").ends_with("html") {
            std::io::Read::read_to_string(&mut entry, &mut out).expect("read entry");
        }
    }
    out
}

#[test]
fn an_equation_survives_kfx_and_reads_as_text_where_nothing_draws_it() {
    let dir = build_epub(&[
        ("OEBPS/content.opf", OPF),
        ("OEBPS/nav.xhtml", NAV),
        ("OEBPS/a.xhtml", CHAPTER.as_bytes()),
    ]);
    let mut book = Book::open(dir.path().join("book.epub")).expect("open epub");

    let kfx = export(&mut book, Format::Kfx);
    let mut from_kfx = Book::from_bytes(&kfx, Format::Kfx).expect("open kfx");
    let back = documents(&export(&mut from_kfx, Format::Epub));
    for wanted in [SQUARE, HALF, "速度 = v", "display=\"block\""] {
        assert!(back.contains(wanted), "{wanted} is missing from {back}");
    }

    let markdown = String::from_utf8(export(&mut book, Format::Markdown)).unwrap();
    assert!(markdown.contains("Area $r^2$ here"), "{markdown}");
    assert!(markdown.contains("$$\n\\frac{a}{2}\n$$"), "{markdown}");

    let azw3 = export(&mut book, Format::Azw3);
    // The EXTH block ends where the title starts.
    let u32_at = |at: usize| u32::from_be_bytes(azw3[at..at + 4].try_into().unwrap()) as usize;
    let record0 = u32_at(78);
    let exth = 16 + u32_at(record0 + 20);
    assert_eq!(&azw3[record0 + exth..][..4], b"EXTH");
    assert_eq!(exth + u32_at(record0 + exth + 4), u32_at(record0 + 84));
    let mut from_azw3 = Book::from_bytes(&azw3, Format::Azw3).expect("open azw3");
    let text = documents(&export(&mut from_azw3, Format::Epub));
    assert!(!text.contains("<math"), "{text}");
    for wanted in ["r²", "a/2", "速度"] {
        assert!(text.contains(wanted), "{wanted} is missing from {text}");
    }
}
