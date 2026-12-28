//! Detects a book whose stylesheets a converter flattened into one sheet of
//! generated classes.

use std::collections::BTreeSet;
use std::io;

use selectors::parser::{Combinator, Component, Selector};

use crate::formats::epub::edit::EpubPackage;
use crate::html::BokoSelectors;
use crate::style::Stylesheet;
use crate::util::{decode_text, extract_xml_encoding};

#[derive(Debug, Clone)]
pub struct FlattenedStyles {
    pub sheets: Vec<String>,
    pub generated_classes: usize,
    pub producer: Option<String>,
}

pub fn flattened_styles(epub_bytes: &[u8]) -> io::Result<Option<FlattenedStyles>> {
    let pkg = EpubPackage::parse(epub_bytes)?;
    Ok(detect(&pkg))
}

fn detect(pkg: &EpubPackage) -> Option<FlattenedStyles> {
    let mut sheets = Vec::new();
    let mut generated = 0;
    for name in pkg.names() {
        if !name.to_ascii_lowercase().ends_with(".css") {
            continue;
        }
        let Some(bytes) = pkg.get(name) else { continue };
        let n = flat_classes(&decode_text(bytes, extract_xml_encoding(bytes)))
            .iter()
            .filter(|c| is_generated(c))
            .count();
        if n > 0 {
            sheets.push(name.to_string());
            generated += n;
        }
    }
    if sheets.is_empty() {
        return None;
    }
    sheets.sort();
    Some(FlattenedStyles {
        sheets,
        generated_classes: generated,
        producer: producer(pkg),
    })
}

fn is_generated(class: &str) -> bool {
    class
        .strip_prefix("calibre")
        .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit()))
}

fn producer(pkg: &EpubPackage) -> Option<String> {
    let opf = pkg.opf_bytes().ok()?;
    let text = decode_text(opf, extract_xml_encoding(opf));
    let mut from = 0;
    while let Some(rel) = text[from..].find("<dc:contributor") {
        let start = from + rel;
        let open_end = start + text[start..].find('>')?;
        let close = open_end + text[open_end..].find("</dc:contributor>")?;
        let tag = &text[start..=open_end];
        let body = text[open_end + 1..close].trim();
        if tag.contains("bkp") && body.to_ascii_lowercase().contains("calibre") {
            return Some(body.to_string());
        }
        from = close + 1;
    }
    None
}

#[derive(Debug, Clone, Default)]
struct Shape {
    tag: Option<String>,
    classes: Vec<String>,
    context_classes: Vec<String>,
    context_tags: Vec<String>,
}

fn decompose(selector: &Selector<BokoSelectors>) -> Option<Shape> {
    let mut iter = selector.iter();
    let mut shape = Shape::default();
    for c in &mut iter {
        match c {
            Component::Class(v) => shape.classes.push(v.0.clone()),
            Component::LocalName(n) => {
                shape.tag = Some(n.lower_name.as_ref().to_ascii_lowercase());
            }
            Component::ExplicitUniversalType => {}
            _ => return None,
        }
    }
    loop {
        match iter.next_sequence() {
            None => break,
            Some(Combinator::Descendant) | Some(Combinator::Child) => {}
            Some(_) => return None,
        }
        for c in &mut iter {
            match c {
                Component::Class(v) => shape.context_classes.push(v.0.clone()),
                Component::LocalName(n) => shape
                    .context_tags
                    .push(n.lower_name.as_ref().to_ascii_lowercase()),
                Component::ExplicitUniversalType => {}
                _ => return None,
            }
        }
    }
    Some(shape)
}

fn flat_classes(css: &str) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = BTreeSet::new();
    for rule in &Stylesheet::parse(css).rules {
        for selector in &rule.selectors {
            let Some(shape) = decompose(selector) else {
                continue;
            };
            if shape.tag.is_some()
                || shape.classes.len() != 1
                || !shape.context_classes.is_empty()
                || !shape.context_tags.is_empty()
            {
                continue;
            }
            out.insert(shape.classes[0].clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn epub(files: &[(&str, &str)]) -> Vec<u8> {
        use zip::write::SimpleFileOptions;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mimetype", stored).unwrap();
        zip.write_all(b"application/epub+zip").unwrap();
        zip.start_file("META-INF/container.xml", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
        for (name, body) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn opf(items: &[(&str, &str, &str)], spine: &[&str], contributor: &str) -> String {
        let mut s = String::from(
            r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf"><dc:identifier id="id">x</dc:identifier><dc:title>T</dc:title><dc:language>ja</dc:language>"#,
        );
        s.push_str(contributor);
        s.push_str("</metadata>\n  <manifest>\n");
        for (id, href, mt) in items {
            s.push_str(&format!(
                "    <item href=\"{href}\" id=\"{id}\" media-type=\"{mt}\"/>\n"
            ));
        }
        s.push_str("  </manifest>\n  <spine>");
        for id in spine {
            s.push_str(&format!("<itemref idref=\"{id}\"/>"));
        }
        s.push_str("</spine>\n</package>");
        s
    }

    fn reference() -> Vec<u8> {
        let title = r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" class="hltr"><head><link rel="stylesheet" type="text/css" href="styles/book.css"/></head><body class="p-titlepage"><div class="main"><div class="author gfont"><p>A</p></div></div></body></html>"#;
        let text = r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" class="vrtl"><head><link rel="stylesheet" type="text/css" href="styles/book.css"/></head><body class="p-text"><div class="main"><p class="start-1em gfont bold">B</p><p>C<span class="tcy">12</span></p></div></body></html>"#;
        epub(&[
            (
                "OEBPS/content.opf",
                &opf(
                    &[
                        ("t", "title.xhtml", "application/xhtml+xml"),
                        ("c1", "ch1.xhtml", "application/xhtml+xml"),
                        ("c2", "ch2.xhtml", "application/xhtml+xml"),
                        ("css", "styles/book.css", "text/css"),
                        ("base", "styles/base.css", "text/css"),
                    ],
                    &["t", "c1", "c2"],
                    "",
                ),
            ),
            ("OEBPS/title.xhtml", title),
            ("OEBPS/ch1.xhtml", text),
            ("OEBPS/ch2.xhtml", text),
            (
                "OEBPS/styles/book.css",
                "@charset \"UTF-8\";\n@import url(base.css);\n.p-titlepage .main { margin: 0 auto 0 auto; text-align: center; padding: 4em 1em 1.5em 1em; }\n.p-titlepage .author { margin: 1.5em 0 3em 0; padding: 1.5em 0 0 0; font-size: 0.85em; border-top: 1px solid black; }\n.p-titlepage .author p { margin: 0.5em 0 0 0; }\n",
            ),
            (
                "OEBPS/styles/base.css",
                "html, .hltr { -webkit-writing-mode: horizontal-tb; }\n.vrtl { -webkit-writing-mode: vertical-rl; }\nbody { margin: 0; padding: 0; font-size: 100%; text-align: justify; }\np { margin: 0; text-indent: 0; }\n.gfont { font-family: sans-serif-ja, sans-serif; }\n.bold { font-weight: bold; }\n.start-1em { margin-top: 1em; }\n.tcy { -webkit-text-combine: horizontal; text-combine-upright: all; }\n",
            ),
        ])
    }

    fn flattened() -> Vec<u8> {
        let title = r#"<?xml version='1.0' encoding='utf-8'?>
<html xmlns="http://www.w3.org/1999/xhtml">
<head>
  <link href="styles/stylesheet.css" rel="stylesheet" type="text/css"/>
  <link href="styles/page_styles.css" rel="stylesheet" type="text/css"/>
</head>
<body class="p-titlepage">
  <div class="main1"><div class="author"><p class="calibre2"><span>A</span></p></div></div>
</body>
</html>"#;
        let text = r#"<?xml version='1.0' encoding='utf-8'?>
<html xmlns="http://www.w3.org/1999/xhtml">
<head>
  <link href="styles/stylesheet.css" rel="stylesheet" type="text/css"/>
  <link href="styles/page_styles.css" rel="stylesheet" type="text/css"/>
</head>
<body class="p-titlepage">
  <div class="main"><p class="start-1em"><span class="calibre5">B</span></p><p class="calibre1"><span class="calibre5">C</span><span class="tcy">12</span></p></div>
</body>
</html>"#;
        let css = ".author {\n  display: block;\n  font-size: 0.85em;\n  line-height: 150%;\n  padding: 1.5em 0 0;\n  margin: 1.5em 0 3em;\n  border-top: black solid 1px;\n}\n.calibre {\n  display: block;\n  line-height: 150%;\n}\n.calibre1 {\n  display: block;\n  line-height: 150%;\n  text-indent: inherit;\n  margin: 0;\n}\n.calibre2 {\n  display: block;\n  line-height: 150%;\n  margin: 0.5em 0 0;\n}\n.calibre5 {\n  line-height: 150%;\n}\n.main {\n  display: block;\n  line-height: 150%;\n}\n.main1 {\n  display: block;\n  line-height: 1.6;\n  text-align: center;\n  padding: 4em 1em 1.5em;\n  margin: 0 auto;\n}\n.p-titlepage {\n  -webkit-writing-mode: vertical-rl;\n  display: block;\n  font-size: 100%;\n  line-height: 1.75;\n  text-align: justify;\n  writing-mode: vertical-rl;\n  margin: 0 5pt;\n}\n.start-1em {\n  display: block;\n  font-family: sans-serif-ja, sans-serif;\n  font-weight: bold;\n  line-height: 150%;\n  margin: 1em 0 0;\n}\n.tcy {\n  -webkit-text-combine: horizontal;\n  line-height: 150%;\n  text-combine-upright: all;\n}\n.pcalibre:hover {\n  color: #696969;\n}\n";
        epub(&[
            (
                "OEBPS/content.opf",
                &opf(
                    &[
                        ("t", "title.xhtml", "application/xhtml+xml"),
                        ("c1", "ch1.xhtml", "application/xhtml+xml"),
                        ("c2", "ch2.xhtml", "application/xhtml+xml"),
                        ("css", "styles/stylesheet.css", "text/css"),
                        ("page", "styles/page_styles.css", "text/css"),
                    ],
                    &["t", "c1", "c2"],
                    r#"<dc:contributor opf:role="bkp">calibre (2.56.0) [http://calibre-ebook.com]</dc:contributor>"#,
                ),
            ),
            ("OEBPS/title.xhtml", title),
            ("OEBPS/ch1.xhtml", text),
            ("OEBPS/ch2.xhtml", text),
            ("OEBPS/styles/stylesheet.css", css),
            (
                "OEBPS/styles/page_styles.css",
                "@page {\n  margin-bottom: 5pt;\n  margin-top: 5pt;\n  }\n",
            ),
        ])
    }

    #[test]
    fn detects_the_flattener_by_its_generated_classes() {
        let f = flattened_styles(&flattened()).unwrap().unwrap();
        assert_eq!(f.sheets, vec!["OEBPS/styles/stylesheet.css"]);
        assert_eq!(f.generated_classes, 4);
        assert!(f.producer.unwrap().starts_with("calibre (2.56.0)"));
        assert!(flattened_styles(&reference()).unwrap().is_none());
    }
}
