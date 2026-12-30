//! Vertical-text CSS a Japanese EPUB carries reaches the KFX it exports, in the
//! shape Kindle Previewer's own conversion of the same EPUB gives it:
//! `text-orientation` and `text-align-last`, unprefixed or `-epub-` prefixed,
//! link colours, and blank-line spacer paragraphs.

use std::collections::BTreeSet;
use std::io::Write;

use kfxconv::formats::kfx::ion::IonValue;
use kfxconv::formats::kfx::package::KfxPackage;
use kfxconv::{Book, Format};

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
        collect_settings(&pkg, "", v.unwrap_annotated(), &mut set);
    }
    set
}

/// Each symbol or integer field of `v` as `(field, value)`, a nested struct's
/// fields named `outer.inner`.
fn collect_settings(
    pkg: &KfxPackage,
    prefix: &str,
    v: &IonValue,
    set: &mut BTreeSet<(String, String)>,
) {
    for (k, x) in v.as_struct().unwrap_or_default() {
        let field = format!("{prefix}{}", pkg.symbols().resolve(*k));
        match x {
            IonValue::Symbol(s) => {
                set.insert((field, pkg.symbols().resolve(*s).to_string()));
            }
            IonValue::Int(n) => {
                set.insert((field, n.to_string()));
            }
            IonValue::Decimal(d) => {
                set.insert((field, d.to_string()));
            }
            IonValue::Struct(_) => collect_settings(pkg, &format!("{field}."), x, set),
            _ => {}
        }
    }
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

/// Opaque blue, `#0000ff`, as KFX packs it (ARGB).
const BLUE: &str = "4278190335";

/// A link's colour is a link state, as in Kindle's own conversions: both
/// `link_unvisited_style` and `link_visited_style` carry it, the link's own
/// `text_color` is left unset, and no `underline: none` is added.
#[test]
fn link_colour_becomes_link_states() {
    let css = format!(
        "{BASE_CSS}a {{ color: inherit; text-decoration: inherit; }}\n\
         a:link, a:visited {{ color: #0000ff; }}\n"
    );
    let set = style_settings(&css, r#"<p>本文<a href="ch1.xhtml">リンク</a>。</p>"#);
    assert!(
        has(&set, "link_unvisited_style.text_color", BLUE),
        "{set:?}"
    );
    assert!(has(&set, "link_visited_style.text_color", BLUE), "{set:?}");
    assert!(!has(&set, "text_color", BLUE), "{set:?}");
    assert!(!has(&set, "underline", "none"), "{set:?}");
}

/// A link coloured as the text around it changes nothing on screen, and
/// Kindle's own conversions give it no colour at all.
#[test]
fn link_coloured_as_its_text_carries_no_colour() {
    let css = format!(
        "{BASE_CSS}.lnk {{ color: inherit; text-decoration: none; }}\n\
         .lnk:link {{ color: #000; }}\n"
    );
    let set = style_settings(
        &css,
        r#"<p>本文<a class="lnk" href="ch1.xhtml">リンク</a>。</p>"#,
    );
    let colours: Vec<_> = set
        .iter()
        .filter(|(f, _)| f.contains("text_color") || f == "underline")
        .collect();
    assert!(colours.is_empty(), "{colours:?}");
}

/// `<p><br/></p>` is a blank line, which Kindle's own conversions write as
/// block-start margin on the next paragraph (`margin_right` in vertical-rl),
/// never as a paragraph of its own. `normal` is 1.75em in a Japanese book, so
/// a line is 28/32 = 0.875lh, and 1lh, what the body is set in, is 1.75em.
#[test]
fn spacer_paragraphs_become_block_start_margin() {
    let body = r#"<p>一</p><p><br/></p><p>二</p><p><br/></p><p><br/></p><p><br/></p><p><br/></p><p>三</p>"#;
    let css = format!("{BASE_CSS}p {{ margin: 0; }}\n");
    let set = style_settings(&css, body);
    assert!(has(&set, "margin_right.unit", "lh"), "{set:?}");
    assert!(has(&set, "margin_right.value", "0.875"), "{set:?}");
    let four_lines = |(field, value): &(String, String)| {
        field == "margin_right.value" && (value.parse::<f64>().unwrap() - 3.5).abs() < 1e-4
    };
    assert!(set.iter().any(four_lines), "{set:?}");
    let tight = format!("{css}.t {{ line-height: 1.5; margin-right: 1em; }}\n");
    let set = style_settings(&tight, r#"<p>本文本文</p><p class="t">注</p>"#);
    assert!(has(&set, "line_height.value", "0.85714"), "{set:?}");
    assert!(has(&set, "margin_right.value", "0.97222"), "{set:?}");

    let dir = build_epub(&css, body);
    let mut book = Book::open(dir.path().join("book.epub")).expect("open epub");
    let mut out = std::io::Cursor::new(Vec::new());
    book.export(Format::Kfx, &mut out).expect("export kfx");
    let bytes = out.into_inner();
    let pkg = KfxPackage::parse(&bytes).expect("parse kfx");
    let texts: usize = pkg
        .entities()
        .iter()
        .filter(|e| pkg.symbols().resolve(e.type_id() as u64) == "content")
        .map(|e| {
            let v = e.parse_ion().expect("content ion");
            v.unwrap_annotated()
                .as_struct()
                .unwrap_or_default()
                .iter()
                .find(|(k, _)| pkg.symbols().resolve(*k) == "content_list")
                .and_then(|(_, l)| l.as_list().map(|l| l.len()))
                .unwrap_or(0)
        })
        .sum();
    assert_eq!(texts, 3, "only the three paragraphs with text carry text");
}
