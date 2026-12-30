//! Text-preservation validation — verify that every visible character in
//! the source EPUB is preserved in the converted KFX.

use std::collections::HashMap;

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::formats::kfx::ion::IonValue;
use crate::formats::kfx::symbols::KfxSymbol;
use crate::validate::pair::{BookPair, Epub, Kfx};

/// Comparison report: char counts on each side plus per-character defects.
/// Direction-neutral: callers interpret `only_in_epub` / `only_in_kfx` based
/// on which side is the conversion source (see [`super::Direction`]).
#[derive(Debug, Default)]
pub struct Report {
    /// Total non-whitespace characters in the EPUB side (post-normalisation).
    pub epub_chars: usize,
    /// Total non-whitespace characters in the KFX side (post-normalisation).
    pub kfx_chars: usize,
    /// Characters with epub_count > kfx_count, sorted by deficit desc.
    pub only_in_epub: Vec<(char, usize)>,
    /// Characters with kfx_count > epub_count, sorted by deficit desc.
    pub only_in_kfx: Vec<(char, usize)>,
}

impl Report {
    pub fn is_clean_for(&self, dir: super::Direction) -> bool {
        // Clean covers the source side alone. Fabrication in the target —
        // nav metadata reaching visible text — is reported in
        // `only_in_kfx` / `only_in_epub`.
        if dir.epub_is_source() {
            self.only_in_epub.is_empty()
        } else {
            self.only_in_kfx.is_empty()
        }
    }

    /// Percentage of source-side characters preserved in the target side.
    pub fn preservation_ratio(&self, dir: super::Direction) -> f64 {
        let (source_total, dropped) = if dir.epub_is_source() {
            (
                self.epub_chars,
                self.only_in_epub.iter().map(|(_, n)| n).sum::<usize>(),
            )
        } else {
            (
                self.kfx_chars,
                self.only_in_kfx.iter().map(|(_, n)| n).sum::<usize>(),
            )
        };
        if source_total == 0 {
            return 1.0;
        }
        source_total.saturating_sub(dropped) as f64 / source_total as f64
    }

    pub fn print_summary(&self, dir: super::Direction) {
        let (source_chars, target_chars, dropped, fabricated) = if dir.epub_is_source() {
            (
                self.epub_chars,
                self.kfx_chars,
                &self.only_in_epub,
                &self.only_in_kfx,
            )
        } else {
            (
                self.kfx_chars,
                self.epub_chars,
                &self.only_in_kfx,
                &self.only_in_epub,
            )
        };
        let dropped_total: usize = dropped.iter().map(|(_, n)| n).sum();
        let fabricated_total: usize = fabricated.iter().map(|(_, n)| n).sum();
        println!("{} chars (source):  {}", dir.source_label(), source_chars);
        println!("{} chars (target):  {}", dir.target_label(), target_chars);
        println!(
            "Preservation:  {:.4}%",
            self.preservation_ratio(dir) * 100.0
        );
        println!(
            "Dropped (missing in {}): {} ({} unique)",
            dir.target_label(),
            dropped_total,
            dropped.len()
        );
        println!(
            "Fabricated (extra in {}): {} ({} unique)",
            dir.target_label(),
            fabricated_total,
            fabricated.len()
        );
    }

    pub fn print_details(&self, limit: usize, dir: super::Direction) {
        let (dropped, fabricated) = if dir.epub_is_source() {
            (&self.only_in_epub, &self.only_in_kfx)
        } else {
            (&self.only_in_kfx, &self.only_in_epub)
        };
        if !dropped.is_empty() {
            println!(
                "\n--- Dropped (in {}, missing from {}) [first {}] ---",
                dir.source_label(),
                dir.target_label(),
                limit
            );
            for (c, n) in dropped.iter().take(limit) {
                println!("  ({}×)  {:?}  (U+{:04X})", n, c, *c as u32);
            }
            if dropped.len() > limit {
                println!("  ... and {} more unique chars", dropped.len() - limit);
            }
        }
        if !fabricated.is_empty() {
            println!(
                "\n--- Fabricated (in {}, not in {}) [first {}] ---",
                dir.target_label(),
                dir.source_label(),
                limit
            );
            for (c, n) in fabricated.iter().take(limit) {
                println!("  ({}×)  {:?}  (U+{:04X})", n, c, *c as u32);
            }
            if fabricated.len() > limit {
                println!("  ... and {} more unique chars", fabricated.len() - limit);
            }
        }
    }
}

pub fn validate(pair: &BookPair) -> Report {
    let epub = extract_text_from_epub(&pair.epub);
    let kfx = extract_text_from_kfx(&pair.kfx);

    let epub_counts = char_counts(&epub);
    let kfx_counts = char_counts(&kfx);

    let epub_total: usize = epub_counts.values().sum();
    let kfx_total: usize = kfx_counts.values().sum();

    let mut only_in_epub: Vec<(char, usize)> = Vec::new();
    let mut only_in_kfx: Vec<(char, usize)> = Vec::new();
    for (c, ec) in &epub_counts {
        let kc = kfx_counts.get(c).copied().unwrap_or(0);
        if ec > &kc {
            only_in_epub.push((*c, ec - kc));
        }
    }
    for (c, kc) in &kfx_counts {
        let ec = epub_counts.get(c).copied().unwrap_or(0);
        if kc > &ec {
            only_in_kfx.push((*c, kc - ec));
        }
    }
    only_in_epub.sort_by_key(|b| std::cmp::Reverse(b.1));
    only_in_kfx.sort_by_key(|b| std::cmp::Reverse(b.1));

    Report {
        epub_chars: epub_total,
        kfx_chars: kfx_total,
        only_in_epub,
        only_in_kfx,
    }
}

/// A histogram of the non-whitespace characters in `s`. HTML collapses runs
/// of whitespace and KFX emits its own paragraph breaks, and neither side's
/// whitespace counts carry content.
fn char_counts(s: &str) -> HashMap<char, usize> {
    let mut out = HashMap::new();
    for c in s.chars() {
        if c.is_whitespace() {
            continue;
        }
        *out.entry(c).or_insert(0) += 1;
    }
    out
}

// ============================================================================

/// The visible text of a source EPUB's spine XHTML files. `<script>`,
/// `<style>` and `<rp>` content drops out; every other tag is a transparent
/// container around its text leaves.
pub fn extract_text_from_epub(epub: &Epub) -> String {
    let mut out = String::new();
    for doc in epub.docs() {
        extract_text_from_xhtml(epub.visible(doc), &mut out);
    }
    out
}

/// Walk a single XHTML document and append all visible text to `out`.
pub fn extract_text_from_xhtml(xhtml: &str, out: &mut String) {
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().trim_text(false);

    // Text inside script, style, head, <rp> and <nav> is suppressed. An EPUB 3
    // nav document holds landmark and TOC labels, which the Kindle reader
    // draws in its own UI and not as book text.
    let mut suppress_depth: usize = 0;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "script" | "style" | "head" | "rp" | "nav" => {
                    suppress_depth += 1;
                }
                _ => {}
            },
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "script" | "style" | "head" | "rp" | "nav" => {
                    suppress_depth = suppress_depth.saturating_sub(1);
                }
                _ => {}
            },
            Ok(Event::Text(e)) if suppress_depth == 0 => {
                out.push_str(e.as_ref());
            }
            // quick-xml emits an entity reference (`&amp;`, `&#160;`) as its
            // own `GeneralRef` event, outside `Text`. Each decodes and
            // appends here.
            Ok(Event::GeneralRef(e)) if suppress_depth == 0 => {
                let entity = e.as_ref();
                if let Some(resolved) = crate::formats::epub::parser::resolve_entity(entity) {
                    out.push_str(&resolved);
                }
            }
            Ok(Event::CData(e)) if suppress_depth == 0 => {
                out.push_str(&e);
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
}

// ============================================================================

/// Every `content` fragment's text, plus one copy of each ruby annotation per
/// style_event reference. `extract_pairs_from_kfx` yields one pair per
/// reference, undoing `ruby_content`'s deduplication of annotation strings.
pub fn extract_text_from_kfx(kfx: &Kfx) -> String {
    let resolve_sym = |id: u64| kfx.resolve(id);

    // Both entity types that carry reading text: `$145 content`, and `$259
    // storyline`, whose own `content_list` holds the text of a storyline that
    // names no separate content fragment.
    let text_types: [u32; 2] = [KfxSymbol::Content as u32, KfxSymbol::Storyline as u32];

    let mut out = String::new();
    for ent in kfx.entities() {
        if !text_types.contains(&ent.type_id) {
            continue;
        }
        let Some(value) = kfx.value(ent) else {
            continue;
        };
        collect_content_text(value, &resolve_sym, &mut out);
    }

    // Annotations: one copy per style_event reference, not one per deduped
    // ruby_content entry. `extract_pairs_from_kfx` yields one entry per
    // reference.
    let pairs = super::ruby::extract_pairs_from_kfx(kfx);
    for pair in pairs {
        out.push_str(&pair.annotation);
        out.push(' ');
    }

    out
}

fn collect_content_text<F>(value: &IonValue, resolve_sym: &F, out: &mut String)
where
    F: Fn(u64) -> String,
{
    let inner = match value {
        IonValue::Annotated(_, inner) => inner.as_ref(),
        _ => value,
    };
    if let IonValue::Struct(fields) = inner {
        for (k, v) in fields {
            match resolve_sym(*k).as_str() {
                // `$145 content`: leaf text as a string, or a content_ref
                // struct (`$176 name` + `$169 index`) resolved when the
                // outer loop reaches its target Content entity.
                "content" => {
                    if let IonValue::String(s) = v.unwrap_annotated() {
                        out.push_str(s);
                        out.push(' ');
                    }
                }
                // `$146 content_list`: structural children. A string is leaf
                // text; a struct carries its own `content` /
                // `content_list` and is walked recursively.
                "content_list" => {
                    if let IonValue::List(items) = v {
                        for item in items {
                            match item.unwrap_annotated() {
                                IonValue::String(s) => {
                                    out.push_str(s);
                                    out.push(' ');
                                }
                                IonValue::Struct(_) => {
                                    collect_content_text(item, resolve_sym, out);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xhtml_strips_script_and_style() {
        let mut out = String::new();
        extract_text_from_xhtml(
            r#"<html><head><style>p{color:red}</style></head>
               <body><script>alert(1)</script><p>hello</p></body></html>"#,
            &mut out,
        );
        assert!(!out.contains("color:red"));
        assert!(!out.contains("alert"));
        assert!(out.contains("hello"));
    }

    #[test]
    fn xhtml_keeps_rt_drops_rp() {
        let mut out = String::new();
        extract_text_from_xhtml(
            "<p><ruby>漢<rp>(</rp><rt>かん</rt><rp>)</rp></ruby></p>",
            &mut out,
        );
        // base + annotation kept, parens dropped
        assert!(out.contains("漢"));
        assert!(out.contains("かん"));
        assert!(!out.contains("("));
        assert!(!out.contains(")"));
    }

    #[test]
    fn whitespace_normalised() {
        let a = char_counts("foo bar\nbaz\tqux");
        let b = char_counts("foo  bar     baz qux");
        // 'f','o','o','b','a','r','z','q','u','x' counts identical
        for c in ['f', 'o', 'b', 'a', 'r', 'z', 'q', 'u', 'x'] {
            assert_eq!(a.get(&c), b.get(&c), "mismatch for {:?}", c);
        }
    }
}
