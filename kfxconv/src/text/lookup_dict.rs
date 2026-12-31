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
use std::fs::File;
use std::hash::BuildHasher;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use hashbrown::hash_table::{Entry, HashTable};

/// What a MOBI index label holds in place of `ー`: one mark per preceding vowel
/// (`マフラー` is stored `マフラゕ`). Anywhere else these are kana, `ゖ` being the
/// fold of `ヶ`.
const PROLONGED_MARKS: &[char] = &['\u{3095}', '\u{3096}', '\u{3097}', '\u{3098}', '\u{309F}'];

/// MOBI header offsets, from the start of record 0, of the two indexes whose
/// labels are headwords.
const ORTH_INDEX: usize = 40;
const KEYS_INDEX: usize = 52;

/// A dictionary's headwords, each folded by [`normalize`].
///
/// The words lie end to end in one string, and the table holds where each one
/// is: a dictionary has some 450,000, and a `String` apiece takes longer to
/// allocate and free than the index takes to read.
#[derive(Debug, Default)]
pub struct LookupDict {
    text: String,
    /// The byte range of each distinct word in `text`.
    words: HashTable<(usize, usize)>,
    hasher: hashbrown::DefaultHashBuilder,
}

impl LookupDict {
    /// Read the headwords of a MOBI dictionary or headword list (`.gz`/`.txt`) at `path`.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let mut file = File::open(path)?;
        let mut magic = Vec::new();
        file.by_ref().take(2).read_to_end(&mut magic)?;
        file.rewind()?;
        if magic == [0x1f, 0x8b] {
            return Self::from_headwords_gz(file);
        }
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("txt") || e.eq_ignore_ascii_case("headwords"))
        {
            let mut data = Vec::new();
            file.read_to_end(&mut data)?;
            let text = std::str::from_utf8(&data).map_err(|_| bad("non-utf8 headword list"))?;
            return Self::from_headwords_text(text);
        }
        Self::from_mobi(file)
    }

    /// Read headwords from a newline-delimited UTF-8 text list.
    pub fn from_headwords_text(text: &str) -> io::Result<Self> {
        Self::from_words(text.lines()).or_no_headwords()
    }

    /// Read headwords from a gzip-compressed newline-delimited UTF-8 text list.
    pub fn from_headwords_gz(data: impl Read) -> io::Result<Self> {
        let mut text = String::new();
        GzDecoder::new(data).read_to_string(&mut text)?;
        Self::from_headwords_text(&text)
    }

    /// Read the headwords of a MOBI dictionary. Of a file that is mostly entry
    /// text, only the index records are read.
    pub fn from_mobi(data: impl Read + Seek) -> io::Result<Self> {
        let mut pdb = Pdb::open(data)?;
        let record0 = pdb.record(0)?;
        let mut dict = Self::default();
        for offset in [ORTH_INDEX, KEYS_INDEX] {
            let Some(first) = be_u32(&record0, offset) else {
                continue;
            };
            if first == u32::MAX {
                continue;
            }
            dict.add_index(&mut pdb, first as usize)?;
        }
        dict.or_no_headwords()
    }

    /// Build a dictionary from headwords directly.
    pub fn from_words<'a>(words: impl IntoIterator<Item = &'a str>) -> Self {
        let mut dict = Self::default();
        for word in words {
            dict.insert(word.chars());
        }
        dict
    }

    /// Make room for `more` words. Growing the table hashes every word again,
    /// which for a whole dictionary takes longer than filling it.
    fn reserve(&mut self, more: usize) {
        let (text, hasher) = (&self.text, &self.hasher);
        self.words
            .reserve(more, |&(a, b)| hasher.hash_one(&text[a..b]));
    }

    fn or_no_headwords(self) -> io::Result<Self> {
        if self.is_empty() {
            return Err(bad("no headword index"));
        }
        Ok(self)
    }

    /// Add the headword `chars` spells, folded, unless it is there or empty.
    fn insert(&mut self, chars: impl Iterator<Item = char>) {
        let start = self.text.len();
        self.text.extend(chars.filter_map(fold));
        let (text, hasher) = (&self.text, &self.hasher);
        let word = &text[start..];
        let is_new = !word.is_empty()
            && match self.words.entry(
                hasher.hash_one(word),
                |&(a, b)| text[a..b] == *word,
                |&(a, b)| hasher.hash_one(&text[a..b]),
            ) {
                Entry::Occupied(_) => false,
                Entry::Vacant(slot) => {
                    slot.insert((start, text.len()));
                    true
                }
            };
        if !is_new {
            self.text.truncate(start);
        }
    }

    /// Whether the device would find `s` as a whole.
    pub fn contains(&self, s: &str) -> bool {
        let word = normalize(s);
        self.words
            .find(self.hasher.hash_one(word.as_str()), |&(a, b)| {
                self.text[a..b] == word
            })
            .is_some()
    }

    /// The number of distinct folded headwords.
    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Whether any headword is written in kana: a Japanese dictionary, not an
    /// English or Chinese one.
    pub fn is_japanese(&self) -> bool {
        self.text
            .chars()
            .any(|c| ('\u{3041}'..='\u{3096}').contains(&c))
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

    /// Load and merge every Japanese dictionary or headword list directly inside `dir`, or
    /// inside its `japanese` folder where it has one: `dir` may be the folder of every language.
    /// Non-Japanese dictionaries (without kana headwords) and unsupported files are skipped.
    /// Open errors are reported to stderr; returns `None` if no Japanese dictionary was loaded.
    pub fn load_dir(dir: &Path) -> Option<Self> {
        let japanese = dir.join("japanese");
        let dir = if japanese.is_dir() { &japanese } else { dir };
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            // `is_dir` follows a symbolic link. A broken one stays, for `open` to report.
            .filter(|path| Self::is_supported_path(path) && !path.is_dir())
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
        self.reserve(other.len());
        for &(a, b) in &other.words {
            self.insert(other.text[a..b].chars());
        }
    }

    /// Add every label of the index whose header is record `first`. A label is
    /// either UTF-8 or, when the header carries ORDT tables, a run of indexes
    /// into the second ORDT table (one byte each, or two when the ORDT type is
    /// 0); an index past the table is a code point in its own right.
    fn add_index(&mut self, pdb: &mut Pdb<impl Read + Seek>, first: usize) -> io::Result<()> {
        let header = pdb
            .record(first)
            .map_err(|_| bad("index past the records"))?;
        if !header.starts_with(b"INDX") {
            return Err(bad("index header is not INDX"));
        }
        let data_records = be_u32(&header, 24).ok_or_else(|| bad("truncated INDX"))? as usize;

        let ordt_type = be_u32(&header, 0xa4).unwrap_or(0);
        let ordt_len = be_u32(&header, 0xa8).unwrap_or(0) as usize;
        let ordt2_at = be_u32(&header, 0xb0).unwrap_or(0) as usize;
        let ordt2: Option<Vec<u16>> = (ordt_len > 0
            && header.get(ordt2_at..ordt2_at + 4) == Some(b"ORDT".as_slice()))
        .then(|| {
            (0..ordt_len)
                .map_while(|i| be_u16(&header, ordt2_at + 4 + 2 * i))
                .collect()
        });

        // A label takes 3 bytes at least: its length and its place in the IDXT.
        // The bound keeps a damaged count from reserving more than that.
        let end = pdb.len().min((first + 1).saturating_add(data_records));
        let index_bytes = pdb.offsets[end].saturating_sub(pdb.offsets[first + 1]);
        let labels = be_u32(&header, 36).unwrap_or(0) as usize;
        self.reserve(labels.min(index_bytes as usize / 3));

        for i in first + 1..end {
            let record = pdb.record(i)?;
            if !record.starts_with(b"INDX") {
                return Err(bad("index data record is not INDX"));
            }
            let (Some(idxt), Some(count)) = (be_u32(&record, 20), be_u32(&record, 24)) else {
                return Err(bad("truncated INDX data record"));
            };
            for i in 0..count as usize {
                let Some(at) = be_u16(&record, idxt as usize + 4 + 2 * i) else {
                    break;
                };
                let at = at as usize;
                let Some(&len) = record.get(at) else { break };
                let Some(raw) = record.get(at + 1..at + 1 + len as usize) else {
                    break;
                };
                match &ordt2 {
                    Some(table) if ordt_type == 0 => {
                        let codes = raw
                            .chunks_exact(2)
                            .map(|p| u16::from_be_bytes([p[0], p[1]]));
                        self.insert(label_chars(ordt_chars(codes, table)));
                    }
                    Some(table) => {
                        let codes = raw.iter().map(|&b| u16::from(b));
                        self.insert(label_chars(ordt_chars(codes, table)));
                    }
                    None => self.insert(label_chars(String::from_utf8_lossy(raw).chars())),
                }
            }
        }
        Ok(())
    }
}

/// The characters a MOBI index label states, its [`PROLONGED_MARKS`] as `ー`.
fn label_chars(label: impl Iterator<Item = char>) -> impl Iterator<Item = char> {
    label.map(|c| {
        if PROLONGED_MARKS.contains(&c) {
            'ー'
        } else {
            c
        }
    })
}

/// The characters `codes` stand for in an ORDT `table`.
fn ordt_chars(codes: impl Iterator<Item = u16>, table: &[u16]) -> impl Iterator<Item = char> {
    codes.filter_map(|code| {
        let cp = table.get(usize::from(code)).copied().unwrap_or(code);
        char::from_u32(u32::from(cp))
    })
}

/// Fold `s` the way the device compares a selection with a label: notation
/// dropped, katakana as hiragana. Folding twice changes nothing, so a headword
/// list may hold folded words.
pub fn normalize(s: &str) -> String {
    s.chars().filter_map(fold).collect()
}

/// [`normalize`] for one character: `None` for notation the dictionary writes
/// into its labels that the device ignores when it compares a selection
/// against them. That is 大辞泉's `×` (表外漢字) and `▽` (表外音訓), the reading
/// separators `‐` and `・`, and bracketing.
fn fold(c: char) -> Option<char> {
    match c {
        '×' | '▽' | '‐' | '・' | '（' | '）' | '(' | ')' | '＝' | '=' | '〔' | '〕' | '［'
        | '］' | '[' | ']' | '〈' | '〉' | '《' | '》' | '｛' | '｝' | ' ' | '\u{3000}' | '-'
        | '‧' | '·' => None,
        'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60),
        c => Some(c),
    }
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

/// A Palm database, read a record at a time.
struct Pdb<R> {
    data: R,
    /// Where each record starts, then the length of the file.
    offsets: Vec<u64>,
}

impl<R: Read + Seek> Pdb<R> {
    fn open(mut data: R) -> io::Result<Self> {
        let len = data.seek(SeekFrom::End(0))?;
        data.rewind()?;
        let mut header = [0; 78];
        data.read_exact(&mut header)
            .map_err(|_| bad("truncated header"))?;
        let n = usize::from(u16::from_be_bytes([header[76], header[77]]));
        let mut table = vec![0; 8 * n];
        data.read_exact(&mut table)
            .map_err(|_| bad("truncated record table"))?;
        let offsets = table
            .chunks_exact(8)
            .map(|e| u64::from(u32::from_be_bytes([e[0], e[1], e[2], e[3]])))
            .chain([len])
            .collect();
        Ok(Self { data, offsets })
    }

    /// The number of records.
    fn len(&self) -> usize {
        self.offsets.len() - 1
    }

    fn record(&mut self, i: usize) -> io::Result<Vec<u8>> {
        let (Some(&start), Some(&end)) = (self.offsets.get(i), self.offsets.get(i + 1)) else {
            return Err(bad("no such record"));
        };
        let file_len = self.offsets[self.len()];
        if start > end || end > file_len {
            return Err(bad("record out of range"));
        }
        self.data.seek(SeekFrom::Start(start))?;
        let mut record = vec![0; (end - start) as usize];
        self.data.read_exact(&mut record)?;
        Ok(record)
    }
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
        let label_key = |s: &str| normalize(&label_chars(s.chars()).collect::<String>());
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
        assert!(LookupDict::from_mobi(io::Cursor::new(b"not a dictionary")).is_err());
    }

    #[test]
    fn loads_headwords_from_text_gzip_and_mobi() {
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
        let from_gz = LookupDict::from_headwords_gz(gz.as_slice()).unwrap();
        assert_eq!(from_gz.len(), 4);
        assert!(from_gz.contains("竦む"));
        assert!(from_gz.contains("マフラー"));
        assert!(from_gz.contains("マホウツカイ"));
        assert!(from_gz.contains("三ヶ日"));

        // One index in UTF-8, whose header counts far more labels than there
        // are, and one in two-byte ORDT codes.
        let utf8 = ["マフラ\u{3095}", "まほう‐つかい"].map(|w| w.as_bytes().to_vec());
        let table: Vec<u16> = "竦×む".encode_utf16().collect();
        let codes = [vec![0, 1, 0, 0, 0, 2], vec![0, 0, 0, 2]];
        let mobi = palm_database(&[
            &be_u32s(56, &[(ORTH_INDEX, 1), (KEYS_INDEX, 3)]),
            &index_header(u32::MAX, &[]),
            &index_record(&utf8),
            &index_header(2, &table),
            &index_record(&codes),
        ]);
        let from_mobi = LookupDict::from_mobi(io::Cursor::new(&mobi)).unwrap();
        assert_eq!(from_mobi.len(), 3);
        for word in ["マフラー", "マホウツカイ", "竦む"] {
            assert!(from_mobi.contains(word), "{word}");
        }
        assert!(LookupDict::from_mobi(io::Cursor::new(&mobi[..mobi.len() - 200])).is_err());
    }

    /// `len` zero bytes with each big-endian value written at its offset.
    fn be_u32s(len: usize, values: &[(usize, u32)]) -> Vec<u8> {
        let mut out = vec![0; len];
        for &(at, value) in values {
            out[at..at + 4].copy_from_slice(&value.to_be_bytes());
        }
        out
    }

    fn index_header(labels: u32, ordt: &[u16]) -> Vec<u8> {
        let mut out = be_u32s(
            0xc0,
            &[
                (24, 1),
                (36, labels),
                (0xa8, ordt.len() as u32),
                (0xb0, 0xc0),
            ],
        );
        out[..4].copy_from_slice(b"INDX");
        out.extend(b"ORDT");
        out.extend(ordt.iter().flat_map(|c| c.to_be_bytes()));
        out
    }

    fn index_record(labels: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0; 28];
        let mut idxt = b"IDXT".to_vec();
        for label in labels {
            idxt.extend((out.len() as u16).to_be_bytes());
            out.push(label.len() as u8);
            out.extend(label);
        }
        let at = out.len() as u32;
        out[..4].copy_from_slice(b"INDX");
        out[20..24].copy_from_slice(&at.to_be_bytes());
        out[24..28].copy_from_slice(&(labels.len() as u32).to_be_bytes());
        out.extend(idxt);
        out
    }

    fn palm_database(records: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![0; 76];
        out.extend((records.len() as u16).to_be_bytes());
        let mut at = 78 + 8 * records.len();
        for record in records {
            out.extend((at as u32).to_be_bytes());
            out.extend([0; 4]);
            at += record.len();
        }
        out.extend(records.concat());
        out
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

        // Of a folder of every language, only the `japanese` one is read
        let every = base.join("every");
        std::fs::create_dir_all(every.join("japanese")).unwrap();
        std::fs::write(every.join("beside.txt"), "ちゅうごくご\n").unwrap();
        std::fs::write(every.join("japanese/ja.txt"), "にほんご\n").unwrap();
        for dir in [every.join("japanese"), every] {
            let dict = LookupDict::load_dir(&dir).unwrap();
            assert_eq!(dict.len(), 1);
            assert!(dict.contains("にほんご"));
        }

        // A symbolic link to a dictionary is read as the dictionary
        #[cfg(unix)]
        {
            let linked = base.join("linked");
            std::fs::create_dir_all(&linked).unwrap();
            std::os::unix::fs::symlink(dir_a.join("ja.txt"), linked.join("ja.txt")).unwrap();
            assert_eq!(LookupDict::load_dir(&linked).unwrap().len(), 3);
        }

        // Only English -> None
        let en_only = base.join("en_only");
        std::fs::create_dir_all(&en_only).unwrap();
        std::fs::write(en_only.join("words.txt"), "apple\nbanana\n").unwrap();
        assert!(LookupDict::load_dir(&en_only).is_none());

        let _ = std::fs::remove_dir_all(&base);
    }
}
