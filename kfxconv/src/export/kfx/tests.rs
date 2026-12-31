use super::*;
use crate::kfx_metrics::{CJK_POSITIONS_PER_PAGE, POSITIONS_PER_PAGE};

fn kfx_from_epub_with(identifiers: &str) -> crate::formats::kfx::loader::BookData {
    kfx_from_epub(identifiers, "", "<p>Text.</p>")
}

/// The KFX of a one-chapter Japanese EPUB: `metadata` goes into its OPF,
/// `spine` onto the `<spine>` tag, and `body` is the chapter.
fn kfx_from_epub(metadata: &str, spine: &str, body: &str) -> crate::formats::kfx::loader::BookData {
    kfx_from_epub_holding(&[], metadata, spine, body)
}

/// [`kfx_from_epub`] with `files` beside the chapter.
fn kfx_from_epub_holding(
    files: &[(&str, &[u8])],
    metadata: &str,
    spine: &str,
    body: &str,
) -> crate::formats::kfx::loader::BookData {
    let mut book = epub_holding(files, metadata, spine, body);
    let mut kfx = std::io::Cursor::new(Vec::new());
    book.export(crate::Format::Kfx, &mut kfx).unwrap();
    crate::formats::kfx::loader::load(&kfx.into_inner()).unwrap()
}

fn epub_holding(files: &[(&str, &[u8])], metadata: &str, spine: &str, body: &str) -> Book {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut put = |name: &str, body: &str| {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    };
    put("mimetype", "application/epub+zip");
    put(
        "META-INF/container.xml",
        r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    );
    put(
        "content.opf",
        &format!(
            r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="ASIN">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">{metadata}
    <dc:title>朝の献立</dc:title>
    <dc:creator>山田 花子</dc:creator>
    <dc:language>ja</dc:language>
  </metadata>
  <manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine {spine}><itemref idref="c"/></spine>
</package>"#
        ),
    );
    put(
        "c.xhtml",
        &format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>c</title></head><body>{body}</body></html>"#
        ),
    );
    for (name, data) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    let epub = zip.finish().unwrap().into_inner();
    crate::Book::from_bytes(&epub, crate::Format::Epub).unwrap()
}

/// The raw KFX of a one-chapter Japanese EPUB whose body is set in
/// `body_stack`, with `face_css` (an `@font-face` rule or nothing) and a
/// font file at `fonts/f.otf`.
fn kfx_with_body_font(face_css: &str, body_stack: &str) -> Vec<u8> {
    kfx_with_fonts(face_css, body_stack, "")
}

/// [`kfx_with_body_font`] with `extra_css` appended, for a chapter that opens
/// on a short `<h2>` before its body paragraph.
fn kfx_with_fonts(face_css: &str, body_stack: &str, extra_css: &str) -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut put = |name: &str, body: &[u8]| {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(body).unwrap();
    };
    put("mimetype", b"application/epub+zip");
    put(
        "META-INF/container.xml",
        br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    );
    put(
        "content.opf",
        br#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">x</dc:identifier>
    <dc:title>t</dc:title><dc:language>ja</dc:language>
  </metadata>
  <manifest>
    <item id="c" href="c.xhtml" media-type="application/xhtml+xml"/>
    <item id="s" href="s.css" media-type="text/css"/>
    <item id="f" href="fonts/f.otf" media-type="font/otf"/>
  </manifest>
  <spine><itemref idref="c"/></spine>
</package>"#,
    );
    put(
        "s.css",
        format!("{face_css}\nbody {{ font-family: {body_stack}; }}\n{extra_css}").as_bytes(),
    );
    put("fonts/f.otf", b"OTTO\0\0\0\0");
    put(
        "c.xhtml",
        r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>c</title><link rel="stylesheet" href="s.css"/></head><body><h2>猫</h2><p>吾輩は猫である。名前はまだ無い。</p></body></html>"#.as_bytes(),
    );
    let epub = zip.finish().unwrap().into_inner();
    let mut book = crate::Book::from_bytes(&epub, crate::Format::Epub).unwrap();
    let mut kfx = std::io::Cursor::new(Vec::new());
    book.export(crate::Format::Kfx, &mut kfx).unwrap();
    kfx.into_inner()
}

/// `document_data`'s `font_family`, if it states one.
fn document_font_family(kfx: &[u8]) -> Option<String> {
    let data = crate::formats::kfx::loader::load(kfx).unwrap();
    let (_, raw) = data.by_type[&(KfxSymbol::DocumentData as u64)]
        .iter()
        .next()?;
    let fields = raw.unwrap_annotated().as_struct()?;
    fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::FontFamily as u64)
        .and_then(|(_, v)| v.as_string())
        .map(str::to_string)
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}

/// Amazon's shape: `document_data` names the body's first family, embedded or
/// not, and the body is headed `default` in its place, so the reader's font
/// choice still applies. Read back, `default` is that family again.
#[test]
fn a_body_font_is_the_document_default_and_reads_back() {
    let face = r#"@font-face { font-family: "Embedded"; src: url("fonts/f.otf"); }"#;
    for (face_css, stack, document, body, read_back) in [
        (
            face,
            r#""Embedded", serif"#,
            "embedded",
            "default,serif",
            "embedded,serif",
        ),
        ("", "sans-serif", "sans-serif", "default", "sans-serif"),
    ] {
        let kfx = kfx_with_body_font(face_css, stack);
        assert_eq!(document_font_family(&kfx).as_deref(), Some(document));
        assert!(contains(&kfx, body), "{stack}");
        let mut book = crate::Book::from_bytes(&kfx, crate::Format::Kfx).unwrap();
        let id = book.spine()[0].id;
        let chapter = book.load_chapter(id).unwrap();
        let fonts: Vec<_> = chapter
            .iter_dfs()
            .filter_map(|n| {
                chapter
                    .styles
                    .get(chapter.node(n)?.style)?
                    .font_family
                    .clone()
            })
            .collect();
        assert!(fonts.iter().any(|f| f == read_back), "{stack}: {fonts:?}");
    }
}

#[test]
fn a_stack_headed_by_the_body_face_defers_to_the_reader_font() {
    // Send to Kindle's shape: a heading that names the body's typeface first,
    // here with it repeated, defers to `default` like the body, so the
    // reader's font choice reaches headings too.
    let kfx = kfx_with_fonts(
        r#"@font-face { font-family: "Embedded"; src: url("fonts/f.otf"); }"#,
        r#""Embedded", serif"#,
        r#"h2 { font-family: "Embedded", "Embedded", sans-serif; }"#,
    );
    assert!(contains(&kfx, "default,sans-serif"));
}

#[test]
fn a_font_a_kindle_draws_nothing_from_stays_out_of_the_book() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut put = |name: &str, data: &[u8]| {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    };
    put("mimetype", b"application/epub+zip");
    put(
        "META-INF/container.xml",
        br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    );
    put(
        "content.opf",
        br#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">urn:uuid:0c9e8b7a-6d5c-4b3a-9f8e-7d6c5b4a3f2e</dc:identifier><dc:title>Fonts</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/><item id="s" href="s.css" media-type="text/css"/><item id="f1" href="colour.ttf" media-type="font/ttf"/><item id="f2" href="outline.ttf" media-type="font/ttf"/></manifest><spine><itemref idref="c"/></spine></package>"#,
    );
    put(
        "s.css",
        b"@font-face { font-family: Colour; src: url(colour.ttf); }\n@font-face { font-family: Outline; src: url(outline.ttf); }\np { font-family: Colour, Outline; }\n",
    );
    put(
        "c.xhtml",
        br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>c</title><link rel="stylesheet" type="text/css" href="s.css"/></head><body><p>Text.</p></body></html>"#,
    );
    put("colour.ttf", &crate::font::tests::color_face(16));
    put("outline.ttf", &crate::font::tests::face_covering(&['T']));
    let epub = zip.finish().unwrap().into_inner();

    let mut book = crate::Book::from_bytes(&epub, crate::Format::Epub).unwrap();
    let mut kfx = std::io::Cursor::new(Vec::new());
    book.export(crate::Format::Kfx, &mut kfx).unwrap();
    let data = crate::formats::kfx::loader::load(&kfx.into_inner()).unwrap();

    assert_eq!(data.font_locations.len(), 1, "one bcRawFont");
    let families: Vec<&str> = data
        .by_type
        .get(&(KfxSymbol::Font as u64))
        .into_iter()
        .flat_map(|fonts| fonts.values())
        .filter_map(|font| match font {
            IonValue::Struct(fields) => fields.iter().find_map(|(id, v)| match v {
                IonValue::String(family) if *id == KfxSymbol::FontFamily as u64 => {
                    Some(family.as_str())
                }
                _ => None,
            }),
            _ => None,
        })
        .collect();
    assert_eq!(families, ["Outline"]);
}

#[test]
fn every_export_carries_the_key_a_kindle_reads_the_book_by() {
    let by_asin =
        kfx_from_epub_with(r#"<dc:identifier id="ASIN">B00EXAMPL3</dc:identifier>"#).metadata;
    let none = kfx_from_epub_with("").metadata;
    for meta in [&by_asin, &none] {
        let asin = meta.asin.as_deref().expect("an ASIN");
        assert_eq!(asin.len(), 32);
        assert_ne!(asin, "B00EXAMPL3");
        assert!(looks_like_kfx_book_id(&meta.identifier));
    }
    assert_ne!(by_asin.asin, none.asin);
}

#[test]
fn test_build_symbol_table_ion() {
    let symbols = vec!["section-1".to_string(), "section-2".to_string()];
    let ion = build_symbol_table_ion(&symbols);

    assert_eq!(&ion[..4], &[0xe0, 0x01, 0x00, 0xea]);
}

/// Decode a `build_format_capabilities_ion` result to its unannotated value.
fn decode_format_caps(ion: &[u8]) -> IonValue {
    use crate::formats::kfx::ion::IonParser;
    match IonParser::new(ion)
        .parse()
        .expect("format capabilities parse")
    {
        IonValue::Annotated(ann, inner) => {
            assert_eq!(ann, vec![KfxSymbol::FormatCapabilities as u64]);
            *inner
        }
        other => panic!("format capabilities not annotated: {other:?}"),
    }
}

#[test]
fn approximate_pages_fall_every_1850_positions_along_the_pid_axis() {
    // Two sections: a 1-position root plus 3000 characters, then a root
    // plus 2000. Pages start at pids 0, 1850, 3700 — the last inside the
    // second section's text, at offset 3700 - (3001 + 1).
    let secs = vec![
        SectionPos {
            name: "c0".into(),
            sym: 0,
            eids: vec![(10, 1), (11, 3000)],
        },
        SectionPos {
            name: "c1".into(),
            sym: 0,
            eids: vec![(20, 1), (21, 2000)],
        },
    ];
    let entries = build_approximate_page_list_entries(&secs, POSITIONS_PER_PAGE);
    let pages: Vec<(String, i64, i64)> = entries
        .iter()
        .map(|e| {
            let unit = e.unwrap_annotated().as_struct().unwrap();
            let label = get_field(unit, KfxSymbol::Representation as u64)
                .and_then(|r| get_field(r.as_struct()?, KfxSymbol::Label as u64))
                .and_then(|l| l.as_string())
                .unwrap()
                .to_string();
            let target = get_field(unit, KfxSymbol::TargetPosition as u64)
                .and_then(|t| t.as_struct())
                .unwrap();
            let int = |k: KfxSymbol| match get_field(target, k as u64) {
                Some(IonValue::Int(v)) => *v,
                other => panic!("{other:?}"),
            };
            (label, int(KfxSymbol::Id), int(KfxSymbol::Offset))
        })
        .collect();
    assert_eq!(
        pages,
        vec![
            ("1".to_string(), 10, 0),
            ("2".to_string(), 11, 1849),
            ("3".to_string(), 21, 3700 - 3002),
        ]
    );
}

#[test]
fn image_only_reflowable_books_omit_approximate_page_list() {
    let secs = vec![
        SectionPos {
            name: "c0".into(),
            sym: 0,
            eids: vec![(10, 1), (11, 1)],
        },
        SectionPos {
            name: "c1".into(),
            sym: 0,
            eids: vec![(20, 1), (21, 1)],
        },
    ];
    assert!(build_approximate_page_list_entries(&secs, POSITIONS_PER_PAGE).is_empty());
}

#[test]
fn cjk_books_take_smaller_virtual_pages() {
    assert_eq!(positions_per_page("ja"), CJK_POSITIONS_PER_PAGE);
    assert_eq!(positions_per_page("zh-TW"), CJK_POSITIONS_PER_PAGE);
    assert_eq!(positions_per_page("en"), POSITIONS_PER_PAGE);
    assert_eq!(positions_per_page(""), POSITIONS_PER_PAGE);
}

#[test]
fn format_capabilities_are_a_list_of_key_version_structs() {
    // Store books and Kindle Previewer output alike: a list of
    // {$492: key, version: n}, never a {namespace, major, minor} struct.
    let content = KfxFragment::new(KfxSymbol::Content, "content_c0", IonValue::Null);
    let caps = decode_format_caps(&build_format_capabilities_ion(&[content]));
    let list = caps.as_list().expect("format capabilities must be a list");
    assert_eq!(list.len(), 1);
    let entry = list[0].as_struct().expect("entry struct");
    assert_eq!(
        get_field(entry, KfxSymbol::Key as u64).and_then(|v| v.as_string()),
        Some("kfxgen.textBlock")
    );
    assert!(matches!(
        get_field(entry, KfxSymbol::Version as u64),
        Some(IonValue::Int(1))
    ));
}

#[test]
fn format_capabilities_skip_text_block_without_content() {
    let caps = decode_format_caps(&build_format_capabilities_ion(&[]));
    assert_eq!(caps.as_list().map(<[IonValue]>::len), Some(0));
}

#[test]
fn test_metadata_fragment_contains_reading_orders() {
    let mut ctx = ExportContext::new();
    // Register some sections
    ctx.register_section("c0");
    ctx.register_section("c1");

    let meta = crate::model::Metadata::default();
    let frag = build_metadata_fragment(&meta, &ctx);

    assert_eq!(frag.ftype, KfxSymbol::Metadata as u64);
    assert!(frag.is_nameless());

    // Extract Ion and verify structure
    if let crate::formats::kfx::fragment::FragmentData::Ion(ion) = &frag.data {
        if let IonValue::Struct(fields) = ion {
            let has_reading_orders = fields
                .iter()
                .any(|(id, _)| *id == KfxSymbol::ReadingOrders as u64);
            assert!(has_reading_orders, "metadata should contain reading_orders");
        } else {
            panic!("expected Struct");
        }
    } else {
        panic!("expected Ion data");
    }
}

#[test]
fn test_book_metadata_fragment_has_categorised_metadata() {
    // Load a real book from fixtures
    let book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
    let ctx = ExportContext::new();
    let container_id = generate_container_id("test");

    let frag = build_book_metadata_fragment(&book, &container_id, &ctx);

    assert_eq!(frag.ftype, KfxSymbol::BookMetadata as u64);
    assert!(frag.is_nameless());

    // Extract Ion and verify structure
    if let crate::formats::kfx::fragment::FragmentData::Ion(ion) = &frag.data {
        if let IonValue::Struct(fields) = ion {
            let has_categorised = fields
                .iter()
                .any(|(id, _)| *id == KfxSymbol::CategorisedMetadata as u64);
            assert!(
                has_categorised,
                "book_metadata should contain categorised_metadata"
            );

            // Get the categorised_metadata list
            let categorised = fields
                .iter()
                .find(|(id, _)| *id == KfxSymbol::CategorisedMetadata as u64)
                .map(|(_, v)| v);

            if let Some(IonValue::List(categories)) = categorised {
                // Four categories: ebook, title, audit, capability. The
                // capability list is empty and its slot is held.
                assert_eq!(categories.len(), 4, "should have 4 metadata categories");
            } else {
                panic!("categorised_metadata should be a list");
            }
        } else {
            panic!("expected Struct");
        }
    } else {
        panic!("expected Ion data");
    }

    // A store book keeps its ASIN and type where the caller asks for it; a
    // printed book's ASIN and a key kfxconv made name no Kindle book.
    let mut book = book;
    for (asin, keep, stays) in [
        ("B00KVZWVZ6", true, true),
        ("B00KVZWVZ6", false, false),
        ("4087718654", true, false),
        ("ICFSKEHXAACNNUAFJQH4LSD2MINWBVBY", true, false),
    ] {
        let mut meta = book.metadata().clone();
        meta.asin = Some(asin.to_string());
        book.set_metadata_override(meta);
        book.set_keep_store_identity(keep);
        let written = format!(
            "{:?}",
            build_book_metadata_fragment(&book, &container_id, &ctx)
        );
        // `ASIN` and `content_id`.
        let times = if stays { 2 } else { 0 };
        assert_eq!(written.matches(asin).count(), times, "{asin} {keep}");
        assert_eq!(written.contains("EBOK"), stays, "{asin} {keep}");
        assert_eq!(written.contains("PDOC"), !stays, "{asin} {keep}");
    }
}

#[test]
fn test_metadata_kv_helper() {
    let kv = metadata_kv(
        "test_key",
        &crate::formats::kfx::metadata::MetadataValue::Text("test_value".to_string()),
    );

    if let IonValue::Struct(fields) = kv {
        assert_eq!(fields.len(), 2);

        let key_field = fields.iter().find(|(id, _)| *id == KfxSymbol::Key as u64);
        let value_field = fields.iter().find(|(id, _)| *id == KfxSymbol::Value as u64);

        assert!(key_field.is_some(), "should have key field");
        assert!(value_field.is_some(), "should have value field");

        if let Some((_, IonValue::String(k))) = key_field {
            assert_eq!(k, "test_key");
        }
        if let Some((_, IonValue::String(v))) = value_field {
            assert_eq!(v, "test_value");
        }
    } else {
        panic!("expected Struct");
    }
}

#[test]
fn test_book_navigation_structure() {
    // Test that navigation has correct wrapper structure:
    // [{reading_order_name: default, nav_containers: [nav_container::{}...]}]
    let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
    let mut ctx = ExportContext::new();

    // Collect spine info first to avoid borrow issues
    let spine_info: Vec<_> = book
        .spine()
        .iter()
        .enumerate()
        .map(|(idx, entry)| {
            let section_name = format!("c{}", idx);
            let source_path = book.source_id(entry.id).unwrap_or("").to_string();
            (entry.id, section_name, source_path)
        })
        .collect();

    // Survey chapters to populate path_to_fragment
    for (chapter_id, section_name, source_path) in &spine_info {
        ctx.register_section(section_name);
        if let Ok(chapter) = book.load_chapter(*chapter_id) {
            survey_chapter(&chapter, *chapter_id, source_path, &mut ctx);
        }
    }

    let frag = build_book_navigation_fragment_with_positions(&book, &ctx, &[]);

    assert_eq!(frag.ftype, KfxSymbol::BookNavigation as u64);

    if let crate::formats::kfx::fragment::FragmentData::Ion(ion) = &frag.data {
        if let IonValue::List(reading_orders) = ion {
            assert_eq!(reading_orders.len(), 1, "should have one reading order");

            if let IonValue::Struct(fields) = &reading_orders[0] {
                let has_reading_order_name = fields
                    .iter()
                    .any(|(id, _)| *id == KfxSymbol::ReadingOrderName as u64);
                let has_nav_containers = fields
                    .iter()
                    .any(|(id, _)| *id == KfxSymbol::NavContainers as u64);

                assert!(has_reading_order_name, "should have reading_order_name");
                assert!(has_nav_containers, "should have nav_containers");
            } else {
                panic!("reading order should be a struct");
            }
        } else {
            panic!("book_navigation should be a list");
        }
    } else {
        panic!("expected Ion data");
    }
}

/// The synthesized cover TOC entry targets the cover section root — the id
/// the `cover_page` landmark uses, which the device merges with it into one
/// jumpable 表紙. A content eid gets the entry dropped on-device.
#[test]
fn cover_toc_entry_targets_section_root_matching_landmark() {
    let book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
    let first_chapter = book.spine()[0].id;
    const SECTION_ROOT: u64 = 866;

    let mut ctx = ExportContext::new();
    // Cover landmark left at the section root (as the real pipeline leaves
    // it — exempt from fix_landmark_content_ids).
    ctx.landmark_fragments.insert(
        LandmarkType::Cover,
        LandmarkTarget {
            fragment_id: SECTION_ROOT,
            offset: 0,
            label: "Cover".to_string(),
        },
    );
    ctx.chapter_fragments.insert(first_chapter, SECTION_ROOT);
    ctx.content_ids_by_chapter
        .entry(first_chapter)
        .or_default()
        .push(881);

    let entry = build_cover_toc_entry(&book, &ctx).expect("cover entry");
    let IonValue::Annotated(_, boxed) = &entry else {
        panic!("nav_unit should be annotated");
    };
    let IonValue::Struct(fields) = boxed.as_ref() else {
        panic!("expected struct");
    };
    let tp = fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::TargetPosition as u64)
        .map(|(_, v)| v)
        .expect("target_position");
    let IonValue::Struct(tp_fields) = tp else {
        panic!("target_position should be a struct");
    };
    let id = tp_fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::Id as u64)
        .and_then(|(_, v)| match v {
            IonValue::Int(n) => Some(*n),
            _ => None,
        })
        .expect("id");
    assert_eq!(
        id, SECTION_ROOT as i64,
        "cover TOC must target the section root, matching the landmark"
    );
}

/// The feature keys a content_features fragment declares.
fn feature_keys(frag: &KfxFragment) -> Vec<String> {
    let FragmentData::Ion(IonValue::Struct(fields)) = &frag.data else {
        panic!("expected Ion struct");
    };
    let Some((_, IonValue::List(items))) = fields
        .iter()
        .find(|(id, _)| *id == KfxSymbol::Features as u64)
    else {
        panic!("content_features should contain a features list");
    };
    items
        .iter()
        .filter_map(|item| {
            item.as_struct()
                .and_then(|f| get_field(f, KfxSymbol::Key as u64))
                .and_then(|v| v.as_string())
                .map(str::to_string)
        })
        .collect()
}

#[test]
fn test_content_features_fragment() {
    let ctx = ExportContext::new();
    let frag = build_content_features_fragment(&ctx, ContentFacts::default());

    assert_eq!(frag.ftype, KfxSymbol::ContentFeatures as u64);
    assert!(frag.is_nameless());
    assert_eq!(feature_keys(&frag), ["reflow-style", "CanonicalFormat"]);
}

/// A book with no images and no long section claims nothing about media.
/// `yj_hdv` covers tiled imagery this writer never emits.
#[test]
fn a_plain_book_declares_no_media_features() {
    let ctx = ExportContext::new();
    let keys = feature_keys(&build_content_features_fragment(
        &ctx,
        ContentFacts::default(),
    ));
    for claim in [
        "yj_hdv",
        "yj_jpegxr_sd",
        "yj_jpg_rst_marker_present",
        "reflow-section-size",
    ] {
        assert!(
            !keys.contains(&claim.to_string()),
            "a plain book must not declare {claim}"
        );
    }
}

/// A right-to-left book with any vertical text is a vertical document, as in
/// Kindle Previewer; any other is set the way most of its text is. A horizontal
/// document over vertical text declares `yj_mixed_writing_mode`.
#[test]
fn the_document_axis_follows_the_page_progression_then_most_of_the_text() {
    use KfxSymbol as S;
    let rtl = r#"page-progression-direction="rtl""#;
    let stated = |mode| format!(r#"<meta name="primary-writing-mode" content="{mode}"/>"#);
    let block = |mode: &str, text: &str| format!("<p style='writing-mode:{mode}'>{text}</p>");
    let [long, short] = ["本文がここに続く。", "短文"];
    let mostly_across = block("horizontal-tb", long) + &block("vertical-rl", short);
    let mostly_down = block("horizontal-tb", short) + &block("vertical-rl", long);
    let across = block("horizontal-tb", long);
    let image = "<div style='writing-mode:vertical-rl'><img src='x.png' alt=''/></div>";
    for (metadata, spine, body, mode, mixed) in [
        ("", "", &*mostly_across, S::HorizontalTb, true),
        ("", rtl, &mostly_across, S::VerticalRl, false),
        (
            &*stated("vertical-rl"),
            "",
            &mostly_across,
            S::VerticalRl,
            false,
        ),
        (
            &*stated("horizontal-lr"),
            "",
            &mostly_down,
            S::HorizontalTb,
            true,
        ),
        ("", "", &mostly_down, S::VerticalRl, false),
        ("", "", &block("vertical-lr", long), S::VerticalLr, false),
        ("", "", image, S::VerticalRl, false),
        ("", rtl, &across, S::HorizontalTb, false),
    ] {
        let data = kfx_from_epub(metadata, spine, body);
        let only = |kind: S| data.by_type[&(kind as u64)].values().next().unwrap();
        let document = only(S::DocumentData)
            .unwrap_annotated()
            .as_struct()
            .unwrap();
        let features = feature_keys(&KfxFragment::nameless(
            S::ContentFeatures,
            only(S::ContentFeatures).clone(),
        ));
        let declares = |key: &str| features.iter().any(|k| k == key);
        let what = format!("{metadata} {spine} {body}");
        assert_eq!(
            get_field(document, S::WritingMode as u64).and_then(|v| v.as_symbol()),
            Some(mode as u64),
            "{what}"
        );
        assert_eq!(declares("yj_mixed_writing_mode"), mixed, "{what}");
        assert!(declares("jp-reflow-language"), "{what}");
        assert_eq!(
            declares("jpvertical-reflow-language"),
            mixed || mode != S::HorizontalTb,
            "{what}"
        );
    }
}

#[test]
fn jpeg_xr_plates_are_declared() {
    let ctx = ExportContext::new();
    let facts = ContentFacts {
        jxr_image: true,
        ..Default::default()
    };
    assert!(
        feature_keys(&build_content_features_fragment(&ctx, facts))
            .contains(&"yj_jpegxr_sd".to_string())
    );
}

#[test]
fn restart_markers_are_declared() {
    let ctx = ExportContext::new();
    let facts = ContentFacts {
        jpeg_restart_markers: true,
        ..Default::default()
    };
    assert!(
        feature_keys(&build_content_features_fragment(&ctx, facts))
            .contains(&"yj_jpg_rst_marker_present".to_string())
    );
}

/// The declared size scales with how far the longest section overruns the
/// renderer's 65536-position bound, and is absent below it.
#[test]
fn long_sections_declare_a_scaled_reflow_section_size() {
    assert_eq!(ContentFacts::default().reflow_section_size(), None);
    for (pids, expected) in [
        (65536, None),
        (65537, Some(2)),
        (65536 + 16384, Some(3)),
        (65536 + 7 * 16384, Some(9)),
        (i64::from(u32::MAX), Some(256)), // clamped
    ] {
        let facts = ContentFacts {
            max_section_pids: pids,
            ..Default::default()
        };
        assert_eq!(facts.reflow_section_size(), expected, "at {pids} positions");
    }
}

/// The facts are read back off the finished fragments: a resource any
/// emission path adds is seen.
#[test]
fn content_facts_read_media_off_the_fragments() {
    let jxr = KfxFragment::new(
        KfxSymbol::ExternalResource,
        "e0",
        IonValue::Struct(vec![(
            KfxSymbol::Format as u64,
            IonValue::Symbol(KfxSymbol::Jxr as u64),
        )]),
    );
    // A JPEG carrying a restart marker (FF D0) after its SOI.
    let jpeg = KfxFragment::raw(
        KfxSymbol::Bcrawmedia,
        "resource/r0",
        vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0xFF, 0xD0, 0xFF, 0xD9],
    );
    let facts = ContentFacts::from_fragments(&[jxr, jpeg]);
    assert!(facts.jxr_image);
    assert!(facts.jpeg_restart_markers);

    // A font that happens to contain the same bytes is not a JPEG.
    let font = KfxFragment::raw(
        KfxSymbol::Bcrawmedia,
        "resource/f0",
        vec![0x00, 0x01, 0x00, 0x00, 0xFF, 0xD0],
    );
    assert!(!ContentFacts::from_fragments(&[font]).jpeg_restart_markers);
}

#[test]
fn direction_is_rtl_only_for_horizontal_rtl_books() {
    // Vertical-rl rtl book: the writing-mode `-rl` override carries the
    // turn and direction stays ltr, matching Amazon.
    assert_eq!(
        direction_for_progression(true, KfxSymbol::VerticalRl),
        KfxSymbol::Ltr
    );
    // Horizontal rtl book (rtl manga): no `-rl` writing mode, and direction
    // carries the turn.
    assert_eq!(
        direction_for_progression(true, KfxSymbol::HorizontalTb),
        KfxSymbol::Rtl
    );
    // Vertical-lr rtl (contradictory/Mongolian) takes direction rtl.
    assert_eq!(
        direction_for_progression(true, KfxSymbol::VerticalLr),
        KfxSymbol::Rtl
    );
    // ltr books are always ltr regardless of writing mode.
    assert_eq!(
        direction_for_progression(false, KfxSymbol::HorizontalTb),
        KfxSymbol::Ltr
    );
    assert_eq!(
        direction_for_progression(false, KfxSymbol::VerticalRl),
        KfxSymbol::Ltr
    );
}

#[test]
fn test_document_data_fragment() {
    let mut ctx = ExportContext::new();
    ctx.register_section("c0");
    ctx.register_section("c1");
    // Simulate some fragment IDs being used
    ctx.next_fragment_id();
    ctx.next_fragment_id();

    let frag = build_document_data_fragment(&ctx);

    assert_eq!(frag.ftype, KfxSymbol::DocumentData as u64);
    assert!(frag.is_nameless());

    // Extract Ion and verify structure
    if let crate::formats::kfx::fragment::FragmentData::Ion(ion) = &frag.data {
        if let IonValue::Struct(fields) = ion {
            // Check for required fields
            let field_ids: Vec<u64> = fields.iter().map(|(id, _)| *id).collect();

            assert!(
                field_ids.contains(&(KfxSymbol::Direction as u64)),
                "should have direction"
            );
            assert!(
                field_ids.contains(&(KfxSymbol::ColumnCount as u64)),
                "should have column_count"
            );
            assert!(
                field_ids.contains(&(KfxSymbol::FontSize as u64)),
                "should have font_size"
            );
            assert!(
                field_ids.contains(&(KfxSymbol::WritingMode as u64)),
                "should have writing_mode"
            );
            assert!(
                field_ids.contains(&(KfxSymbol::Selection as u64)),
                "should have selection"
            );
            assert!(
                field_ids.contains(&(KfxSymbol::MaxId as u64)),
                "should have max_id"
            );
            assert!(
                field_ids.contains(&(KfxSymbol::LineHeight as u64)),
                "should have line_height"
            );
            assert!(
                field_ids.contains(&(KfxSymbol::ReadingOrders as u64)),
                "should have reading_orders"
            );
        } else {
            panic!("expected Struct");
        }
    } else {
        panic!("expected Ion data");
    }
}

#[test]
fn test_document_data_max_id_reflects_all_fragment_ids() {
    let mut ctx = ExportContext::new();
    ctx.register_section("c0");

    // Simulate generating many fragment IDs (like content generation does)
    for _ in 0..100 {
        ctx.next_fragment_id();
    }

    let frag = build_document_data_fragment(&ctx);

    // Extract max_id from the fragment
    if let crate::formats::kfx::fragment::FragmentData::Ion(IonValue::Struct(fields)) = &frag.data {
        let max_id_field = fields.iter().find(|(id, _)| *id == KfxSymbol::MaxId as u64);

        if let Some((_, IonValue::Int(max_id))) = max_id_field {
            // max_id covers the 100 generated IDs; ExportContext starts at 866.
            assert!(
                *max_id >= 100,
                "max_id ({}) should reflect all generated fragment IDs",
                max_id
            );
        } else {
            panic!("max_id should be an integer");
        }
    } else {
        panic!("expected Ion struct data");
    }
}

#[test]
fn test_nameless_uses_null_symbol() {
    // Build a nameless fragment and serialize it
    let ctx = ExportContext::new();
    let frag = build_content_features_fragment(&ctx, ContentFacts::default());
    let entities =
        serialize_fragments(&[frag], &ctx.symbols).expect("nameless fragment serializes");

    assert_eq!(entities[0].id, KfxSymbol::Null as u32);

    // A name nobody interned is an error, not entity id `$0`.
    let unknown = KfxFragment::new(KfxSymbol::Style, "s99", IonValue::Null);
    assert!(serialize_fragments(&[unknown], &ctx.symbols).is_err());
}

#[test]
fn test_build_headings_entries_empty() {
    let ctx = ExportContext::new();
    let entries = build_headings_entries(&ctx);
    assert!(
        entries.is_empty(),
        "No headings should produce empty entries"
    );
}

#[test]
fn test_build_headings_entries_single_level() {
    use crate::formats::kfx::context::HeadingPosition;

    let mut ctx = ExportContext::new();

    // Push h2 headings at different positions
    ctx.heading_positions.push(HeadingPosition {
        level: 2,
        fragment_id: 100,
        offset: 0,
    });
    ctx.heading_positions.push(HeadingPosition {
        level: 2,
        fragment_id: 100,
        offset: 50,
    });
    ctx.heading_positions.push(HeadingPosition {
        level: 2,
        fragment_id: 101,
        offset: 0,
    });

    let entries = build_headings_entries(&ctx);

    assert_eq!(entries.len(), 1, "Should have one level group for h2");

    // Verify it's a nav_unit with h2 landmark_type
    if let IonValue::Annotated(annotations, inner) = &entries[0] {
        assert_eq!(annotations[0], KfxSymbol::NavUnit as u64);
        if let IonValue::Struct(fields) = inner.as_ref() {
            let landmark = fields
                .iter()
                .find(|(id, _)| *id == KfxSymbol::LandmarkType as u64);
            assert!(landmark.is_some(), "Should have landmark_type");
            if let Some((_, IonValue::Symbol(sym))) = landmark {
                assert_eq!(*sym, KfxSymbol::H2 as u64);
            }

            let nested = fields
                .iter()
                .find(|(id, _)| *id == KfxSymbol::Entries as u64);
            assert!(nested.is_some(), "Should have nested entries");
            if let Some((_, IonValue::List(list))) = nested {
                assert_eq!(list.len(), 3, "Should have 3 nested h2 entries");
            }
        }
    } else {
        panic!("Expected annotated nav_unit");
    }
}

#[test]
fn test_build_headings_entries_multiple_levels() {
    use crate::formats::kfx::context::HeadingPosition;

    let mut ctx = ExportContext::new();

    ctx.heading_positions.push(HeadingPosition {
        level: 1,
        fragment_id: 99,
        offset: 0,
    });
    ctx.heading_positions.push(HeadingPosition {
        level: 2,
        fragment_id: 100,
        offset: 0,
    });
    ctx.heading_positions.push(HeadingPosition {
        level: 3,
        fragment_id: 100,
        offset: 20,
    });
    ctx.heading_positions.push(HeadingPosition {
        level: 4,
        fragment_id: 101,
        offset: 0,
    });
    ctx.heading_positions.push(HeadingPosition {
        level: 3,
        fragment_id: 101,
        offset: 30,
    });

    let entries = build_headings_entries(&ctx);

    assert_eq!(entries.len(), 4, "Should have four level groups");

    // Verify ordering is by level (BTreeMap ensures h1 < h2 < h3 < h4)
    let levels: Vec<u64> = entries
        .iter()
        .filter_map(|e| {
            if let IonValue::Annotated(_, inner) = e {
                if let IonValue::Struct(fields) = inner.as_ref() {
                    fields
                        .iter()
                        .find(|(id, _)| *id == KfxSymbol::LandmarkType as u64)
                        .and_then(|(_, v)| {
                            if let IonValue::Symbol(sym) = v {
                                Some(*sym)
                            } else {
                                None
                            }
                        })
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect();

    assert_eq!(
        levels,
        vec![
            KfxSymbol::H1 as u64,
            KfxSymbol::H2 as u64,
            KfxSymbol::H3 as u64,
            KfxSymbol::H4 as u64
        ]
    );
}

#[test]
fn test_build_headings_entries_target_position() {
    use crate::formats::kfx::context::HeadingPosition;

    let mut ctx = ExportContext::new();

    ctx.heading_positions.push(HeadingPosition {
        level: 2,
        fragment_id: 12345,
        offset: 99,
    });

    let entries = build_headings_entries(&ctx);
    assert_eq!(entries.len(), 1);

    // Verify target_position has correct id and offset
    if let IonValue::Annotated(_, inner) = &entries[0]
        && let IonValue::Struct(fields) = inner.as_ref()
    {
        let target = fields
            .iter()
            .find(|(id, _)| *id == KfxSymbol::TargetPosition as u64);
        if let Some((_, IonValue::Struct(pos_fields))) = target {
            let id_field = pos_fields
                .iter()
                .find(|(id, _)| *id == KfxSymbol::Id as u64);
            let offset_field = pos_fields
                .iter()
                .find(|(id, _)| *id == KfxSymbol::Offset as u64);

            if let Some((_, IonValue::Int(id))) = id_field {
                assert_eq!(*id, 12345);
            } else {
                panic!("Expected Int id");
            }

            if let Some((_, IonValue::Int(offset))) = offset_field {
                assert_eq!(*offset, 99);
            } else {
                panic!("Expected Int offset");
            }
        }
    }
}

#[test]
fn position_maps_are_section_keyed_with_per_section_walk() {
    use crate::ChapterId;
    use crate::formats::kfx::fragment::FragmentData;

    let mut ctx = ExportContext::new();
    let c0 = ctx.register_section("c0");
    let c1 = ctx.register_section("c1");
    let chapter1 = ChapterId(1);
    let chapter2 = ChapterId(2);
    ctx.content_ids_by_chapter
        .entry(chapter1)
        .or_default()
        .extend(vec![100, 101, 102]);
    ctx.content_ids_by_chapter
        .entry(chapter2)
        .or_default()
        .extend(vec![200, 201]);
    // chapter_fragments = the section roots; no content_id_lengths ⇒ every
    // span defaults to 1.
    ctx.chapter_fragments.insert(chapter1, 90);
    ctx.chapter_fragments.insert(chapter2, 95);

    let names = vec!["c0".to_string(), "c1".to_string()];
    let secs = section_positions(&ctx, &names);

    // Each section = root (chapter_fragment) first, then its content, span 1.
    assert_eq!(secs.len(), 2);
    assert_eq!(secs[0].sym, c0);
    assert_eq!(secs[0].eids, vec![(90, 1), (100, 1), (101, 1), (102, 1)]);
    assert_eq!(secs[1].sym, c1);
    assert_eq!(secs[1].eids, vec![(95, 1), (200, 1), (201, 1)]);

    // position_id_map: section-keyed {section_name, pid, length}.
    let pidmap = build_position_id_map_fragment(&secs);
    let FragmentData::Ion(IonValue::Struct(top)) = &pidmap.data else {
        panic!("position_id_map should be a struct");
    };
    let IonValue::List(sec_entries) = top
        .iter()
        .find(|(k, _)| *k == KfxSymbol::Contains as u64)
        .map(|(_, v)| v)
        .expect("contains")
    else {
        panic!("contains should be a list");
    };
    let field = |s: &IonValue, key: KfxSymbol| -> i64 {
        let IonValue::Struct(f) = s else { panic!() };
        f.iter()
            .find(|(k, _)| *k == key as u64)
            .and_then(|(_, v)| match v {
                IonValue::Int(n) => Some(*n),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(sec_entries.len(), 2);
    // section 0: pid 0, length 4; section 1: pid 4, length 3.
    assert_eq!(field(&sec_entries[0], KfxSymbol::Pid), 0);
    assert_eq!(field(&sec_entries[0], KfxSymbol::Length), 4);
    assert_eq!(field(&sec_entries[1], KfxSymbol::Pid), 4);
    assert_eq!(field(&sec_entries[1], KfxSymbol::Length), 3);

    // section_position_id_map: one entity per section, keyed by section name.
    let spm = build_section_position_id_map_fragments(&secs);
    assert_eq!(spm.len(), 2);
    assert!(
        spm.iter()
            .all(|f| f.ftype == KfxSymbol::SectionPositionIdMap as u64)
    );
    // Section 0 walk: [0,90] [1,100] 1 1 [1,0] — each element advances by the
    // PREVIOUS span; a bare int names previous+1, a pair names an explicit eid.
    let FragmentData::Ion(IonValue::Struct(s0)) = &spm[0].data else {
        panic!("section_position_id_map should be a struct");
    };
    let IonValue::List(walk) = s0
        .iter()
        .find(|(k, _)| *k == KfxSymbol::Contains as u64)
        .map(|(_, v)| v)
        .expect("contains")
    else {
        panic!("walk should be a list");
    };
    let expect_pair = |v: &IonValue, a: i64, e: i64| {
        let IonValue::List(p) = v else {
            panic!("expected [advance, eid]")
        };
        assert_eq!(p[0].as_int(), Some(a));
        assert_eq!(p[1].as_int(), Some(e));
    };
    assert_eq!(walk.len(), 5);
    expect_pair(&walk[0], 0, 90); // root: advance 0, explicit eid
    expect_pair(&walk[1], 1, 100); // advance 1 (root span), explicit (not 91)
    assert_eq!(walk[2].as_int(), Some(1)); // 101 == 100+1 → bare advance
    assert_eq!(walk[3].as_int(), Some(1)); // 102 == 101+1 → bare advance
    expect_pair(&walk[4], 1, 0); // terminator at pid == length
}

#[test]
fn position_maps_preserve_spine_order_over_non_monotonic_fids() {
    use crate::ChapterId;
    use crate::formats::kfx::fragment::FragmentData;

    let mut ctx = ExportContext::new();
    let c0 = ctx.register_section("c0");
    let c1 = ctx.register_section("c1");
    let chapter0 = ChapterId(0);
    let chapter1 = ChapterId(1);
    // Simulate KFX→KFX preserving source EIDs where ChapterId(0) has a higher
    // fragment id than ChapterId(1).
    ctx.chapter_fragments.insert(chapter0, 500);
    ctx.chapter_fragments.insert(chapter1, 100);
    ctx.content_ids_by_chapter.insert(chapter0, vec![501]);
    ctx.content_ids_by_chapter.insert(chapter1, vec![101]);

    let names = vec!["c0".to_string(), "c1".to_string()];
    let secs = section_positions(&ctx, &names);
    assert_eq!(secs[0].sym, c0);
    assert_eq!(secs[0].eids, vec![(500, 1), (501, 1)]);
    assert_eq!(secs[1].sym, c1);
    assert_eq!(secs[1].eids, vec![(100, 1), (101, 1)]);

    let pos_map = build_position_map_fragment(&ctx, &HashMap::new());
    let FragmentData::Ion(IonValue::List(entries)) = &pos_map.data else {
        panic!("position_map should be a list");
    };
    let contains_of = |entry: &IonValue| -> Vec<i64> {
        let IonValue::Struct(fields) = entry else {
            panic!()
        };
        fields
            .iter()
            .find(|(k, _)| *k == KfxSymbol::Contains as u64)
            .and_then(|(_, v)| v.as_list())
            .unwrap()
            .iter()
            .filter_map(|i| i.as_int())
            .collect()
    };
    assert_eq!(contains_of(&entries[0]), vec![500, 501]);
    assert_eq!(contains_of(&entries[1]), vec![100, 101]);
}

/// Location boundaries walk the pid axis at a fixed character stride and resolve
/// inside a paragraph. Both fragments come off one walk, so they are parallel.
#[test]
fn location_boundaries_land_inside_the_text_and_both_maps_agree() {
    let mut ctx = ExportContext::new();
    // Two elements of 100 characters each, 100 UTF-8 bytes: one byte per
    // character, so the stride is the byte budget itself.
    ctx.record_content_length(10, 100, 100);
    ctx.record_content_length(11, 100, 100);
    assert_eq!(location_stride(&ctx), LOCATION_TEXT_BYTES as i64);

    let secs = vec![SectionPos {
        name: "c0".into(),
        sym: 900,
        eids: vec![(10, 100), (11, 100)],
    }];
    let bounds = location_boundaries(&ctx, &secs);

    // Axis is 200 long, stride 128 ⇒ boundaries at pid 0 and 128.
    assert_eq!(bounds.len(), 2);
    assert_eq!((bounds[0].pid, bounds[0].eid, bounds[0].offset), (0, 10, 0));
    assert_eq!(
        (bounds[1].pid, bounds[1].eid, bounds[1].offset),
        (128, 11, 28),
        "a boundary past the first element resolves into the second, at its own offset"
    );

    // Both fragments state the same boundaries, entry for entry.
    let locations = |f: &KfxFragment| -> Vec<IonValue> {
        let FragmentData::Ion(IonValue::List(outer)) = &f.data else {
            panic!("locations fragment should be a list");
        };
        let IonValue::Struct(fields) = &outer[0] else {
            panic!("locations entry should be a struct");
        };
        let IonValue::List(items) = fields
            .iter()
            .find(|(k, _)| *k == KfxSymbol::Locations as u64)
            .map(|(_, v)| v)
            .expect("locations")
        else {
            panic!("locations should be a list");
        };
        items.clone()
    };
    let map = build_location_map_fragment(&bounds);
    let pids = build_location_pid_map_fragment(&bounds);
    assert_eq!(map.ftype, KfxSymbol::LocationMap as u64);
    assert_eq!(pids.ftype, KfxSymbol::YjLocationPidMap as u64);
    let (m, p) = (locations(&map), locations(&pids));
    assert_eq!(m.len(), p.len(), "the two maps must be parallel");
    assert_eq!(
        p.iter().map(|v| v.as_int()).collect::<Vec<_>>(),
        vec![Some(0), Some(128)]
    );
    let IonValue::Struct(second) = &m[1] else {
        panic!("location entry should be a struct")
    };
    let field = |key: KfxSymbol| {
        second
            .iter()
            .find(|(k, _)| *k == key as u64)
            .and_then(|(_, v)| v.as_int())
    };
    assert_eq!(field(KfxSymbol::Id), Some(11));
    assert_eq!(field(KfxSymbol::Offset), Some(28));
}

/// The stride follows the script: a byte budget spent on 3-byte characters
/// buys a third as many of them, and picture pages do not stretch it.
#[test]
fn location_stride_scales_with_bytes_per_character() {
    let mut ctx = ExportContext::new();
    ctx.record_content_length(1, 300, 900); // all 3-byte characters
    let cjk = (LOCATION_TEXT_BYTES * 300).div_ceil(900) as i64;
    assert_eq!(location_stride(&ctx), cjk);
    assert_eq!(cjk, 43);

    // A hundred picture pages hold a hundred position slots and no text;
    // the stride must not move.
    for id in 100..200 {
        ctx.record_content_slot(id);
    }
    assert_eq!(location_stride(&ctx), cjk);

    // One-byte characters spend the budget one per byte.
    let mut latin = ExportContext::new();
    latin.record_content_length(1, 500, 500);
    assert_eq!(location_stride(&latin), LOCATION_TEXT_BYTES as i64);

    // A book with no text at all still yields a usable stride.
    assert_eq!(
        location_stride(&ExportContext::new()),
        LOCATION_TEXT_BYTES as i64
    );
}

#[allow(clippy::vec_init_then_push, clippy::needless_range_loop)]
mod entity_structure_tests {
    use super::*;
    use crate::formats::kfx::fragment::FragmentData;
    use crate::model::Book;

    #[test]
    fn test_entity_order_matches_reference() {
        // Build KFX from EPUB and verify entity order matches Amazon reference
        let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
        let container_id = generate_container_id("test");
        let mut ctx = ExportContext::new();

        // Collect spine info
        let spine_info: Vec<_> = book
            .spine()
            .iter()
            .enumerate()
            .map(|(idx, entry)| {
                let section_name = format!("c{}", idx);
                (entry.id, section_name)
            })
            .collect();

        // Pass 1: Survey
        for (chapter_id, section_name) in &spine_info {
            ctx.register_section(section_name);
            let source_path = book.source_id(*chapter_id).unwrap_or("").to_string();
            if let Ok(chapter) = book.load_chapter(*chapter_id) {
                survey_chapter(&chapter, *chapter_id, &source_path, &mut ctx);
            }
        }

        // Pass 2: Build fragments in correct order
        let mut fragments = Vec::new();

        fragments.push(build_content_features_fragment(
            &ctx,
            ContentFacts::default(),
        ));
        fragments.push(build_book_metadata_fragment(&book, &container_id, &ctx));
        fragments.push(build_metadata_fragment(book.metadata(), &ctx));
        fragments.push(build_document_data_fragment(&ctx));
        fragments.push(build_book_navigation_fragment_with_positions(
            &book,
            &ctx,
            &[],
        ));

        let mut section_fragments = Vec::new();
        let mut storyline_fragments = Vec::new();
        let mut content_fragments = Vec::new();

        for (chapter_id, section_name) in &spine_info {
            if let Ok(chapter) = book.load_chapter(*chapter_id) {
                let (section, storyline, content) =
                    build_chapter_entities_grouped(&chapter, *chapter_id, section_name, &mut ctx);
                section_fragments.push(section);
                storyline_fragments.push(storyline);
                if let Some(c) = content {
                    content_fragments.push(c);
                }
            }
        }

        fragments.extend(section_fragments);
        fragments.extend(storyline_fragments);
        fragments.extend(content_fragments);

        // Entity type order: content_features, book_metadata, metadata, document_data,
        // book_navigation, then grouped sections, storylines, content.

        let types: Vec<u64> = fragments.iter().map(|f| f.ftype).collect();

        assert_eq!(types[0], KfxSymbol::ContentFeatures as u64);
        assert_eq!(types[1], KfxSymbol::BookMetadata as u64);
        assert_eq!(types[2], KfxSymbol::Metadata as u64);
        assert_eq!(types[3], KfxSymbol::DocumentData as u64);
        assert_eq!(types[4], KfxSymbol::BookNavigation as u64);

        let after_header = &types[5..];
        let section_count = after_header
            .iter()
            .take_while(|&&t| t == KfxSymbol::Section as u64)
            .count();
        assert!(section_count > 0, "should have sections after header");

        let after_sections = &after_header[section_count..];
        let storyline_count = after_sections
            .iter()
            .take_while(|&&t| t == KfxSymbol::Storyline as u64)
            .count();
        assert!(storyline_count > 0, "should have storylines after sections");

        let after_storylines = &after_sections[storyline_count..];
        let content_count = after_storylines
            .iter()
            .take_while(|&&t| t == KfxSymbol::Content as u64)
            .count();
        // Content is optional (image-only chapters may not have content)
        for t in after_storylines.iter().take(content_count) {
            assert_eq!(
                *t,
                KfxSymbol::Content as u64,
                "content should follow storylines"
            );
        }

        // Verify grouping - no interleaving
        for i in 1..section_count {
            assert_eq!(
                after_header[i],
                KfxSymbol::Section as u64,
                "sections should be grouped"
            );
        }
        for i in 1..storyline_count {
            assert_eq!(
                after_sections[i],
                KfxSymbol::Storyline as u64,
                "storylines should be grouped"
            );
        }
    }

    #[test]
    fn test_chapter_entities_grouped_returns_correct_types() {
        let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
        let mut ctx = ExportContext::new();

        // Get first chapter
        let spine_entry = book.spine().first().unwrap();
        let chapter_id = spine_entry.id;
        let section_name = "c0";
        ctx.register_section(section_name);

        // Survey chapter first
        let source_path = book.source_id(chapter_id).unwrap_or("").to_string();
        if let Ok(chapter) = book.load_chapter(chapter_id) {
            survey_chapter(&chapter, chapter_id, &source_path, &mut ctx);
        }

        // Build entities
        let chapter = book.load_chapter(chapter_id).unwrap();
        let (section, storyline, content) =
            build_chapter_entities_grouped(&chapter, chapter_id, section_name, &mut ctx);

        // Verify types
        assert_eq!(section.ftype, KfxSymbol::Section as u64);
        assert_eq!(storyline.ftype, KfxSymbol::Storyline as u64);

        // Verify section has section_name and page_templates
        if let FragmentData::Ion(IonValue::Struct(fields)) = &section.data {
            let has_section_name = fields
                .iter()
                .any(|(id, _)| *id == KfxSymbol::SectionName as u64);
            let has_page_templates = fields
                .iter()
                .any(|(id, _)| *id == KfxSymbol::PageTemplates as u64);
            assert!(has_section_name, "section should have section_name");
            assert!(has_page_templates, "section should have page_templates");
        }

        // Verify storyline has story_name and content_list
        if let FragmentData::Ion(IonValue::Struct(fields)) = &storyline.data {
            let has_story_name = fields
                .iter()
                .any(|(id, _)| *id == KfxSymbol::StoryName as u64);
            let has_content_list = fields
                .iter()
                .any(|(id, _)| *id == KfxSymbol::ContentList as u64);
            assert!(has_story_name, "storyline should have story_name");
            assert!(has_content_list, "storyline should have content_list");
        }

        if let Some(content_frag) = content {
            assert_eq!(content_frag.ftype, KfxSymbol::Content as u64);
            if let FragmentData::Ion(IonValue::Struct(fields)) = &content_frag.data {
                let has_name = fields.iter().any(|(id, _)| *id == KfxSymbol::Name as u64);
                let has_content_list = fields
                    .iter()
                    .any(|(id, _)| *id == KfxSymbol::ContentList as u64);
                assert!(has_name, "content should have name");
                assert!(has_content_list, "content should have content_list");
            }
        }
    }
}

// A titlepage section takes type:text (not type:container) beside a standalone
// cover section, which needs a book whose cover image differs from its titlepage
// image. No fixture here has that pair.

mod page_background_tests {
    use super::*;
    use crate::style::{BackgroundSize, ComputedStyle};

    /// A picture `<body>` paints rides on the section's page template: the
    /// storyline walk emits the root's children, never the root. Anything else
    /// about body's box stays off it.
    #[test]
    fn body_background_becomes_a_page_style() {
        let mut chapter = Chapter::new();
        let style = ComputedStyle {
            background_image: Some("OEBPS/images/paper.jpg".to_string()),
            background_size: BackgroundSize::Cover,
            // Body's box, which must not follow the picture onto the page.
            margin_top: crate::style::Length::Px(40.0),
            ..Default::default()
        };
        let id = chapter.styles.intern(style);
        chapter.node_mut(chapter.root()).unwrap().style = id;

        let page = page_background_style(&chapter).expect("a painted body yields a page style");
        assert_eq!(
            page.background_image.as_deref(),
            Some("OEBPS/images/paper.jpg")
        );
        assert_eq!(page.background_size, BackgroundSize::Cover);
        assert_eq!(page.margin_top, ComputedStyle::default().margin_top);
    }

    #[test]
    fn an_unpainted_body_leaves_the_page_template_alone() {
        let mut chapter = Chapter::new();
        let id = chapter.styles.intern(ComputedStyle {
            margin_top: crate::style::Length::Px(40.0),
            ..Default::default()
        });
        chapter.node_mut(chapter.root()).unwrap().style = id;
        assert!(page_background_style(&chapter).is_none());
    }
}

mod resource_export_tests {
    use super::*;
    use crate::model::Book;

    #[test]
    fn test_kfx_export_includes_images() {
        let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
        let data = build_kfx_container(&mut book, &|_, _, _, _| {}).unwrap();

        // 人間失格 is a text novel with one ~32KB cover image; the full KFX is
        // ~330KB. Assert it's substantial (text + bundled image), not empty.
        assert!(
            data.len() > 200_000,
            "KFX should include text + image data, got {} bytes",
            data.len()
        );
    }

    #[test]
    fn export_with_progress_emits_phases_in_order() {
        use std::cell::RefCell;
        let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
        let phases = RefCell::new(Vec::<String>::new());
        let mut sink = Vec::new();
        KfxExporter::new()
            .export_with_progress(
                &mut book,
                &mut std::io::Cursor::new(&mut sink),
                &|phase, cur, total, _label| {
                    // First sighting of each phase, in emission order. Counts must be sane.
                    assert!(cur >= 1 && cur <= total, "{phase}: {cur}/{total}");
                    let mut p = phases.borrow_mut();
                    if p.last().map(String::as_str) != Some(phase) {
                        p.push(phase.to_string());
                    }
                },
            )
            .unwrap();
        let seen = phases.into_inner();
        // The pipeline runs survey → chapters → images → finalize; the fixture
        // has a cover, and all four fire.
        let order = ["survey", "chapters", "images", "finalize"];
        let idxs: Vec<usize> = order
            .iter()
            .map(|p| {
                seen.iter()
                    .position(|s| s == p)
                    .unwrap_or_else(|| panic!("missing phase {p}; saw {seen:?}"))
            })
            .collect();
        assert!(
            idxs.windows(2).all(|w| w[0] < w[1]),
            "phases out of order: {seen:?}"
        );
        assert!(!sink.is_empty(), "should have written KFX bytes");
    }

    /// A picture is known by its bytes where its name does not tell.
    #[test]
    fn every_picture_a_page_shows_is_bundled_whatever_its_name() {
        let encoded = |format| {
            let mut out = std::io::Cursor::new(Vec::new());
            ::image::DynamicImage::new_rgb8(8, 8)
                .write_to(&mut out, format)
                .unwrap();
            out.into_inner()
        };
        let png = encoded(::image::ImageFormat::Png);
        let bmp = encoded(::image::ImageFormat::Bmp);
        let jpeg = crate::image::jpeg::encode_as_jpeg(&::image::DynamicImage::new_rgb8(8, 8));
        let jpeg = jpeg.unwrap();
        let files: [(&str, &[u8]); 6] = [
            ("a.png", &png),
            ("b.bmp", &bmp),
            ("c.jfif", &jpeg),
            ("d.jpe", &jpeg),
            ("e", &png),
            ("f.dat", b"not a picture"),
        ];
        let body: String = files
            .iter()
            .map(|(name, _)| format!("<p>Text.</p><p><img src='{name}'/></p>"))
            .collect();
        let book = kfx_from_epub_holding(&files, "", "", &body);
        assert_eq!(book.raw_media.len(), 5);
    }

    /// A page takes the fixed-layout route as its picture alone, so a page with
    /// text beside the picture keeps the book off it.
    #[test]
    fn a_fixed_layout_page_with_text_keeps_its_text() {
        let picture = crate::image::jpeg::encode_as_jpeg(&::image::DynamicImage::new_rgb8(8, 8));
        let files: [(&str, &[u8]); 1] = [("a.jpg", &picture.unwrap())];
        let fixed = r#"<meta property="rendition:layout">pre-paginated</meta>"#;
        for (body, pictures_only) in [
            ("<div><img src='a.jpg'/></div>", true),
            ("<div><img src='a.jpg'/></div><p>Colophon</p>", false),
        ] {
            let mut book = epub_holding(&files, fixed, "", body);
            assert_eq!(
                is_fixed_layout_image_book(&mut book),
                pictures_only,
                "{body}"
            );
        }
    }

    /// Under an image limit every picture fits the screen, whatever the book's
    /// layout, and what states a picture's size states its new one.
    #[test]
    fn an_image_limit_shrinks_every_picture_and_the_size_stated_of_it() {
        let limit = crate::ImageLimit {
            width: 100,
            height: 160,
        };
        let photo =
            ::image::DynamicImage::ImageRgb8(::image::ImageBuffer::from_fn(300, 400, |x, y| {
                ::image::Rgb([(x * y % 251) as u8, (y / 2) as u8, (x / 2) as u8])
            }));
        let mut png = std::io::Cursor::new(Vec::new());
        photo.write_to(&mut png, ::image::ImageFormat::Png).unwrap();
        let png = png.into_inner();
        let jpeg = crate::image::jpeg::encode_as_jpeg(&photo).unwrap();
        let mut jxr = std::io::Cursor::new(Vec::new());
        let files: [(&str, &[u8]); 2] = [("a.png", &png), ("b.jpg", &jpeg)];
        let reflowable = "<p>Text.</p><p><img src='a.png'/></p><p><img src='b.jpg'/></p>";
        epub_holding(&files, "", "", reflowable)
            .export(crate::Format::Kfx, &mut jxr)
            .unwrap();
        let fixed = r#"<meta property="rendition:layout">pre-paginated</meta>"#;
        for (name, pictures, mut book) in [
            (
                "a cover",
                1,
                Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap(),
            ),
            ("reflowable", 2, epub_holding(&files, "", "", reflowable)),
            (
                "fixed layout",
                1,
                epub_holding(&files, fixed, "", "<img src='a.png'/>"),
            ),
            (
                "stored JPEG-XR",
                2,
                Book::from_bytes(jxr.get_ref(), crate::Format::Kfx).unwrap(),
            ),
        ] {
            book.set_image_limit(Some(limit));
            let fits = |bytes: &[u8]| {
                let (w, h) = crate::util::extract_image_dimensions(bytes).unwrap();
                assert!(w <= 100 && h <= 160, "{name}: {w}x{h}");
                (w as i64, h as i64)
            };

            let mut azw3 = std::io::Cursor::new(Vec::new());
            book.export(crate::Format::Azw3, &mut azw3).unwrap();
            let mut azw3 = Book::from_bytes(azw3.get_ref(), crate::Format::Azw3).unwrap();
            let records: Vec<_> = azw3.list_assets().to_vec();
            let mut shrunk = 0;
            for path in &records {
                let data = azw3.load_asset(path).unwrap();
                if crate::image::ImageFormat::sniff(&data).is_some() {
                    fits(&data);
                    shrunk += 1;
                }
            }
            assert!(shrunk >= pictures, "{name}: {shrunk} pictures in the AZW3");

            let written = book.image_bytes().1;
            let mut coarse = std::io::Cursor::new(Vec::new());
            book.set_image_quality(30);
            book.export(crate::Format::Azw3, &mut coarse).unwrap();
            assert!(book.image_bytes().1 - written < written, "{name}: quality");
            let mut coarse = std::io::Cursor::new(Vec::new());
            book.export(crate::Format::Kfx, &mut coarse).unwrap();
            book.set_image_quality(85);

            let mut kfx = std::io::Cursor::new(Vec::new());
            book.export(crate::Format::Kfx, &mut kfx).unwrap();
            assert!(
                coarse.get_ref().len() < kfx.get_ref().len(),
                "{name}: quality"
            );
            let kfx = crate::formats::kfx::loader::load(kfx.get_ref()).unwrap();
            let int = |fields: &[(u64, IonValue)], key: KfxSymbol| {
                fields.iter().find_map(|(k, v)| match v {
                    IonValue::Int(n) if *k == key as u64 => Some(*n),
                    _ => None,
                })
            };
            let mut sizes = Vec::new();
            for resource in kfx.by_type[&(KfxSymbol::ExternalResource as u64)].values() {
                let IonValue::Struct(fields) = resource else {
                    panic!("{name}: {resource:?}");
                };
                let location = fields.iter().find_map(|(k, v)| match v {
                    IonValue::String(s) if *k == KfxSymbol::Location as u64 => Some(s),
                    _ => None,
                });
                // A fixed-layout page's thumbnail has a size of its own.
                if location.unwrap().ends_with("thumb") {
                    continue;
                }
                let size = fits(&kfx.raw_media[location.unwrap()]);
                assert_eq!(
                    int(fields, KfxSymbol::ResourceWidth),
                    Some(size.0),
                    "{name}"
                );
                assert_eq!(
                    int(fields, KfxSymbol::ResourceHeight),
                    Some(size.1),
                    "{name}"
                );
                sizes.push(size);
            }
            assert!(sizes.len() >= pictures, "{name}: {sizes:?}");
            // A page made for one picture is that picture's size.
            for section in kfx.by_type[&(KfxSymbol::Section as u64)].values() {
                let IonValue::Struct(fields) = section else {
                    continue;
                };
                for (_, templates) in fields {
                    let IonValue::List(templates) = templates else {
                        continue;
                    };
                    for template in templates {
                        if let IonValue::Struct(t) = template
                            && let Some(w) = int(t, KfxSymbol::FixedWidth)
                        {
                            let page = (w, int(t, KfxSymbol::FixedHeight).unwrap());
                            assert!(sizes.contains(&page), "{name}: {page:?} of {sizes:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn test_kfx_cover_jpeg_interiors_jxr() {
        // EPUB→KFX re-encodes interior raster plates as grayscale JXR and keeps
        // the COVER as JPEG — Amazon's own shape, and what the Kindle
        // library-gallery / sleep-screen thumbnailer reads.
        let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
        let kfx = build_kfx_container(&mut book, &|_, _, _, _| {}).unwrap();
        let loaded = crate::formats::kfx::loader::load(&kfx).expect("load own kfx");
        let is_jxr = |v: &Vec<u8>| v.len() >= 3 && v[0] == 0x49 && v[1] == 0x49 && v[2] == 0xBC;
        let is_jpeg = |v: &Vec<u8>| v.len() >= 3 && v[0] == 0xFF && v[1] == 0xD8 && v[2] == 0xFF;
        // 人間失格 is a text novel — its one image is the cover, which stays JPEG.
        assert!(
            loaded.raw_media.values().filter(|v| is_jpeg(v)).count() >= 1,
            "cover should stay JPEG for the thumbnailer"
        );
        assert_eq!(
            loaded.raw_media.values().filter(|v| is_jxr(v)).count(),
            0,
            "a cover-only book has no JXR interiors"
        );

        // And the interior-plate path really emits JXR (II-BC magic).
        let img: ::image::GrayImage =
            ::image::ImageBuffer::from_fn(32, 32, |x, _| ::image::Luma([(x * 8) as u8]));
        let img = ::image::DynamicImage::ImageLuma8(img);
        for (name, format) in [
            ("a.png", ::image::ImageFormat::Png),
            ("a.bmp", ::image::ImageFormat::Bmp),
            ("a.webp", ::image::ImageFormat::WebP),
        ] {
            let mut source = std::io::Cursor::new(Vec::new());
            img.write_to(&mut source, format).unwrap();
            // A block image's width comes from the source's dims.
            assert_eq!(
                crate::util::extract_image_dimensions(source.get_ref()),
                Some((32, 32)),
                "{name}"
            );
            let jxr = encode_jxr_asset(source.get_ref(), crate::jxr::ColorMode::Grayscale)
                .expect("interior plate → JXR");
            assert_eq!(&jxr[0..3], &[0x49, 0x49, 0xBC], "{name} must become JXR");
            // The plate's fixed-layout page is sized from these dims; if unreadable
            // the plate letterboxes (margins). Must round-trip through the IFD.
            assert_eq!(
                crate::util::extract_image_dimensions(&jxr),
                Some((32, 32)),
                "JXR plate dimensions must be readable for full-bleed page sizing"
            );
        }
    }

    /// §13.3. A cover arrives as JPEG-XR whenever its source is a KFX plate,
    /// which the importer passes through undecoded. `crate::image` carries no
    /// JPEG-XR decoder; the library tile draws JPEG alone.
    #[test]
    fn a_jpeg_xr_cover_is_transcoded_for_the_library_tile() {
        let gray: ::image::GrayImage =
            ::image::ImageBuffer::from_fn(32, 32, |x, _| ::image::Luma([(x * 8) as u8]));
        let mut png = std::io::Cursor::new(Vec::new());
        ::image::DynamicImage::ImageLuma8(gray)
            .write_to(&mut png, ::image::ImageFormat::Png)
            .unwrap();
        let jxr =
            encode_jxr_asset(png.get_ref(), crate::jxr::ColorMode::Grayscale).expect("plate → JXR");

        let cover = cover_jpeg_for_kfx(&jxr, crate::jxr::ColorMode::Color, "ja")
            .expect("a JPEG-XR cover transcodes");
        assert_eq!(
            crate::image::ImageFormat::sniff(&cover),
            Some(crate::image::ImageFormat::Jpeg)
        );
        assert_eq!(
            crate::util::extract_image_dimensions(&cover),
            Some((32, 32))
        );
    }

    #[test]
    fn encode_jxr_asset_honors_color_mode() {
        use crate::jxr::ColorMode;
        // A genuinely-colorful plate, distinct R/G/B against the auto-gray path
        let rgb: ::image::RgbImage = ::image::ImageBuffer::from_fn(32, 32, |x, y| {
            ::image::Rgb([(x * 8) as u8, (y * 8) as u8, ((x + y) * 4) as u8])
        });
        let mut png = std::io::Cursor::new(Vec::new());
        ::image::DynamicImage::ImageRgb8(rgb)
            .write_to(&mut png, ::image::ImageFormat::Png)
            .unwrap();
        let dec = |bytes: &[u8]| -> (String, usize) {
            let c = crate::jxr::decode::container::parse(bytes).unwrap();
            let n = crate::jxr::decode::decoder::Decoder::new(c.image_data)
                .decode()
                .unwrap()
                .num_components;
            (c.pixel_format_uuid, n)
        };
        // Grayscale mode → 8bppGray (1 component).
        let g = encode_jxr_asset(png.get_ref(), ColorMode::Grayscale).unwrap();
        assert_eq!(&g[0..3], &[0x49, 0x49, 0xBC]);
        let (g_uuid, g_nc) = dec(&g);
        assert_eq!(g_nc, 1, "grayscale mode → 1 component");
        assert!(
            g_uuid.ends_with("dc908"),
            "grayscale → 8bppGray UUID, got {g_uuid}"
        );
        // Color mode → 24bppRGB (3 components).
        let c = encode_jxr_asset(png.get_ref(), ColorMode::Color).unwrap();
        assert_eq!(&c[0..3], &[0x49, 0x49, 0xBC]);
        let (c_uuid, c_nc) = dec(&c);
        assert_eq!(c_nc, 3, "color mode → 3 components");
        assert!(
            c_uuid.ends_with("dc90d"),
            "color → 24bppRGB UUID, got {c_uuid}"
        );
    }

    /// Decode a grayscale JXR plate into (width, height, luma bytes).
    fn decode_gray_jxr(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let c = crate::jxr::decode::container::parse(bytes).unwrap();
        let d = crate::jxr::decode::decoder::Decoder::new(c.image_data)
            .decode()
            .unwrap();
        let buf = d.to_pixel_buffer().unwrap();
        assert_eq!(buf.channels, 1, "expected a single luma plane");
        (d.width, d.height, buf.data)
    }

    #[test]
    fn transparent_raster_flattens_white_in_jxr() {
        // 32×32 RGBA PNG: an opaque black 8×8 square top-left, the rest fully
        // transparent black. Without alpha flattening `to_luma8` maps the
        // transparent region to luma 0 and the plate renders as a black slab.
        let rgba: ::image::RgbaImage = ::image::ImageBuffer::from_fn(32, 32, |x, y| {
            if x < 8 && y < 8 {
                ::image::Rgba([0, 0, 0, 255])
            } else {
                ::image::Rgba([0, 0, 0, 0])
            }
        });
        let mut png = std::io::Cursor::new(Vec::new());
        ::image::DynamicImage::ImageRgba8(rgba)
            .write_to(&mut png, ::image::ImageFormat::Png)
            .unwrap();
        let out = encode_jxr_asset(png.get_ref(), crate::jxr::ColorMode::Grayscale).unwrap();
        let (w, _h, luma) = decode_gray_jxr(&out);
        let px = |x: u32, y: u32| luma[(y * w + x) as usize];
        // Sample away from the square's edge (JXR is lossy; avoid ringing).
        assert!(
            px(24, 24) >= 240,
            "transparent background must flatten to white, got {}",
            px(24, 24)
        );
        assert!(
            px(2, 2) <= 15,
            "opaque content stays black, got {}",
            px(2, 2)
        );
    }

    #[test]
    fn a_jpeg_loses_its_chroma_without_touching_its_luma() {
        use crate::jxr::ColorMode;
        use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
        // Sizes off the MCU grid, over every way a page's luma is laid out.
        let (w, h) = (75u32, 53u32);
        let pixels = |color: bool| -> Vec<u8> {
            (0..w * h)
                .flat_map(|i| {
                    let (x, y) = (i % w, i / w);
                    let v = (x * x * 7 + y * 31 + (x * y) % 61) as u8;
                    if color {
                        [v, 255 - v, (y * 4) as u8]
                    } else {
                        [v; 3]
                    }
                })
                .collect()
        };
        let encode = |color: bool, sampling, restart, progressive| {
            let mut out = Vec::new();
            let mut e = Encoder::new(&mut out, 85);
            e.set_sampling_factor(sampling);
            e.set_progressive(progressive);
            if restart {
                e.set_restart_interval(3);
            }
            e.encode(&pixels(color), w as u16, h as u16, ColorType::Rgb)
                .unwrap();
            out
        };
        // The luma plane as stored, ahead of any conversion to RGB.
        let luma = |jpeg: &[u8]| {
            use ::image::ImageDecoder;
            let d = ::image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(jpeg)).unwrap();
            let gray = d.color_type() == ::image::ColorType::L8;
            (gray, ::image::load_from_memory(jpeg).unwrap().to_rgb8())
        };
        use SamplingFactor::{F_1_1, F_2_1, F_2_2};
        for (sampling, restart) in [(F_1_1, false), (F_2_1, true), (F_2_2, false), (F_2_2, true)] {
            let gray = encode(false, sampling, restart, false);
            let color = encode(true, sampling, restart, false);

            let out = encode_asset_for_kfx(&gray, ColorMode::Color, "ja");
            assert!(out.len() < gray.len());
            let ((one, got), (_, want)) = (luma(&out), luma(&gray));
            assert!(one, "a neutral page is stored as one component");
            assert_eq!(got, want, "every sample decodes as before");

            let kept = encode_asset_for_kfx(&color, ColorMode::Color, "ja");
            assert_eq!(luma(&kept), luma(&color), "a color page keeps its color");

            for out in [
                encode_asset_for_kfx(&color, ColorMode::Grayscale, "ja"),
                cover_jpeg_for_kfx(&color, ColorMode::Grayscale, "ja").unwrap(),
            ] {
                let ((one, got), (_, rgb)) = (luma(&out), luma(&color));
                assert!(one, "grayscale mode drops the color");
                // Luma of the decoded RGB, off by what clamping and rounding cost.
                let mean = got
                    .pixels()
                    .zip(rgb.pixels())
                    .map(|(g, p)| {
                        let y = 0.299 * f32::from(p[0])
                            + 0.587 * f32::from(p[1])
                            + 0.114 * f32::from(p[2]);
                        (y - f32::from(g[0])).abs()
                    })
                    .sum::<f32>()
                    / (w * h) as f32;
                assert!(mean < 3.0, "gray is the page's luma, off by {mean}");
            }
        }
        // Progressive scans are out of the transcoder's reach: a neutral one
        // stands, grayscale mode re-encodes.
        let progressive = encode(true, F_1_1, false, true);
        assert!(!luma(&encode_asset_for_kfx(&progressive, ColorMode::Color, "ja")).0);
        assert!(
            luma(&encode_asset_for_kfx(
                &progressive,
                ColorMode::Grayscale,
                "ja"
            ))
            .0
        );
        // A truncated scan is carried over as it came.
        let cut = &encode(false, F_2_2, false, false)[..900];
        assert_eq!(
            encode_asset_for_kfx(cut, ColorMode::Color, "ja"),
            crate::image::jpeg::sanitize_for_kfx(cut).unwrap_or(cut.to_vec())
        );
    }

    #[cfg(feature = "svg")]
    #[test]
    fn svg_asset_rasterizes_to_jxr_plate() {
        // 20×10 CSS px SVG, left half black on a transparent background.
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10" viewBox="0 0 20 10"><rect x="0" y="0" width="10" height="10" fill="black"/></svg>"#;
        let out = encode_asset_for_kfx(svg, crate::jxr::ColorMode::Grayscale, "ja");
        assert_eq!(
            &out[0..3],
            &[0x49, 0x49, 0xBC],
            "svg must become a JXR plate, not raw XML labeled jpg"
        );
        // 4× supersample of the intrinsic CSS size, dims readable from the IFD.
        assert_eq!(crate::util::extract_image_dimensions(&out), Some((80, 40)));
        let (w, _h, luma) = decode_gray_jxr(&out);
        let px = |x: u32, y: u32| luma[(y * w + x) as usize];
        assert!(
            px(20, 20) <= 15,
            "painted rect is black, got {}",
            px(20, 20)
        );
        assert!(
            px(60, 20) >= 240,
            "transparent background flattens to white, got {}",
            px(60, 20)
        );
    }

    #[cfg(not(feature = "svg"))]
    #[test]
    fn svg_asset_is_refused_without_a_rasterizer() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"></svg>"#;
        let err = reject_unrasterizable_svg("art.svg", svg).expect_err("svg must be refused");
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        reject_unrasterizable_svg("photo.jpg", &[0xFF, 0xD8, 0xFF]).expect("a JPEG still passes");
    }

    #[cfg(feature = "svg")]
    #[test]
    fn svg_cover_rasterizes_to_jpeg() {
        // 20×10 CSS px SVG, left half black on a transparent background.
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10" viewBox="0 0 20 10"><rect x="0" y="0" width="10" height="10" fill="black"/></svg>"#;
        let out =
            cover_jpeg_for_kfx(svg, crate::jxr::ColorMode::Color, "ja").expect("svg cover encodes");
        assert_eq!(
            &out[0..3],
            &[0xFF, 0xD8, 0xFF],
            "cover must become a JPEG, not raw XML the device cannot render"
        );
        assert_eq!(crate::util::extract_image_dimensions(&out), Some((80, 40)));
    }

    #[test]
    fn test_kfx_asset_roundtrip() {
        // Export EPUB to KFX
        let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
        let kfx_data = build_kfx_container(&mut book, &|_, _, _, _| {}).unwrap();

        // Write to temp file and re-open
        let temp_path = std::env::temp_dir().join("test_roundtrip.kfx");
        std::fs::write(&temp_path, &kfx_data).unwrap();

        let mut reimported = Book::open(&temp_path).unwrap();
        let assets: Vec<_> = reimported.list_assets().to_vec();

        // Load all assets and verify total size
        let total_size: usize = assets
            .iter()
            .filter_map(|a| reimported.load_asset(a).ok())
            .map(|d| d.len())
            .sum();

        std::fs::remove_file(&temp_path).ok();

        // 人間失格 has a single ~32KB cover image; it must survive the roundtrip.
        assert!(
            total_size > 30_000,
            "Expected the cover image (~32KB) among KFX assets, got {} bytes",
            total_size
        );
    }
}

mod anchor_resolution_tests {
    use super::*;
    use crate::model::Book;

    #[test]
    fn test_cross_file_anchor_resolution_flow() {
        // Full anchor resolution on 人間失格.epub, whose TOC links enter the body
        let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();

        // Step 1: Resolve all links using centralized resolver
        let resolved = book.resolve_links().unwrap();

        assert!(!resolved.is_empty(), "Should have resolved some links");

        // Check for some broken links (external links won't resolve)
        let broken_count = resolved.broken_links().len();
        eprintln!("Resolved {} links, {} broken", resolved.len(), broken_count);
    }

    #[test]
    fn test_anchor_symbol_reuse() {
        // Anchor symbols agree between link_to and anchor creation
        let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();

        let mut ctx = ExportContext::new();

        // Collect spine info
        let spine_info: Vec<_> = book
            .spine()
            .iter()
            .enumerate()
            .map(|(idx, entry)| {
                let section_name = format!("c{}", idx);
                (entry.id, section_name)
            })
            .collect();

        // Step 1: Resolve links
        let resolved = book.resolve_links().unwrap();

        // Step 2: Register link targets from ResolvedLinks
        register_link_targets(&mut book, &spine_info, &resolved, &mut ctx).unwrap();

        // Step 3: Verify that href lookups return the same symbol as GlobalNodeId lookups
        for (source, target) in resolved.iter() {
            if let AnchorTarget::Internal(gid) = target {
                // Get the href for this link
                if let Ok(chapter) = book.load_chapter(source.chapter)
                    && let Some(href) = chapter.semantics.href(source.node)
                {
                    let href_symbol = ctx.anchor_registry.get_href_symbol(href);
                    let node_symbol = ctx.anchor_registry.get_symbol(*gid);

                    assert_eq!(
                        href_symbol, node_symbol,
                        "href '{}' and GlobalNodeId {:?} should have same symbol",
                        href, gid
                    );

                    // Only need to verify one link
                    return;
                }
            }
        }

        // Reaching here means no internal link was found
        panic!("Should have found at least one internal link to verify");
    }

    #[test]
    fn test_anchor_entities_created_in_full_export() {
        // Test that anchor entities are actually created during full export
        let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
        let kfx_data = build_kfx_container(&mut book, &|_, _, _, _| {}).unwrap();

        // Parse the KFX container to find anchor entities
        use crate::formats::kfx::container::{
            parse_container_header, parse_container_info, parse_index_table,
        };

        // 1. Parse header to get container_info location
        let header = parse_container_header(&kfx_data).expect("Failed to parse header");

        // 2. Parse container_info to get index table location
        let ci_start = header.container_info_offset;
        let ci_end = ci_start + header.container_info_length;
        let container_info = parse_container_info(&kfx_data[ci_start..ci_end])
            .expect("Failed to parse container info");

        // 3. Parse the index table
        let (idx_offset, idx_len) = container_info.index.expect("No index table");
        let index = parse_index_table(
            &kfx_data[idx_offset..idx_offset + idx_len],
            header.header_len,
        );

        // Find anchor entities (type 266 = $266 = Anchor)
        let anchor_count = index.iter().filter(|e| e.type_id == 266).count();

        // 人間失格 has no endnotes; its internal links are the 7 TOC targets
        // (はしがき, 第一〜第三の手記, 一, 二, あとがき) → 7 anchor entities.
        assert!(
            anchor_count >= 7,
            "Expected anchor entities for the TOC targets, got {}",
            anchor_count
        );
    }
}
