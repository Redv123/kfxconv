//! Conversion-fidelity validation: does EPUB ⇄ KFX conversion preserve the
//! source's semantics? Each check diffs one feature across an `(epub, kfx)` pair.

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

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use super::*;
    use crate::validate::BookPair;
    use crate::{Book, Format};

    /// What a stylesheet hides counts as no loss, and what it shows still does.
    #[test]
    fn hidden_content_is_not_a_loss_and_visible_content_is() {
        let mut png = Cursor::new(Vec::new());
        image::RgbImage::new(8, 8)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let epub = |css: &str| {
            let opf = r##"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="i"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>t</dc:title><dc:identifier id="i">x</dc:identifier><dc:language>ja</dc:language><dc:creator id="a">N</dc:creator><meta refines="#a" property="file-as">N</meta></metadata><manifest><item id="c" href="t/c.xhtml" media-type="application/xhtml+xml"/><item id="s" href="s/a.css" media-type="text/css"/><item id="b" href="s/b.css" media-type="text/css"/><item id="p" href="p.png" media-type="image/png"/></manifest><spine><itemref idref="c"/></spine></package>"##;
            let chapter = r##"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>c</title><link rel="stylesheet" type="text/css" href="../s/a.css"/></head>
<body><h2 class="x">QQ</h2><h2>Shown</h2><p>text <a href="#v">in</a><br/><span id="v">end</span></p>
<div class="x"><p>Q&amp;Q<br/></p><p><a href="https://example.com/q">Q</a><ruby>隠<rt>かく</rt></ruby><img src="../p.png" alt=""/></p></div><p><a href="https://example.com/r">R</a> and <a href="https://example.com/r">R</a></p><p>last</p></body></html>"##;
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
            let pair = &BookPair::open(epub, &kfx).unwrap();
            [
                ("text", text::validate(pair).is_clean_for(dir)),
                ("nav", nav::validate(pair).is_clean()),
                ("links", links::validate(pair).is_clean_for(dir)),
                ("images", images::validate(pair).dropped_count(dir) == 0),
                ("ruby", ruby::validate(pair).is_clean()),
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

        // An author sorted by the name itself is no loss on the way back.
        let mut back = Cursor::new(Vec::new());
        Book::from_bytes(&kfx, Format::Kfx)
            .unwrap()
            .export(Format::Epub, &mut back)
            .unwrap();
        let pair = &BookPair::open(back.into_inner(), &kfx).unwrap();
        let report = metadata::validate(pair, Direction::KfxToEpub);
        assert_eq!(report.kfx_author_pronunciations, ["N"]);
        assert!(report.is_clean(), "{:?}", report.diffs);
    }
}
