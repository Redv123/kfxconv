//! Japanese morphological segmentation for KFX `$696 word_boundary_list`.
//!
//! Amazon's own Japanese KFX files populate `$696 word_boundary_list` with
//! IPADIC-granularity morpheme lengths encoded as `(gap, length)` pairs over
//! the element's base-text character space (excluding trailing newlines).

use std::borrow::Cow;
use std::sync::OnceLock;

use lindera::dictionary::load_dictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;

const MAX_UNKNOWN_HIRAGANA_RESEGMENT_CHARS: usize = 32;

fn segmenter() -> &'static Segmenter {
    static SEG: OnceLock<Segmenter> = OnceLock::new();
    SEG.get_or_init(|| {
        let dict = load_dictionary("embedded://ipadic")
            .expect("embedded IPADIC dictionary should load");
        // Amazon's native Japanese KFX files emit `(0, 1)` for full-width spaces
        // (U+3000, verified against `tests/fixtures/[太宰 治] 人間失格.kfx`).
        Segmenter::new(Mode::Normal, dict, None).keep_whitespace(true)
    })
}

/// True when a BCP-47 / ISO-639 language tag names Japanese (`ja`, `ja-JP`, `jpn`).
pub fn is_japanese_lang(lang: &str) -> bool {
    let trimmed = lang.trim();
    trimmed.eq_ignore_ascii_case("ja")
        || trimmed.eq_ignore_ascii_case("jpn")
        || trimmed
            .get(..3)
            .is_some_and(|p| p.eq_ignore_ascii_case("ja-") || p.eq_ignore_ascii_case("ja_"))
}

/// Segment a single base-text string into KFX `$696 word_boundary_list`
/// `(gap, length)` pairs in Unicode scalar (`char`) units.
pub fn word_boundaries(text: &str) -> Vec<i64> {
    word_boundaries_for_runs(std::iter::once(Some(text)))
}

fn is_all_hiragana(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| ('\u{3040}'..='\u{309F}').contains(&c))
}

fn emit_unknown_hiragana(seg: &Segmenter, slice: &str, out: &mut Vec<i64>, pending_gap: &mut i64) {
    let first_len = slice.chars().next().map_or(0, char::len_utf8);
    if first_len == 0 {
        return;
    }
    out.push(*pending_gap);
    out.push(1);
    *pending_gap = 0;

    let mut stack = Vec::new();
    if first_len < slice.len() {
        stack.push(&slice[first_len..]);
    }

    while let Some(cur) = stack.pop() {
        let Ok(tokens) = seg.segment(Cow::Borrowed(cur)) else {
            *pending_gap += cur.chars().count() as i64;
            continue;
        };

        let mut prev_byte = 0;
        for tok in tokens {
            if tok.byte_start < prev_byte || tok.byte_end > cur.len() {
                continue;
            }
            if tok.byte_start > prev_byte {
                *pending_gap += cur[prev_byte..tok.byte_start].chars().count() as i64;
            }
            let ts = &cur[tok.byte_start..tok.byte_end];
            let tclen = ts.chars().count();
            if tok.word_id.is_unknown() && tclen >= 4 && is_all_hiragana(ts) {
                let flen = ts.chars().next().map_or(0, char::len_utf8);
                out.push(*pending_gap);
                out.push(1);
                *pending_gap = 0;
                if tok.byte_end < cur.len() {
                    stack.push(&cur[tok.byte_end..]);
                }
                if flen < ts.len() {
                    stack.push(&ts[flen..]);
                }
                prev_byte = cur.len();
                break;
            } else if tclen > 0 {
                out.push(*pending_gap);
                out.push(tclen as i64);
                *pending_gap = 0;
            }
            prev_byte = tok.byte_end;
        }
        if prev_byte < cur.len() {
            *pending_gap += cur[prev_byte..].chars().count() as i64;
        }
    }
}

fn emit_segment(seg: &Segmenter, slice: &str, out: &mut Vec<i64>, pending_gap: &mut i64) {
    let Ok(tokens) = seg.segment(Cow::Borrowed(slice)) else {
        *pending_gap += slice.chars().count() as i64;
        return;
    };

    let mut prev_byte = 0;
    for tok in tokens {
        if tok.byte_start < prev_byte || tok.byte_end > slice.len() {
            continue;
        }
        if tok.byte_start > prev_byte {
            *pending_gap += slice[prev_byte..tok.byte_start].chars().count() as i64;
        }
        let s = &slice[tok.byte_start..tok.byte_end];
        let clen = s.chars().count();
        // IPADIC groups consecutive unknown hiragana without bound (`HIRAGANA GROUP=1`),
        // which can swallow an entire clause after a stray kana (e.g. `ゃ...`, `ぎて...`).
        // Peel off the leading character and re-segment the tail iteratively (up to a cap,
        // beyond which we emit 1-char tokens directly in O(n)) while leaving known
        // dictionary words and katakana names untouched.
        if tok.word_id.is_unknown() && clen >= 4 && is_all_hiragana(s) {
            if clen > MAX_UNKNOWN_HIRAGANA_RESEGMENT_CHARS {
                for _ in 0..clen {
                    out.push(*pending_gap);
                    out.push(1);
                    *pending_gap = 0;
                }
            } else {
                emit_unknown_hiragana(seg, s, out, pending_gap);
            }
        } else if clen > 0 {
            out.push(*pending_gap);
            out.push(clen as i64);
            *pending_gap = 0;
        }
        prev_byte = tok.byte_end;
    }
    if prev_byte < slice.len() {
        *pending_gap += slice[prev_byte..].chars().count() as i64;
    }
}

/// Segment an element's inline runs into KFX `$696 word_boundary_list`
/// `(gap, length)` pairs. `Some(s)` is a text run; `None` is a single-character
/// inline element slot (such as an inline glyph image) that is skipped via `gap`.
pub fn word_boundaries_for_runs<'a>(runs: impl Iterator<Item = Option<&'a str>>) -> Vec<i64> {
    let seg = segmenter();
    let mut out = Vec::new();
    let mut pending_gap: i64 = 0;

    for run in runs {
        let Some(text) = run else {
            pending_gap += 1;
            continue;
        };
        if text.is_empty() {
            continue;
        }

        // Trim trailing newlines (matching Amazon's KFX output) while keeping
        // track of their char count in case another run follows.
        let trimmed = text.trim_end_matches(['\n', '\r']);
        let trailing_nl = text[trimmed.len()..].chars().count() as i64;
        if trimmed.is_empty() {
            pending_gap += trailing_nl;
            continue;
        }

        emit_segment(seg, trimmed, &mut out, &mut pending_gap);
        pending_gap += trailing_nl;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice_words(text: &str, boundaries: &[i64]) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let mut words = Vec::new();
        let mut pos = 0usize;
        for pair in boundaries.chunks_exact(2) {
            pos += pair[0] as usize;
            let len = pair[1] as usize;
            words.push(chars[pos..pos + len].iter().collect());
            pos += len;
        }
        words
    }

    #[test]
    fn segments_japanese_sentence_into_morphemes() {
        let text = "　恥の多い生涯を送って来ました。\n";
        let b = word_boundaries(text);
        assert_eq!(b.len() % 2, 0);
        let sum: i64 = b.iter().sum();
        // Excludes trailing '\n'.
        assert_eq!(sum as usize, text.chars().count() - 1);
        let words = slice_words(text, &b);
        assert_eq!(
            words,
            vec!["　", "恥", "の", "多い", "生涯", "を", "送っ", "て", "来", "まし", "た", "。"]
        );
    }

    #[test]
    fn skips_inline_image_slots_via_gap() {
        let b = word_boundaries_for_runs([Some("私"), None, Some("は")].into_iter());
        assert_eq!(b, vec![0, 1, 1, 1]);
    }

    #[test]
    fn splits_unknown_long_hiragana_grouping() {
        for text in [
            "「お前の頭が古すぎてがたがきているだけじゃないのか」",
            "まあわっちにすりゃぬしどもはそろってひよっこの上に",
        ] {
            let b = word_boundaries(text);
            assert_eq!(b.iter().sum::<i64>() as usize, text.chars().count());
            let words = slice_words(text, &b);
            assert!(
                words.iter().all(|w| w.chars().count() <= 4),
                "unexpected long token in {words:?}"
            );
        }
    }

    #[test]
    fn preserves_known_hiragana_and_unknown_katakana() {
        for word in ["おっかなびっくり", "ドストイエフスキイ"] {
            let b = word_boundaries(word);
            assert_eq!(slice_words(word, &b), vec![word]);
        }
    }

    #[test]
    fn handles_long_unknown_hiragana_runs_without_overflow() {
        for (ch, count) in [('ぁ', 200), ('ぁ', 8000), ('ゎ', 500), ('ゑ', 500)] {
            let text: String = std::iter::repeat_n(ch, count).collect();
            let b = word_boundaries(&text);
            assert_eq!(b.len(), count * 2);
            assert_eq!(b.iter().sum::<i64>() as usize, count);
            assert!(b.chunks_exact(2).all(|pair| pair == [0, 1]));
        }
    }
}
