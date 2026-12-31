//! Ruby validation — extract `(base, annotation)` pairs independently from
//! the source EPUB and from the converted KFX, then compare as multisets.

use std::collections::HashMap;

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::formats::kfx::ion::IonValue;
use crate::formats::kfx::symbols::KfxSymbol;
use crate::validate::pair::{BookPair, Entity, Epub, Kfx};

/// A single ruby pair: base text plus its annotation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RubyPair {
    pub base: String,
    pub annotation: String,
}

impl RubyPair {
    fn from_trimmed(base: &str, annotation: &str) -> Self {
        Self {
            base: base.trim().to_string(),
            annotation: annotation.trim().to_string(),
        }
    }
}

/// Result of comparing EPUB-side and KFX-side pair sets. Direction-neutral:
/// `only_in_epub` and `only_in_kfx` read against the ground-truth side named
/// by [`crate::validate::Direction`].
#[derive(Debug, Default)]
pub struct Report {
    pub epub_pairs: Vec<RubyPair>,
    pub kfx_pairs: Vec<RubyPair>,
    /// Pairs present in EPUB but not in KFX. In EPUB→KFX, these are pairs
    /// kfxconv dropped or mispaired. In KFX→EPUB, these are pairs kfxconv fabricated.
    pub only_in_epub: Vec<(RubyPair, usize)>,
    /// Pairs present in KFX but not in EPUB. In EPUB→KFX, these are pairs
    /// kfxconv fabricated. In KFX→EPUB, these are pairs kfxconv dropped or mispaired.
    pub only_in_kfx: Vec<(RubyPair, usize)>,
    /// Pairs present in both, with min(epub_count, kfx_count) per unique pair.
    pub matched: usize,
}

impl Report {
    pub fn is_clean(&self) -> bool {
        self.only_in_epub.is_empty() && self.only_in_kfx.is_empty()
    }

    /// The share of the source side's pairs the target kept; 1 for a source with none.
    pub fn preservation_ratio(&self, dir: super::Direction) -> f64 {
        let source = if dir.epub_is_source() {
            self.epub_pairs.len()
        } else {
            self.kfx_pairs.len()
        };
        if source == 0 {
            return 1.0;
        }
        self.matched as f64 / source as f64
    }

    pub fn print_summary(&self, dir: super::Direction) {
        println!("EPUB pairs:    {}", self.epub_pairs.len());
        println!("KFX pairs:     {}", self.kfx_pairs.len());
        println!("Matched:       {}", self.matched);
        let epub_only_total: usize = self.only_in_epub.iter().map(|(_, n)| n).sum();
        let kfx_only_total: usize = self.only_in_kfx.iter().map(|(_, n)| n).sum();
        let (dropped, dropped_n, fabricated, fabricated_n) = if dir.epub_is_source() {
            // EPUB→KFX: EPUB-only = dropped by kfxconv; KFX-only = fabricated.
            (
                &self.only_in_epub,
                epub_only_total,
                &self.only_in_kfx,
                kfx_only_total,
            )
        } else {
            // KFX→EPUB: KFX-only = dropped by kfxconv; EPUB-only = fabricated.
            (
                &self.only_in_kfx,
                kfx_only_total,
                &self.only_in_epub,
                epub_only_total,
            )
        };
        println!(
            "Dropped (missing in {}): {} ({} unique)",
            dir.target_label(),
            dropped_n,
            dropped.len()
        );
        println!(
            "Fabricated (extra in {}): {} ({} unique)",
            dir.target_label(),
            fabricated_n,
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
                "\n--- Dropped (in source {}, missing from {}) [first {}] ---",
                dir.source_label(),
                dir.target_label(),
                limit
            );
            for (pair, n) in dropped.iter().take(limit) {
                println!("  ({}×)  {}  →  {}", n, pair.base, pair.annotation);
            }
            if dropped.len() > limit {
                println!("  ... and {} more unique pairs", dropped.len() - limit);
            }
        }
        if !fabricated.is_empty() {
            println!(
                "\n--- Fabricated (in {}, not in source {}) [first {}] ---",
                dir.target_label(),
                dir.source_label(),
                limit
            );
            for (pair, n) in fabricated.iter().take(limit) {
                println!("  ({}×)  {}  →  {}", n, pair.base, pair.annotation);
            }
            if fabricated.len() > limit {
                println!("  ... and {} more unique pairs", fabricated.len() - limit);
            }
        }
    }
}

/// Compare ruby pairs across both sides. Direction-neutral — caller interprets
/// the resulting `only_in_epub` / `only_in_kfx` per conversion direction.
pub fn validate(pair: &BookPair) -> Report {
    let epub_pairs = extract_pairs_from_epub(&pair.epub);
    let kfx_pairs = extract_pairs_from_kfx(&pair.kfx);

    // Multiset diff: count occurrences of each pair on both sides.
    let mut epub_counts: HashMap<RubyPair, usize> = HashMap::new();
    for p in &epub_pairs {
        *epub_counts.entry(p.clone()).or_insert(0) += 1;
    }
    let mut kfx_counts: HashMap<RubyPair, usize> = HashMap::new();
    for p in &kfx_pairs {
        *kfx_counts.entry(p.clone()).or_insert(0) += 1;
    }

    let mut only_in_epub: Vec<(RubyPair, usize)> = Vec::new();
    let mut only_in_kfx: Vec<(RubyPair, usize)> = Vec::new();
    let mut matched: usize = 0;

    for (pair, ecount) in &epub_counts {
        let kcount = kfx_counts.get(pair).copied().unwrap_or(0);
        matched += ecount.min(&kcount).to_owned();
        if ecount > &kcount {
            only_in_epub.push((pair.clone(), ecount - kcount));
        }
    }
    for (pair, kcount) in &kfx_counts {
        let ecount = epub_counts.get(pair).copied().unwrap_or(0);
        if kcount > &ecount {
            only_in_kfx.push((pair.clone(), kcount - ecount));
        }
    }

    // Sort by frequency descending so the worst offenders surface first.
    only_in_epub.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.base.cmp(&b.0.base)));
    only_in_kfx.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.base.cmp(&b.0.base)));

    Report {
        epub_pairs,
        kfx_pairs,
        only_in_epub,
        only_in_kfx,
        matched,
    }
}

// ============================================================================

/// Extract ruby pairs from a source EPUB. Spine order is preserved.
pub fn extract_pairs_from_epub(epub: &Epub) -> Vec<RubyPair> {
    let mut pairs = Vec::new();
    for doc in epub.docs() {
        extract_pairs_from_xhtml(epub.visible(doc), &mut pairs);
    }
    pairs
}

/// The ruby element a walk is inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RubyState {
    /// Not inside any ruby-related element.
    Outside,
    /// Inside `<ruby>` but not yet inside an rb/rt/rp child — text here
    /// becomes implicit base (e.g. `<ruby>漢<rt>かん</rt></ruby>`).
    InRuby,
    /// Inside `<rb>` — text accumulates as base for the current pair.
    InRb,
    /// Inside `<rt>` — text accumulates as the annotation.
    InRt,
    /// Inside `<rp>` — fallback parens, skipped entirely.
    InRp,
}

/// A run of bases and the readings that follow it.
#[derive(Default)]
struct RubyRun {
    bases: Vec<String>,
    /// Whether an `<rb>` holds the last of `bases`: the next one starts another.
    explicit: bool,
    readings: Vec<String>,
}

impl RubyRun {
    fn start_base(&mut self, out: &mut Vec<RubyPair>) {
        self.end_before_base(out);
        if self.explicit || self.bases.is_empty() {
            self.bases.push(String::new());
        }
        self.explicit = true;
    }

    fn push_base(&mut self, text: &str, out: &mut Vec<RubyPair>) {
        if !self.readings.is_empty() {
            if text.trim().is_empty() {
                return;
            }
            self.end_before_base(out);
        }
        match self.bases.last_mut() {
            Some(base) => base.push_str(text),
            None => self.bases.push(text.to_string()),
        }
    }

    fn end_before_base(&mut self, out: &mut Vec<RubyPair>) {
        if !self.readings.is_empty() {
            std::mem::take(self).pair(out);
        }
    }

    /// The nth base takes the nth reading, the last base those left over, and a
    /// base without a reading makes no pair.
    fn pair(self, out: &mut Vec<RubyPair>) {
        let last = self.bases.len().saturating_sub(1);
        for (i, base) in self.bases.iter().enumerate() {
            let end = if i == last {
                self.readings.len()
            } else {
                self.readings.len().min(i + 1)
            };
            if let Some(readings) = self.readings.get(i..end).filter(|r| !r.is_empty())
                && !base.is_empty()
            {
                out.push(RubyPair::from_trimmed(base, &readings.concat()));
            }
        }
    }
}

/// Walk a single XHTML document and append all ruby pairs to `out`.
pub fn extract_pairs_from_xhtml(xhtml: &str, out: &mut Vec<RubyPair>) {
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().trim_text(false);

    let mut state = RubyState::Outside;
    let mut run = RubyRun::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "ruby" => {
                    state = RubyState::InRuby;
                    run = RubyRun::default();
                }
                "rb" if state != RubyState::Outside => {
                    state = RubyState::InRb;
                    run.start_base(out);
                }
                "rt" if state != RubyState::Outside => {
                    state = RubyState::InRt;
                    run.readings.push(String::new());
                }
                "rp" if state != RubyState::Outside => {
                    state = RubyState::InRp;
                }
                _ => {}
            },
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "ruby" => {
                    state = RubyState::Outside;
                    std::mem::take(&mut run).pair(out);
                }
                "rb" | "rt" | "rp" if state != RubyState::Outside => {
                    state = RubyState::InRuby;
                }
                _ => {}
            },
            // A self-closing rt is an empty reading.
            Ok(Event::Empty(e)) => {
                if e.local_name().as_ref() == "rt" && state != RubyState::Outside {
                    run.readings.push(String::new());
                }
            }
            Ok(Event::Text(e)) => push_ruby_text(state, &e, &mut run, out),
            Ok(Event::CData(e)) => push_ruby_text(state, &e, &mut run, out),
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
}

fn push_ruby_text(state: RubyState, text: &str, run: &mut RubyRun, out: &mut Vec<RubyPair>) {
    match state {
        RubyState::Outside | RubyState::InRp => {}
        RubyState::InRuby | RubyState::InRb => run.push_base(text, out),
        RubyState::InRt => {
            if let Some(reading) = run.readings.last_mut() {
                reading.push_str(text);
            }
        }
    }
}

// ============================================================================

/// Extract ruby pairs from a converted KFX file. Storyline order is preserved.
pub fn extract_pairs_from_kfx(kfx: &Kfx) -> Vec<RubyPair> {
    let resolve_sym = |id: u64| kfx.resolve(id);

    // Pass 1: build content_map (name → Vec<String>) and ruby_lookup
    // (ruby_name → Vec<annotation> indexed by ruby_id-1).
    let mut content_map: HashMap<String, Vec<String>> = HashMap::new();
    let mut ruby_lookup: HashMap<String, Vec<String>> = HashMap::new();
    let mut storyline_locs: Vec<&Entity> = Vec::new();

    let content_type = KfxSymbol::Content as u32;
    let ruby_content_type = KfxSymbol::RubyContent as u32;
    let storyline_type = KfxSymbol::Storyline as u32;

    for ent in kfx.entities() {
        if ent.type_id == storyline_type {
            storyline_locs.push(ent);
            continue;
        }
        if ent.type_id != content_type && ent.type_id != ruby_content_type {
            continue;
        }
        let Some(value) = kfx.value(ent) else {
            continue;
        };

        if ent.type_id == content_type {
            if let Some((name, texts)) = extract_content_texts(value, &resolve_sym) {
                content_map.insert(name, texts);
            }
        } else if ent.type_id == ruby_content_type
            && let Some((ruby_name, annotations)) = extract_ruby_content(value, &resolve_sym)
        {
            ruby_lookup.insert(ruby_name, annotations);
        }
    }

    // Pass 2: walk every storyline, collect pairs in document order.
    let mut pairs = Vec::new();
    for ent in &storyline_locs {
        let Some(value) = kfx.value(ent) else {
            continue;
        };
        collect_pairs_from_ion(value, &content_map, &ruby_lookup, &resolve_sym, &mut pairs);
    }

    pairs
}

/// True for a content_list member struct carrying a `type` field: a child
/// element. Each occupies one position in the parent's style_event offset
/// space, where only bare-string runs contribute per character.
fn is_child_element<F>(fields: &[(u64, IonValue)], resolve_sym: &F) -> bool
where
    F: Fn(u64) -> String,
{
    fields.iter().any(|(k, _)| resolve_sym(*k) == "type")
}

fn extract_content_texts<F>(value: &IonValue, resolve_sym: &F) -> Option<(String, Vec<String>)>
where
    F: Fn(u64) -> String,
{
    let inner = match value {
        IonValue::Annotated(_, inner) => inner.as_ref(),
        _ => value,
    };
    let IonValue::Struct(fields) = inner else {
        return None;
    };
    let mut name = String::new();
    let mut texts: Vec<String> = Vec::new();
    for (k, v) in fields {
        match resolve_sym(*k).as_str() {
            "name" => {
                if let IonValue::Symbol(s) = v {
                    name = resolve_sym(*s);
                } else if let IonValue::String(s) = v {
                    name = s.clone();
                }
            }
            "content_list" => {
                if let IonValue::List(items) = v {
                    for item in items {
                        if let IonValue::String(s) = item {
                            texts.push(s.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if name.is_empty() {
        None
    } else {
        Some((name, texts))
    }
}

fn extract_ruby_content<F>(value: &IonValue, resolve_sym: &F) -> Option<(String, Vec<String>)>
where
    F: Fn(u64) -> String,
{
    let inner = match value {
        IonValue::Annotated(_, inner) => inner.as_ref(),
        _ => value,
    };
    let IonValue::Struct(fields) = inner else {
        return None;
    };

    let mut ruby_name = String::new();
    let mut annotations: Vec<String> = Vec::new();
    for (k, v) in fields {
        match resolve_sym(*k).as_str() {
            "ruby_name" => {
                if let IonValue::Symbol(s) = v {
                    ruby_name = resolve_sym(*s);
                }
            }
            "content_list" => {
                if let IonValue::List(items) = v {
                    for item in items {
                        let IonValue::Struct(item_fields) = item else {
                            continue;
                        };
                        let mut content = String::new();
                        let mut ruby_id: i64 = 0;
                        for (ik, iv) in item_fields {
                            match resolve_sym(*ik).as_str() {
                                "content" => {
                                    if let IonValue::String(s) = iv {
                                        content = s.clone();
                                    }
                                }
                                "ruby_id" => {
                                    if let IonValue::Int(n) = iv {
                                        ruby_id = *n;
                                    }
                                }
                                _ => {}
                            }
                        }
                        if ruby_id > 0 {
                            let idx = (ruby_id - 1) as usize;
                            while annotations.len() <= idx {
                                annotations.push(String::new());
                            }
                            annotations[idx] = content;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if ruby_name.is_empty() {
        None
    } else {
        Some((ruby_name, annotations))
    }
}

fn collect_pairs_from_ion<F>(
    value: &IonValue,
    content_map: &HashMap<String, Vec<String>>,
    ruby_lookup: &HashMap<String, Vec<String>>,
    resolve_sym: &F,
    pairs: &mut Vec<RubyPair>,
) where
    F: Fn(u64) -> String,
{
    match value {
        IonValue::Struct(fields) => {
            // Base text of a text element with style_events, one pair per ruby
            // style_event. It arrives as a content ref (name + index), an
            // inline string, or the interleave shape (see `is_child_element`).
            let mut content_name = String::new();
            let mut content_index: i64 = -1;
            let mut inline_text: Option<String> = None;
            let mut interleave: Option<Vec<char>> = None;
            let mut style_events: Option<&Vec<IonValue>> = None;
            for (k, v) in fields {
                match resolve_sym(*k).as_str() {
                    "content" => match v.unwrap_annotated() {
                        IonValue::Struct(cfields) => {
                            for (ck, cv) in cfields {
                                match resolve_sym(*ck).as_str() {
                                    "name" => {
                                        if let IonValue::Symbol(s) = cv {
                                            content_name = resolve_sym(*s);
                                        }
                                    }
                                    "index" => {
                                        if let IonValue::Int(n) = cv {
                                            content_index = *n;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        // Storylines can inline an element's text directly.
                        IonValue::String(s) => inline_text = Some(s.clone()),
                        _ => {}
                    },
                    "content_list" => {
                        if let IonValue::List(items) = v {
                            let mut buf: Vec<char> = Vec::new();
                            let mut saw_run = false;
                            for item in items {
                                match item.unwrap_annotated() {
                                    IonValue::String(s) => {
                                        saw_run = true;
                                        buf.extend(s.chars());
                                    }
                                    IonValue::Struct(sf) if is_child_element(sf, resolve_sym) => {
                                        buf.push('\u{FFFC}');
                                    }
                                    _ => {}
                                }
                            }
                            if saw_run {
                                interleave = Some(buf);
                            }
                        }
                    }
                    "style_events" => {
                        if let IonValue::List(items) = v {
                            style_events = Some(items);
                        }
                    }
                    _ => {}
                }
            }

            let element_chars: Option<Vec<char>> = if !content_name.is_empty() && content_index >= 0
            {
                content_map
                    .get(&content_name)
                    .and_then(|v| v.get(content_index as usize))
                    .map(|t| t.chars().collect())
            } else if let Some(t) = &inline_text {
                Some(t.chars().collect())
            } else {
                interleave
            };

            if let (Some(events), Some(chars)) = (style_events, element_chars) {
                for evt in events {
                    let IonValue::Struct(efields) = evt else {
                        continue;
                    };
                    let mut offset: i64 = -1;
                    let mut length: i64 = -1;
                    let mut ruby_name = String::new();
                    let mut ruby_id: i64 = 0;
                    // Sub-ranges from `ruby_id_list`: one style_event annotates
                    // several base spans, each with its own `ruby_id`, and each
                    // yields one pair.
                    let mut id_list: Vec<(i64, i64, i64)> = Vec::new();
                    for (k, v) in efields {
                        match resolve_sym(*k).as_str() {
                            "offset" => {
                                if let IonValue::Int(n) = v {
                                    offset = *n;
                                }
                            }
                            "length" => {
                                if let IonValue::Int(n) = v {
                                    length = *n;
                                }
                            }
                            "ruby_name" => {
                                if let IonValue::Symbol(s) = v {
                                    ruby_name = resolve_sym(*s);
                                }
                            }
                            "ruby_id" => {
                                if let IonValue::Int(n) = v {
                                    ruby_id = *n;
                                }
                            }
                            "ruby_id_list" => {
                                if let Some(entries) = v.as_list() {
                                    for entry in entries {
                                        let Some(ef) = entry.unwrap_annotated().as_struct() else {
                                            continue;
                                        };
                                        let (mut o, mut l, mut rid) = (0i64, 0i64, 0i64);
                                        for (ek, ev2) in ef {
                                            match resolve_sym(*ek).as_str() {
                                                "offset" => {
                                                    if let IonValue::Int(n) = ev2 {
                                                        o = *n;
                                                    }
                                                }
                                                "length" => {
                                                    if let IonValue::Int(n) = ev2 {
                                                        l = *n;
                                                    }
                                                }
                                                "ruby_id" => {
                                                    if let IonValue::Int(n) = ev2 {
                                                        rid = *n;
                                                    }
                                                }
                                                _ => {}
                                            }
                                        }
                                        if l > 0 && rid > 0 {
                                            id_list.push((o, l, rid));
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if offset < 0 || ruby_name.is_empty() {
                        continue;
                    }
                    // A `ruby_id` above 0 covers the whole [0, length) span. Below
                    // it, `ruby_id_list` carries the sub-ranges.
                    let ranges: Vec<(i64, i64, i64)> = if ruby_id > 0 {
                        vec![(0, length, ruby_id)]
                    } else {
                        id_list
                    };
                    for (sub_off, sub_len, rid) in ranges {
                        if sub_len <= 0 || rid <= 0 {
                            continue;
                        }
                        let start = (offset + sub_off).max(0) as usize;
                        let end = (start + sub_len as usize).min(chars.len());
                        if start < end {
                            let base: String = chars[start..end].iter().collect();
                            let annotation = ruby_lookup
                                .get(&ruby_name)
                                .and_then(|v| v.get((rid - 1) as usize))
                                .cloned()
                                .unwrap_or_default();
                            pairs.push(RubyPair::from_trimmed(&base, &annotation));
                        }
                    }
                }
            }

            // Recurse — storylines have nested content_list etc.
            for (_, v) in fields {
                collect_pairs_from_ion(v, content_map, ruby_lookup, resolve_sym, pairs);
            }
        }
        IonValue::List(items) => {
            for item in items {
                collect_pairs_from_ion(item, content_map, ruby_lookup, resolve_sym, pairs);
            }
        }
        IonValue::Annotated(_, inner) => {
            collect_pairs_from_ion(inner, content_map, ruby_lookup, resolve_sym, pairs);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xhtml_simple_ruby() {
        let mut pairs = Vec::new();
        extract_pairs_from_xhtml("<p><ruby>漢字<rt>かんじ</rt></ruby></p>", &mut pairs);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].base, "漢字");
        assert_eq!(pairs[0].annotation, "かんじ");
    }

    #[test]
    fn xhtml_explicit_rb() {
        let mut pairs = Vec::new();
        extract_pairs_from_xhtml(
            "<p><ruby><rb>漢字</rb><rt>かんじ</rt></ruby></p>",
            &mut pairs,
        );
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].base, "漢字");
        assert_eq!(pairs[0].annotation, "かんじ");
    }

    #[test]
    fn xhtml_compound_implicit() {
        let mut pairs = Vec::new();
        extract_pairs_from_xhtml(
            "<p><ruby>漢<rt>かん</rt>字<rt>じ</rt></ruby></p>",
            &mut pairs,
        );
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0], RubyPair::from_trimmed("漢", "かん"));
        assert_eq!(pairs[1], RubyPair::from_trimmed("字", "じ"));
    }

    #[test]
    fn xhtml_compound_explicit_rb() {
        let mut pairs = Vec::new();
        extract_pairs_from_xhtml(
            "<p><ruby><rb>漢</rb><rt>かん</rt><rb>字</rb><rt>じ</rt></ruby></p>",
            &mut pairs,
        );
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0], RubyPair::from_trimmed("漢", "かん"));
        assert_eq!(pairs[1], RubyPair::from_trimmed("字", "じ"));
    }

    /// The nth `<rb>` takes the nth `<rt>`, and the last one those left over.
    #[test]
    fn xhtml_bases_pair_with_readings_in_order() {
        for (ruby, expected) in [
            (
                "<rb>東</rb>\n<rb>京</rb><rp>(</rp><rt>とう</rt> <rt>きょう</rt><rp>)</rp>",
                vec![("東", "とう"), ("京", "きょう")],
            ),
            ("<rb>東</rb><rb>京</rb><rt>とう</rt>", vec![("東", "とう")]),
            (
                "<rb>東</rb><rb>京</rb><rt>とう</rt><rt>き</rt><rt>ょう</rt>",
                vec![("東", "とう"), ("京", "きょう")],
            ),
            ("漢<rt>か</rt><rt>ん</rt>", vec![("漢", "かん")]),
        ] {
            let mut pairs = Vec::new();
            extract_pairs_from_xhtml(&format!("<p><ruby>{ruby}</ruby></p>"), &mut pairs);
            let expected: Vec<_> = expected
                .iter()
                .map(|(base, reading)| RubyPair::from_trimmed(base, reading))
                .collect();
            assert_eq!(pairs, expected, "{ruby}");
        }
    }

    #[test]
    fn xhtml_rp_is_skipped() {
        let mut pairs = Vec::new();
        extract_pairs_from_xhtml(
            "<p><ruby>漢<rp>(</rp><rt>かん</rt><rp>)</rp></ruby></p>",
            &mut pairs,
        );
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0], RubyPair::from_trimmed("漢", "かん"));
    }

    #[test]
    fn xhtml_orphan_ruby_dropped() {
        let mut pairs = Vec::new();
        extract_pairs_from_xhtml("<p><ruby>orphan</ruby></p>", &mut pairs);
        assert!(pairs.is_empty());
    }

    #[test]
    fn xhtml_text_outside_ruby_ignored() {
        let mut pairs = Vec::new();
        extract_pairs_from_xhtml(
            "<p>before <ruby>A<rt>a</rt></ruby> middle <ruby>B<rt>b</rt></ruby> after</p>",
            &mut pairs,
        );
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0], RubyPair::from_trimmed("A", "a"));
        assert_eq!(pairs[1], RubyPair::from_trimmed("B", "b"));
    }
}
