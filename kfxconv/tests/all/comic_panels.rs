//! A comic's author-drawn panels, from the page's markup to its spine entry.

use kfxconv::Book;
use kfxconv::model::Format;

use super::common::build_epub;

const OPF: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Panels</dc:title>
    <dc:identifier id="id">urn:uuid:11111111-2222-3333-4444-555555555555</dc:identifier>
    <dc:language>en</dc:language>
    <meta property="dcterms:modified">2024-01-01T00:00:00Z</meta>
    <meta property="rendition:layout">pre-paginated</meta>
  </metadata>
  <manifest>
    <item id="p" href="text/p.xhtml" media-type="application/xhtml+xml"/>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="css" href="style/p.css" media-type="text/css"/>
  </manifest>
  <spine><itemref idref="p"/></spine>
</package>"#;

const NAV: &[u8] = br#"<?xml version="1.0"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>N</title></head>
<body><nav epub:type="toc"><ol><li><a href="text/p.xhtml">Page</a></li></ol></nav></body></html>"#;

const PAGE: &[u8] = br#"<?xml version="1.0"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>P</title>
<meta name="viewport" content="width=1000, height=2000"/>
<link rel="stylesheet" type="text/css" href="../style/p.css"/></head><body>
<div id="reg"><a class="app-amzn-magnify" data-app-amzn-magnify='{"targetId":"mag","ordinal":1}'></a></div>
<div id="mag"><div id="window"><img src="p.jpg" alt=""/></div></div>
</body></html>"#;

/// The panel's image is sized in px, so its width reads right only against the
/// page's own viewport.
const CSS: &[u8] = b"#reg { left: 10%; top: 20%; width: 50%; height: 25%; }
#window { left: 0%; top: 0%; width: 100%; height: 100%; }
#window img { left: -20%; top: -80%; width: 2000px; height: 8000px; }";

/// `azw3` with its EXTH 528 record, `true`, renumbered to 122: the fixed-layout
/// mark, which the AZW3 exporter does not write.
fn marked_fixed_layout(mut azw3: Vec<u8>) -> Vec<u8> {
    let record = b"\0\0\x02\x10\0\0\0\x0ctrue";
    let at = azw3
        .windows(record.len())
        .position(|w| w == record)
        .expect("an EXTH 528 record");
    azw3[at..at + 4].copy_from_slice(&122u32.to_be_bytes());
    azw3
}

#[test]
fn panels_reach_the_spine_from_epub_and_azw3() {
    let dir = build_epub(&[
        ("OEBPS/content.opf", OPF),
        ("OEBPS/nav.xhtml", NAV),
        ("OEBPS/text/p.xhtml", PAGE),
        ("OEBPS/style/p.css", CSS),
    ]);
    let mut epub = Book::open(dir.path().join("book.epub")).expect("open epub");
    let mut azw3 = std::io::Cursor::new(Vec::new());
    epub.export(Format::Azw3, &mut azw3).expect("export azw3");
    let azw3 = marked_fixed_layout(azw3.into_inner());
    let azw3 = Book::from_bytes(&azw3, Format::Azw3).expect("open azw3");

    for (format, book) in [("epub", &epub), ("azw3", &azw3)] {
        let panels: Vec<_> = book.spine().iter().flat_map(|e| &e.panels).collect();
        let [panel] = panels[..] else {
            panic!("{format}: {panels:?}");
        };
        assert_eq!(panel.ordinal, 1, "{format}");
        for (got, want) in [
            (panel.source.left, 0.1),
            (panel.source.top, 0.2),
            (panel.source.width, 0.5),
            (panel.source.height, 0.25),
            (panel.image.width, 2.0),
            (panel.image.height, 4.0),
        ] {
            assert!((got - want).abs() < 1e-4, "{format}: {panel:?}");
        }
    }
}
