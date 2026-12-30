//! The text a stylesheet's `content` generates, in each format an EPUB
//! converts to.

use std::io::{Cursor, Read, Write};

use kfxconv::formats::kfx::package::KfxPackage;
use kfxconv::{Book, Format};

const CHAPTER: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>c</title>
<link rel="stylesheet" type="text/css" href="style.css"/></head>
<body><p class="n">body text</p><p class="d">rop cap</p></body></html>"#;

const CSS: &str = r#".n::before { content: "NOTE " } .n::after { content: "!" }
.d::before { content: "D"; float: left; font-size: 3em }"#;

fn book() -> Vec<u8> {
    let members = [
        ("mimetype", "application/epub+zip"),
        (
            "META-INF/container.xml",
            r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        ),
        (
            "content.opf",
            r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="i"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>t</dc:title><dc:identifier id="i">x</dc:identifier><dc:language>en</dc:language></metadata><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/><item id="s" href="style.css" media-type="text/css"/></manifest><spine><itemref idref="c"/></spine></package>"#,
        ),
        ("c.xhtml", CHAPTER),
        ("style.css", CSS),
    ];
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in members {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn export(format: Format) -> Vec<u8> {
    let mut book = Book::from_bytes(&book(), Format::Epub).expect("open epub");
    let mut out = Cursor::new(Vec::new());
    book.export(format, &mut out).expect("export");
    out.into_inner()
}

/// Kindle Previewer sets generated text between two U+200B, a drop cap
/// excepted.
#[test]
fn kfx_holds_generated_text_between_zero_width_spaces() {
    let pkg = KfxPackage::parse(&export(Format::Kfx)).expect("parse kfx");
    let content: String = pkg
        .entities()
        .iter()
        .filter(|e| pkg.symbols().resolve(e.type_id() as u64) == "content")
        .map(|e| format!("{:?}", e.parse_ion().expect("ion")))
        .collect();
    let zwsp = '\u{200B}'.escape_debug();
    assert!(
        content.contains(&format!("\"{zwsp}NOTE {zwsp}body text{zwsp}!{zwsp}\"")),
        "{content}"
    );
    assert!(content.contains("\"Drop cap\""), "{content}");
}

#[test]
fn markdown_holds_generated_text_alone() {
    let text = String::from_utf8(export(Format::Markdown)).unwrap();
    assert!(text.contains("NOTE body text!"), "{text}");
}

/// The default EPUB keeps the source document and its stylesheet, which
/// generates the text there.
#[test]
fn epub_keeps_the_document_and_leaves_the_text_to_its_stylesheet() {
    let mut zip = zip::ZipArchive::new(Cursor::new(export(Format::Epub))).unwrap();
    let mut all = String::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let name = file.name().unwrap();
        if name.ends_with("html") || name.ends_with(".css") {
            file.read_to_string(&mut all).unwrap();
        }
    }
    assert!(all.contains(r#"<p class="n">body text</p>"#), "{all}");
    assert_eq!(all.matches("NOTE ").count(), 1, "{all}");
    assert!(all.contains(r#"content: "NOTE ""#), "{all}");
}
