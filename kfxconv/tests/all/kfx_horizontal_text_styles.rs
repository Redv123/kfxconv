//! Markup common in English EPUBs reaches the KFX it exports in the shape
//! Kindle Previewer's own conversion of the same EPUB gives it: definition
//! lists, superscript note markers, and back-of-book notes.

use std::collections::HashMap;
use std::io::Write;

use kfxconv::formats::kfx::ion::IonValue;
use kfxconv::formats::kfx::package::KfxPackage;
use kfxconv::{Book, Format};

/// An EPUB 3 whose spine is `chapters`, each `(file name, body)`, sharing `css`.
fn build_epub(css: &str, chapters: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("create tempdir");
    let file = std::fs::File::create(dir.path().join("book.epub")).expect("create epub");
    let mut zip = zip::ZipWriter::new(file);
    let stored: zip::write::SimpleFileOptions =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let manifest: String = chapters
        .iter()
        .enumerate()
        .map(|(i, (name, _))| {
            format!(r#"<item id="c{i}" href="{name}" media-type="application/xhtml+xml"/>"#)
        })
        .collect();
    let spine: String = (0..chapters.len())
        .map(|i| format!(r#"<itemref idref="c{i}"/>"#))
        .collect();
    let opf = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Horizontal</dc:title>
    <dc:identifier id="bookid">urn:uuid:6b2f3c4d-5e6f-4a70-8182-93a4b5c6d7e8</dc:identifier>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="css" href="style.css" media-type="text/css"/>
    {manifest}
  </manifest>
  <spine>{spine}</spine>
</package>"#
    );
    let nav = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Contents</title></head>
<body><nav epub:type="toc"><ol><li><a href="{}">Start</a></li></ol></nav></body></html>"#,
        chapters[0].0
    );
    let mut members: Vec<(String, Vec<u8>)> = vec![
        ("mimetype".into(), b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml".into(),
            br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#
                .to_vec(),
        ),
        ("OEBPS/content.opf".into(), opf.into_bytes()),
        ("OEBPS/nav.xhtml".into(), nav.into_bytes()),
        ("OEBPS/style.css".into(), css.as_bytes().to_vec()),
    ];
    for (name, body) in chapters {
        let doc = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en"><head><title>{name}</title>
<link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>{body}</body></html>"#
        );
        members.push((format!("OEBPS/{name}"), doc.into_bytes()));
    }
    for (name, bytes) in members {
        zip.start_file(name, stored).expect("start_file");
        zip.write_all(&bytes).expect("write entry");
    }
    zip.finish().expect("finish zip");
    dir
}

/// One text-bearing element of the exported storylines, in reading order.
#[derive(Debug)]
struct TextElem {
    text: String,
    /// Whether any element nested inside it carries text too.
    has_text_children: bool,
    /// Each style_event as `(covered text, link_to present, style fields)`.
    events: Vec<(String, bool, HashMap<String, String>)>,
    /// The element's own fields that hold symbols: `yj.classification`, `position`.
    fields: HashMap<String, String>,
}

struct Exported {
    pkg: KfxPackage,
    styles: HashMap<String, HashMap<String, String>>,
    content: HashMap<String, Vec<String>>,
}

impl Exported {
    fn new(css: &str, chapters: &[(&str, &str)]) -> Self {
        let dir = build_epub(css, chapters);
        let mut book = Book::open(dir.path().join("book.epub")).expect("open epub");
        let mut out = std::io::Cursor::new(Vec::new());
        book.export(Format::Kfx, &mut out).expect("export kfx");
        let pkg = KfxPackage::parse(&out.into_inner()).expect("parse kfx");
        let mut styles = HashMap::new();
        let mut content = HashMap::new();
        for e in pkg.entities() {
            let ty = pkg.symbols().resolve(e.type_id() as u64).to_string();
            let v = e.parse_ion().expect("ion");
            let v = v.unwrap_annotated();
            match ty.as_str() {
                "style" => {
                    let name = field(&pkg, v, "style_name").map(|n| sym(&pkg, n));
                    if let Some(name) = name {
                        styles.insert(name, flat_fields(&pkg, v));
                    }
                }
                "content" => {
                    let name = field(&pkg, v, "name").map(|n| sym(&pkg, n));
                    let list = field(&pkg, v, "content_list")
                        .and_then(|l| l.as_list())
                        .map(|l| {
                            l.iter()
                                .filter_map(|s| s.as_string().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    if let Some(name) = name {
                        content.insert(name, list);
                    }
                }
                _ => {}
            }
        }
        Exported {
            pkg,
            styles,
            content,
        }
    }

    fn texts(&self) -> Vec<TextElem> {
        let mut out = Vec::new();
        for e in self.pkg.entities() {
            if self.pkg.symbols().resolve(e.type_id() as u64) != "storyline" {
                continue;
            }
            let v = e.parse_ion().expect("ion");
            if let Some(list) = field(&self.pkg, v.unwrap_annotated(), "content_list") {
                for child in list.as_list().unwrap_or_default() {
                    self.walk(child, &mut out);
                }
            }
        }
        out
    }

    /// Push `v`'s text element (if any) then its descendants'; returns whether
    /// `v` or a descendant carries text.
    fn walk(&self, v: &IonValue, out: &mut Vec<TextElem>) -> bool {
        let v = v.unwrap_annotated();
        if v.as_struct().is_none() {
            return false;
        }
        let text = field(&self.pkg, v, "content").and_then(|c| {
            let name = sym(&self.pkg, field(&self.pkg, c, "name")?);
            let index = field(&self.pkg, c, "index")?.as_int()? as usize;
            self.content.get(&name)?.get(index).cloned()
        });
        let slot = out.len();
        if let Some(text) = &text {
            let mut events = Vec::new();
            for ev in field(&self.pkg, v, "style_events")
                .and_then(|l| l.as_list())
                .unwrap_or_default()
            {
                let off = field(&self.pkg, ev, "offset")
                    .and_then(|x| x.as_int())
                    .unwrap_or(0) as usize;
                let len = field(&self.pkg, ev, "length")
                    .and_then(|x| x.as_int())
                    .unwrap_or(0) as usize;
                let covered: String = text.chars().skip(off).take(len).collect();
                let style = field(&self.pkg, ev, "style")
                    .map(|s| sym(&self.pkg, s))
                    .and_then(|s| self.styles.get(&s).cloned())
                    .unwrap_or_default();
                events.push((covered, field(&self.pkg, ev, "link_to").is_some(), style));
            }
            out.push(TextElem {
                text: text.clone(),
                has_text_children: false,
                events,
                fields: flat_fields(&self.pkg, v),
            });
        }
        let mut child_text = false;
        for child in field(&self.pkg, v, "content_list")
            .and_then(|l| l.as_list())
            .unwrap_or_default()
        {
            child_text |= self.walk(child, out);
        }
        if text.is_some() {
            out[slot].has_text_children = child_text;
        }
        text.is_some() || child_text
    }
}

fn field<'a>(pkg: &KfxPackage, v: &'a IonValue, name: &str) -> Option<&'a IonValue> {
    v.unwrap_annotated()
        .as_struct()?
        .iter()
        .find(|(k, _)| pkg.symbols().resolve(*k) == name)
        .map(|(_, x)| x.unwrap_annotated())
}

fn sym(pkg: &KfxPackage, v: &IonValue) -> String {
    match v.unwrap_annotated() {
        IonValue::Symbol(s) => pkg.symbols().resolve(*s).to_string(),
        IonValue::String(s) => s.clone(),
        other => format!("{other:?}"),
    }
}

/// A struct's symbol-valued fields as `name → symbol`.
fn flat_fields(pkg: &KfxPackage, v: &IonValue) -> HashMap<String, String> {
    v.as_struct()
        .unwrap_or_default()
        .iter()
        .filter_map(|(k, x)| match x.unwrap_annotated() {
            IonValue::Symbol(s) => Some((
                pkg.symbols().resolve(*k).to_string(),
                pkg.symbols().resolve(*s).to_string(),
            )),
            _ => None,
        })
        .collect()
}

/// Each `<dt>` and `<dd>` is a text element of its own, in source order, as
/// Kindle Previewer gives them: no term nested inside the description that
/// follows it.
#[test]
fn definition_list_terms_and_descriptions_stay_in_order() {
    let ex = Exported::new(
        "dt { font-weight: bold; } dd { margin: 0 0 1em 1em; }",
        &[(
            "ch1.xhtml",
            r#"<dl><dt>Rating:</dt><dd><a href="http://example.com/teen">Teen And Up</a></dd>
<dt>Language:</dt><dd>English</dd></dl>"#,
        )],
    );
    let texts = ex.texts();
    let order: Vec<&str> = texts.iter().map(|t| t.text.as_str()).collect();
    let pos = |s: &str| {
        order
            .iter()
            .position(|t| *t == s)
            .unwrap_or_else(|| panic!("{s} missing: {order:?}"))
    };
    assert!(pos("Rating:") < pos("Teen And Up"), "{order:?}");
    assert!(pos("Teen And Up") < pos("Language:"), "{order:?}");
    assert!(pos("Language:") < pos("English"), "{order:?}");
    for t in &texts {
        assert!(
            !t.has_text_children,
            "{:?} holds nested text: {texts:?}",
            t.text
        );
    }
}

/// A link inside `<sup>` stays raised: `vertical-align` is not inherited, but
/// the link's text sits in the superscript box all the same.
#[test]
fn link_inside_sup_keeps_superscript() {
    let ex = Exported::new(
        "sup { font-size: 75%; } a { text-decoration: none; }",
        &[
            (
                "ch1.xhtml",
                r#"<p>The tide turned.<sup><a href="notes.xhtml#n1" id="r1">1</a></sup> Then it rained.<sup>2</sup></p>"#,
            ),
            (
                "notes.xhtml",
                r#"<p id="n1"><a href="ch1.xhtml#r1">1</a> A note.</p>"#,
            ),
        ],
    );
    let texts = ex.texts();
    let para = texts
        .iter()
        .find(|t| t.text.starts_with("The tide"))
        .expect("paragraph");
    for wanted in ["1", "2"] {
        let (_, _, style) = para
            .events
            .iter()
            .find(|(covered, _, _)| covered == wanted)
            .unwrap_or_else(|| panic!("no event over {wanted}: {:?}", para.events));
        assert_eq!(
            style.get("baseline_style").map(String::as_str),
            Some("superscript"),
            "marker {wanted}: {:?}",
            para.events
        );
    }
}

/// Notes the EPUB never labels, found by their links pointing at each other
/// and gathered at the back of the book, are `yj.endnote` with no `position`,
/// as Kindle Previewer classifies them.
#[test]
fn inferred_back_of_book_notes_are_endnotes() {
    let ex = Exported::new(
        "sup { font-size: 75%; }",
        &[
            (
                "ch1.xhtml",
                r#"<p>The tide turned.<sup><a href="notes.xhtml#n1" id="r1">1</a></sup></p>
<p>Then it rained.<sup><a href="notes.xhtml#n2" id="r2">2</a></sup></p>"#,
            ),
            (
                "notes.xhtml",
                r#"<h1>Notes</h1>
<p class="note" id="n1"><a href="ch1.xhtml#r1">1</a> The first note.</p>
<p class="note" id="n2"><a href="ch1.xhtml#r2">2</a> The second note.</p>"#,
            ),
        ],
    );
    let texts = ex.texts();
    let note = texts
        .iter()
        .find(|t| t.text.contains("The first note."))
        .expect("note body");
    assert_eq!(
        note.fields.get("yj.classification").map(String::as_str),
        Some("yj.endnote"),
        "{:?}",
        note.fields
    );
    assert!(!note.fields.contains_key("position"), "{:?}", note.fields);
}

/// `text-combine-upright` combines a run only in vertical text; in a
/// horizontal book Kindle Previewer drops it, so the run (`.hiv` around
/// digits and note markers in Traditional Chinese templates) keeps its plain
/// glyphs, no `text_combine` or tate-chu-yoko `writing_mode` in any style.
#[test]
fn text_combine_upright_is_dropped_in_horizontal_text() {
    let css = ".hiv { -webkit-text-combine: horizontal; text-combine-upright: all; }\n\
               .ref { font-size: smaller; vertical-align: super; }\n";
    let body = r#"<p>見圖<span class="hiv">12</span>所示<span class="ref"><span class="hiv"><a href="c2.xhtml#n1" id="r1">04</a></span></span>。</p>"#;
    let notes = r#"<p id="n1"><a href="c1.xhtml#r1">04</a> 註文。</p>"#;
    let ex = Exported::new(css, &[("c1.xhtml", body), ("c2.xhtml", notes)]);
    let combined: Vec<_> = ex
        .styles
        .iter()
        .filter(|(_, f)| f.contains_key("text_combine") || f.contains_key("character_width"))
        .collect();
    assert!(combined.is_empty(), "{combined:?}");
}

/// A run styled as its paragraph, such as the `koboSpan` a Kobo-processed
/// EPUB wraps every sentence in, takes no style_event, as in Kindle
/// Previewer's conversions; a link to its `id` still lands on it.
#[test]
fn a_run_styled_as_its_block_takes_no_style_event() {
    // `widows` is inherited, but counts the paragraph's lines, not a run's.
    let css = "p { widows: 1; }\n.koboSpan { -webkit-text-combine: inherit; }\n.em { font-style: italic; }\n";
    let body = r#"<p><span class="koboSpan" id="kobo.1.1">第一句。</span><span class="koboSpan" id="kobo.2.1">第二句<span class="em">強調</span>。</span></p>"#;
    let back = r#"<p><a href="c1.xhtml#kobo.2.1">回去</a></p>"#;
    let ex = Exported::new(css, &[("c1.xhtml", body), ("c2.xhtml", back)]);
    let texts = ex.texts();
    let para = texts
        .iter()
        .find(|t| t.text.starts_with("第一句"))
        .expect("paragraph");
    let covered: Vec<_> = para.events.iter().map(|(c, _, _)| c.as_str()).collect();
    assert_eq!(covered, ["強調"], "{:?}", para.events);
    assert!(
        para.events
            .iter()
            .all(|(_, _, st)| !st.contains_key("keep_lines_together")),
        "{:?}",
        para.events
    );
    let link = texts.iter().find(|t| t.text == "回去").expect("link");
    assert!(
        link.events.iter().any(|(_, has_link, _)| *has_link),
        "{:?}",
        link.events
    );
}

impl Exported {
    /// The `yj.classification` and `position` on the element whose text
    /// contains `needle` or on any element around it.
    fn note_fields(&self, needle: &str) -> (Option<String>, Option<String>) {
        fn walk(
            ex: &Exported,
            v: &IonValue,
            needle: &str,
            mut found: (Option<String>, Option<String>),
        ) -> Option<(Option<String>, Option<String>)> {
            let v = v.unwrap_annotated();
            v.as_struct()?;
            let fields = flat_fields(&ex.pkg, v);
            if let Some(c) = fields.get("yj.classification") {
                found.0 = Some(c.clone());
            }
            if let Some(p) = fields.get("position") {
                found.1 = Some(p.clone());
            }
            let text = field(&ex.pkg, v, "content").and_then(|c| {
                let name = sym(&ex.pkg, field(&ex.pkg, c, "name")?);
                let index = field(&ex.pkg, c, "index")?.as_int()? as usize;
                ex.content.get(&name)?.get(index).cloned()
            });
            if text.is_some_and(|t| t.contains(needle)) {
                return Some(found);
            }
            field(&ex.pkg, v, "content_list")
                .and_then(|l| l.as_list())
                .unwrap_or_default()
                .iter()
                .find_map(|c| walk(ex, c, needle, found.clone()))
        }
        for e in self.pkg.entities() {
            if self.pkg.symbols().resolve(e.type_id() as u64) != "storyline" {
                continue;
            }
            let v = e.parse_ion().expect("ion");
            if let Some(hit) = walk(self, &v, needle, (None, None)) {
                return hit;
            }
        }
        panic!("no element holds {needle:?}");
    }
}

/// Notes found by their links that sit in the same file as their references
/// are a chapter's notes, `yj.chapternote`, as Kindle Previewer classifies
/// them; only notes cited from another file are `yj.endnote`.
#[test]
fn inferred_notes_in_their_chapter_are_chapternotes() {
    let ex = Exported::new(
        "",
        &[(
            "c1.xhtml",
            r#"<p>正文<a id="footnote-1-backlink" href="c1.xhtml#footnote-1">1</a>。</p>
<div class="foot footnotes"><hr/>
<div id="footnote-1"><p class="footnote"><a href="c1.xhtml#footnote-1-backlink">1</a>譯注：同檔注文。</p></div></div>"#,
        )],
    );
    assert_eq!(
        ex.note_fields("同檔注文"),
        (Some("yj.chapternote".into()), None)
    );
}

/// An `epub:type="footnote"` note is a `footnote` placed at the page foot only
/// when its reference says `epub:type="noteref"`; cited through
/// `role="doc-noteref"` alone, as InDesign exports, Kindle Previewer finds it
/// by its links and makes it a chapter's note.
#[test]
fn a_footnote_is_a_footnote_only_through_a_noteref() {
    let body = |noteref: &str| {
        format!(
            r#"<p>正文<span id="fn-backlink"><a role="doc-noteref"{noteref} href="c1.xhtml#fn">1</a></span>。</p>
<div class="_idFootnotes"><div id="fn" class="_idFootnote" role="doc-footnote" epub:type="footnote"><p><a href="c1.xhtml#fn-backlink">註1</a>：腳注文。</p></div></div>"#
        )
    };
    let indesign = Exported::new("", &[("c1.xhtml", &body(""))]);
    assert_eq!(
        indesign.note_fields("腳注文"),
        (Some("yj.chapternote".into()), None)
    );
    let marked = Exported::new("", &[("c1.xhtml", &body(r#" epub:type="noteref""#))]);
    assert_eq!(
        marked.note_fields("腳注文"),
        (Some("footnote".into()), Some("footer".into()))
    );
}

impl Exported {
    /// The dimensioned `field` of the style named `style_name`, as
    /// `(value, unit)`.
    fn length(&self, style_name: &str, field_name: &str) -> Option<(f64, String)> {
        for e in self.pkg.entities() {
            if self.pkg.symbols().resolve(e.type_id() as u64) != "style" {
                continue;
            }
            let v = e.parse_ion().expect("ion");
            let v = v.unwrap_annotated();
            if field(&self.pkg, v, "style_name")
                .map(|n| sym(&self.pkg, n))
                .as_deref()
                != Some(style_name)
            {
                continue;
            }
            let len = field(&self.pkg, v, field_name)?;
            let value = match field(&self.pkg, len, "value")?.unwrap_annotated() {
                IonValue::Decimal(s) => s.parse().ok()?,
                IonValue::Float(f) => *f,
                IonValue::Int(i) => *i as f64,
                _ => return None,
            };
            let unit = sym(&self.pkg, field(&self.pkg, len, "unit")?);
            return Some((value, unit));
        }
        None
    }
}

/// Horizontal margins are a percentage of a 384pt page, as Kindle Previewer
/// writes them, so a quotation keeps its measure at a larger font: 1em of a
/// 16px font is 3.125%, at 1.5em 4.688%, 12pt 3.125%, 16px (7.2pt) 1.875%.
/// An indent beside a margin, or a negative one, follows into percent; a
/// positive indent alone stays in em.
#[test]
fn horizontal_margins_are_a_percentage_of_the_page() {
    let css = ".a { margin-left: 2em; margin-right: 1em; }\n\
               .b { font-size: 1.5em; margin-left: 1em; }\n\
               .c { margin-left: 12pt; margin-right: 16px; }\n\
               .d { margin-left: 1em; text-indent: -1em; }\n\
               .e { text-indent: 2em; }\n\
               .f { text-indent: 16px; }\n\
               .g { margin-left: 0.3em; text-indent: 2em; }\n";
    let body = r#"<p class="a">甲</p><p class="b">乙</p><p class="c">丙</p><p class="d">丁</p><p class="e">戊</p><p class="f">己</p><p class="g">庚</p><p>正文正文正文正文正文正文正文正文</p>"#;
    let ex = Exported::new(css, &[("c1.xhtml", body)]);
    let pct = |v: f64| Some((v, "percent".to_string()));
    let em = |v: f64| Some((v, "em".to_string()));
    assert_eq!(ex.length("a", "margin_left"), pct(6.25));
    assert_eq!(ex.length("a", "margin_right"), pct(3.125));
    assert_eq!(ex.length("b", "margin_left"), pct(4.688));
    assert_eq!(ex.length("c", "margin_left"), pct(3.125));
    assert_eq!(ex.length("c", "margin_right"), pct(1.875));
    assert_eq!(ex.length("d", "margin_left"), pct(3.125));
    assert_eq!(ex.length("d", "text_indent"), pct(-3.125));
    assert_eq!(ex.length("e", "text_indent"), em(2.0));
    assert_eq!(ex.length("f", "text_indent"), em(0.6));
    assert_eq!(ex.length("g", "margin_left"), pct(0.938));
    assert_eq!(ex.length("g", "text_indent"), pct(6.25));
}

/// The line height most of the text is set in is 1lh, `normal` body text that
/// states none included, and the others keep their ratio to it, `normal` text
/// beside a body that states its own too. A margin keeps its length.
#[test]
fn the_body_line_height_is_the_readers_own() {
    let lh = |v: f64| Some((v, "lh".to_string()));
    for (body_css, note, heading) in [
        ("", 1.25, 0.83333),
        ("body { line-height: 1.5 }", 1.0, 0.66666),
    ] {
        let css = format!(
            "{body_css} .s {{ line-height: 1.5; font-size: 0.8em }} .h {{ line-height: 1 }}
             .g {{ margin-top: 1.5em }}"
        );
        let body = r#"<p class="h">題</p><p class="s">注</p><p class="s">注</p>
            <p class="g">正文正文正文正文正文</p>"#;
        let ex = Exported::new(&css, &[("c1.xhtml", body)]);
        let stated = ex.length("s", "line_height").or(lh(1.0));
        assert_eq!(stated, lh(note), "{css}");
        assert_eq!(ex.length("h", "line_height"), lh(heading), "{css}");
        assert_eq!(ex.length("g", "margin_top"), lh(1.25), "{css}");
    }

    let css = "p { line-height: 1.5 } .w { line-height: 2 }";
    let body = r#"<h2 class="h">題</h2>散文<div class="d">塊<div class="in">内</div></div>
        <div class="w"><h3 class="k">包</h3></div>
        <p class="g">正文正文<i class="i">正文</i>正文正文正文</p>"#;
    let ex = Exported::new(css, &[("c1.xhtml", body)]);
    for (class, want) in [
        ("h", lh(0.8)),
        ("d", lh(0.8)),
        ("in", None),
        ("w", lh(1.33334)),
        ("k", None),
        ("g", lh(1.0)),
        ("i", None),
    ] {
        assert_eq!(ex.length(class, "line_height"), want, ".{class}");
    }
    let texts = ex.texts();
    let loose = texts.iter().find(|t| t.text == "散文").expect("loose text");
    assert_eq!(ex.length(&loose.fields["style"], "line_height"), lh(0.8));

    // No line goes under 0.6lh, and the margin beside it keeps its 1.5em.
    let css = "p { line-height: 3 } .h { font-size: 1em; margin-top: 1.5em }";
    let body = r#"<p>正文</p><h2 class="h">題</h2><p>正文正文正文正文</p>"#;
    let ex = Exported::new(css, &[("c1.xhtml", body)]);
    assert_eq!(ex.length("h", "line_height"), lh(0.6));
    assert_eq!(ex.length("h", "margin_top"), lh(2.08333));
}

/// An indent counts in percent under an ancestor's left margin too, the
/// body's included, and a percentage is of the containing block: inside a
/// wrapper padded 1em, 2em is 6.25% of the page but 6.452% of the wrapper,
/// as Kindle Previewer writes it for a wrapper it keeps.
#[test]
fn an_indent_under_an_indented_ancestor_is_a_percentage_of_its_container() {
    let css = "body { margin-left: 1em; }\np { text-indent: 2em; }\n";
    let body = r#"<p class="plain">甲</p><p>正文正文正文正文正文正文正文正文</p>"#;
    let ex = Exported::new(css, &[("c1.xhtml", body)]);
    assert_eq!(
        ex.length("plain", "text_indent"),
        Some((6.25, "percent".to_string()))
    );

    let css =
        "p { text-indent: 2em; }\n.pad { padding-left: 1em; }\n.right { margin-right: 2em; }\n";
    let body = r#"<div class="pad"><p class="inner">乙</p></div><div class="right"><p class="beside">丙</p></div><p>正文正文正文正文正文正文正文正文</p>"#;
    let ex = Exported::new(css, &[("c1.xhtml", body)]);
    assert_eq!(
        ex.length("pad", "padding_left"),
        Some((3.125, "percent".to_string()))
    );
    assert_eq!(
        ex.length("inner", "text_indent"),
        Some((6.452, "percent".to_string()))
    );
    // A right margin alone leaves the first line's start where it was.
    assert_eq!(
        ex.length("beside", "text_indent"),
        Some((2.0, "em".to_string()))
    );
}

/// A run that spans its whole paragraph styles the paragraph itself, as Send
/// to Kindle writes it: no style_event, its properties on the paragraph's
/// style. A run over part of the text, or one a link can reach by its `id`,
/// keeps its style_event.
#[test]
fn a_run_spanning_its_whole_block_styles_the_block() {
    let css = ".it { font-style: italic; }\n";
    let body = r#"<p><span class="it">Whole line.</span></p><p>Plain <span class="it">part</span>.</p><p><span class="it" id="t">Target line.</span></p>"#;
    let ex = Exported::new(css, &[("c1.xhtml", body)]);
    let texts = ex.texts();
    let find = |s: &str| texts.iter().find(|t| t.text == s).expect(s);

    let whole = find("Whole line.");
    assert!(whole.events.is_empty(), "{:?}", whole.events);
    let style = &ex.styles[&whole.fields["style"]];
    assert_eq!(
        style.get("font_style").map(String::as_str),
        Some("italic"),
        "{style:?}"
    );

    let part = find("Plain part.");
    let covered: Vec<_> = part.events.iter().map(|(c, _, _)| c.as_str()).collect();
    assert_eq!(covered, ["part"]);

    let target = find("Target line.");
    assert_eq!(target.events.len(), 1, "{:?}", target.events);
}
