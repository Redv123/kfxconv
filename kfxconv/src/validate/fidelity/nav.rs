//! Headings + TOC validation — verify that `<h1>`–`<h6>` from spine XHTML
//! and the OPF/NCX/nav table-of-contents survive into KFX's `book_navigation`
//! ($389) entity.

use crate::formats::epub::structure::{dir_of, rebase_toc};
use std::collections::HashMap;
use std::collections::HashSet;

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::formats::epub::{parse_nav_toc, parse_ncx};
use crate::formats::kfx::ion::IonValue;
use crate::formats::kfx::symbols::KfxSymbol;
use crate::model::TocEntry;
use crate::validate::pair::{BookPair, Epub, Kfx};

/// A nav_unit's resolved target inside KFX.
#[derive(Debug, Clone)]
pub struct NavTarget {
    /// Element ID the nav_unit jumps to.
    pub element_id: u64,
    /// Optional offset within the fragment.
    pub offset: u64,
}

/// A dangling nav target: target_position.id is not present in any storyline.
#[derive(Debug, Clone)]
pub struct DanglingNav {
    /// "headings" or "toc" — which container the dangling entry came from.
    pub container: String,
    pub target: NavTarget,
}

#[derive(Debug, Default)]
pub struct Report {
    // --- EPUB side ---
    /// Count of `<h1>`–`<h6>` per level in the EPUB spine (level → count).
    pub epub_headings_by_level: HashMap<u8, usize>,
    /// Recursive count of TOC entries from the richer of the EPUB 3 nav doc
    /// and the EPUB 2 NCX, the selection the importer makes. A retail EPUB
    /// pairs a full nav with a stub NCX, or the reverse.
    pub epub_toc_entry_count: usize,
    /// Count of TOC entries pointing at manifest items not in the spine.
    /// A manifest item outside the spine takes no KFX position-based
    /// navigation, and drops out of the count diff.
    pub epub_non_spine_toc_entries: usize,
    /// Whether the EPUB has any usable TOC (nav or NCX). If not, TOC checks are
    /// skipped.
    pub epub_has_toc: bool,
    /// Distinct `<content src>`/`<a href>` paths, everything before `#`, over
    /// all TOC entries. A well-formed TOC carries about one per top-level
    /// chapter; a value of 1 against many entries is a placeholder href.
    pub epub_distinct_toc_hrefs: usize,
    /// TOC paths (before `#`) that don't resolve to any manifest entry. Each one
    /// is a broken TOC link.
    pub epub_unresolved_toc_hrefs: Vec<String>,

    // --- KFX side ---
    /// Whether the KFX carries a headings nav container. Amazon KFX regularly
    /// ships none, and heading-level comparison runs only on one that does.
    pub kfx_has_headings_nav: bool,
    /// Count of nav_units under the KFX headings container, keyed by level.
    /// Only counts leaf entries (the inner ones with offsets), not the level
    /// group entry which `build_headings_entries` emits as a wrapper.
    pub kfx_headings_by_level: HashMap<u8, usize>,
    /// All NavUnit target_positions inside the headings container.
    pub kfx_heading_targets: Vec<NavTarget>,
    /// Flat count of TOC nav_units (counts every node with a target_position).
    pub kfx_toc_entry_count: usize,
    pub kfx_toc_targets: Vec<NavTarget>,

    // --- Defects ---
    /// Nav targets whose element_id isn't present in any storyline.
    pub dangling_nav: Vec<DanglingNav>,
    /// Per-level heading count discrepancies (epub - kfx), only listed
    /// when non-zero. Positive = kfxconv's converter dropped headings (in
    /// EPUB→KFX) or fabricated headings (in KFX→EPUB), depending on direction.
    pub heading_count_diffs: Vec<(u8, i64)>,
    /// TOC count discrepancy (epub - kfx). Only set when EPUB has NCX.
    pub toc_count_diff: Option<i64>,
}

impl Report {
    pub fn is_clean(&self) -> bool {
        self.dangling_nav.is_empty()
            && self.heading_count_diffs.is_empty()
            && self.toc_count_diff.unwrap_or(0) == 0
            && self.epub_unresolved_toc_hrefs.is_empty()
            && !self.toc_collapsed_to_placeholder()
    }

    /// True for a multi-entry TOC whose entries all point at one file: a
    /// placeholder href stamped over every entry. A real TOC carries at least
    /// one distinct path per chapter.
    pub fn toc_collapsed_to_placeholder(&self) -> bool {
        self.epub_has_toc && self.epub_toc_entry_count > 1 && self.epub_distinct_toc_hrefs <= 1
    }

    pub fn print_summary(&self, dir: super::Direction) {
        let epub_total: usize = self.epub_headings_by_level.values().sum();
        let kfx_total: usize = self.kfx_headings_by_level.values().sum();
        println!("EPUB headings:");
        for level in 1..=6u8 {
            let n = self
                .epub_headings_by_level
                .get(&level)
                .copied()
                .unwrap_or(0);
            if n > 0 {
                println!("  h{}:  {}", level, n);
            }
        }
        println!("  total: {}", epub_total);
        if self.kfx_has_headings_nav {
            println!("KFX headings nav (h1 intentionally not navigated):");
            for level in 2..=6u8 {
                let n = self.kfx_headings_by_level.get(&level).copied().unwrap_or(0);
                if n > 0 {
                    println!("  h{}:  {}", level, n);
                }
            }
            println!("  total: {}", kfx_total);
        } else {
            println!("KFX headings nav: (no headings container — comparison skipped)");
        }
        println!("TOC entries:");
        if self.epub_has_toc {
            if self.epub_non_spine_toc_entries > 0 {
                println!(
                    "  EPUB TOC:    {} ({} non-spine, can't be addressed in KFX)",
                    self.epub_toc_entry_count, self.epub_non_spine_toc_entries
                );
            } else {
                println!("  EPUB TOC:    {}", self.epub_toc_entry_count);
            }
        } else {
            println!("  EPUB TOC:    (none — TOC check skipped)");
        }
        println!("  KFX TOC nav: {}", self.kfx_toc_entry_count);
        if self.epub_has_toc {
            println!(
                "  EPUB TOC distinct hrefs: {} (of {} entries)",
                self.epub_distinct_toc_hrefs, self.epub_toc_entry_count
            );
        }
        println!(
            "Defects (source = {}, target = {}):",
            dir.source_label(),
            dir.target_label()
        );
        println!("  dangling nav targets:       {}", self.dangling_nav.len());
        println!(
            "  heading level diffs:        {}",
            self.heading_count_diffs.len()
        );
        println!(
            "  TOC hrefs not in manifest:  {}",
            self.epub_unresolved_toc_hrefs.len()
        );
        if self.toc_collapsed_to_placeholder() {
            println!(
                "  TOC collapsed to placeholder: {} of {} TOC entries share 1 href",
                self.epub_toc_entry_count, self.epub_toc_entry_count
            );
        }
        if let Some(d) = self.toc_count_diff {
            println!("  TOC count diff (epub-kfx):  {}", d);
        }
    }

    pub fn print_details(&self, limit: usize, _dir: super::Direction) {
        if !self.heading_count_diffs.is_empty() {
            println!("\n--- Heading level discrepancies (epub − kfx) ---");
            for (level, diff) in &self.heading_count_diffs {
                println!("  h{}:  {:+}", level, diff);
            }
        }
        if !self.epub_unresolved_toc_hrefs.is_empty() {
            println!("\n--- TOC targets not in manifest [first {}] ---", limit);
            for h in self.epub_unresolved_toc_hrefs.iter().take(limit) {
                println!("  {}", h);
            }
            if self.epub_unresolved_toc_hrefs.len() > limit {
                println!(
                    "  ... and {} more",
                    self.epub_unresolved_toc_hrefs.len() - limit
                );
            }
        }
        if !self.dangling_nav.is_empty() {
            println!(
                "\n--- Nav targets pointing at missing elements [first {}] ---",
                limit
            );
            for d in self.dangling_nav.iter().take(limit) {
                println!(
                    "  [{}]  element_id {}  +{}",
                    d.container, d.target.element_id, d.target.offset
                );
            }
            if self.dangling_nav.len() > limit {
                println!("  ... and {} more", self.dangling_nav.len() - limit);
            }
        }
    }
}

pub fn validate(pair: &BookPair) -> Report {
    let epub_side = extract_epub_nav(&pair.epub);
    let kfx = extract_kfx_nav(&pair.kfx);

    // Levels h2–h6: `export::kfx::level_to_symbol` maps h1 to `None`. The
    // comparison runs only on a KFX carrying a headings container, which
    // Amazon's own KFX regularly ships without.
    let mut heading_count_diffs: Vec<(u8, i64)> = Vec::new();
    if kfx.has_headings_container {
        for level in 2..=6u8 {
            let ep = epub_side
                .headings_by_level
                .get(&level)
                .copied()
                .unwrap_or(0) as i64;
            let kfx_c = kfx.headings_by_level.get(&level).copied().unwrap_or(0) as i64;
            if ep != kfx_c {
                heading_count_diffs.push((level, ep - kfx_c));
            }
        }
    }

    // The expected count drops non-spine entries, which position-based nav
    // cannot address, and the synthesized leading cover entry, which the
    // source NCX does not carry.
    let toc_count_diff = epub_side.has_toc.then(|| {
        let expected = epub_side
            .toc_entry_count
            .saturating_sub(epub_side.non_spine_toc_entries);
        let cover_synth = kfx.cover_target.is_some() && kfx.toc_targets.len() > expected;
        let kfx_count = kfx.toc_targets.len() - cover_synth as usize;
        expected as i64 - kfx_count as i64
    });

    // A nav target is dangling unless it resolves to a storyline element id or
    // to the cover, whose section-root position is navigable through
    // `section_position_id_map` and lives in no storyline.
    let reachable = |id: u64| Some(id) == kfx.cover_target || kfx.element_ids.contains(&id);
    let mut dangling_nav: Vec<DanglingNav> = Vec::new();
    for t in &kfx.heading_targets {
        if !reachable(t.element_id) {
            dangling_nav.push(DanglingNav {
                container: "headings".into(),
                target: t.clone(),
            });
        }
    }
    for t in &kfx.toc_targets {
        if !reachable(t.element_id) {
            dangling_nav.push(DanglingNav {
                container: "toc".into(),
                target: t.clone(),
            });
        }
    }

    Report {
        epub_headings_by_level: epub_side.headings_by_level,
        epub_toc_entry_count: epub_side.toc_entry_count,
        epub_non_spine_toc_entries: epub_side.non_spine_toc_entries,
        epub_has_toc: epub_side.has_toc,
        epub_distinct_toc_hrefs: epub_side.distinct_toc_hrefs,
        epub_unresolved_toc_hrefs: epub_side.unresolved_toc_hrefs,
        kfx_has_headings_nav: kfx.has_headings_container,
        kfx_headings_by_level: kfx.headings_by_level,
        kfx_heading_targets: kfx.heading_targets,
        kfx_toc_entry_count: kfx.toc_targets.len(),
        kfx_toc_targets: kfx.toc_targets,
        dangling_nav,
        heading_count_diffs,
        toc_count_diff,
    }
}

/// The sorted, deduped element ids that headings and toc entries target and no
/// storyline contains: each tap-jumps to nowhere on device. [`validate`]'s
/// `dangling_nav` is this same rule, `cover_target` exemption included.
pub(crate) fn dangling_nav_targets(kfx: &Kfx) -> Vec<u64> {
    let kfx = extract_kfx_nav(kfx);
    let reachable = |id: u64| Some(id) == kfx.cover_target || kfx.element_ids.contains(&id);
    let mut dangling: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
    for t in kfx.heading_targets.iter().chain(&kfx.toc_targets) {
        if !reachable(t.element_id) {
            dangling.insert(t.element_id);
        }
    }
    dangling.into_iter().collect()
}

// ============================================================================

#[derive(Debug, Default)]
struct EpubNav {
    headings_by_level: HashMap<u8, usize>,
    /// Flat-recursive count of every TocEntry node.
    toc_entry_count: usize,
    /// Count of TOC entries whose href path is in the manifest and not the
    /// spine. KFX position-based navigation addresses spine content alone, and
    /// the count diff excludes these.
    non_spine_toc_entries: usize,
    has_toc: bool,
    distinct_toc_hrefs: usize,
    unresolved_toc_hrefs: Vec<String>,
}

fn extract_epub_nav(epub: &Epub) -> EpubNav {
    // 1. Headings — walk every spine xhtml.
    let mut headings_by_level: HashMap<u8, usize> = HashMap::new();
    for doc in epub.docs() {
        count_headings(epub.visible(doc), &mut headings_by_level);
    }

    // The spine path set as absolute zip paths, the one vocabulary in which
    // two references to a file compare equal: a nav doc and the OPF need not
    // share a directory.
    let spine_paths: HashSet<String> = epub
        .opf
        .spine_ids
        .iter()
        .filter_map(|id| epub.opf.manifest.get(id))
        .map(|(href, _)| epub.resolve(href))
        .collect();

    // Every manifest item as an absolute zip path, to flag NCX `<content src>`
    // / nav `<a href>` entries that resolve to no file in the manifest.
    let manifest_paths: HashSet<String> = epub
        .opf
        .manifest
        .values()
        .map(|(href, _)| epub.resolve(href))
        .collect();

    // 2. TOC — both the EPUB 2 NCX and the EPUB 3 nav doc, validated against
    //    the richer of the two, the selection the importer makes. A retail
    //    EPUB pairs a full nav with a stub NCX, or ships only the nav.
    let load_toc = |href: Option<&String>, parse: fn(&str) -> std::io::Result<Vec<TocEntry>>| {
        let href = href?;
        let path = epub.resolve(href);
        let text = epub.read_text(&path).ok()?;
        let entries = parse(&text).ok()?;
        // A TOC's own hrefs are relative to the TOC document, not to the OPF —
        // they only coincide when the two share a directory. Rebase to
        // absolute so they compare against the spine and manifest sets above.
        let entries = rebase_toc(&entries, &dir_of(&path));
        (!entries.is_empty()).then_some(entries)
    };
    let ncx_entries = load_toc(epub.opf.ncx_href.as_ref(), parse_ncx);
    let nav_entries = load_toc(epub.opf.nav_href.as_ref(), parse_nav_toc);
    let toc_entries = match (ncx_entries, nav_entries) {
        (Some(ncx), Some(nav)) => {
            if count_toc_entries(&ncx) > count_toc_entries(&nav) {
                Some(ncx)
            } else {
                Some(nav)
            }
        }
        (only @ Some(_), None) | (None, only @ Some(_)) => only,
        (None, None) => None,
    };

    let (toc_entry_count, non_spine_toc_entries, has_toc, distinct_toc_hrefs, unresolved_toc_hrefs) =
        if let Some(entries) = toc_entries {
            let total = count_toc_entries(&entries);
            let non_spine = count_non_spine_entries(&entries, &spine_paths);
            let mut href_paths: Vec<String> = Vec::new();
            collect_toc_hrefs(&entries, &mut href_paths);
            let distinct: HashSet<&String> = href_paths.iter().collect();
            let unresolved: Vec<String> = href_paths
                .iter()
                .filter(|p| !manifest_paths.contains(*p))
                .cloned()
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            (total, non_spine, true, distinct.len(), unresolved)
        } else {
            (0, 0, false, 0, Vec::new())
        };

    EpubNav {
        headings_by_level,
        toc_entry_count,
        non_spine_toc_entries,
        has_toc,
        distinct_toc_hrefs,
        unresolved_toc_hrefs,
    }
}

/// Recursively collect TOC entry hrefs (path component before `#`).
fn collect_toc_hrefs(entries: &[TocEntry], out: &mut Vec<String>) {
    for e in entries {
        let path = e.href.split('#').next().unwrap_or(&e.href).to_string();
        if !path.is_empty() {
            out.push(path);
        }
        collect_toc_hrefs(&e.children, out);
    }
}

/// Count of TOC entries whose href path, everything before `#`, names no
/// spine document. KFX position-based navigation addresses spine content
/// alone.
fn count_non_spine_entries(entries: &[TocEntry], spine_paths: &HashSet<String>) -> usize {
    let mut n = 0;
    for e in entries {
        let path = e.href.split('#').next().unwrap_or(&e.href);
        if !spine_paths.contains(path) {
            n += 1;
        }
        n += count_non_spine_entries(&e.children, spine_paths);
    }
    n
}

fn count_toc_entries(entries: &[TocEntry]) -> usize {
    let mut n = 0;
    for e in entries {
        n += 1;
        n += count_toc_entries(&e.children);
    }
    n
}

/// Count `<h1>`–`<h6>` start tags by level in one XHTML.
fn count_headings(xhtml: &str, out: &mut HashMap<u8, usize>) {
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().trim_text(false);

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = e.local_name();
                let bytes = local.as_ref().as_bytes();
                if bytes.len() == 2
                    && bytes[0] == b'h'
                    && let Some(level) = match bytes[1] {
                        b'1' => Some(1),
                        b'2' => Some(2),
                        b'3' => Some(3),
                        b'4' => Some(4),
                        b'5' => Some(5),
                        b'6' => Some(6),
                        _ => None,
                    }
                {
                    *out.entry(level).or_insert(0) += 1;
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
}

// ============================================================================

#[derive(Debug, Default)]
struct KfxNav {
    /// Count of leaf nav_units per heading level, excluding targets on an
    /// image element (`type: image`): only `<div>` promotes to `<hN>`, so such
    /// a target is a Kindle heading-jump with no `<hN>` on the EPUB side.
    headings_by_level: HashMap<u8, usize>,
    /// Whether the KFX carries a headings nav container. Amazon KFX regularly
    /// ships none, and heading-level comparison runs only on one that does.
    has_headings_container: bool,
    /// Every nav_unit target_position inside the headings container.
    heading_targets: Vec<NavTarget>,
    /// Heading level (2..=6) parallel to `heading_targets`, in the same order.
    heading_target_levels: Vec<u8>,
    /// Element IDs of `type: image` content structs — excluded from the heading
    /// count (see `headings_by_level`).
    image_element_ids: HashSet<u64>,
    /// Every nav_unit target_position inside the toc container.
    toc_targets: Vec<NavTarget>,
    /// Element IDs present in storylines (for reachability check).
    element_ids: HashSet<u64>,
    /// The `cover_page` landmark's target id, marking a book with a cover,
    /// whose synthesized leading TOC entry the source-count comparison
    /// discounts. That entry targets a reachable storyline element.
    cover_target: Option<u64>,
}

fn extract_kfx_nav(kfx: &Kfx) -> KfxNav {
    let resolve_sym = |id: u64| kfx.resolve(id);

    let book_nav_type = KfxSymbol::BookNavigation as u32;
    let storyline_type = KfxSymbol::Storyline as u32;
    let nav_container_type = KfxSymbol::NavContainer as u32;

    let mut nav = KfxNav::default();

    // Every nav_container ($391) entity indexed by name, the form
    // book_navigation's referenced (symbol) shape resolves through. Fixed-
    // layout and PDOC books carry that shape.
    let mut nav_container_by_name: HashMap<String, &IonValue> = HashMap::new();
    for ent in kfx.entities() {
        if ent.type_id == nav_container_type
            && let Some(value) = kfx.value(ent)
        {
            nav_container_by_name.insert(resolve_sym(ent.id as u64), value);
        }
    }

    for ent in kfx.entities() {
        if ent.type_id == book_nav_type {
            if let Some(value) = kfx.value(ent) {
                extract_from_book_nav(value, &resolve_sym, &nav_container_by_name, &mut nav);
            }
        } else if ent.type_id == storyline_type
            && let Some(value) = kfx.value(ent)
        {
            collect_element_ids(
                value,
                &resolve_sym,
                &mut nav.element_ids,
                &mut nav.image_element_ids,
            );
        }
    }

    // Heading count per level over every heading target except those on an
    // image element, which carries no `<hN>` in the EPUB.
    let mut headings_by_level: HashMap<u8, usize> = HashMap::new();
    for (target, level) in nav.heading_targets.iter().zip(&nav.heading_target_levels) {
        if !nav.image_element_ids.contains(&target.element_id) {
            *headings_by_level.entry(*level).or_insert(0) += 1;
        }
    }
    nav.headings_by_level = headings_by_level;

    nav
}

/// Walk the book_navigation value — reading_orders, each with `nav_containers`
/// of `{nav_type, entries}` — descending the headings and toc containers'
/// `entries` trees for every nav_unit carrying a `target_position`.
fn extract_from_book_nav<F>(
    value: &IonValue,
    resolve_sym: &F,
    containers_by_name: &HashMap<String, &IonValue>,
    out: &mut KfxNav,
) where
    F: Fn(u64) -> String,
{
    // book_navigation is List[ Struct{ reading_order_name, nav_containers } ]
    let inner = match value {
        IonValue::Annotated(_, b) => b.as_ref(),
        v => v,
    };
    let IonValue::List(readings) = inner else {
        return;
    };
    for r in readings {
        let r_inner = match r {
            IonValue::Annotated(_, b) => b.as_ref(),
            v => v,
        };
        let IonValue::Struct(fields) = r_inner else {
            continue;
        };
        for (k, v) in fields {
            if resolve_sym(*k) == "nav_containers"
                && let IonValue::List(containers) = v
            {
                for c in containers {
                    extract_from_nav_container(c, resolve_sym, containers_by_name, out);
                }
            }
        }
    }
}

fn extract_from_nav_container<F>(
    value: &IonValue,
    resolve_sym: &F,
    containers_by_name: &HashMap<String, &IonValue>,
    out: &mut KfxNav,
) where
    F: Fn(u64) -> String,
{
    let unwrapped = match value {
        IonValue::Annotated(_, b) => b.as_ref(),
        v => v,
    };
    // Referenced form: a symbol naming a separate nav_container entity (the
    // fixed-layout / PDOC shape). Resolve it to that entity; inline structs pass
    // through unchanged.
    let container = match unwrapped {
        IonValue::Symbol(s) => match containers_by_name.get(&resolve_sym(*s)) {
            Some(&v) => v,
            None => return,
        },
        other => other,
    };
    let inner = match container {
        IonValue::Annotated(_, b) => b.as_ref(),
        v => v,
    };
    let IonValue::Struct(fields) = inner else {
        return;
    };

    let mut nav_type = String::new();
    let mut entries: Option<&Vec<IonValue>> = None;
    for (k, v) in fields {
        match resolve_sym(*k).as_str() {
            "nav_type" => {
                if let IonValue::Symbol(s) = v {
                    nav_type = resolve_sym(*s);
                }
            }
            "entries" => {
                if let IonValue::List(items) = v {
                    entries = Some(items);
                }
            }
            _ => {}
        }
    }

    let Some(entries) = entries else { return };

    match nav_type.as_str() {
        "$headings" | "headings" => {
            // Per-level entries: a top-level nav_unit carries a
            // `landmark_type` ($h2..$h6) and nested `entries`, one per
            // heading at that level.
            out.has_headings_container = true;
            for level_unit in entries {
                walk_heading_level_unit(level_unit, resolve_sym, out);
            }
        }
        "$toc" | "toc" => {
            // TOC: flat-traverse all nav_units; count every node with a
            // target_position. Hierarchy is preserved in nested `entries`.
            for u in entries {
                walk_toc_unit(u, resolve_sym, out);
            }
        }
        "$landmarks" | "landmarks" => {
            // Only the cover_page target is needed (to know the book has a cover,
            // so the synthesized 表紙 TOC entry is expected); the rest are out of
            // scope here.
            for u in entries {
                record_cover_landmark(u, resolve_sym, out);
            }
        }
        _ => {}
    }
}

/// Record the `cover_page` landmark's target id — a signal that kfxconv prepended a
/// synthesized cover (表紙) TOC entry, so the TOC-count comparison can discount it.
fn record_cover_landmark<F>(value: &IonValue, resolve_sym: &F, out: &mut KfxNav)
where
    F: Fn(u64) -> String,
{
    let inner = match value {
        IonValue::Annotated(_, b) => b.as_ref(),
        v => v,
    };
    let IonValue::Struct(fields) = inner else {
        return;
    };
    let is_cover = fields.iter().any(|(k, v)| {
        resolve_sym(*k) == "landmark_type"
            && matches!(v, IonValue::Symbol(s) if {
                let n = resolve_sym(*s);
                n == "cover_page" || n == "$cover_page"
            })
    });
    if is_cover && let Some(target) = extract_target_position(value, resolve_sym) {
        out.cover_target = Some(target.element_id);
    }
}

fn walk_heading_level_unit<F>(value: &IonValue, resolve_sym: &F, out: &mut KfxNav)
where
    F: Fn(u64) -> String,
{
    let inner = match value {
        IonValue::Annotated(_, b) => b.as_ref(),
        v => v,
    };
    let IonValue::Struct(fields) = inner else {
        return;
    };

    let mut level: Option<u8> = None;
    let mut nested: Option<&Vec<IonValue>> = None;
    for (k, v) in fields {
        match resolve_sym(*k).as_str() {
            "landmark_type" => {
                if let IonValue::Symbol(s) = v {
                    let name = resolve_sym(*s);
                    level = match name.as_str() {
                        "$h2" | "h2" => Some(2),
                        "$h3" | "h3" => Some(3),
                        "$h4" | "h4" => Some(4),
                        "$h5" | "h5" => Some(5),
                        "$h6" | "h6" => Some(6),
                        _ => None,
                    };
                }
            }
            "entries" => {
                if let IonValue::List(items) = v {
                    nested = Some(items);
                }
            }
            _ => {}
        }
    }

    let Some(level) = level else { return };
    let Some(nested) = nested else { return };

    for unit in nested {
        if let Some(target) = extract_target_position(unit, resolve_sym) {
            out.heading_targets.push(target);
            out.heading_target_levels.push(level);
        }
    }
}

fn walk_toc_unit<F>(value: &IonValue, resolve_sym: &F, out: &mut KfxNav)
where
    F: Fn(u64) -> String,
{
    let inner = match value {
        IonValue::Annotated(_, b) => b.as_ref(),
        v => v,
    };
    let IonValue::Struct(fields) = inner else {
        return;
    };
    if let Some(target) = extract_target_position(value, resolve_sym) {
        out.toc_targets.push(target);
    }
    for (k, v) in fields {
        if resolve_sym(*k) == "entries"
            && let IonValue::List(children) = v
        {
            for c in children {
                walk_toc_unit(c, resolve_sym, out);
            }
        }
    }
}

fn extract_target_position<F>(value: &IonValue, resolve_sym: &F) -> Option<NavTarget>
where
    F: Fn(u64) -> String,
{
    let inner = match value {
        IonValue::Annotated(_, b) => b.as_ref(),
        v => v,
    };
    let IonValue::Struct(fields) = inner else {
        return None;
    };
    for (k, v) in fields {
        if resolve_sym(*k) == "target_position"
            && let IonValue::Struct(pos_fields) = v
        {
            let mut id: Option<u64> = None;
            let mut offset: u64 = 0;
            for (pk, pv) in pos_fields {
                match resolve_sym(*pk).as_str() {
                    "id" => {
                        if let IonValue::Int(n) = pv
                            && *n >= 0
                        {
                            id = Some(*n as u64);
                        }
                    }
                    "offset" => {
                        if let IonValue::Int(n) = pv
                            && *n >= 0
                        {
                            offset = *n as u64;
                        }
                    }
                    _ => {}
                }
            }
            return id.map(|id| NavTarget {
                element_id: id,
                offset,
            });
        }
    }
    None
}

fn collect_element_ids<F>(
    value: &IonValue,
    resolve_sym: &F,
    out: &mut HashSet<u64>,
    image_ids: &mut HashSet<u64>,
) where
    F: Fn(u64) -> String,
{
    match value {
        IonValue::Struct(fields) => {
            // Capture this struct's own id + whether it is an image content
            // element (`type: image`), so an image-typed heading nav target can
            // be excluded from the heading count.
            let mut this_id: Option<u64> = None;
            let mut is_image = false;
            for (k, v) in fields {
                match resolve_sym(*k).as_str() {
                    "id" => {
                        if let IonValue::Int(n) = v
                            && *n >= 0
                        {
                            this_id = Some(*n as u64);
                            out.insert(*n as u64);
                        }
                    }
                    "type" => {
                        if let IonValue::Symbol(s) = v
                            && resolve_sym(*s) == "image"
                        {
                            is_image = true;
                        }
                    }
                    _ => {}
                }
                collect_element_ids(v, resolve_sym, out, image_ids);
            }
            if is_image && let Some(id) = this_id {
                image_ids.insert(id);
            }
        }
        IonValue::List(items) => {
            for item in items {
                collect_element_ids(item, resolve_sym, out, image_ids);
            }
        }
        IonValue::Annotated(_, inner) => {
            collect_element_ids(inner, resolve_sym, out, image_ids);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_headings_by_level() {
        let xhtml = "<html><body><h1>A</h1><h2>B</h2><h2>C</h2><h3>D</h3></body></html>";
        let mut out = HashMap::new();
        count_headings(xhtml, &mut out);
        assert_eq!(out.get(&1), Some(&1));
        assert_eq!(out.get(&2), Some(&2));
        assert_eq!(out.get(&3), Some(&1));
    }

    #[test]
    fn counts_toc_entries_recursively() {
        let entries = vec![
            TocEntry {
                title: "A".into(),
                href: "a".into(),
                target: None,
                play_order: None,
                children: vec![
                    TocEntry {
                        title: "A.1".into(),
                        href: "a1".into(),
                        target: None,
                        play_order: None,
                        children: vec![],
                    },
                    TocEntry {
                        title: "A.2".into(),
                        href: "a2".into(),
                        target: None,
                        play_order: None,
                        children: vec![],
                    },
                ],
            },
            TocEntry {
                title: "B".into(),
                href: "b".into(),
                target: None,
                play_order: None,
                children: vec![],
            },
        ];
        assert_eq!(count_toc_entries(&entries), 4);
    }
}
