//! What a table, a drop cap, a typeface and a language state survives EPUB → KFX → EPUB.

use std::io::{Cursor, Write};

use kfxconv::{Book, Format};

fn zip_epub(dir: &std::path::Path, entries: &[(&str, &[u8])]) -> std::path::PathBuf {
    let path = dir.join("book.epub");
    let file = std::fs::File::create(&path).expect("create epub");
    let mut zip = zip::ZipWriter::new(file);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in entries {
        zip.start_file(*name, stored).expect("start_file");
        zip.write_all(bytes).expect("write entry");
    }
    zip.finish().expect("finish zip");
    path
}

fn unzip(bytes: &[u8]) -> Vec<(String, String)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes.to_vec())).expect("read zip");
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("entry");
        let name = f.name().unwrap().into_owned();
        let mut body = String::new();
        if std::io::Read::read_to_string(&mut f, &mut body).is_ok() {
            out.push((name, body));
        }
    }
    out
}

const CONTAINER: &[u8] = br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

const OPF: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Spanning Cells</dc:title>
    <dc:identifier id="bookid">urn:uuid:22222222-0000-0000-0000-000000000000</dc:identifier>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="css" href="s.css" media-type="text/css"/>
    <item id="zed" href="zed.ttf" media-type="font/ttf"/>
    <item id="bad" href="bad.ttf" media-type="font/ttf"/>
  </manifest>
  <spine><itemref idref="c1"/></spine>
</package>"#;

const NAV: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Contents</title></head>
<body><nav epub:type="toc"><ol><li><a href="c1.xhtml">Table</a></li></ol></nav></body>
</html>"#;

/// A 3-column grid whose first row is one cell spanning all three, and whose
/// first body cell spans two rows. Both spans must come back — as must the
/// column widths, which are the only thing that makes the first column narrow.
const CHAPTER: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Table</title>
<link rel="stylesheet" type="text/css" href="s.css"/></head>
<body>
  <h1>Table</h1>
  <table>
    <caption>Totals by region</caption>
    <colgroup>
      <col style="width: 20%"/>
      <col style="width: 40%"/>
      <col style="width: 40%"/>
    </colgroup>
    <tr><td colspan="3">Quarterly totals</td></tr>
    <tr><td rowspan="2">Region</td><td>Q1</td><td>Q2</td></tr>
    <tr><td style="background-color: #cccccc">101</td><td>202</td></tr>
  </table>
  <p><span style="float: left; font-size: 3em">D</span>rop cap over H<sub>2</sub>O</p>
  <p class="zed">Z</p>
  <p lang="en-GB">colour</p>
  <p lang="ja">&#26085;<span lang="ja-JP">&#26412;</span><span lang="zh-Hant">&#38272;</span></p>
  <p lang="zh-Hant">&#38272;<b lang="zh-TW">&#25142;</b></p>
</body></html>"#;

/// Two faces of a family its style spells in another case, the second's file no font.
const CSS: &[u8] = br#"@font-face { font-family: "ZED"; font-weight: bold; font-style: italic; src: url(zed.ttf); }
@font-face { font-family: "ZED"; src: url(bad.ttf); }
.zed { font-family: Zed; }"#;

/// Every `colspan=`/`rowspan=` value in the document, in document order.
fn spans(doc: &str, attr: &str) -> Vec<String> {
    let needle = format!("{attr}=\"");
    doc.match_indices(&needle)
        .filter_map(|(at, _)| {
            doc[at + needle.len()..]
                .split_once('"')
                .map(|(v, _)| v.to_string())
        })
        .collect()
}

/// The files of the book taken EPUB → KFX → EPUB.
fn round_trip_files() -> Vec<(String, String)> {
    let dir = tempfile::tempdir().expect("tempdir");
    let epub = zip_epub(
        dir.path(),
        &[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", CONTAINER),
            ("OEBPS/content.opf", OPF),
            ("OEBPS/nav.xhtml", NAV),
            ("OEBPS/c1.xhtml", CHAPTER),
            ("OEBPS/s.css", CSS),
            ("OEBPS/zed.ttf", b"OTTO\0\0\0\0"),
            ("OEBPS/bad.ttf", b"scrambled"),
        ],
    );

    let mut book = Book::open(&epub).expect("open spanning-cells epub");
    let mut kfx = Cursor::new(Vec::new());
    book.export(Format::Kfx, &mut kfx).expect("export kfx");
    let kfx = kfx.into_inner();

    let mut out = Cursor::new(Vec::new());
    Book::from_bytes(&kfx, Format::Kfx)
        .expect("import the exported kfx")
        .export(Format::Epub, &mut out)
        .expect("export epub");

    unzip(&out.into_inner())
}

/// [`round_trip_files`]' document holding the table, and the stylesheet.
fn round_trip() -> (String, String) {
    let files = round_trip_files();
    let doc = files
        .iter()
        .find(|(name, body)| name.ends_with(".xhtml") && body.contains("<table"))
        .map(|(_, body)| body.clone())
        .expect("round-tripped epub has the table");
    let css = files
        .iter()
        .find(|(name, _)| name.ends_with(".css"))
        .map(|(_, body)| body.clone())
        .expect("round-tripped epub has a stylesheet");
    (doc, css)
}

#[test]
fn cell_spans_survive_the_epub_kfx_epub_round_trip() {
    let (doc, _) = round_trip();
    // The caption comes back as one, where HTML has it: first in the table.
    let table = &doc[doc.find("<table").expect("a table")..];
    let inside = &table[table.find('>').expect("closed tag") + 1..];
    assert!(inside.starts_with("<caption"), "{doc}");
    assert_eq!(doc.matches("Totals by region").count(), 1, "{doc}");
    assert_eq!(
        spans(&doc, "colspan"),
        vec!["3".to_string()],
        "the header cell must still span three columns:\n{doc}"
    );
    assert_eq!(
        spans(&doc, "rowspan"),
        vec!["2".to_string()],
        "the region cell must still span two rows:\n{doc}"
    );
}

/// What KFX states apart from the run it shows on: a cell's background, a drop
/// cap's lines, and the size of a subscript.
#[test]
fn backgrounds_drop_caps_and_subscripts_survive_the_round_trip() {
    let (doc, css) = round_trip();
    assert!(css.contains("background-color: #cccccc"), "{css}");
    assert!(
        css.contains("vertical-align: sub; font-size: 0.83"),
        "{css}"
    );
    let cap = "float: left; font-size: 2.8em; line-height: 1; margin-right: 0.1em";
    assert!(
        doc.contains(&format!("<span style=\"{cap}\">D</span>rop cap")),
        "{doc}"
    );
}

/// A font file is named after its bytes and reached under the name its styles
/// use; one no reader can open is left out with its `@font-face`.
#[test]
fn embedded_fonts_survive_the_epub_kfx_epub_round_trip() {
    let files = round_trip_files();
    let file = |ext: &str| {
        let mut found = files.iter().filter(|(name, _)| name.ends_with(ext));
        let (name, body) = found.next().expect(ext);
        assert!(found.next().is_none(), "one {ext}: {files:?}");
        (name.as_str(), body.as_str())
    };
    let (font, bytes) = file(".otf");
    assert_eq!(bytes, "OTTO\0\0\0\0");
    let font = font.strip_prefix("OEBPS/").expect("beside the sheet");
    let (_, css) = file(".css");
    assert_eq!(css.matches("@font-face").count(), 1, "{css}");
    let face = format!(
        "@font-face {{ font-family: \"Zed\"; font-weight: bold; font-style: italic; src: url(\"{font}\") }}"
    );
    assert!(css.contains(&face), "{css}");
    assert!(css.contains("font-family: Zed;"), "{css}");
    let (_, opf) = file(".opf");
    assert!(
        opf.contains(&format!("href=\"{font}\" media-type=\"font/otf\"")),
        "{opf}"
    );
    assert!(!files.iter().any(|(name, _)| name.ends_with(".ttf")));
}

/// Text in another language than what holds it says so, and no other does: KFX
/// states one on nearly every style, `zh-tw` and `zh-hant` alike.
#[test]
fn foreign_languages_survive_the_round_trip() {
    let (doc, _) = round_trip();
    let stated = ["en", "ja", "zh-hant", "zh-hant"];
    assert_eq!(spans(&doc, " lang"), stated, "{doc}");
    assert_eq!(spans(&doc, "xml:lang"), stated, "{doc}");
}

/// A table's `column_format` is the only place KFX states column proportions.
#[test]
fn column_widths_survive_the_epub_kfx_epub_round_trip() {
    let (doc, css) = round_trip();
    // `<col>` tags only — not the `<colgroup>` that wraps them.
    let col_tags: Vec<usize> = doc
        .match_indices("<col")
        .map(|(at, _)| at)
        .filter(|at| !doc[*at..].starts_with("<colgroup"))
        .collect();
    assert_eq!(col_tags.len(), 3, "one `<col>` per source column:\n{doc}");

    // The widths land either inline or in a class the sheet defines; either
    // way all three must be findable from the document.
    let mut widths: Vec<String> = Vec::new();
    for at in col_tags {
        let tag = &doc[at..at + doc[at..].find('>').expect("closed tag")];
        if let Some(inline) = tag
            .split_once("style=\"")
            .and_then(|(_, r)| r.split_once('"'))
        {
            widths.push(inline.0.to_string());
        } else if let Some(class) = tag
            .split_once("class=\"")
            .and_then(|(_, r)| r.split_once('"'))
        {
            let selector = format!(".{} {{ ", class.0);
            let rule = css
                .split_once(&selector)
                .and_then(|(_, r)| r.split_once(" }"))
                .unwrap_or_else(|| panic!("stylesheet defines {}:\n{css}", class.0));
            widths.push(rule.0.to_string());
        }
    }
    assert_eq!(widths.len(), 3, "every column states its width:\n{doc}");
    assert!(
        widths[0].contains("20%"),
        "the first column keeps its 20%, got {:?}",
        widths[0]
    );
    assert!(
        widths[1].contains("40%") && widths[2].contains("40%"),
        "the remaining columns keep their 40%, got {:?}",
        widths
    );
}
