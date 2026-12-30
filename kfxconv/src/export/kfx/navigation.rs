//! book_navigation: TOC, landmarks, headings and page lists, and the landmarks the IR resolves.

use super::*;

/// Build the book navigation fragment, taking fid:off positions from
/// ctx.position_map. Order matches reference KFX: headings, toc, landmarks.
///
/// `secs` is the book's position layout; a source with no page-list of its own
/// takes approximate page numbers from it, so the device still shows
/// "page X of Y".
pub(super) fn build_book_navigation_fragment_with_positions(
    book: &Book,
    ctx: &ExportContext,
    secs: &[SectionPos],
) -> KfxFragment {
    let mut nav_containers = Vec::new();

    // 0. page_list nav container FIRST (Amazon's order): printed page label →
    //    content position, one flat nav_unit per page. A source carrying no
    //    `<nav epub:type="page-list">` gets virtual pages instead.
    let mut page_list_entries = build_page_list_entries(book.page_list(), ctx);
    if book.page_list().is_empty() {
        let per_page = positions_per_page(&book.metadata().language);
        page_list_entries = build_approximate_page_list_entries(secs, per_page);
    }
    if !page_list_entries.is_empty() {
        let page_list_container = IonValue::Struct(vec![
            (
                KfxSymbol::NavType as u64,
                IonValue::Symbol(KfxSymbol::PageList as u64),
            ),
            (
                KfxSymbol::NavContainerName as u64,
                IonValue::Symbol(ctx.nav_container_symbols.page_list),
            ),
            (KfxSymbol::Entries as u64, IonValue::List(page_list_entries)),
        ]);
        let annotated = IonValue::Annotated(
            vec![KfxSymbol::NavContainer as u64],
            Box::new(page_list_container),
        );
        nav_containers.push(annotated);
    }

    // 1. Add headings nav container (first, per reference KFX order)
    let headings_entries = build_headings_entries(ctx);
    let headings_container = IonValue::Struct(vec![
        (
            KfxSymbol::NavType as u64,
            IonValue::Symbol(KfxSymbol::Headings as u64),
        ),
        (
            KfxSymbol::NavContainerName as u64,
            IonValue::Symbol(ctx.nav_container_symbols.headings),
        ),
        (KfxSymbol::Entries as u64, IonValue::List(headings_entries)),
    ]);
    let annotated = IonValue::Annotated(
        vec![KfxSymbol::NavContainer as u64],
        Box::new(headings_container),
    );
    nav_containers.push(annotated);

    // 2. TOC nav container. Amazon lists the cover (表紙) first: a source cover
    //    entry at a content eid is dropped and its children kept, then the
    //    canonical cover → section root is prepended with the landmark's id.
    let src_toc = strip_cover_entries(book.toc(), &cover_section_eids(ctx), cover_label(book), ctx);
    let mut toc_entries = build_toc_entries_with_positions(&src_toc, ctx);
    if let Some(cover_entry) = build_cover_toc_entry(book, ctx) {
        toc_entries.insert(0, cover_entry);
    }
    if !toc_entries.is_empty() {
        let toc_container = IonValue::Struct(vec![
            (
                KfxSymbol::NavType as u64,
                IonValue::Symbol(KfxSymbol::Toc as u64),
            ),
            (
                KfxSymbol::NavContainerName as u64,
                IonValue::Symbol(ctx.nav_container_symbols.toc),
            ),
            (KfxSymbol::Entries as u64, IonValue::List(toc_entries)),
        ]);
        let annotated = IonValue::Annotated(
            vec![KfxSymbol::NavContainer as u64],
            Box::new(toc_container),
        );
        nav_containers.push(annotated);
    }

    // 3. Add landmarks nav container (cover_page and start reading location)
    let landmarks_entries = build_landmarks_entries(book, ctx);
    if !landmarks_entries.is_empty() {
        let landmarks_container = IonValue::Struct(vec![
            (
                KfxSymbol::NavType as u64,
                IonValue::Symbol(KfxSymbol::Landmarks as u64),
            ),
            (
                KfxSymbol::NavContainerName as u64,
                IonValue::Symbol(ctx.nav_container_symbols.landmarks),
            ),
            (KfxSymbol::Entries as u64, IonValue::List(landmarks_entries)),
        ]);
        let annotated = IonValue::Annotated(
            vec![KfxSymbol::NavContainer as u64],
            Box::new(landmarks_container),
        );
        nav_containers.push(annotated);
    }

    // Wrap in reading order structure: [{reading_order_name, nav_containers}]
    let reading_order = IonValue::Struct(vec![
        (
            KfxSymbol::ReadingOrderName as u64,
            IonValue::Symbol(KfxSymbol::Default as u64),
        ),
        (
            KfxSymbol::NavContainers as u64,
            IonValue::List(nav_containers),
        ),
    ]);

    let book_nav = IonValue::List(vec![reading_order]);

    KfxFragment::nameless(KfxSymbol::BookNavigation, book_nav)
}

/// Build headings navigation entries grouped by heading level: one nav_unit per
/// level (h2, h3, …), nesting that level's headings.
pub(super) fn build_headings_entries(ctx: &ExportContext) -> Vec<IonValue> {
    use std::collections::BTreeMap;

    // Group headings by level
    let mut by_level: BTreeMap<u8, Vec<&crate::formats::kfx::context::HeadingPosition>> =
        BTreeMap::new();
    for heading in &ctx.heading_positions {
        by_level.entry(heading.level).or_default().push(heading);
    }

    // Convert heading level to KFX symbol
    fn level_to_symbol(level: u8) -> Option<KfxSymbol> {
        match level {
            1 => Some(KfxSymbol::H1),
            2 => Some(KfxSymbol::H2),
            3 => Some(KfxSymbol::H3),
            4 => Some(KfxSymbol::H4),
            5 => Some(KfxSymbol::H5),
            6 => Some(KfxSymbol::H6),
            _ => None,
        }
    }

    let mut entries = Vec::new();

    for (level, headings) in by_level {
        let Some(level_symbol) = level_to_symbol(level) else {
            continue;
        };

        if headings.is_empty() {
            continue;
        }

        // Build nested entries for each heading of this level
        let nested_entries: Vec<IonValue> = headings
            .iter()
            .map(|h| {
                IonValue::Annotated(
                    vec![KfxSymbol::NavUnit as u64],
                    Box::new(IonValue::Struct(vec![
                        (
                            KfxSymbol::Representation as u64,
                            IonValue::Struct(vec![(
                                KfxSymbol::Label as u64,
                                IonValue::String("heading-nav-unit".to_string()),
                            )]),
                        ),
                        (
                            KfxSymbol::TargetPosition as u64,
                            IonValue::Struct(vec![
                                (KfxSymbol::Id as u64, IonValue::Int(h.fragment_id as i64)),
                                (KfxSymbol::Offset as u64, IonValue::Int(h.offset as i64)),
                            ]),
                        ),
                    ])),
                )
            })
            .collect();

        // Use first heading's position for the level entry
        let first = headings[0];

        // Build the level entry with nested headings
        let level_entry = IonValue::Annotated(
            vec![KfxSymbol::NavUnit as u64],
            Box::new(IonValue::Struct(vec![
                (
                    KfxSymbol::LandmarkType as u64,
                    IonValue::Symbol(level_symbol as u64),
                ),
                (
                    KfxSymbol::Representation as u64,
                    IonValue::Struct(vec![(
                        KfxSymbol::Label as u64,
                        IonValue::String("heading-nav-unit".to_string()),
                    )]),
                ),
                (
                    KfxSymbol::TargetPosition as u64,
                    IonValue::Struct(vec![
                        (
                            KfxSymbol::Id as u64,
                            IonValue::Int(first.fragment_id as i64),
                        ),
                        (KfxSymbol::Offset as u64, IonValue::Int(first.offset as i64)),
                    ]),
                ),
                (KfxSymbol::Entries as u64, IonValue::List(nested_entries)),
            ])),
        );

        entries.push(level_entry);
    }

    entries
}

/// Build landmark nav entries from `ctx.landmark_fragments`, each converted to a
/// KFX nav_unit through the schema's type mapping.
fn build_landmarks_entries(book: &Book, ctx: &ExportContext) -> Vec<IonValue> {
    use crate::formats::kfx::schema::schema;

    let mut entries = Vec::new();

    // Sort landmarks: Cover, StartReading, then the rest. `landmark_fragments`
    // is a HashMap; the key is TOTAL — reading position then landmark type.
    let mut landmarks: Vec<_> = ctx.landmark_fragments.iter().collect();
    landmarks.sort_by_key(|(lt, target)| {
        let rank = match lt {
            LandmarkType::Cover => 0u8,
            LandmarkType::StartReading => 1,
            _ => 2,
        };
        (rank, target.fragment_id, target.offset, **lt)
    });

    for (landmark_type, target) in landmarks {
        // Convert IR landmark type to KFX symbol via schema
        let Some(kfx_symbol) = schema().landmark_to_kfx(*landmark_type) else {
            continue; // Skip landmarks with no KFX equivalent
        };

        // The cover TOC entry and the `cover_page` landmark share one section
        // id, merged on the device under the LANDMARK's label. The
        // localized cover word (表紙) matches the TOC entry.
        let label = if *landmark_type == LandmarkType::Cover {
            cover_label(book).to_string()
        } else {
            target.label.clone()
        };

        let entry = IonValue::Annotated(
            vec![KfxSymbol::NavUnit as u64],
            Box::new(IonValue::Struct(vec![
                (
                    KfxSymbol::LandmarkType as u64,
                    IonValue::Symbol(kfx_symbol as u64),
                ),
                (
                    KfxSymbol::Representation as u64,
                    IonValue::Struct(vec![(KfxSymbol::Label as u64, IonValue::String(label))]),
                ),
                (
                    KfxSymbol::TargetPosition as u64,
                    IonValue::Struct(vec![
                        (
                            KfxSymbol::Id as u64,
                            IonValue::Int(target.fragment_id as i64),
                        ),
                        (
                            KfxSymbol::Offset as u64,
                            IonValue::Int(target.offset as i64),
                        ),
                    ]),
                ),
            ])),
        );
        entries.push(entry);
    }

    entries
}

/// The cover's display word, localized as Amazon does: 表紙 for a Japanese book,
/// else "Cover".
fn cover_label(book: &Book) -> &'static str {
    if book
        .metadata()
        .language
        .to_ascii_lowercase()
        .starts_with("ja")
    {
        "表紙"
    } else {
        "Cover"
    }
}

/// Build the cover's leading TOC nav_unit (表紙 / "Cover Page"), targeting the
/// cover section root — the id the `cover_page` landmark uses, which the device
/// merges with it. `None` without a cover landmark.
pub(super) fn build_cover_toc_entry(book: &Book, ctx: &ExportContext) -> Option<IonValue> {
    let cover = ctx.landmark_fragments.get(&LandmarkType::Cover)?;
    let target_id = cover.fragment_id;
    let label = cover_label(book);

    let nav_unit = IonValue::Struct(vec![
        (
            KfxSymbol::Representation as u64,
            IonValue::Struct(vec![(
                KfxSymbol::Label as u64,
                IonValue::String(label.to_string()),
            )]),
        ),
        (
            KfxSymbol::TargetPosition as u64,
            IonValue::Struct(vec![
                (KfxSymbol::Id as u64, IonValue::Int(target_id as i64)),
                (KfxSymbol::Offset as u64, IonValue::Int(0)),
            ]),
        ),
    ]);
    Some(IonValue::Annotated(
        vec![KfxSymbol::NavUnit as u64],
        Box::new(nav_unit),
    ))
}

/// EIDs of the cover section (root + content). Strips a cover entry the source
/// TOC carries at a content eid, leaving the canonical one prepended at the
/// section root. Empty where the book has no cover.
fn cover_section_eids(ctx: &ExportContext) -> Vec<u64> {
    let Some(cover) = ctx.landmark_fragments.get(&LandmarkType::Cover) else {
        return Vec::new();
    };
    let mut eids = vec![cover.fragment_id];
    if let Some(cc) = ctx.cover_content_id {
        eids.push(cc);
    }
    if let Some((cid, _)) = ctx
        .chapter_fragments
        .iter()
        .find(|&(_, &fid)| fid == cover.fragment_id)
        && let Some(content) = ctx.content_ids_by_chapter.get(cid)
    {
        eids.extend(content.iter().copied());
    }
    eids
}

/// The source TOC with its own cover entry removed, its children promoted to
/// the level the removed entry held — the rule
/// [`crate::formats::epub::split`]'s carve applies to an out-of-range entry.
fn strip_cover_entries(
    entries: &[crate::model::TocEntry],
    cover_eids: &[u64],
    cover_label: &str,
    ctx: &ExportContext,
) -> Vec<crate::model::TocEntry> {
    let mut out = Vec::new();
    for entry in entries {
        let children = strip_cover_entries(&entry.children, cover_eids, cover_label, ctx);
        if is_cover_entry(entry, cover_eids, cover_label, ctx) {
            out.extend(children);
        } else {
            out.push(crate::model::TocEntry {
                children,
                ..entry.clone()
            });
        }
    }
    out
}

/// Whether a source TOC entry is the book's own cover, by either of the two
/// things that identify one.
fn is_cover_entry(
    entry: &crate::model::TocEntry,
    cover_eids: &[u64],
    cover_label: &str,
    ctx: &ExportContext,
) -> bool {
    // By title: a 表紙 / Cover entry is the source's own cover — catches a
    // round-tripped entry whose href mis-resolves outside the cover section.
    // (Real publisher EPUBs never list the cover in the TOC.)
    let title = entry.title.trim();
    if title == cover_label
        || title.eq_ignore_ascii_case("cover")
        || title.eq_ignore_ascii_case("cover page")
    {
        return true;
    }
    // By position: an entry landing in the cover section is the cover.
    match resolve_toc_target(&entry.target, &entry.href, ctx) {
        Some((fid, _)) => cover_eids.contains(&fid),
        None => false,
    }
}

/// Build TOC entries recursively with anchor entity IDs, pointing at content
/// fragment IDs with offset 0. `resolve_links()` pre-resolves `entry.target`.
/// An entry whose target won't resolve is dropped; its children take its place.
fn build_toc_entries_with_positions(
    entries: &[crate::model::TocEntry],
    ctx: &ExportContext,
) -> Vec<IonValue> {
    let mut out = Vec::new();
    for entry in entries {
        let child_entries = build_toc_entries_with_positions(&entry.children, ctx);

        // Use pre-resolved target to look up position
        let Some((fragment_id, offset)) = resolve_toc_target(&entry.target, &entry.href, ctx)
        else {
            out.extend(child_entries);
            continue;
        };

        let mut fields = Vec::new();

        // Add representation with label
        let representation = IonValue::Struct(vec![(
            KfxSymbol::Label as u64,
            IonValue::String(entry.title.clone()),
        )]);
        fields.push((KfxSymbol::Representation as u64, representation));

        // Target position points directly to content fragment
        let target = IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Int(fragment_id as i64)),
            (KfxSymbol::Offset as u64, IonValue::Int(offset as i64)),
        ]);
        fields.push((KfxSymbol::TargetPosition as u64, target));

        if !child_entries.is_empty() {
            fields.push((KfxSymbol::Entries as u64, IonValue::List(child_entries)));
        }

        let nav_unit = IonValue::Struct(fields);
        // Annotate with nav_unit::
        out.push(IonValue::Annotated(
            vec![KfxSymbol::NavUnit as u64],
            Box::new(nav_unit),
        ));
    }
    out
}

/// Resolve a TOC entry's pre-resolved target to (fragment_id, offset).
///
/// Uses the target from `resolve_links()` to look up the content position.
fn resolve_toc_target(
    target: &Option<AnchorTarget>,
    href: &str,
    ctx: &ExportContext,
) -> Option<(u64, usize)> {
    match target {
        Some(AnchorTarget::Internal(gid)) => {
            // Look up node position - TOC always uses offset 0 (Kindle requirement)
            if let Some((fragment_id, _offset)) = ctx.anchor_registry.get_node_position(*gid) {
                return Some((fragment_id, 0));
            }
            // Body-level ids (promoted to NodeId::ROOT by html::transform) have
            // no element of their own to anchor to. Fall back to chapter start.
            if gid.node == crate::model::NodeId::ROOT
                && let Some(fragment_id) = ctx.anchor_registry.get_chapter_position(gid.chapter)
            {
                return Some((fragment_id, 0));
            }
        }
        Some(AnchorTarget::Chapter(chapter_id)) => {
            // Look up chapter position
            if let Some(fragment_id) = ctx.anchor_registry.get_chapter_position(*chapter_id) {
                return Some((fragment_id, 0));
            }
        }
        Some(AnchorTarget::External(_)) => {
            // A TOC entry targeting a URL names no position.
            return None;
        }
        None => {}
    }

    eprintln!("Warning: TOC href not resolved: {}", href);
    None
}

/// Build flat `page_list` nav entries — one `nav_unit` per physical page,
/// Amazon's `nav_unit::{representation:{label}, target_position:{id, offset}}`.
/// An href that doesn't resolve is dropped.
fn build_page_list_entries(
    entries: &[crate::model::TocEntry],
    ctx: &ExportContext,
) -> Vec<IonValue> {
    entries
        .iter()
        .filter_map(|entry| {
            let (fragment_id, offset) = resolve_page_target(&entry.target, &entry.href, ctx)?;

            let representation = IonValue::Struct(vec![(
                KfxSymbol::Label as u64,
                IonValue::String(entry.title.clone()),
            )]);
            let target = IonValue::Struct(vec![
                (KfxSymbol::Id as u64, IonValue::Int(fragment_id as i64)),
                (KfxSymbol::Offset as u64, IonValue::Int(offset as i64)),
            ]);
            let nav_unit = IonValue::Struct(vec![
                (KfxSymbol::Representation as u64, representation),
                (KfxSymbol::TargetPosition as u64, target),
            ]);
            Some(IonValue::Annotated(
                vec![KfxSymbol::NavUnit as u64],
                Box::new(nav_unit),
            ))
        })
        .collect()
}

/// Positions per virtual page in a Latin-script book, the cadence Kindle
/// Previewer gives one with no page-list of its own (upstream boko measured it
/// against Previewer output on English books).
pub(super) const KFX_POSITIONS_PER_PAGE: i64 = 1850;

/// Positions per virtual page in a CJK book. A position is one character, and
/// a CJK character carries several Latin ones' worth of text: Japanese store
/// books carrying their print edition's page-list average ~450 positions a
/// page (394–498 across four light novels). An estimate, not yet checked
/// against Kindle Previewer.
pub(super) const KFX_CJK_POSITIONS_PER_PAGE: i64 = 450;

/// The virtual page size for a book in `language`.
pub(super) fn positions_per_page(language: &str) -> i64 {
    if crate::formats::kfx::metadata::classify_cjk_language(language).is_some() {
        KFX_CJK_POSITIONS_PER_PAGE
    } else {
        KFX_POSITIONS_PER_PAGE
    }
}

/// Virtual page numbers for a book with no source page-list: labels "1".."N",
/// one every `per_page` positions along the same pid axis `location_boundaries`
/// walks, each targeting the `{id, offset}` its page begins at.
pub(super) fn build_approximate_page_list_entries(
    secs: &[SectionPos],
    per_page: i64,
) -> Vec<IonValue> {
    // Pure-image / zero-text reflowable books have only placeholder `span = 1`
    // entries; synthesizing a 1–2 page `page_list` from them is misleading.
    if !secs
        .iter()
        .any(|s| s.eids.iter().any(|&(_, span)| span > 1))
    {
        return Vec::new();
    }
    let mut entries = Vec::new();
    let mut base = 0i64;
    let mut next = 0i64;
    let mut page = 0u64;
    for s in secs {
        for &(eid, span) in &s.eids {
            let span = span.max(1);
            while next < base + span {
                page += 1;
                let representation = IonValue::Struct(vec![(
                    KfxSymbol::Label as u64,
                    IonValue::String(page.to_string()),
                )]);
                let target = IonValue::Struct(vec![
                    (KfxSymbol::Id as u64, IonValue::Int(eid as i64)),
                    (KfxSymbol::Offset as u64, IonValue::Int(next - base)),
                ]);
                entries.push(IonValue::Annotated(
                    vec![KfxSymbol::NavUnit as u64],
                    Box::new(IonValue::Struct(vec![
                        (KfxSymbol::Representation as u64, representation),
                        (KfxSymbol::TargetPosition as u64, target),
                    ])),
                ));
                next += per_page;
            }
            base += span;
        }
    }
    entries
}

/// Resolve a page-list entry's target to `(fragment_id, offset)`, preserving the
/// byte offset — the difference from [`resolve_toc_target`], which forces 0. A
/// body-level id or fragment-less href falls back to the chapter start.
fn resolve_page_target(
    target: &Option<AnchorTarget>,
    href: &str,
    ctx: &ExportContext,
) -> Option<(u64, usize)> {
    match target {
        Some(AnchorTarget::Internal(gid)) => {
            if let Some((fragment_id, offset)) = ctx.anchor_registry.get_node_position(*gid) {
                return Some((fragment_id, offset));
            }
            // Body-level ids (promoted to NodeId::ROOT by html::transform) have no
            // element of their own — land on the chapter start.
            if gid.node == crate::model::NodeId::ROOT
                && let Some(fragment_id) = ctx.anchor_registry.get_chapter_position(gid.chapter)
            {
                return Some((fragment_id, 0));
            }
        }
        Some(AnchorTarget::Chapter(chapter_id)) => {
            if let Some(fragment_id) = ctx.anchor_registry.get_chapter_position(*chapter_id) {
                return Some((fragment_id, 0));
            }
        }
        Some(AnchorTarget::External(_)) => return None,
        None => {}
    }

    eprintln!("Warning: page-list href not resolved: {}", href);
    None
}

/// Resolve landmarks from the Book's IR into `landmark_fragments`. A landmark
/// names a section, never a point in one, so the offset is always 0. First of a
/// type wins, and `BodyMatter` doubles as `StartReading`.
pub(super) fn resolve_landmarks_from_ir(
    book: &Book,
    source_to_chapter: &HashMap<String, ChapterId>,
    ctx: &mut ExportContext,
) {
    for landmark in book.landmarks() {
        // Split href into file path and optional anchor
        let (href_path, _anchor) = match landmark.href.split_once('#') {
            Some((path, anchor)) => (path, Some(anchor)),
            None => (landmark.href.as_str(), None),
        };

        // Try to find the chapter ID for this href
        let chapter_id = source_to_chapter.get(href_path).copied();

        if let Some(cid) = chapter_id {
            let target = match landmark.target {
                Some(AnchorTarget::Internal(gid)) => {
                    // A landmark targets a section, not a point in it: the
                    // fragment is the target chapter's, and the offset is 0.
                    ctx.chapter_fragments
                        .get(&gid.chapter)
                        .copied()
                        .map(|frag_id| LandmarkTarget {
                            fragment_id: frag_id,
                            offset: 0,
                            label: landmark.label.clone(),
                        })
                }
                Some(AnchorTarget::Chapter(target_chapter)) => {
                    // Use chapter's fragment ID
                    ctx.chapter_fragments
                        .get(&target_chapter)
                        .copied()
                        .map(|frag_id| LandmarkTarget {
                            fragment_id: frag_id,
                            offset: 0,
                            label: landmark.label.clone(),
                        })
                }
                _ => {
                    // Fall back to chapter's fragment ID
                    ctx.chapter_fragments
                        .get(&cid)
                        .copied()
                        .map(|frag_id| LandmarkTarget {
                            fragment_id: frag_id,
                            offset: 0,
                            label: landmark.label.clone(),
                        })
                }
            };

            if let Some(target) = target {
                // Add only on a vacant entry (first wins)
                ctx.landmark_fragments
                    .entry(landmark.landmark_type)
                    .or_insert(target.clone());

                // BodyMatter can serve as StartReading if no explicit SRL
                if landmark.landmark_type == LandmarkType::BodyMatter {
                    ctx.landmark_fragments
                        .entry(LandmarkType::StartReading)
                        .or_insert(target);
                }
            }
        }
    }
}
