//! The grapheme clusters of a book's body text that nothing draws.

use std::collections::HashMap;
use std::io;
use std::ops::Range;

use super::edit::{EpubPackage, Member, MemberRole, Tok, member_text, members, tokens};

/// One grapheme cluster of a book's text: how often it occurs and the content
/// documents it occurs in, in spine order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextCluster {
    pub text: String,
    pub count: usize,
    pub documents: Vec<String>,
}

/// Elements whose text is not body text, or which a `span` cannot enter.
const NOT_BODY_TEXT: &[&str] = &["head", "script", "style", "svg", "math", "textarea"];

/// The grapheme clusters of the spine's body text that `drawn` rejects and no face the book
/// ships covers (only faces `face_draws` accepts), in order of first appearance. Character
/// references count as their characters; attribute values and `NOT_BODY_TEXT` do not.
pub fn uncovered_clusters(
    pkg: &EpubPackage,
    drawn: impl Fn(&str) -> bool,
    face_draws: impl Fn(&crate::font::Face) -> bool,
) -> io::Result<Vec<TextCluster>> {
    let all = members(pkg)?;
    let fonts: Vec<&[u8]> = all
        .iter()
        .filter(|m| m.role == MemberRole::Font)
        .filter_map(|m| pkg.get(&m.path))
        .collect();
    let faces: Vec<crate::font::Face> = fonts
        .iter()
        .flat_map(|data| {
            (0..crate::font::Face::count(data))
                .filter_map(move |i| crate::font::Face::parse(data, i))
        })
        .filter(|face| face_draws(face))
        .collect();
    let mut verdicts: HashMap<String, bool> = HashMap::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<TextCluster> = Vec::new();
    for doc in content_documents(&all) {
        let text = member_text(pkg, &doc)?;
        for_each_cluster(&text, |cluster, _| {
            let uncovered = match verdicts.get(cluster) {
                Some(&uncovered) => uncovered,
                None => {
                    let uncovered =
                        !drawn(cluster) && !faces.iter().any(|f| f.covers_cluster(cluster));
                    verdicts.insert(cluster.to_string(), uncovered);
                    uncovered
                }
            };
            if !uncovered {
                return;
            }
            match seen.get(cluster) {
                Some(&i) => {
                    out[i].count += 1;
                    if out[i].documents.last() != Some(&doc) {
                        out[i].documents.push(doc.clone());
                    }
                }
                None => {
                    seen.insert(cluster.to_string(), out.len());
                    out.push(TextCluster {
                        text: cluster.to_string(),
                        count: 1,
                        documents: vec![doc.clone()],
                    });
                }
            }
        });
    }
    Ok(out)
}

/// The spine's XHTML documents, in reading order.
fn content_documents(all: &[Member]) -> Vec<String> {
    let mut docs: Vec<(usize, &str)> = all
        .iter()
        .filter(|m| matches!(m.role, MemberRole::Text | MemberRole::Nav))
        .filter_map(|m| m.spine_index.map(|i| (i, m.path.as_str())))
        .collect();
    docs.sort_unstable();
    docs.into_iter().map(|(_, p)| p.to_string()).collect()
}

/// Calls `f` with each grapheme cluster of an XHTML document's body text and
/// the byte range of `text` it was read from.
fn for_each_cluster(text: &str, mut f: impl FnMut(&str, Range<usize>)) {
    use unicode_segmentation::UnicodeSegmentation;
    let mut outside = 0usize;
    for tok in tokens(text) {
        match tok {
            Tok::Tag {
                name,
                closing,
                self_closing,
                ..
            } => {
                let local = name.rsplit(':').next().unwrap_or(&name);
                if !self_closing && NOT_BODY_TEXT.contains(&local) {
                    outside = if closing {
                        outside.saturating_sub(1)
                    } else {
                        outside + 1
                    };
                }
            }
            Tok::Text { start, end } if outside == 0 => {
                let (resolved, origin) = resolve_references(&text[start..end]);
                for (at, cluster) in resolved.grapheme_indices(true) {
                    let first = origin[at].start;
                    let last = origin[at + cluster.len() - 1].end;
                    f(cluster, start + first..start + last);
                }
            }
            Tok::Text { .. } => {}
        }
    }
}

/// The text of a run of raw XHTML text: character references resolved, and
/// comments, processing instructions, CDATA sections and declarations left
/// out. Beside it, for each byte, the range of `raw` it was read from.
fn resolve_references(raw: &str) -> (String, Vec<Range<usize>>) {
    let mut text = String::with_capacity(raw.len());
    let mut origin = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let rest = &raw[i..];
        if rest.starts_with('<') {
            let skip = if rest.starts_with("<!--") {
                rest.find("-->").map(|e| e + 3)
            } else if rest.starts_with("<![CDATA[") {
                rest.find("]]>").map(|e| e + 3)
            } else if rest.starts_with("<?") {
                rest.find("?>").map(|e| e + 2)
            } else {
                rest.find('>').map(|e| e + 1)
            };
            i += skip.unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with('&')
            && let Some(semi) = rest[1..].find(';').filter(|n| *n <= 32)
            && let Some(value) = super::parser::resolve_entity(&rest[1..1 + semi])
        {
            let unit = i..i + semi + 2;
            origin.extend(std::iter::repeat_n(unit, value.len()));
            text.push_str(&value);
            i += semi + 2;
            continue;
        }
        let Some(c) = rest.chars().next() else {
            break;
        };
        origin.extend(std::iter::repeat_n(i..i + c.len_utf8(), c.len_utf8()));
        text.push(c);
        i += c.len_utf8();
    }
    (text, origin)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::edit::tests::package_from;
    use super::*;

    const GLYPH_DOC: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>😀 a</title><link href=\"../styles/main.css\" rel=\"stylesheet\" type=\"text/css\"/></head><body><p class=\"x\" title=\"😀\">Hi 😀😀 and &#x1F600; then 👋🏽 or 👋.</p><p>\u{1121C}b<!-- 😀 --></p><script>var s = \"😀\";</script><svg xmlns=\"http://www.w3.org/2000/svg\"><text>😀</text></svg></body></html>";

    pub(crate) fn glyph_book() -> EpubPackage {
        package_from(&[
            (
                "OEBPS/content.opf",
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"uid\">\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:identifier id=\"uid\">urn:uuid:7b1c3a52-5f0e-4a36-9b7e-2f4c1d9e8a10</dc:identifier><dc:title>Glyphs</dc:title><dc:language>en</dc:language><meta property=\"dcterms:modified\">2026-01-01T00:00:00Z</meta></metadata>\n  <manifest>\n    <item href=\"nav.xhtml\" id=\"nav\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n    <item href=\"text/a.xhtml\" id=\"a\" media-type=\"application/xhtml+xml\" properties=\"svg scripted\"/>\n    <item href=\"text/b.xhtml\" id=\"b\" media-type=\"application/xhtml+xml\"/>\n    <item href=\"styles/main.css\" id=\"css\" media-type=\"text/css\"/>\n  </manifest>\n  <spine>\n    <itemref idref=\"a\"/>\n    <itemref idref=\"b\"/>\n  </spine>\n</package>\n",
            ),
            (
                "OEBPS/nav.xhtml",
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>Contents</title></head><body><nav epub:type=\"toc\"><ol><li><a href=\"text/a.xhtml\">A</a></li><li><a href=\"text/b.xhtml\">B</a></li></ol></nav></body></html>",
            ),
            ("OEBPS/text/a.xhtml", GLYPH_DOC),
            (
                "OEBPS/text/b.xhtml",
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>b</title></head><body><p>plain</p></body></html>",
            ),
            ("OEBPS/styles/main.css", "p { margin: 0 }\n"),
        ])
    }

    /// Add a font covering `chars` to a [`glyph_book`], file and manifest item.
    pub(crate) fn ship_font(pkg: &mut EpubPackage, chars: &[char]) {
        pkg.set(
            "OEBPS/fonts/k.ttf",
            crate::font::tests::face_covering(chars),
        );
        let opf = member_text(pkg, "OEBPS/content.opf").unwrap().replace(
            "</manifest>",
            "<item href=\"fonts/k.ttf\" id=\"k\" media-type=\"font/ttf\"/></manifest>",
        );
        pkg.replace("OEBPS/content.opf", opf.into_bytes());
    }

    fn ascii_only(cluster: &str) -> bool {
        cluster.is_ascii()
    }

    fn any_face(_: &crate::font::Face) -> bool {
        true
    }

    #[test]
    fn uncovered_clusters_read_body_text_only() {
        let pkg = glyph_book();
        let found = uncovered_clusters(&pkg, ascii_only, any_face).unwrap();
        let summary: Vec<(&str, usize)> =
            found.iter().map(|c| (c.text.as_str(), c.count)).collect();
        assert_eq!(
            summary,
            vec![("😀", 3), ("👋🏽", 1), ("👋", 1), ("\u{1121C}", 1)]
        );
        assert_eq!(found[0].documents, vec!["OEBPS/text/a.xhtml".to_string()]);
    }

    #[test]
    fn a_face_the_book_ships_covers_its_characters() {
        let mut pkg = glyph_book();
        ship_font(&mut pkg, &['\u{1121C}']);
        let found = uncovered_clusters(&pkg, ascii_only, any_face).unwrap();
        assert!(found.iter().all(|c| c.text != "\u{1121C}"));
        assert_eq!(found.len(), 3);

        let found = uncovered_clusters(&pkg, ascii_only, |_| false).unwrap();
        assert_eq!(found.len(), 4, "a face that does not draw covers nothing");
    }
}
