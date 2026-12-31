//! Japanese morphological segmentation for KFX `$696 word_boundary_list`.
//!
//! Amazon's own Japanese KFX files populate `$696 word_boundary_list` with
//! morpheme lengths encoded as `(gap, length)` pairs over
//! the element's base-text character space (excluding trailing newlines).
//!
//! The base is IPADIC: measured against the `$696` lists of Amazon's own
//! store books it agrees with Amazon far better than SudachiDict, whose long
//! units (`魔法少女`, `東京特許許可局`) a device can only look up by their
//! first part. With a [`LookupDict`] set, adjacent morphemes are merged into a
//! single unit wherever the merge is a headword of the reader's own
//! dictionary, so `可能性` or `朝ごはん` is one tap and one lookup.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use super::lookup_dict::LookupDict;

use lindera::dictionary::load_dictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;

const MAX_UNKNOWN_HIRAGANA_RESEGMENT_CHARS: usize = 32;

/// The environment variable naming the IPADIC folder.
pub const IPADIC_ENV: &str = "KFXCONV_IPADIC";

/// The folder IPADIC loads from: the one [`IPADIC_ENV`] names, else the nearest
/// `dictionaries/japanese/ipadic` above the executable, above the working
/// directory, or in kfxconv's data directory.
fn ipadic_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(IPADIC_ENV) {
        return Some(PathBuf::from(dir));
    }
    let above = |start: PathBuf| {
        start
            .ancestors()
            .map(|dir| dir.join("dictionaries/japanese/ipadic"))
            .find(|dir| dir.is_dir())
    };
    std::env::current_exe()
        .ok()
        .and_then(above)
        .or_else(|| std::env::current_dir().ok().and_then(above))
        .or_else(|| {
            default_dictionaries_dir()
                .map(|dir| dir.join("japanese/ipadic"))
                .filter(|dir| dir.is_dir())
        })
}

/// Whether IPADIC is there to segment with. The first call that finds it
/// missing or unreadable says so on stderr.
pub fn is_available() -> bool {
    segmenter().is_some()
}

fn segmenter() -> Option<&'static Segmenter> {
    static SEG: OnceLock<Option<Segmenter>> = OnceLock::new();
    SEG.get_or_init(|| {
        let Some(dir) = ipadic_dir() else {
            eprintln!(
                "kfxconv: no dictionaries/japanese/ipadic folder: Japanese text goes without word boundaries"
            );
            return None;
        };
        let dict = match load_dictionary(&dir.to_string_lossy()) {
            Ok(dict) => dict,
            Err(e) => {
                eprintln!(
                    "kfxconv: {}: {e}: Japanese text goes without word boundaries",
                    dir.display()
                );
                return None;
            }
        };
        // Amazon's native Japanese KFX files emit `(0, 1)` for each full-width
        // space (U+3000, verified against `tests/fixtures/[太宰 治] 人間失格.kfx`),
        // while ASCII spaces are skipped via `gap`. Keep whitespace tokens from
        // lindera so `U+3000` is emitted and ASCII whitespace runs feed `pending_gap`.
        Some(Segmenter::new(Mode::Normal, dict, None).keep_whitespace(true))
    })
    .as_ref()
}

/// The environment variable naming a Kindle dictionary (`.azw`/`.mobi`),
/// headword list (`.gz`/`.txt`), or directory whose headwords guide merging.
/// Setting it to an empty string disables dictionary loading and auto-discovery.
pub const LOOKUP_DICT_ENV: &str = "KFXCONV_JA_LOOKUP_DICT";

/// The longest run of morphemes, and of characters, a merge may join.
const MAX_MERGE_TOKENS: usize = 6;
const MAX_MERGE_CHARS: usize = 16;

struct LookupState {
    env_read: bool,
    dict: Option<Arc<LookupDict>>,
}

static LOOKUP: Mutex<LookupState> = Mutex::new(LookupState {
    env_read: false,
    dict: None,
});

/// Set, or with `None` clear, the dictionary whose headwords guide merging.
/// Overrides [`LOOKUP_DICT_ENV`].
pub fn set_lookup_dictionary(dict: Option<LookupDict>) {
    let mut state = LOOKUP.lock().unwrap_or_else(|e| e.into_inner());
    state.env_read = true;
    state.dict = dict.map(Arc::new);
}

/// The nearest `dictionaries/japanese` in `start` or above it. `dictionaries`
/// has a folder for each language, and only the Japanese one is read.
fn nearest_japanese_dir(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .map(|anc| anc.join("dictionaries/japanese"))
        .find(|cand| cand.is_dir())
}

/// `dictionaries/` in kfxconv's user data directory.
fn default_dictionaries_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .filter(|p| !p.is_empty())
            .map(|h| PathBuf::from(h).join("Library/Application Support/kfxconv/dictionaries"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .filter(|p| !p.is_empty())
            .map(|a| PathBuf::from(a).join("kfxconv").join("dictionaries"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|p| !p.is_empty()) {
            return Some(PathBuf::from(xdg).join("kfxconv").join("dictionaries"));
        }
        std::env::var_os("HOME")
            .filter(|p| !p.is_empty())
            .map(|h| PathBuf::from(h).join(".local/share/kfxconv/dictionaries"))
    }
}

/// Discover and merge Japanese dictionaries from:
/// 1. the nearest ancestor of the current working directory with `dictionaries/japanese/`,
/// 2. the nearest ancestor of the current executable with `dictionaries/japanese/`,
/// 3. kfxconv's user data directory's `dictionaries/japanese/`.
fn discover_lookup_dictionary() -> Option<LookupDict> {
    let mut dirs = Vec::new();
    if let Ok(cwd) = std::env::current_dir()
        && let Some(dir) = nearest_japanese_dir(&cwd)
    {
        dirs.push(dir);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
        && let Some(dir) = nearest_japanese_dir(parent)
    {
        dirs.push(dir);
    }
    if let Some(dir) = default_dictionaries_dir() {
        dirs.push(dir.join("japanese"));
    }
    LookupDict::load_from_dirs(dirs)
}

/// The dictionary in force: the one set via [`set_lookup_dictionary`], else the
/// one named by [`LOOKUP_DICT_ENV`] (empty string explicitly disables), else
/// any Japanese dictionaries auto-discovered in `dictionaries/japanese/`.
pub fn lookup_dictionary() -> Option<Arc<LookupDict>> {
    let mut state = LOOKUP.lock().unwrap_or_else(|e| e.into_inner());
    if !state.env_read {
        state.env_read = true;
        match std::env::var_os(LOOKUP_DICT_ENV) {
            Some(val) if val.is_empty() => {}
            Some(val) => {
                let path = Path::new(&val);
                if path.is_dir() {
                    state.dict = LookupDict::load_dir(path).map(Arc::new);
                } else {
                    match LookupDict::open(path) {
                        Ok(d) => state.dict = Some(Arc::new(d)),
                        Err(e) => {
                            eprintln!("kfxconv: {LOOKUP_DICT_ENV}={}: {e}", path.to_string_lossy())
                        }
                    }
                }
            }
            None => state.dict = discover_lookup_dictionary().map(Arc::new),
        }
    }
    state.dict.clone()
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

fn is_ascii_whitespace_run(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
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

/// The part of speech that decides what a morpheme may merge with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `助詞`: merges only with particles (`に|は`, `と|も`), as Amazon does.
    Particle,
    /// `助動詞`, `記号` and a katakana `助詞`: never merge. A run like `ま|し|た` spells a
    /// reading (`ま‐した`, 真下) of an unrelated headword.
    Fixed,
    /// Everything else: merges only with content morphemes, so `今日|は`
    /// never becomes the greeting `今日は`.
    Content,
}

/// One morpheme waiting to be emitted, possibly merged with its neighbours.
struct Piece<'a> {
    text: &'a str,
    kind: Kind,
    pos: Pos,
}

/// The IPADIC part of speech a [`FIXED_UNITS`] pattern asks of a morpheme.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pos {
    /// `助詞`
    Particle,
    /// `助動詞`
    Auxiliary,
    /// `名詞,非自立`: the nominalizing `の` of `買うのは`
    DependentNoun,
    Other,
}

/// Morpheme sequences Amazon's `$696` keeps as one unit wherever IPADIC
/// segments them so (measured on a Send to Kindle conversion: every
/// occurrence at a word edge whole). Each crosses parts of speech, or is no
/// headword, so the dictionary-guided merge of [`flush_run`] never joins it:
/// `の` here is a noun, and `で` in `現実的で|は` an auxiliary.
const FIXED_UNITS: &[&[(&str, &[Pos])]] = &[
    &[
        ("の", &[Pos::DependentNoun, Pos::Particle]),
        ("は", &[Pos::Particle]),
    ],
    &[
        ("で", &[Pos::Auxiliary, Pos::Particle]),
        ("は", &[Pos::Particle]),
    ],
    &[
        ("な", &[Pos::Auxiliary]),
        ("の", &[Pos::DependentNoun]),
        ("が", &[Pos::Particle]),
    ],
    &[("くらい", &[Pos::Particle]), ("の", &[Pos::Particle])],
];

/// Fold the tail of `run`, which spells a stretch of `slice` ending at byte
/// `end`, into one [`Kind::Fixed`] piece where it matches a [`FIXED_UNITS`]
/// pattern. A run's pieces are contiguous: a gap flushes it.
fn fold_fixed_unit<'a>(run: &mut Vec<Piece<'a>>, slice: &'a str, end: usize) {
    for unit in FIXED_UNITS {
        let Some(start) = run.len().checked_sub(unit.len()) else {
            continue;
        };
        let tail = &run[start..];
        let matches = tail
            .iter()
            .zip(unit.iter())
            .all(|(piece, (text, pos))| piece.text == *text && pos.contains(&piece.pos));
        if !matches {
            continue;
        }
        let bytes: usize = tail.iter().map(|p| p.text.len()).sum();
        run.truncate(start);
        run.push(Piece {
            text: &slice[end - bytes..end],
            kind: Kind::Fixed,
            pos: Pos::Other,
        });
        return;
    }
}

/// Whether merging content morphemes into `joined` is safe. A dictionary's
/// kana labels are readings, so an all-hiragana join (`どう|し`, `は|は`)
/// matches unrelated words (同士, 母); a join that keeps a kanji or katakana
/// is matched by how it is written.
fn content_join_is_written(joined: &str) -> bool {
    joined
        .chars()
        .any(|c| !('\u{3041}'..='\u{309F}').contains(&c))
}

fn push_unit(out: &mut Vec<i64>, pending_gap: &mut i64, len: usize) {
    out.push(*pending_gap);
    out.push(len as i64);
    *pending_gap = 0;
}

/// Emit `run`, merging, leftmost-longest, each stretch of morphemes that
/// together spell a headword of `dict`.
fn flush_run(
    run: &mut Vec<Piece<'_>>,
    dict: Option<&LookupDict>,
    out: &mut Vec<i64>,
    pending_gap: &mut i64,
) {
    let mut i = 0;
    while i < run.len() {
        let mut end = i;
        let kind = run[i].kind;
        if let Some(dict) = dict.filter(|_| kind != Kind::Fixed) {
            let mut joined = String::from(run[i].text);
            for j in i + 1..run.len().min(i + MAX_MERGE_TOKENS) {
                if run[j].kind != kind {
                    break;
                }
                joined.push_str(run[j].text);
                if joined.chars().count() > MAX_MERGE_CHARS {
                    break;
                }
                // A particle repeated is laughter (`は|は`), not a compound particle.
                let safe = match kind {
                    Kind::Particle => run[j].text != run[j - 1].text,
                    _ => content_join_is_written(&joined),
                };
                if safe && dict.contains(&joined) {
                    end = j;
                }
            }
        }
        let len = run[i..=end].iter().map(|p| p.text.chars().count()).sum();
        push_unit(out, pending_gap, len);
        i = end + 1;
    }
    run.clear();
}

fn emit_segment(
    seg: &Segmenter,
    dict: Option<&LookupDict>,
    slice: &str,
    out: &mut Vec<i64>,
    pending_gap: &mut i64,
) {
    let Ok(tokens) = seg.segment(Cow::Borrowed(slice)) else {
        *pending_gap += slice.chars().count() as i64;
        return;
    };

    let mut run: Vec<Piece<'_>> = Vec::new();
    let mut prev_byte = 0;
    for mut tok in tokens {
        if tok.byte_start < prev_byte || tok.byte_end > slice.len() {
            continue;
        }
        if tok.byte_start > prev_byte {
            flush_run(&mut run, dict, out, pending_gap);
            *pending_gap += slice[prev_byte..tok.byte_start].chars().count() as i64;
        }
        let (start, end) = (tok.byte_start, tok.byte_end);
        let s = &slice[start..end];
        let clen = s.chars().count();
        if is_ascii_whitespace_run(s) {
            flush_run(&mut run, dict, out, pending_gap);
            *pending_gap += clen as i64;
        } else if s.chars().all(|c| c == '\u{3000}') {
            // Amazon KFX emits one `(gap, 1)` per full-width space, however
            // many the dictionary groups into one token.
            flush_run(&mut run, dict, out, pending_gap);
            for _ in 0..clen {
                push_unit(out, pending_gap, 1);
            }
        } else if tok.word_id.is_unknown() && clen >= 4 && is_all_hiragana(s) {
            // IPADIC groups consecutive unknown hiragana without bound (`HIRAGANA GROUP=1`),
            // which can swallow an entire clause after a stray kana (e.g. `ゃ...`, `ぎて...`).
            // Peel off the leading character and re-segment the tail iteratively (up to a cap,
            // beyond which we emit 1-char tokens directly in O(n)) while leaving known
            // dictionary words and katakana names untouched.
            flush_run(&mut run, dict, out, pending_gap);
            if clen > MAX_UNKNOWN_HIRAGANA_RESEGMENT_CHARS {
                for _ in 0..clen {
                    push_unit(out, pending_gap, 1);
                }
            } else {
                emit_unknown_hiragana(seg, s, out, pending_gap);
            }
        } else if clen > 0 {
            let dependent_noun = tok.get_detail(1) == Some("非自立");
            let pos = match tok.get_detail(0).unwrap_or("") {
                "助詞" => Pos::Particle,
                "助動詞" => Pos::Auxiliary,
                "名詞" if dependent_noun => Pos::DependentNoun,
                _ => Pos::Other,
            };
            let kind = match tok.get_detail(0).unwrap_or("") {
                // A particle written in katakana is no modern particle: it is
                // IPADIC reading a name's tail as kanbun `ノ` (`ベン|ノ|の` for
                // `ベンノの`), and `ノ|の` folds to the headword `のの`.
                "助詞" if !is_all_hiragana(s) => Kind::Fixed,
                "助詞" => Kind::Particle,
                "助動詞" | "記号" => Kind::Fixed,
                _ => Kind::Content,
            };
            run.push(Piece { text: s, kind, pos });
            fold_fixed_unit(&mut run, slice, end);
        }
        prev_byte = end;
    }
    flush_run(&mut run, dict, out, pending_gap);
    if prev_byte < slice.len() {
        *pending_gap += slice[prev_byte..].chars().count() as i64;
    }
}

/// Segment an element's inline runs into KFX `$696 word_boundary_list`
/// `(gap, length)` pairs. `Some(s)` is a text run; `None` is a single-character
/// inline element slot (such as an inline glyph image) that is skipped via `gap`.
pub fn word_boundaries_for_runs<'a>(runs: impl Iterator<Item = Option<&'a str>>) -> Vec<i64> {
    word_boundaries_for_runs_with(runs, lookup_dictionary().as_deref())
}

/// [`word_boundaries_for_runs`] against an explicit lookup dictionary rather
/// than the one in force. Empty without IPADIC.
pub fn word_boundaries_for_runs_with<'a>(
    runs: impl Iterator<Item = Option<&'a str>>,
    dict: Option<&LookupDict>,
) -> Vec<i64> {
    let Some(seg) = segmenter() else {
        return Vec::new();
    };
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

        emit_segment(seg, dict, trimmed, &mut out, &mut pending_gap);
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
            vec![
                "　", "恥", "の", "多い", "生涯", "を", "送っ", "て", "来", "まし", "た", "。"
            ]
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
    fn skips_ascii_spaces_via_gap_while_keeping_fullwidth_spaces() {
        let text = "ＧＡ文庫編集部 気付";
        let b = word_boundaries(text);
        let words = slice_words(text, &b);
        assert!(!words.iter().any(|w| w.contains(' ')));
        assert_eq!(words.last().map(String::as_str), Some("気付"));
        assert_eq!(b.iter().sum::<i64>() as usize, text.chars().count());

        let text2 = "© Jougi Shiraishi　　ISBN 978";
        let b2 = word_boundaries(text2);
        let words2 = slice_words(text2, &b2);
        assert!(!words2.iter().any(|w| w.contains(' ')));
        assert_eq!(words2.iter().filter(|w| w.as_str() == "　").count(), 2);
        assert_eq!(b2.iter().sum::<i64>() as usize, text2.chars().count());

        let text3 = "  私  ";
        let b3 = word_boundaries(text3);
        assert_eq!(b3, vec![2, 1]);
        assert_eq!(slice_words(text3, &b3), vec!["私"]);
    }

    fn words_with(text: &str, dict: &LookupDict) -> Vec<String> {
        let b = word_boundaries_for_runs_with(std::iter::once(Some(text)), Some(dict));
        assert_eq!(b.iter().sum::<i64>() as usize, text.chars().count());
        slice_words(text, &b)
    }

    #[test]
    fn merges_morphemes_into_a_headword_of_the_lookup_dictionary() {
        let dict = LookupDict::from_words(["魔法少女", "可能性", "×食べ放題"]);
        let words = words_with("魔法少女の可能性と食べ放題", &dict);
        assert!(words.contains(&"魔法少女".to_string()), "{words:?}");
        assert!(words.contains(&"可能性".to_string()), "{words:?}");
        assert!(words.contains(&"食べ放題".to_string()), "{words:?}");
    }

    #[test]
    fn leaves_morphemes_split_where_no_headword_spans_them() {
        let dict = LookupDict::from_words(["まほう"]);
        let words = words_with("魔法少女", &dict);
        assert_eq!(words, vec!["魔法", "少女"]);
    }

    #[test]
    fn never_merges_content_with_a_particle() {
        // `今日は` is a headword (the greeting); `今日|は` in prose must stay apart.
        let dict = LookupDict::from_words(["こんにち‐は", "今日は"]);
        let words = words_with("今日は晴れ", &dict);
        assert_eq!(&words[..2], ["今日", "は"]);
    }

    #[test]
    fn never_merges_auxiliaries_or_all_hiragana_content() {
        // `ました` and `どうし` are readings of 真下 and 同士.
        let dict = LookupDict::from_words(["ま‐した", "どう‐し", "はは"]);
        let words = words_with("来ました。どうしよう。ははは", &dict);
        assert!(
            !words
                .iter()
                .any(|w| w == "ました" || w == "どうし" || w == "はは"),
            "{words:?}"
        );
    }

    #[test]
    fn never_merges_a_katakana_particle() {
        // IPADIC reads `ベンノの` as `ベン|ノ(助詞)|の`; `のの` is a headword.
        let dict = LookupDict::from_words(["のの"]);
        let words = words_with("ベンノの言葉", &dict);
        assert!(!words.iter().any(|w| w == "ノの"), "{words:?}");
    }

    #[test]
    fn merges_particle_runs_that_are_headwords() {
        let dict = LookupDict::from_words(["に‐は"]);
        let words = words_with("町には", &dict);
        assert_eq!(words.last().map(String::as_str), Some("には"));
    }

    #[test]
    fn keeps_amazons_fixed_units_whole_without_a_dictionary() {
        let words = |text: &str| {
            let b = word_boundaries_for_runs_with(std::iter::once(Some(text)), None);
            slice_words(text, &b)
        };
        // `の` a noun, `で` an auxiliary, `くらいの` no headword: Amazon keeps each whole.
        assert_eq!(
            words("買うのは現実的ではない"),
            ["買う", "のは", "現実", "的", "では", "ない"]
        );
        assert_eq!(words("空腹なのが辛い")[..2], ["空腹", "なのが"]);
        assert_eq!(words("しょうがないくらいの音")[2], "くらいの");
        assert_eq!(words("ここでは")[1], "では");
        // Only where IPADIC cuts so: `もの|は` and `でも` stay as they were.
        assert_eq!(words("ものは"), ["もの", "は"]);
        assert_eq!(words("それでも"), ["それでも"]);
    }

    #[test]
    fn merges_shichirin_only_with_lookup_dictionary() {
        let plain = word_boundaries_for_runs_with(std::iter::once(Some("七輪に手をかざす")), None);
        assert_eq!(&slice_words("七輪に手をかざす", &plain)[..2], ["七", "輪"]);

        let dict = LookupDict::from_words(["七輪", "しちりん"]);
        let merged = words_with("七輪に手をかざす", &dict);
        assert_eq!(merged.first().map(String::as_str), Some("七輪"));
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
