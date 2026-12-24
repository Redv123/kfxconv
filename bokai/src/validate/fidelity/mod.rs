//! Conversion-fidelity validation: does EPUB ⇄ KFX conversion preserve the
//! source's semantics? Each check diffs one feature across an `(epub, kfx)` pair.

use std::collections::HashSet;
use std::io::{Read, Seek};

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use crate::html::{
    Origin, Stylesheet, extract_stylesheets_from_dom, hidden_elements, inline_css_imports,
    parse_dom, resolve_path,
};
use crate::util::percent_decode;

// Shared by every child module's `super::Direction` references.
pub(crate) use super::Direction;

pub mod epub_diff;
pub mod fxl;
pub mod images;
pub mod links;
pub mod metadata;
pub mod nav;
pub mod page_progression;
pub mod ruby;
pub mod text;
pub mod writing_mode;

/// Numbers each tag of a document, to find its element again in the DOM.
const TAG_NUMBER: &str = "data-bokai-tag";

/// `xhtml`, the document at `path`, without the elements its stylesheets set
/// to `display: none`. The converter drops those, and a check that counts them
/// reports a loss no reader sees.
fn visible_xhtml<R: Read + Seek>(archive: &mut ZipArchive<R>, path: &str, xhtml: &str) -> String {
    let tags = tag_ranges(xhtml);

    let mut numbered = String::with_capacity(xhtml.len() + tags.len() * 24);
    let mut copied = 0;
    for (n, tag) in tags.iter().enumerate() {
        numbered.push_str(&xhtml[copied..tag.name_end]);
        numbered.push_str(&format!(" {TAG_NUMBER}=\"{n}\""));
        copied = tag.name_end;
    }
    numbered.push_str(&xhtml[copied..]);

    let dom = parse_dom(&numbered);
    let (linked, inline) = extract_stylesheets_from_dom(&dom);
    let mut sheets: Vec<(Stylesheet, Origin)> = Vec::new();
    for href in linked {
        let css_path = resolve_path(path, &percent_decode(&href));
        if let Some(css) = read_css(archive, &css_path, &mut HashSet::new()) {
            sheets.push((Stylesheet::parse(&css), Origin::Author));
        }
    }
    for css in inline {
        sheets.push((Stylesheet::parse(&css), Origin::Author));
    }

    let mut hidden: Vec<&TagRange> = hidden_elements(&dom, &sheets)
        .into_iter()
        .filter_map(|id| tags.get(dom.get_attr(id, TAG_NUMBER)?.parse::<usize>().ok()?))
        .collect();
    hidden.sort_by_key(|tag| tag.start);

    let mut visible = String::with_capacity(xhtml.len());
    let mut copied = 0;
    for tag in hidden {
        if tag.start >= copied {
            visible.push_str(&xhtml[copied..tag.start]);
            copied = tag.end;
        }
    }
    visible.push_str(&xhtml[copied..]);
    visible
}

/// Where an element stands in its document, in bytes.
struct TagRange {
    start: usize,
    /// The end of the name in the start tag.
    name_end: usize,
    /// The end of the end tag, or of the start tag where nothing closes it.
    end: usize,
}

/// Every element of `xhtml`, in document order.
fn tag_ranges(xhtml: &str) -> Vec<TagRange> {
    let mut reader = Reader::from_str(xhtml);
    let mut tags: Vec<TagRange> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    loop {
        let event = reader.read_event();
        let end = reader.buffer_position() as usize;
        // The bytes a tag spends on its brackets, and on the slash of an empty one.
        let (tag, brackets) = match &event {
            Ok(Event::Start(tag)) => (tag, 2),
            Ok(Event::Empty(tag)) => (tag, 3),
            Ok(Event::End(_)) => {
                if let Some(n) = open.pop() {
                    tags[n].end = end;
                }
                continue;
            }
            Ok(Event::Eof) | Err(_) => return tags,
            Ok(_) => continue,
        };
        let start = end - tag.len() - brackets;
        if brackets == 2 {
            open.push(tags.len());
        }
        tags.push(TagRange {
            start,
            name_end: start + 1 + tag.name().as_ref().len(),
            end,
        });
    }
}

/// The stylesheet at `path` with its `@import`s inlined, each file once.
fn read_css<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    path: &str,
    visited: &mut HashSet<String>,
) -> Option<String> {
    if !visited.insert(path.to_string()) {
        return Some(String::new());
    }
    let mut bytes = Vec::new();
    archive.by_name(path).ok()?.read_to_end(&mut bytes).ok()?;
    let css = String::from_utf8_lossy(&bytes);
    Some(inline_css_imports(&css, path, |child| {
        read_css(archive, child, visited)
    }))
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use super::*;
    use crate::{Book, Format};

    /// What a stylesheet hides counts as no loss, and what it shows still does.
    #[test]
    fn hidden_content_is_not_a_loss_and_visible_content_is() {
        let mut png = Cursor::new(Vec::new());
        image::RgbImage::new(8, 8)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let epub = |css: &str| {
            let opf = r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="i"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>t</dc:title><dc:identifier id="i">x</dc:identifier><dc:language>ja</dc:language></metadata><manifest><item id="c" href="t/c.xhtml" media-type="application/xhtml+xml"/><item id="s" href="s/a.css" media-type="text/css"/><item id="b" href="s/b.css" media-type="text/css"/><item id="p" href="p.png" media-type="image/png"/></manifest><spine><itemref idref="c"/></spine></package>"#;
            let chapter = r##"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>c</title><link rel="stylesheet" type="text/css" href="../s/a.css"/></head>
<body><h2 class="x">QQ</h2><h2>Shown</h2><p>text <a href="#v">in</a><br/><span id="v">end</span></p>
<div class="x"><p>Q&amp;Q<br/></p><p><a href="https://example.com/q">Q</a><ruby>隠<rt>かく</rt></ruby><img src="../p.png" alt=""/></p></div><p>last</p></body></html>"##;
            let members: [(&str, &[u8]); 6] = [
                ("META-INF/container.xml", br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#),
                ("content.opf", opf.as_bytes()),
                ("t/c.xhtml", chapter.as_bytes()),
                ("s/a.css", b"@import 'b.css';"),
                ("s/b.css", css.as_bytes()),
                ("p.png", png.get_ref()),
            ];
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            for (name, bytes) in members {
                zip.start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap().into_inner()
        };
        let hiding = epub(".x { display: none }");
        let mut kfx = Cursor::new(Vec::new());
        Book::from_bytes(&hiding, Format::Epub)
            .unwrap()
            .export(Format::Kfx, &mut kfx)
            .unwrap();
        let kfx = kfx.into_inner();

        // Each check's verdict on `epub` against the KFX that lacks `.x`.
        let clean = |epub: &[u8]| {
            let dir = Direction::EpubToKfx;
            [
                (
                    "text",
                    text::validate(epub, &kfx).unwrap().is_clean_for(dir),
                ),
                ("nav", nav::validate(epub, &kfx).unwrap().is_clean()),
                (
                    "links",
                    links::validate(epub, &kfx).unwrap().is_clean_for(dir),
                ),
                (
                    "images",
                    images::validate(epub, &kfx).unwrap().dropped_count(dir) == 0,
                ),
                ("ruby", ruby::validate(epub, &kfx).unwrap().is_clean()),
            ]
        };
        assert_eq!(
            clean(&hiding).map(|c| c.1),
            [true; 5],
            "{:?}",
            clean(&hiding)
        );
        let showing = epub(".x { color: red }");
        assert_eq!(
            clean(&showing).map(|c| c.1),
            [false; 5],
            "{:?}",
            clean(&showing)
        );
    }
}
