//! Vertical-text CSS a Japanese EPUB carries reaches the KFX it exports, in the
//! shape Kindle Previewer's own conversion of the same EPUB gives it:
//! `text-orientation` and `text-align-last`, unprefixed or `-epub-` prefixed.

use std::collections::BTreeSet;
use std::io::Write;

use bokai::formats::kfx::ion::IonValue;
use bokai::formats::kfx::package::KfxPackage;
use bokai::{Book, Format};

fn build_epub(css: &str, body: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("create tempdir");
    let file = std::fs::File::create(dir.path().join("book.epub")).expect("create epub");
    let mut zip = zip::ZipWriter::new(file);
    let stored: zip::write::SimpleFileOptions =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let opf = r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>縦書き</dc:title>
    <dc:identifier id="bookid">urn:uuid:5a1e2b3c-4d5e-4f60-8172-839405a6b7c8</dc:identifier>
    <dc:language>ja</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="css" href="style.css" media-type="text/css"/>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine page-progression-direction="rtl"><itemref idref="ch1"/></spine>
</package>"#;
    let nav = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>目次</title></head>
<body><nav epub:type="toc"><ol><li><a href="ch1.xhtml">本文</a></li></ol></nav></body></html>"#;
    let ch1 = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="ja" class="vrtl"><head><title>本文</title>
<link rel="stylesheet" type="text/css" href="style.css"/></head>
<body class="vrtl">{body}</body></html>"#
    );
    let members: [(&str, &[u8]); 6] = [
        ("mimetype", b"application/epub+zip"),
        (
            "META-INF/container.xml",
            br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#,
        ),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/nav.xhtml", nav.as_bytes()),
        ("OEBPS/style.css", css.as_bytes()),
        ("OEBPS/ch1.xhtml", ch1.as_bytes()),
    ];
    for (name, bytes) in members {
        zip.start_file(name, stored).expect("start_file");
        zip.write_all(bytes).expect("write entry");
    }
    zip.finish().expect("finish zip");
    dir
}

/// Every `field: symbol` pair any style fragment of the exported KFX sets.
fn style_settings(css: &str, body: &str) -> BTreeSet<(String, String)> {
    let dir = build_epub(css, body);
    let mut book = Book::open(dir.path().join("book.epub")).expect("open epub");
    let mut out = std::io::Cursor::new(Vec::new());
    book.export(Format::Kfx, &mut out).expect("export kfx");
    let bytes = out.into_inner();
    let pkg = KfxPackage::parse(&bytes).expect("parse kfx");
    let mut set = BTreeSet::new();
    for e in pkg.entities() {
        if pkg.symbols().resolve(e.type_id() as u64) != "style" {
            continue;
        }
        let v = e.parse_ion().expect("style ion");
        for (k, x) in v.unwrap_annotated().as_struct().unwrap_or_default() {
            if let IonValue::Symbol(s) = x {
                set.insert((
                    pkg.symbols().resolve(*k).to_string(),
                    pkg.symbols().resolve(*s).to_string(),
                ));
            }
        }
    }
    set
}

fn has(set: &BTreeSet<(String, String)>, field: &str, value: &str) -> bool {
    set.contains(&(field.to_string(), value.to_string()))
}

const BASE_CSS: &str =
    "html.vrtl, body.vrtl { writing-mode: vertical-rl; -epub-writing-mode: vertical-rl; }\n";

#[test]
fn text_orientation_reaches_kfx() {
    let css = format!(
        "{BASE_CSS}.vrtl .upr {{ text-orientation: upright; -webkit-text-orientation: upright; -epub-text-orientation: upright; }}\n\
         .latin {{ -epub-text-orientation: sideways; }}\n"
    );
    let set = style_settings(
        &css,
        r#"<p>てゐったら大胆<span class="upr">♡</span>……</p>
<p class="latin">romamell.mk@example.com</p>"#,
    );
    assert!(has(&set, "text_orientation", "upright"), "{set:?}");
    assert!(has(&set, "text_orientation", "sideways"), "{set:?}");
}

/// `text-align: end` in a left-to-right document is `right` in Kindle's own
/// conversions, `start` is `left`; `text-align-last` keeps its logical value,
/// and drops where it names the start side a justified line ends on anyway.
#[test]
fn text_align_last_and_logical_alignment_reach_kfx() {
    let css = format!(
        "{BASE_CSS}body.vrtl {{ text-align: justify; -epub-text-align-last: left; }}\n\
         p.end {{ text-align: end; text-align-last: end; -epub-text-align-last: end; }}\n\
         div.qr {{ text-align: start; }}\n"
    );
    let set = style_settings(
        &css,
        r#"<p>本文。</p><p class="end">［了］</p><div class="qr"><p>ご感想</p></div>"#,
    );
    assert!(has(&set, "text_alignment_last", "end"), "{set:?}");
    assert!(has(&set, "text_alignment", "right"), "{set:?}");
    assert!(has(&set, "text_alignment", "left"), "{set:?}");
    assert!(!has(&set, "text_alignment", "end"), "{set:?}");
    assert!(!has(&set, "text_alignment", "start"), "{set:?}");
    assert!(!has(&set, "text_alignment_last", "left"), "{set:?}");
}
