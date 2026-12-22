//! Position, position-id and location maps.

use super::*;

// Navigation Maps ($264, $265, $550)

/// Build position_map fragment ($264): section → the EIDs it contains, which the
/// Kindle reader walks to place a position.
pub(super) fn build_position_map_fragment(
    ctx: &ExportContext,
    _anchor_ids_by_fragment: &HashMap<u64, Vec<u64>>,
) -> KfxFragment {
    let mut entries = Vec::new();

    // Handle standalone cover section (c0) if present
    let section_offset = if let Some(cover_fid) = ctx.cover_fragment_id {
        // Build contains list: [section_id, content_id]
        let mut contains_list = vec![IonValue::Int(cover_fid as i64)];
        if let Some(content_id) = ctx.cover_content_id {
            contains_list.push(IonValue::Int(content_id as i64));
        }
        let entry = IonValue::Struct(vec![
            (KfxSymbol::Contains as u64, IonValue::List(contains_list)),
            (
                KfxSymbol::SectionName as u64,
                IonValue::Symbol(ctx.section_ids[0]),
            ),
        ]);
        entries.push(entry);
        1 // Skip c0 when processing spine chapters
    } else {
        0
    };

    // Build entries for spine chapters (skip cover section if present)
    let mut chapter_entries: Vec<_> = ctx.chapter_fragments.iter().collect();
    chapter_entries.sort_by_key(|(cid, _)| **cid);

    for (idx, &section_sym) in ctx.section_ids.iter().skip(section_offset).enumerate() {
        if let Some(&(chapter_id, fragment_id)) = chapter_entries.get(idx) {
            let mut eid_list = Vec::new();

            // Include page_template ID first (required for section start images)
            eid_list.push(IonValue::Int(*fragment_id as i64));

            // Add all content fragment IDs for this chapter
            if let Some(content_ids) = ctx.content_ids_by_chapter.get(chapter_id) {
                for &content_id in content_ids {
                    eid_list.push(IonValue::Int(content_id as i64));
                }
            }

            let entry = IonValue::Struct(vec![
                (KfxSymbol::Contains as u64, IonValue::List(eid_list)),
                (KfxSymbol::SectionName as u64, IonValue::Symbol(section_sym)),
            ]);
            entries.push(entry);
        }
    }

    let ion = IonValue::List(entries);
    KfxFragment::nameless(KfxSymbol::PositionMap, ion)
}

/// One section's reading-position layout: name (keys `section_position_id_map`),
/// symbol (read inside `position_id_map`), and its EIDs in reading order with
/// each span. The first EID is the section root, span 1.
pub(super) struct SectionPos {
    pub(super) name: String,
    pub(super) sym: u64,
    /// `(eid, span)` in reading order, section root first.
    pub(super) eids: Vec<(u64, i64)>,
}

/// Assemble the per-section position layout — the source of truth for
/// `position_id_map`, `section_position_id_map` and the navigable section roots.
/// `section_names` keys those entities, Amazon's per-section-name shape.
pub(super) fn section_positions(ctx: &ExportContext, section_names: &[String]) -> Vec<SectionPos> {
    let span = |eid: u64| -> i64 {
        // Section roots / images aren't in `content_id_lengths` ⇒ span 1; text
        // content advances by its UTF-16 length.
        ctx.content_id_lengths
            .get(&eid)
            .copied()
            .unwrap_or(1)
            .max(1) as i64
    };

    let mut out: Vec<SectionPos> = Vec::new();

    // Standalone cover section (c0) first, if present.
    let section_offset = if let Some(root) = ctx.cover_fragment_id {
        let mut eids = vec![(root, span(root))];
        if let Some(cc) = ctx.cover_content_id {
            eids.push((cc, span(cc)));
        }
        out.push(SectionPos {
            name: section_names[0].clone(),
            sym: ctx.section_ids[0],
            eids,
        });
        1
    } else {
        0
    };

    // Spine chapters in chapter-id (spine) order, a first-spine-doc cover included
    let mut chapters: Vec<_> = ctx.chapter_fragments.iter().collect();
    chapters.sort_by_key(|(cid, _)| **cid);
    for (idx, &sym) in ctx.section_ids.iter().skip(section_offset).enumerate() {
        let Some(&(chapter_id, &root)) = chapters.get(idx) else {
            continue;
        };
        let mut eids = vec![(root, span(root))];
        if let Some(content) = ctx.content_ids_by_chapter.get(chapter_id) {
            eids.extend(content.iter().map(|&c| (c, span(c))));
        }
        out.push(SectionPos {
            name: section_names[section_offset + idx].clone(),
            sym,
            eids,
        });
    }

    out
}

/// position_id_map ($265), Amazon's section-keyed reflowable shape:
/// `{contains: [{section_name, pid, length}, …]}`, where `length` agrees with the
/// paired `section_position_id_map` terminator. Section roots stay navigable.
pub(super) fn build_position_id_map_fragment(secs: &[SectionPos]) -> KfxFragment {
    let mut entries = Vec::with_capacity(secs.len());
    let mut pid = 0i64;
    for s in secs {
        let length: i64 = s.eids.iter().map(|&(_, span)| span).sum();
        entries.push(IonValue::Struct(vec![
            (KfxSymbol::SectionName as u64, IonValue::Symbol(s.sym)),
            (KfxSymbol::Pid as u64, IonValue::Int(pid)),
            (KfxSymbol::Length as u64, IonValue::Int(length)),
        ]));
        pid += length;
    }
    let ion = IonValue::Struct(vec![(KfxSymbol::Contains as u64, IonValue::List(entries))]);
    KfxFragment::nameless(KfxSymbol::PositionIdMap, ion)
}

/// section_position_id_map ($609): one entity per section, the compact
/// position→EID walk (a bare int for previous + 1, else `[advance, eid]`, with an
/// `[advance, 0]` terminator at the section length). Keyed by section-name symbol.
pub(super) fn build_section_position_id_map_fragments(secs: &[SectionPos]) -> Vec<KfxFragment> {
    secs.iter()
        .map(|s| {
            let mut contains: Vec<IonValue> = Vec::with_capacity(s.eids.len() + 1);
            let mut prev: Option<(u64, i64)> = None;
            for &(eid, span) in &s.eids {
                let advance = prev.map_or(0, |(_, sp)| sp);
                let consecutive = prev.is_some_and(|(p, _)| eid == p + 1);
                if consecutive {
                    contains.push(IonValue::Int(advance));
                } else {
                    contains.push(IonValue::List(vec![
                        IonValue::Int(advance),
                        IonValue::Int(eid as i64),
                    ]));
                }
                prev = Some((eid, span));
            }
            let last_span = prev.map_or(0, |(_, sp)| sp);
            contains.push(IonValue::List(vec![
                IonValue::Int(last_span),
                IonValue::Int(0),
            ]));

            let ion = IonValue::Struct(vec![
                (KfxSymbol::SectionName as u64, IonValue::Symbol(s.sym)),
                (KfxSymbol::Contains as u64, IonValue::List(contains)),
            ]);
            KfxFragment::new(KfxSymbol::SectionPositionIdMap, s.name.clone(), ion)
        })
        .collect()
}

/// How much text one Location covers, in UTF-8 bytes — the Kindle convention, so
/// a Location spans fewer characters of CJK than of Latin. Amazon's own spacing
/// is set at ingest and no fragment states it; 128 is the conventional size.
pub(super) const LOCATION_TEXT_BYTES: usize = 128;

/// One location boundary: where it sits on the pid axis, and the
/// `{id, offset}` coordinate `location_map` states it in.
pub(super) struct LocationBoundary {
    pub(super) pid: i64,
    pub(super) eid: u64,
    /// Characters into that element — non-zero for a boundary inside a
    /// paragraph, which is where most of them belong.
    pub(super) offset: i64,
}

/// The character stride between location boundaries: the [`LOCATION_TEXT_BYTES`]
/// budget scaled by this book's bytes per character. Only text-bearing elements
/// count — a picture holds a position slot and no bytes, and would stretch it.
pub(super) fn location_stride(ctx: &ExportContext) -> i64 {
    let mut chars = 0usize;
    let mut bytes = 0usize;
    for (id, &b) in &ctx.content_id_bytes {
        if b == 0 {
            continue;
        }
        bytes += b;
        chars += ctx.content_id_lengths.get(id).copied().unwrap_or(0);
    }
    if chars == 0 || bytes == 0 {
        return LOCATION_TEXT_BYTES as i64;
    }
    ((LOCATION_TEXT_BYTES * chars).div_ceil(bytes)).max(1) as i64
}

/// Place a boundary every [`location_stride`] characters along the pid axis
/// `secs` defines, on the same pids `section_position_id_map` assigns.
pub(super) fn location_boundaries(
    ctx: &ExportContext,
    secs: &[SectionPos],
) -> Vec<LocationBoundary> {
    let stride = location_stride(ctx);
    let mut out = Vec::new();
    let mut base = 0i64;
    // The next boundary's pid, walked forward across sections so a boundary
    // never restarts at a section edge — the axis is one continuous scale.
    let mut next = 0i64;
    for s in secs {
        for &(eid, span) in &s.eids {
            let span = span.max(1);
            while next < base + span {
                out.push(LocationBoundary {
                    pid: next,
                    eid,
                    offset: next - base,
                });
                next += stride;
            }
            base += span;
        }
    }
    out
}

/// location_map ($550): the boundary list as `{$155 id, $143 offset}`
/// coordinates, in axis order (§10.3).
pub(super) fn build_location_map_fragment(bounds: &[LocationBoundary]) -> KfxFragment {
    let entries = bounds
        .iter()
        .map(|b| {
            IonValue::Struct(vec![
                (KfxSymbol::Id as u64, IonValue::Int(b.eid as i64)),
                (KfxSymbol::Offset as u64, IonValue::Int(b.offset)),
            ])
        })
        .collect();
    KfxFragment::nameless(KfxSymbol::LocationMap, locations_list(entries))
}

/// yj.location_pid_map ($621): the same boundaries as bare pids, parallel to
/// `location_map` entry for entry and non-decreasing (§10.3).
pub(super) fn build_location_pid_map_fragment(bounds: &[LocationBoundary]) -> KfxFragment {
    let entries = bounds.iter().map(|b| IonValue::Int(b.pid)).collect();
    KfxFragment::nameless(KfxSymbol::YjLocationPidMap, locations_list(entries))
}

/// The shape both location fragments share: `[{ $167 locations: [ … ] }]`.
fn locations_list(entries: Vec<IonValue>) -> IonValue {
    IonValue::List(vec![IonValue::Struct(vec![(
        KfxSymbol::Locations as u64,
        IonValue::List(entries),
    )])])
}
