//! The headwords of a Kindle Japanese dictionary, read so the segmenter can
//! choose word units the device's lookup will find.
//!
//! A Kindle looks a selection up whole, and failing that by its longest
//! prefix that is a headword (measured against a device's lookup log). A unit
//! longer than a headword therefore leaves its tail unreachable by a tap, and
//! a unit shorter than one looks up a fragment. [`LookupDict`] answers "is
//! this string a headword" so `ja_segment` can merge morphemes up to one.
//!
//! The headwords come from the dictionary's MOBI index records: the
//! orthographic index (MOBI header offset 40) and the index-keys index (offset
//! 52). Those records are plaintext even in a DRM-protected dictionary; only
//! the entry text is encrypted, and it is never read here. No dictionary data
//! ships with kfxconv: the file is the user's own, named at run time.

use std::collections::HashSet;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;

/// Notation the dictionary writes into its labels that the device ignores when
/// it compares a selection against them: 大辞泉's `×` (表外漢字) and `▽`
/// (表外音訓), the reading separators `‐` and `・`, and bracketing.
const IGNORED: &[char] = &[
    '×', '▽', '‐', '・', '（', '）', '(', ')', '＝', '=', '〔', '〕', '［', '］', '[', ']', '〈',
    '〉', '《', '》', '｛', '｝', ' ', '\u{3000}', '-', '‧', '·',
];

/// What a MOBI index label holds in place of `ー`: one mark per preceding vowel
/// (`マフラー` is stored `マフラゕ`). Anywhere else these are kana, `ゖ` being the
/// fold of `ヶ`.
const PROLONGED_MARKS: &[char] = &['\u{3095}', '\u{3096}', '\u{3097}', '\u{3098}', '\u{309F}'];

/// MOBI header offsets, from the start of record 0, of the two indexes whose
/// labels are headwords.
const ORTH_INDEX: usize = 40;
const KEYS_INDEX: usize = 52;

/// A dictionary's headwords, each folded by [`normalize`].
#[derive(Debug, Default)]
pub struct LookupDict {
    keys: HashSet<String>,
}

impl LookupDict {
    /// Read the headwords of a MOBI dictionary or headword list (`.gz`/`.txt`) at `path`.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let data = std::fs::read(path)?;
        if data.starts_with(&[0x1f, 0x8b]) {
            return Self::from_headwords_gz(&data);
        }
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("txt") || e.eq_ignore_ascii_case("headwords"))
        {
            let text = std::str::from_utf8(&data).map_err(|_| bad("non-utf8 headword list"))?;
            return Self::from_headwords_text(text);
        }
        Self::from_mobi(&data)
    }

    /// Read headwords from a newline-delimited UTF-8 text list.
    pub fn from_headwords_text(text: &str) -> io::Result<Self> {
        let keys: HashSet<String> = text
            .lines()
            .map(normalize)
            .filter(|k| !k.is_empty())
            .collect();
        if keys.is_empty() {
            return Err(bad("no headword index"));
        }
        Ok(Self { keys })
    }

    /// Read headwords from a gzip-compressed newline-delimited UTF-8 text list.
    pub fn from_headwords_gz(data: &[u8]) -> io::Result<Self> {
        let mut decoder = GzDecoder::new(data);
        let mut text = String::new();
        decoder.read_to_string(&mut text)?;
        Self::from_headwords_text(&text)
    }

    /// Read the headwords of a MOBI dictionary held in memory.
    pub fn from_mobi(data: &[u8]) -> io::Result<Self> {
        let records = pdb_records(data)?;
        let record0 = records.first().ok_or_else(|| bad("no records"))?;
        let mut keys = HashSet::new();
        for offset in [ORTH_INDEX, KEYS_INDEX] {
            let Some(first) = be_u32(record0, offset) else {
                continue;
            };
            if first == u32::MAX {
                continue;
            }
            for label in index_labels(&records, first as usize)? {
                let key = label_key(&label);
                if !key.is_empty() {
                    keys.insert(key);
                }
            }
        }
        if keys.is_empty() {
            return Err(bad("no headword index"));
        }
        Ok(Self { keys })
    }

    /// Build a dictionary from headwords directly, for tests.
    pub fn from_words<'a>(words: impl IntoIterator<Item = &'a str>) -> Self {
        let keys = words
            .into_iter()
            .map(normalize)
            .filter(|k| !k.is_empty())
            .collect();
        Self { keys }
    }

    /// Whether the device would find `s` as a whole.
    pub fn contains(&self, s: &str) -> bool {
        self.keys.contains(&normalize(s))
    }

    /// The number of distinct folded headwords.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Whether any headword is written in kana: a Japanese dictionary, not an
    /// English or Chinese one.
    pub fn is_japanese(&self) -> bool {
        self.keys
            .iter()
            .any(|k| k.chars().any(|c| ('\u{3041}'..='\u{3096}').contains(&c)))
    }

    /// Whether `path` has a dictionary or headword-list extension supported by [`Self::open`].
    pub fn is_supported_path(path: &Path) -> bool {
        path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "azw" | "azw3" | "mobi" | "prc" | "gz" | "txt" | "headwords"
            )
        })
    }

    /// Load and merge every Japanese dictionary or headword list directly inside `dir`.
    /// Non-Japanese dictionaries (without kana headwords) and unsupported files are skipped.
    /// Open errors are reported to stderr; returns `None` if no Japanese dictionary was loaded.
    pub fn load_dir(dir: &Path) -> Option<Self> {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if !Self::is_supported_path(&path) {
                    return None;
                }
                entry.metadata().ok()?.is_file().then_some(path)
            })
            .collect();
        paths.sort();

        let mut merged: Option<Self> = None;
        for path in paths {
            match Self::open(&path) {
                Ok(dict) if dict.is_japanese() => match merged.as_mut() {
                    Some(m) => m.extend(dict),
                    None => merged = Some(dict),
                },
                Ok(_) => {}
                Err(e) => eprintln!("kfxconv: lookup dictionary {}: {e}", path.display()),
            }
        }
        merged
    }

    /// Load and merge Japanese dictionaries from `dirs`, deduplicating canonicalized directory
    /// paths and skipping non-directories.
    pub fn load_from_dirs(dirs: impl IntoIterator<Item = PathBuf>) -> Option<Self> {
        let mut seen = HashSet::new();
        let mut merged: Option<Self> = None;
        for dir in dirs {
            if !dir.is_dir() {
                continue;
            }
            let canon = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
            if !seen.insert(canon) {
                continue;
            }
            if let Some(dict) = Self::load_dir(&dir) {
                match merged.as_mut() {
                    Some(m) => m.extend(dict),
                    None => merged = Some(dict),
                }
            }
        }
        merged
    }

    /// Add `other`'s headwords to these.
    pub fn extend(&mut self, other: LookupDict) {
        self.keys.extend(other.keys);
    }
}

/// The headword a MOBI index label states, folded by [`normalize`].
fn label_key(label: &str) -> String {
    normalize(&label.replace(PROLONGED_MARKS, "ー"))
}

/// Fold `s` the way the device compares a selection with a label: notation
/// dropped, katakana as hiragana. Folding twice changes nothing, so a headword
/// list may hold folded words.
pub fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| !IGNORED.contains(c))
        .map(|c| match c {
            'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
            c => c,
        })
        .collect()
}

fn bad(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("lookup dictionary: {what}"),
    )
}

fn be_u16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn be_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The records of a Palm database, by its record-offset table.
fn pdb_records(data: &[u8]) -> io::Result<Vec<&[u8]>> {
    let n = be_u16(data, 76).ok_or_else(|| bad("truncated header"))? as usize;
    let mut offsets = Vec::with_capacity(n + 1);
    for i in 0..n {
        offsets
            .push(be_u32(data, 78 + 8 * i).ok_or_else(|| bad("truncated record table"))? as usize);
    }
    offsets.push(data.len());
    (0..n)
        .map(|i| {
            let (a, b) = (offsets[i], offsets[i + 1]);
            data.get(a..b).ok_or_else(|| bad("record out of range"))
        })
        .collect()
}

/// Every label of the index whose header is record `first`. A label is either
/// UTF-8 or, when the header carries ORDT tables, a run of indexes into the
/// second ORDT table (one byte each, or two when the ORDT type is 0); an index
/// past the table is a code point in its own right.
fn index_labels(records: &[&[u8]], first: usize) -> io::Result<Vec<String>> {
    let header = *records
        .get(first)
        .ok_or_else(|| bad("index past the records"))?;
    if !header.starts_with(b"INDX") {
        return Err(bad("index header is not INDX"));
    }
    let data_records = be_u32(header, 24).ok_or_else(|| bad("truncated INDX"))? as usize;

    let ordt_type = be_u32(header, 0xa4).unwrap_or(0);
    let ordt_len = be_u32(header, 0xa8).unwrap_or(0) as usize;
    let ordt2_at = be_u32(header, 0xb0).unwrap_or(0) as usize;
    let ordt2: Option<Vec<u16>> = (ordt_len > 0
        && header.get(ordt2_at..ordt2_at + 4) == Some(b"ORDT".as_slice()))
    .then(|| {
        (0..ordt_len)
            .filter_map(|i| be_u16(header, ordt2_at + 4 + 2 * i))
            .collect()
    });

    let mut labels = Vec::new();
    for record in records.iter().skip(first + 1).take(data_records) {
        if !record.starts_with(b"INDX") {
            return Err(bad("index data record is not INDX"));
        }
        let (Some(idxt), Some(count)) = (be_u32(record, 20), be_u32(record, 24)) else {
            return Err(bad("truncated INDX data record"));
        };
        for i in 0..count as usize {
            let Some(at) = be_u16(record, idxt as usize + 4 + 2 * i) else {
                break;
            };
            let at = at as usize;
            let Some(&len) = record.get(at) else { break };
            let Some(raw) = record.get(at + 1..at + 1 + len as usize) else {
                break;
            };
            labels.push(match &ordt2 {
                Some(table) => decode_ordt(raw, table, ordt_type == 0),
                None => String::from_utf8_lossy(raw).into_owned(),
            });
        }
    }
    Ok(labels)
}

fn decode_ordt(raw: &[u8], table: &[u16], wide: bool) -> String {
    let codes: Box<dyn Iterator<Item = u32>> = if wide {
        Box::new(
            raw.chunks_exact(2)
                .map(|p| u16::from_be_bytes([p[0], p[1]]) as u32),
        )
    } else {
        Box::new(raw.iter().map(|&b| b as u32))
    };
    codes
        .filter_map(|code| {
            let cp = table.get(code as usize).map_or(code, |&c| c as u32);
            char::from_u32(cp)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_drops_notation_and_folds_kana() {
        assert_eq!(normalize("×竦む"), "竦む");
        assert_eq!(normalize("▽寸×莎"), "寸莎");
        assert_eq!(normalize("すく・む"), "すくむ");
        assert_eq!(normalize("マフラー"), "まふらー");
        assert_eq!(normalize("一字書（き）"), "一字書き");
        // `ゖ` is a prolonged mark in an index label, and `ヶ` folded elsewhere.
        assert_eq!(label_key("マフラ\u{3095}"), "まふらー");
        assert_eq!(label_key("三ヶ日"), "三ゖ日");
        assert_eq!(normalize(&label_key("三ヶ日")), "三ゖ日");
    }

    #[test]
    fn from_words_answers_membership_through_the_fold() {
        let d = LookupDict::from_words(["×竦む", "マフラー", "まほう‐つかい"]);
        assert!(d.contains("竦む"));
        assert!(d.contains("マフラー"));
        assert!(d.contains("マホウツカイ"));
        assert!(!d.contains("魔法少女"));
    }

    #[test]
    fn rejects_a_file_that_is_not_a_palm_database() {
        assert!(LookupDict::from_mobi(b"not a dictionary").is_err());
    }

    #[test]
    fn loads_headwords_from_text_and_gzip() {
        use std::io::Write;
        let text = "×竦む\nマフラー\n\nまほう‐つかい\n三ゖ日\n";
        let from_txt = LookupDict::from_headwords_text(text).unwrap();
        assert_eq!(from_txt.len(), 4);
        assert!(from_txt.contains("竦む"));
        assert!(from_txt.contains("マフラー"));
        assert!(from_txt.contains("マホウツカイ"));
        assert!(!from_txt.contains("魔法少女"));

        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(text.as_bytes()).unwrap();
        let gz = enc.finish().unwrap();
        let from_gz = LookupDict::from_headwords_gz(&gz).unwrap();
        assert_eq!(from_gz.len(), 4);
        assert!(from_gz.contains("竦む"));
        assert!(from_gz.contains("マフラー"));
        assert!(from_gz.contains("マホウツカイ"));
        assert!(from_gz.contains("三ヶ日"));
    }

    #[test]
    fn rejects_empty_headword_text() {
        assert!(LookupDict::from_headwords_text("\n  \n×\n").is_err());
    }

    #[test]
    fn loads_japanese_dictionaries_from_dirs_and_deduplicates() {
        use std::io::Write;
        use std::time::{SystemTime, UNIX_EPOCH};

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "kfxconv_lookup_dir_test_{}_{stamp}",
            std::process::id()
        ));
        let dir_a = base.join("a");
        let dir_b = base.join("b");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();

        // Japanese .txt headword list (includes kana so `is_japanese()` is true)
        std::fs::write(dir_a.join("ja.txt"), "七輪\n御猪口\nしちりん\n").unwrap();
        // English-only .txt should be skipped
        std::fs::write(dir_a.join("en.txt"), "hello\nworld\n").unwrap();
        // Unsupported extension should be skipped even with Japanese text
        std::fs::write(dir_a.join("ignored.md"), "魔法少女\n").unwrap();

        // Japanese .gz headword list in dir_b
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all("可能性\nかのうせい\n".as_bytes()).unwrap();
        let gz = enc.finish().unwrap();
        std::fs::write(dir_b.join("extra.headwords.gz"), gz).unwrap();

        // load_dir on dir_a skips English and unsupported files
        let only_a = LookupDict::load_dir(&dir_a).unwrap();
        assert_eq!(only_a.len(), 3);
        assert!(only_a.contains("七輪"));
        assert!(only_a.contains("御猪口"));
        assert!(!only_a.contains("hello"));
        assert!(!only_a.contains("魔法少女"));

        // load_from_dirs merges dir_a and dir_b and deduplicates repeated dirs
        let alias_a = dir_a.join(".").join("..");
        let merged = LookupDict::load_from_dirs([
            dir_a.clone(),
            dir_a.clone(),
            alias_a.join("a"),
            dir_b.clone(),
            base.join("missing"),
        ])
        .unwrap();
        assert_eq!(merged.len(), 5);
        assert!(merged.contains("七輪"));
        assert!(merged.contains("御猪口"));
        assert!(merged.contains("可能性"));

        // Only English -> None
        let en_only = base.join("en_only");
        std::fs::create_dir_all(&en_only).unwrap();
        std::fs::write(en_only.join("words.txt"), "apple\nbanana\n").unwrap();
        assert!(LookupDict::load_dir(&en_only).is_none());

        let _ = std::fs::remove_dir_all(&base);
    }
}
