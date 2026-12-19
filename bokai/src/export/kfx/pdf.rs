//! PDF → KFX (fixed-layout, PDF-backed PDOC).

use super::*;

// PDF → KFX (fixed-layout, PDF-backed PDOC). The PDF is embedded verbatim as one
// `bcRawMedia`, one rendered page per PDF page; only the skeleton is authored —
// section/storyline/external_resource per page, PDOC metadata, feature flags.

/// Metadata stamped into a PDF→KFX (PDOC) conversion.
#[cfg(feature = "pdf")]
pub struct PdfKfxMeta {
    pub title: String,
    pub author: Option<String>,
    pub language: String,
    /// Publication date — `YYYY`, `YYYY-MM`, `YYYY-MM-DD` or a full ISO
    /// timestamp, emitted as the `issue_date` title-metadata entry truncated to
    /// the date part. `None` omits `issue_date`.
    pub date: Option<String>,
    /// Publisher imprint. Emitted as the `publisher` entry; `None`/blank yields
    /// the empty value Amazon's PDOC also carries.
    pub publisher: Option<String>,
    /// Page progression `Some("rtl")` / `Some("ltr")` / `None`, applied to
    /// `page_progression_direction` ($425) and `document_data.direction` ($192).
    pub page_progression_direction: Option<String>,
}

/// Per-page bookkeeping gathered in the survey pass.
#[cfg(feature = "pdf")]
struct PdfPageRec {
    section_name: String,
    section_sym: u64,
    story_sym: u64,
    res_sym: u64,
    /// `id` of the section's portrait page_template container.
    pt_id: u64,
    /// `id` of the section's landscape page_template container (the Amazon
    /// portrait+landscape pair; shares the same storyline as portrait).
    pt_landscape_id: u64,
    /// `id` of the storyline's outer (page-sized) container.
    container_id: u64,
    /// `id` of the image node — the renderable content EID for this page.
    image_id: u64,
    /// Symbol naming this page's `<section>-ad` auxiliary_data entity, which
    /// carries its `page_rotation`. One per page, text layer or not.
    rotation_aux_sym: u64,
    /// Text layer for this page: the "text" storyline's name symbol, the EID of
    /// the `{story_name, ignore}` child pulling it into the page container, and
    /// one record per extracted run. A page with no runs gets one too.
    text_story_sym: u64,
    text_ref_id: u64,
    /// EID of the empty page-sized container a run-less page's text storyline
    /// holds. Only meaningful when `runs` is empty; the runs carry their own.
    empty_text_id: u64,
    runs: Vec<PdfRunRec>,
}

/// Per-text-run bookkeeping: the text item's EID and the run's UTF-16 length
/// (its span in the section position map — each character is one reading
/// position).
#[cfg(feature = "pdf")]
struct PdfRunRec {
    id: u64,
    len: usize,
}

/// Symbolic name of the single shared PDF raw-media resource.
#[cfg(feature = "pdf")]
const PDF_RSRC_NAME: &str = "rsrc0";

/// Symbolic name of the optional page-1 cover JPEG resource.
#[cfg(feature = "pdf")]
const COVER_RSRC_NAME: &str = "ecover";

/// Convert a probed PDF into a fixed-layout, PDF-backed KFX (PDOC).
/// `cover_jpeg` is embedded as a loose JPEG named by `book_metadata.cover_image`,
/// part of no section. `text` adds the per-page invisible selectable overlay.
#[cfg(feature = "pdf")]
pub fn pdf_to_kfx(
    pdf: &crate::import::pdf::PdfDoc,
    meta: &PdfKfxMeta,
    cover_jpeg: Option<&[u8]>,
    text: Option<&[crate::formats::pdf::render::PageText]>,
) -> io::Result<Vec<u8>> {
    let container_id = generate_container_id(&meta.title);
    let mut ctx = ExportContext::new();
    let n = pdf.pages.len();

    // Page-turn direction for the PDOC, one $rtl/$ltr symbol for both sites
    let ppd_sym = ppd_symbol(meta.page_progression_direction.as_deref());

    // The whole PDF lives in one bcRawMedia entity addressed by this location;
    // every page's external_resource points here, differing only by page_index.
    let raw_location = format!("resource/{PDF_RSRC_NAME}");
    let cover_location = format!("resource/{COVER_RSRC_NAME}");

    // The runs extracted for page `i` (empty when no text layer / scanned page).
    let page_runs = |i: usize| -> &[crate::formats::pdf::render::TextRun] {
        text.and_then(|t| t.get(i))
            .map_or(&[][..], |pt| pt.runs.as_slice())
    };

    // ---- Survey: register section/story/resource symbols, allocate IDs ----
    let mut recs: Vec<PdfPageRec> = Vec::with_capacity(n);
    for i in 0..n {
        let section_name = format!("c{i}");
        let section_sym = ctx.register_section(&section_name);
        let story_sym = ctx.symbols.get_or_intern(&format!("story_c{i}"));
        let res_name = format!("e{i}");
        let res_sym = ctx.symbols.get_or_intern(&res_name);
        ctx.record_section_image_ref(&section_name, &res_name);

        let pt_id = ctx.next_fragment_id();
        let pt_landscape_id = ctx.next_fragment_id();
        let container_id_num = ctx.next_fragment_id();
        let image_id = ctx.next_fragment_id();
        ctx.record_content_slot(image_id);

        // The page's rotation aux and its text overlay: the storyline name, the
        // `{story_name, ignore}` child EID, and one EID per run with its char length.
        let rotation_aux_sym = ctx.symbols.get_or_intern(&format!("{section_name}-ad"));
        let runs = page_runs(i);
        let text_story_sym = ctx.symbols.get_or_intern(&format!("tstory_c{i}"));
        let text_ref_id = ctx.next_fragment_id();
        let run_recs: Vec<PdfRunRec> = runs
            .iter()
            .map(|run| PdfRunRec {
                id: ctx.next_fragment_id(),
                len: run.content.chars().count(),
            })
            .collect();
        let empty_text_id = if run_recs.is_empty() {
            ctx.next_fragment_id()
        } else {
            0
        };

        recs.push(PdfPageRec {
            section_name,
            section_sym,
            story_sym,
            res_sym,
            pt_id,
            pt_landscape_id,
            container_id: container_id_num,
            image_id,
            rotation_aux_sym,
            text_story_sym,
            text_ref_id,
            empty_text_id,
            runs: run_recs,
        });
    }
    // Intern the shared raw-media location; the bcRawMedia entity resolves on it.
    ctx.symbols.get_or_intern(&raw_location);

    // Optional page-1 cover: a loose JPEG resource (external_resource +
    // bcRawMedia) referenced by `book_metadata.cover_image`. Symbols surveyed
    // here as `(res_sym, width_px, height_px)`.
    let cover: Option<(u64, u32, u32)> = cover_jpeg.map(|jpeg| {
        let res_sym = ctx.symbols.get_or_intern(COVER_RSRC_NAME);
        ctx.symbols.get_or_intern(&cover_location);
        let (w, h) = crate::util::extract_image_dimensions(jpeg).unwrap_or((0, 0));
        (res_sym, w, h)
    });

    // Extracted runs make the book's text live, gating the capability flags
    let has_text = recs.iter().any(|r| !r.runs.is_empty());

    // Resource-descriptor aux (Amazon's `d6`/`d7`): `d6` describes the embedded
    // PDF resource, `d7` lists `[d6]`, and `document_data` points at `d7`.

    // ---- Synthesis: build fragments in reference entity order ----
    let mut fragments: Vec<KfxFragment> = Vec::new();
    // 1. content_features ($585). Its media entries describe resources built
    //    further down: this holds the slot and is rebuilt from the finished
    //    fragments; the entity order is part of the format.
    let content_features_index = fragments.len();
    fragments.push(build_pdf_content_features_fragment(
        has_text,
        pdf.pages.iter().any(|p| p.rotation != 0),
        ContentFacts::default(),
    ));
    // 2. book_metadata ($490) — PDOC (with cover_image when a cover is present)
    fragments.push(build_pdf_book_metadata_fragment(
        meta,
        &container_id,
        pdf,
        cover.map(|_| COVER_RSRC_NAME),
        has_text,
    ));
    // 3. metadata ($258) — reading order
    fragments.push(build_fxl_metadata_fragment(&ctx, ppd_sym, None));
    // 4. document_data ($538) — inserted here later, once max_id is known.
    let document_data_index = fragments.len();

    // Sections, storylines, external_resources (grouped like the EPUB path). A
    // page with extracted runs gets a second, invisible "text" storyline holding
    // the selectable overlay; its page-image storyline references that by name.
    let mut sections = Vec::with_capacity(n);
    let mut storylines = Vec::with_capacity(n);
    let mut text_storylines = Vec::new();
    let mut resources = Vec::with_capacity(n);
    for (i, rec) in recs.iter().enumerate() {
        let page = pdf.pages[i];
        sections.push(build_pdf_page_section(rec));
        storylines.push(build_pdf_page_storyline(rec, page.width, page.height));
        text_storylines.push(build_pdf_text_storyline(
            rec,
            page_runs(i),
            page.width,
            page.height,
        ));
        resources.push(build_pdf_external_resource(
            rec,
            i,
            page.width,
            page.height,
            page_runs(i),
            &raw_location,
        ));
    }
    fragments.extend(sections);
    fragments.extend(storylines);
    fragments.extend(text_storylines);

    // auxiliary_data ($597): one `<section>-ad` per page stating the page's
    // rotation, the entire aux set of a Send-to-Kindle PDF KFX. Standalone,
    // addressed by name, unreferenced from the section.
    for (i, rec) in recs.iter().enumerate() {
        fragments.push(build_kv_aux_fragment(
            &format!("{}-ad", rec.section_name),
            rec.rotation_aux_sym,
            "page_rotation",
            IonValue::Int(pdf.pages[i].rotation as i64),
        ));
    }

    // external_resource entities (pages, then the cover), then the bcRawMedia
    // blobs (shared PDF, then the cover JPEG).
    fragments.extend(resources);
    if let (Some((res_sym, w, h)), Some(jpeg)) = (cover, cover_jpeg) {
        fragments.push(build_pdf_cover_external_resource(
            res_sym,
            w,
            h,
            &cover_location,
            jpeg,
        ));
    }
    fragments.push(KfxFragment::raw(
        KfxSymbol::Bcrawmedia as u64,
        &raw_location,
        pdf.bytes.clone(),
    ));
    if let Some(jpeg) = cover_jpeg {
        fragments.push(KfxFragment::raw(
            KfxSymbol::Bcrawmedia as u64,
            &cover_location,
            jpeg.to_vec(),
        ));
    }

    // Navigation: `nav_container` ($391) entities + a thin `book_navigation`
    fragments.extend(build_pdf_nav_fragments(pdf, &recs, &mut ctx));

    // Position system: `position_id_map` (section → pid range) plus
    // `section_position_id_map` (per-section position → EID). Both are required
    // for the overlay text to be selectable.
    fragments.push(build_pdf_position_map_fragment(&recs));
    fragments.push(build_pdf_position_id_map_fragment(&recs));
    fragments.extend(build_pdf_section_position_id_map_fragments(&recs));
    // No `location_map` ($550): Amazon's PDF KFX has none, and page `image_id`s
    // are absent from the section-keyed `position_id_map`.

    // Container metadata.
    fragments.push(build_resource_path_fragment());
    fragments.push(build_pdf_container_entity_map_fragment(
        &container_id,
        &fragments,
        &recs,
        &raw_location,
        cover.map(|(res_sym, _, _)| (res_sym, cover_location.as_str())),
        &ctx,
    ));

    // With every resource built, the real content_features replaces the
    // placeholder pushed at 1, in place.
    fragments[content_features_index] = build_pdf_content_features_fragment(
        has_text,
        pdf.pages.iter().any(|p| p.rotation != 0),
        ContentFacts::from_fragments(&fragments),
    );

    // document_data, with every fragment ID allocated (max_id correct).
    fragments.insert(
        document_data_index,
        build_pdf_document_data_fragment(&ctx, ppd_sym),
    );

    // ---- Serialize ----
    let symtab_ion = build_symbol_table_ion(ctx.symbols.local_symbols());
    let format_caps_ion = build_format_capabilities_ion(&fragments);
    let entities = serialize_fragments(&fragments, ctx.symbols.local_symbols())?;
    Ok(serialize_container(
        &container_id,
        &entities,
        &symtab_ion,
        &format_caps_ion,
    ))
}

/// Build the storyline ($259) for one PDF page: a page-sized container holding
/// the PDF page as a 100%×100% image (Amazon's `l2`), plus — for a page with
/// runs — a `links_extracted` marker and the invisible text-overlay child.
#[cfg(feature = "pdf")]
fn build_pdf_page_storyline(rec: &PdfPageRec, width_pt: f32, height_pt: f32) -> KfxFragment {
    // Amazon sizes the page container in points×100.
    let fixed_w = (width_pt * 100.0).round() as i64;
    let fixed_h = (height_pt * 100.0).round() as i64;

    let image = IonValue::Struct(vec![
        (KfxSymbol::Id as u64, IonValue::Int(rec.image_id as i64)),
        (KfxSymbol::Width as u64, percent_100()),
        (KfxSymbol::Height as u64, percent_100()),
        (
            KfxSymbol::Type as u64,
            IonValue::Symbol(KfxSymbol::Image as u64),
        ),
        (
            KfxSymbol::ResourceName as u64,
            IonValue::Symbol(rec.res_sym),
        ),
    ]);

    // Container content: the PDF page image, then the text-storyline reference
    // marked `ignore: true` (the invisible overlay). Present on every page —
    // see `PdfPageRec::text_story_sym`.
    let content = vec![
        image,
        IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Int(rec.text_ref_id as i64)),
            (
                KfxSymbol::StoryName as u64,
                IonValue::Symbol(rec.text_story_sym),
            ),
            (
                KfxSymbol::Layout as u64,
                IonValue::Symbol(KfxSymbol::Fixed as u64),
            ),
            (KfxSymbol::Ignore as u64, IonValue::Bool(true)),
            (
                KfxSymbol::Type as u64,
                IonValue::Symbol(KfxSymbol::Container as u64),
            ),
        ]),
    ];

    let mut container_fields = vec![
        (KfxSymbol::Id as u64, IonValue::Int(rec.container_id as i64)),
        (KfxSymbol::FixedWidth as u64, IonValue::Int(fixed_w)),
        (KfxSymbol::FixedHeight as u64, IonValue::Int(fixed_h)),
        (
            KfxSymbol::FitText as u64,
            IonValue::Symbol(KfxSymbol::Force as u64),
        ),
        (
            KfxSymbol::Layout as u64,
            IonValue::Symbol(KfxSymbol::ScaleFit as u64),
        ),
        (
            KfxSymbol::Float as u64,
            IonValue::Symbol(KfxSymbol::Center as u64),
        ),
    ];
    container_fields.push((
        KfxSymbol::Type as u64,
        IonValue::Symbol(KfxSymbol::Container as u64),
    ));
    container_fields.push((KfxSymbol::ContentList as u64, IonValue::List(content)));
    let container = IonValue::Struct(container_fields);

    let ion = IonValue::Struct(vec![
        (KfxSymbol::StoryName as u64, IonValue::Symbol(rec.story_sym)),
        (
            KfxSymbol::ContentList as u64,
            IonValue::List(vec![container]),
        ),
    ]);
    KfxFragment::new(
        KfxSymbol::Storyline,
        format!("story_{}", rec.section_name),
        ion,
    )
}

/// Build the invisible "text" storyline ($259) for one PDF page — the selectable
/// overlay (Amazon's `l1SJ`). Each run is a `type: text` at fixed `top`/`left`
/// with `visibility: false`, word-segmented and linked to its `text_baseline`.
#[cfg(feature = "pdf")]
fn build_pdf_text_storyline(
    rec: &PdfPageRec,
    runs: &[crate::formats::pdf::render::TextRun],
    width_pt: f32,
    height_pt: f32,
) -> KfxFragment {
    let items: Vec<IonValue> = rec
        .runs
        .iter()
        .zip(runs)
        .map(|(rr, run)| {
            let style_events: Vec<IonValue> = run
                .words
                .iter()
                .map(|w| {
                    let mut ev = vec![
                        (KfxSymbol::Offset as u64, IonValue::Int(w.offset as i64)),
                        (KfxSymbol::Length as u64, IonValue::Int(w.length as i64)),
                        (KfxSymbol::Width as u64, IonValue::Int(w.width)),
                        (KfxSymbol::Visibility as u64, IonValue::Bool(false)),
                    ];
                    if w.is_word {
                        ev.push((
                            KfxSymbol::Model as u64,
                            IonValue::Symbol(KfxSymbol::Word as u64),
                        ));
                    }
                    IonValue::Struct(ev)
                })
                .collect();

            IonValue::Struct(vec![
                (KfxSymbol::Id as u64, IonValue::Int(rr.id as i64)),
                (
                    KfxSymbol::Position as u64,
                    IonValue::Symbol(KfxSymbol::Fixed as u64),
                ),
                (KfxSymbol::Width as u64, IonValue::Int(run.width)),
                (KfxSymbol::Height as u64, IonValue::Int(run.height)),
                (KfxSymbol::Top as u64, IonValue::Int(run.top)),
                (KfxSymbol::Left as u64, IonValue::Int(run.left)),
                (
                    KfxSymbol::WordIterationType as u64,
                    IonValue::Symbol(KfxSymbol::Model as u64),
                ),
                (
                    KfxSymbol::Type as u64,
                    IonValue::Symbol(KfxSymbol::Text as u64),
                ),
                (KfxSymbol::StyleEvents as u64, IonValue::List(style_events)),
                (
                    KfxSymbol::Content as u64,
                    IonValue::String(run.content.clone()),
                ),
            ])
        })
        .collect();

    // A page that yielded no runs gets a storyline holding one empty page-sized
    // container — what Amazon puts there, keeping every page addressable through
    // the same overlay EID.
    let items = if items.is_empty() {
        vec![IonValue::Struct(vec![
            (
                KfxSymbol::Id as u64,
                IonValue::Int(rec.empty_text_id as i64),
            ),
            (
                KfxSymbol::Width as u64,
                IonValue::Int((width_pt * 100.0).round() as i64),
            ),
            (
                KfxSymbol::Height as u64,
                IonValue::Int((height_pt * 100.0).round() as i64),
            ),
            (KfxSymbol::Top as u64, IonValue::Int(0)),
            (KfxSymbol::Left as u64, IonValue::Int(0)),
            (
                KfxSymbol::Type as u64,
                IonValue::Symbol(KfxSymbol::Container as u64),
            ),
            (
                KfxSymbol::Position as u64,
                IonValue::Symbol(KfxSymbol::Fixed as u64),
            ),
        ])]
    } else {
        items
    };

    let ion = IonValue::Struct(vec![
        (
            KfxSymbol::StoryName as u64,
            IonValue::Symbol(rec.text_story_sym),
        ),
        (KfxSymbol::ContentList as u64, IonValue::List(items)),
    ]);
    KfxFragment::new(
        KfxSymbol::Storyline,
        format!("tstory_{}", rec.section_name),
        ion,
    )
}

/// Build an `auxiliary_data` ($597) fragment: `{kfx_id: <sym>, metadata: [{key,
/// value}, …]}`. `fid` must be the string the `kfx_id` symbol was interned from.
#[cfg(feature = "pdf")]
fn build_aux_fragment(fid: &str, kfx_id_sym: u64, entries: Vec<(&str, IonValue)>) -> KfxFragment {
    let metadata: Vec<IonValue> = entries
        .into_iter()
        .map(|(key, value)| {
            IonValue::Struct(vec![
                (KfxSymbol::Key as u64, IonValue::String(key.to_string())),
                (KfxSymbol::Value as u64, value),
            ])
        })
        .collect();
    let ion = IonValue::Struct(vec![
        (KfxSymbol::KfxId as u64, IonValue::Symbol(kfx_id_sym)),
        (KfxSymbol::Metadata as u64, IonValue::List(metadata)),
    ]);
    KfxFragment::new(KfxSymbol::AuxiliaryData, fid, ion)
}

/// Build a one-entry `auxiliary_data` fragment (the text layer's
/// `links_extracted` / `text_baseline` entries).
#[cfg(feature = "pdf")]
fn build_kv_aux_fragment(fid: &str, kfx_id_sym: u64, key: &str, value: IonValue) -> KfxFragment {
    build_aux_fragment(fid, kfx_id_sym, vec![(key, value)])
}

/// Build the section ($260) for one PDF page: Amazon's portrait+landscape
/// `page_template` pair over one storyline, selected on device by the
/// `condition: (isPortrait)` / `(isLandscape)` s-expression.
#[cfg(feature = "pdf")]
fn build_pdf_page_section(rec: &PdfPageRec) -> KfxFragment {
    let portrait = IonValue::Struct(vec![
        (KfxSymbol::Id as u64, IonValue::Int(rec.pt_id as i64)),
        (KfxSymbol::StoryName as u64, IonValue::Symbol(rec.story_sym)),
        (
            KfxSymbol::Condition as u64,
            IonValue::Sexp(vec![IonValue::Symbol(KfxSymbol::Isportrait as u64)]),
        ),
        (
            KfxSymbol::Layout as u64,
            IonValue::Symbol(KfxSymbol::Vertical as u64),
        ),
        (
            KfxSymbol::Type as u64,
            IonValue::Symbol(KfxSymbol::Container as u64),
        ),
    ]);
    let landscape = IonValue::Struct(vec![
        (
            KfxSymbol::Id as u64,
            IonValue::Int(rec.pt_landscape_id as i64),
        ),
        (KfxSymbol::Width as u64, percent_100()),
        (KfxSymbol::StoryName as u64, IonValue::Symbol(rec.story_sym)),
        (KfxSymbol::FixedWidth as u64, percent_100()),
        (
            KfxSymbol::Condition as u64,
            IonValue::Sexp(vec![IonValue::Symbol(KfxSymbol::Islandscape as u64)]),
        ),
        (
            KfxSymbol::Layout as u64,
            IonValue::Symbol(KfxSymbol::Overflow as u64),
        ),
        (
            KfxSymbol::Type as u64,
            IonValue::Symbol(KfxSymbol::Container as u64),
        ),
    ]);
    let ion = IonValue::Struct(vec![
        (
            KfxSymbol::SectionName as u64,
            IonValue::Symbol(rec.section_sym),
        ),
        (
            KfxSymbol::PageTemplates as u64,
            IonValue::List(vec![portrait, landscape]),
        ),
    ]);
    KfxFragment::new(KfxSymbol::Section, &rec.section_name, ion)
}

/// A length in points, as Amazon writes it: an `Int` on a whole point, an Ion
/// decimal below. Decimal keeps the exact base-10 quantity — `hundredths` counts
/// pt×100 — where a binary float prints 30.219999999999999.
#[cfg(feature = "pdf")]
fn pt_value(hundredths: i64) -> IonValue {
    if hundredths % 100 == 0 {
        return IonValue::Int(hundredths / 100);
    }
    let sign = if hundredths < 0 { "-" } else { "" };
    let h = hundredths.abs();
    IonValue::Decimal(format!("{sign}{}.{:02}", h / 100, h % 100))
}

/// A page dimension in points, at the precision the PDF states it. Not
/// [`pt_value`]: a MediaBox of `351.496 × 598.11` quantized to pt×100 rounds the
/// width to `351.5`. The trim sets the final width.
#[cfg(feature = "pdf")]
fn pt_page_dim(pt: f32) -> IonValue {
    if pt.fract() == 0.0 && pt.abs() < i64::MAX as f32 {
        return IonValue::Int(pt as i64);
    }
    let text = format!("{pt:.4}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    IonValue::Decimal(trimmed.to_string())
}

/// The page's content box, as the insets from each page edge Amazon stores in
/// `margin_left`/`_top`/`_right`/`_bottom`. `None` for a page with no text layer,
/// which Amazon writes as a flat `margin: 0`. Everything here is pt×100.
#[cfg(feature = "pdf")]
fn pdf_page_margins(
    runs: &[crate::formats::pdf::render::TextRun],
    page: (i64, i64),
) -> Option<[i64; 4]> {
    let left = runs.iter().map(|r| r.left).min()?;
    let top = runs.iter().map(|r| r.top).min()?;
    let right = runs.iter().map(|r| r.left + r.width).max()?;
    let bottom = runs.iter().map(|r| r.top + r.height).max()?;
    // Clamped: a run may overhang the MediaBox (a bleed glyph, or a rotated
    // page whose bounds were taken unrotated), and a negative inset crops
    // outwards.
    Some([
        left.max(0),
        top.max(0),
        (page.0 - right).max(0),
        (page.1 - bottom).max(0),
    ])
}

/// Build the external_resource ($164) for one PDF page: a `format: pdf` view of
/// the shared blob at `page_index`, sized to the page and carrying the content
/// box a margin setting crops to. See [`pdf_page_margins`].
#[cfg(feature = "pdf")]
fn build_pdf_external_resource(
    rec: &PdfPageRec,
    page_index: usize,
    width_pt: f32,
    height_pt: f32,
    runs: &[crate::formats::pdf::render::TextRun],
    raw_location: &str,
) -> KfxFragment {
    let page = (
        (width_pt * 100.0).round() as i64,
        (height_pt * 100.0).round() as i64,
    );
    let mut fields = vec![
        (
            KfxSymbol::Format as u64,
            IonValue::Symbol(KfxSymbol::Pdf as u64),
        ),
        (
            KfxSymbol::PageIndex as u64,
            IonValue::Int(page_index as i64),
        ),
        (
            KfxSymbol::Location as u64,
            IonValue::String(raw_location.to_string()),
        ),
        (KfxSymbol::ResourceWidth as u64, pt_page_dim(width_pt)),
        (KfxSymbol::ResourceHeight as u64, pt_page_dim(height_pt)),
        (
            KfxSymbol::ResourceName as u64,
            IonValue::Symbol(rec.res_sym),
        ),
    ];
    match pdf_page_margins(runs, page) {
        Some([left, top, right, bottom]) => fields.extend([
            (KfxSymbol::MarginLeft as u64, pt_value(left)),
            (KfxSymbol::MarginTop as u64, pt_value(top)),
            (KfxSymbol::MarginRight as u64, pt_value(right)),
            (KfxSymbol::MarginBottom as u64, pt_value(bottom)),
        ]),
        // No text layer states where this page's ink stops — the flat
        // `margin: 0` Amazon writes for its own contentless page.
        None => fields.push((KfxSymbol::Margin as u64, IonValue::Int(0))),
    }
    KfxFragment::new(
        KfxSymbol::ExternalResource,
        format!("e{page_index}"),
        IonValue::Struct(fields),
    )
}

/// Build the external_resource ($164) for the page-1 cover JPEG: a loose image
/// resource (a real JPEG, no `page_index`) referenced by
/// `book_metadata.cover_image`, part of no section.
#[cfg(feature = "pdf")]
fn build_pdf_cover_external_resource(
    res_sym: u64,
    width_px: u32,
    height_px: u32,
    location: &str,
    jpeg: &[u8],
) -> KfxFragment {
    let mut fields = vec![
        (KfxSymbol::ResourceName as u64, IonValue::Symbol(res_sym)),
        (
            KfxSymbol::Location as u64,
            IonValue::String(location.to_string()),
        ),
        (
            KfxSymbol::Format as u64,
            IonValue::Symbol(detect_format_symbol("cover.jpg", jpeg)),
        ),
    ];
    if width_px > 0 && height_px > 0 {
        fields.push((
            KfxSymbol::ResourceWidth as u64,
            IonValue::Int(width_px as i64),
        ));
        fields.push((
            KfxSymbol::ResourceHeight as u64,
            IonValue::Int(height_px as i64),
        ));
    }
    if let Some(mime) = crate::util::detect_mime_type("cover.jpg", jpeg) {
        fields.push((KfxSymbol::Mime as u64, IonValue::String(mime.to_string())));
    }
    KfxFragment::new(
        KfxSymbol::ExternalResource,
        COVER_RSRC_NAME,
        IonValue::Struct(fields),
    )
}

/// content_features ($585) for a PDF-backed fixed-layout book. `yj_pdf_links`
/// stays off until link-annotation extraction exists.
#[cfg(feature = "pdf")]
fn build_pdf_content_features_fragment(
    has_text: bool,
    has_rotated_pages: bool,
    facts: ContentFacts,
) -> KfxFragment {
    const YJ: &str = "com.amazon.yjconversion";
    let mut feats = vec![
        content_feature("SDK.Marker", "CanonicalFormat", 2),
        content_feature(YJ, "yj_fixed_layout", 1),
        content_feature(YJ, "yj_graphical_highlights", 1),
        content_feature(YJ, "yj_textbook", 1),
        content_feature(YJ, "yj_pdf_support", 1),
    ];
    // The custom word iterator backs the selectable text layer's word model;
    // only advertise it when there actually is a text layer.
    if has_text {
        feats.push(content_feature(YJ, "yj_custom_word_iterator", 1));
    }
    if has_rotated_pages {
        feats.push(content_feature(YJ, "yj_rotated_pages", 1));
    }
    feats.extend(media_feature_entries(facts));
    let ion = IonValue::Struct(vec![(KfxSymbol::Features as u64, IonValue::List(feats))]);
    KfxFragment::nameless(KfxSymbol::ContentFeatures, ion)
}

/// book_metadata ($490) for a PDOC, mirroring "Send to Kindle" categories.
#[cfg(feature = "pdf")]
fn build_pdf_book_metadata_fragment(
    meta: &PdfKfxMeta,
    container_id: &str,
    pdf: &crate::import::pdf::PdfDoc,
    cover_resource_name: Option<&str>,
    has_text: bool,
) -> KfxFragment {
    fn kv(key: &str, value: IonValue) -> IonValue {
        IonValue::Struct(vec![
            (KfxSymbol::Key as u64, IonValue::String(key.to_string())),
            (KfxSymbol::Value as u64, value),
        ])
    }
    fn category(name: &str, entries: Vec<IonValue>) -> IonValue {
        IonValue::Struct(vec![
            (
                KfxSymbol::Category as u64,
                IonValue::String(name.to_string()),
            ),
            (KfxSymbol::Metadata as u64, IonValue::List(entries)),
        ])
    }

    let content_id = synth_pdoc_content_id(meta, pdf);
    let book_id = generate_book_id(&content_id);

    let mut title_entries = vec![kv("book_id", IonValue::String(book_id))];
    // `issue_date` sits right after `book_id` (Amazon's PDOC field order). Emit
    // it only when the library carries a date, truncated to the YYYY-MM-DD the
    // KFX expects (a bare year passes through unchanged).
    if let Some(date) = meta
        .date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        title_entries.push(kv(
            "issue_date",
            IonValue::String(crate::util::truncate_to_date(date)),
        ));
    }
    title_entries.push(kv("content_id", IonValue::String(content_id.clone())));
    if let Some(author) = &meta.author {
        title_entries.push(kv("author", IonValue::String(author.clone())));
    }
    let publisher = meta.publisher.as_deref().map(str::trim).unwrap_or("");
    title_entries.extend([
        kv("cde_content_type", IonValue::String("PDOC".to_string())),
        kv("ASIN", IonValue::String(content_id.clone())),
        kv("publisher", IonValue::String(publisher.to_string())),
        kv("language", IonValue::String(meta.language.clone())),
        kv("title", IonValue::String(meta.title.clone())),
    ]);
    // The cover_image value is the cover resource's symbolic name, matched
    // against an external_resource, mirroring the EPUB path. PDOC + a
    // synthesized ASIN renders the Kindle tile from this embedded image.
    if let Some(name) = cover_resource_name {
        title_entries.push(kv("cover_image", IonValue::String(name.to_string())));
    }
    title_entries.extend([
        kv("is_sample", IonValue::Bool(false)),
        kv("asset_id", IonValue::String(container_id.to_string())),
    ]);

    let categorised = IonValue::List(vec![
        category(
            "kindle_audit_metadata",
            vec![
                kv("file_creator", IonValue::String("bokai".to_string())),
                kv(
                    "creator_version",
                    IonValue::String(env!("CARGO_PKG_VERSION").to_string()),
                ),
            ],
        ),
        category("kindle_title_metadata", title_entries),
        category(
            "kindle_capability_metadata",
            vec![
                kv("yj_fixed_layout", IonValue::Int(1)),
                kv("yj_textbook", IonValue::Int(1)),
                kv("graphical_highlights", IonValue::Int(1)),
            ],
        ),
        category("kindle_ebook_metadata", {
            let mut e = vec![
                kv(
                    "book_orientation_lock",
                    IonValue::String("none".to_string()),
                ),
                kv(
                    "user_visible_labeling",
                    IonValue::String("page_exclusive".to_string()),
                ),
            ];
            // The selectable text layer (Amazon's `selection: enabled`,
            // `multipage_selection: disabled`) — only when there's live text.
            if has_text {
                e.push(kv("selection", IonValue::String("enabled".to_string())));
                e.push(kv(
                    "multipage_selection",
                    IonValue::String("disabled".to_string()),
                ));
            }
            e
        }),
    ]);

    let ion = IonValue::Struct(vec![(KfxSymbol::CategorisedMetadata as u64, categorised)]);
    KfxFragment::nameless(KfxSymbol::BookMetadata, ion)
}

/// Deterministic content_id/ASIN for a PDOC via
/// [`crate::formats::kfx::metadata::generate_content_id`], seeded by the PDF's
/// stable identity: title + author + byte size + page count.
#[cfg(feature = "pdf")]
fn synth_pdoc_content_id(meta: &PdfKfxMeta, pdf: &crate::import::pdf::PdfDoc) -> String {
    let seed = format!(
        "{}\u{0}{}\u{0}{}\u{0}{}",
        meta.title,
        meta.author.as_deref().unwrap_or(""),
        pdf.bytes.len(),
        pdf.pages.len(),
    );
    crate::formats::kfx::metadata::generate_content_id(&seed)
}

/// Resolve a page-progression-direction string to its KFX symbol: `"rtl"` →
/// `$rtl` (375), `"ltr"` → `$ltr` (376); anything else (incl. `None`) → `None`,
/// meaning "omit the field", for a device default of ltr.
#[cfg(feature = "pdf")]
fn ppd_symbol(ppd: Option<&str>) -> Option<KfxSymbol> {
    match ppd {
        Some("rtl") => Some(KfxSymbol::Rtl),
        Some("ltr") => Some(KfxSymbol::Ltr),
        _ => None,
    }
}

/// document_data ($538): minimal fixed-layout document — max_id, pan_zoom and
/// the reading order, which is all Amazon's PDF document_data carries. (Reflow
/// fields like font_size/line_height are irrelevant to a PDF-backed book.)
#[cfg(feature = "pdf")]
fn build_pdf_document_data_fragment(
    ctx: &ExportContext,
    ppd_sym: Option<KfxSymbol>,
) -> KfxFragment {
    let reading_order = default_reading_order(ctx, ppd_sym);
    let mut fields = vec![
        (KfxSymbol::MaxId as u64, IonValue::Int(ctx.max_eid() as i64)),
        (
            KfxSymbol::PanZoom as u64,
            IonValue::Symbol(KfxSymbol::Enabled as u64),
        ),
        (
            KfxSymbol::ReadingOrders as u64,
            IonValue::List(vec![reading_order]),
        ),
    ];
    // The page progression also reaches `document_data.direction` ($192): a
    // fixed-layout PDOC has no writing_mode, and this field is the
    // document-level signal pairing with the reading order's $425.
    if let Some(sym) = ppd_sym {
        fields.push((KfxSymbol::Direction as u64, IonValue::Symbol(sym as u64)));
    }
    KfxFragment::nameless(KfxSymbol::DocumentData, IonValue::Struct(fields))
}

/// position_map ($264): one entry per page enumerating the section's content
/// EIDs — for a text page the text-ref child and every text item too, matching
/// Amazon's `[content_start, count]` run over image..last-text-item.
#[cfg(feature = "pdf")]
fn pdf_section_span(rec: &PdfPageRec) -> i64 {
    let mut span = 5i64; // pt_id + container + image + pt_landscape + text_ref
    if rec.runs.is_empty() {
        span += 1; // the empty page-sized container that stands in for the runs
    } else {
        span += rec.runs.iter().map(|r| r.len as i64).sum::<i64>();
    }
    span
}

/// position_map ($264): one entry per page enumerating the section's EIDs — both
/// page templates, container, image, and (for a text page) the text-ref child +
/// every text item. Tells the device which EIDs belong to each section.
#[cfg(feature = "pdf")]
fn build_pdf_position_map_fragment(recs: &[PdfPageRec]) -> KfxFragment {
    let entries: Vec<IonValue> = recs
        .iter()
        .map(|rec| {
            let mut ids = vec![
                IonValue::Int(rec.pt_id as i64),
                IonValue::Int(rec.pt_landscape_id as i64),
                IonValue::Int(rec.container_id as i64),
                IonValue::Int(rec.image_id as i64),
            ];
            ids.push(IonValue::Int(rec.text_ref_id as i64));
            if rec.runs.is_empty() {
                ids.push(IonValue::Int(rec.empty_text_id as i64));
            } else {
                ids.extend(rec.runs.iter().map(|r| IonValue::Int(r.id as i64)));
            }
            IonValue::Struct(vec![
                (KfxSymbol::Contains as u64, IonValue::List(ids)),
                (
                    KfxSymbol::SectionName as u64,
                    IonValue::Symbol(rec.section_sym),
                ),
            ])
        })
        .collect();
    KfxFragment::nameless(KfxSymbol::PositionMap, IonValue::List(entries))
}

/// position_id_map ($265) for a fixed-layout (PDF) book: `{contains:
/// [{section_name, pid, length}, …]}` — `pid` the section's cumulative start,
/// `length` its span. Paired with `section_position_id_map`.
#[cfg(feature = "pdf")]
fn build_pdf_position_id_map_fragment(recs: &[PdfPageRec]) -> KfxFragment {
    let mut entries: Vec<IonValue> = Vec::with_capacity(recs.len());
    let mut pid = 0i64;
    for rec in recs {
        let length = pdf_section_span(rec);
        entries.push(IonValue::Struct(vec![
            (
                KfxSymbol::SectionName as u64,
                IonValue::Symbol(rec.section_sym),
            ),
            (KfxSymbol::Pid as u64, IonValue::Int(pid)),
            (KfxSymbol::Length as u64, IonValue::Int(length)),
        ]));
        pid += length;
    }
    let ion = IonValue::Struct(vec![(KfxSymbol::Contains as u64, IonValue::List(entries))]);
    KfxFragment::nameless(KfxSymbol::PositionIdMap, ion)
}

/// section_position_id_map ($609): one entity per section mapping reading
/// positions to EIDs. Each element advances the pid by the PREVIOUS EID's span
/// and names the current EID; `[advance, 0]` terminates at `pid == length`.
#[cfg(feature = "pdf")]
fn build_pdf_section_position_id_map_fragments(recs: &[PdfPageRec]) -> Vec<KfxFragment> {
    recs.iter()
        .map(|rec| {
            // (eid, span) in reading-position order: the portrait page_template
            // opens the section and the landscape one closes it. Amazon's section
            // anchors are these page_template EIDs, real backed elements.
            let mut order: Vec<(u64, i64)> =
                vec![(rec.pt_id, 1), (rec.container_id, 1), (rec.image_id, 1)];
            order.push((rec.text_ref_id, 1));
            if rec.runs.is_empty() {
                order.push((rec.empty_text_id, 1));
            } else {
                order.extend(rec.runs.iter().map(|r| (r.id, r.len as i64)));
            }
            order.push((rec.pt_landscape_id, 1));

            let mut contains: Vec<IonValue> = Vec::with_capacity(order.len() + 1);
            let mut prev: Option<(u64, i64)> = None;
            for &(eid, span) in &order {
                let advance = prev.map_or(0, |(_, s)| s);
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
            // Terminator: advance by the last EID's span; eid 0.
            let last_span = prev.map_or(0, |(_, s)| s);
            contains.push(IonValue::List(vec![
                IonValue::Int(last_span),
                IonValue::Int(0),
            ]));

            let ion = IonValue::Struct(vec![
                (
                    KfxSymbol::SectionName as u64,
                    IonValue::Symbol(rec.section_sym),
                ),
                (KfxSymbol::Contains as u64, IonValue::List(contains)),
            ]);
            // Key the entity by the SECTION NAME symbol, as Amazon does: a
            // `section` and its `section_position_id_map` share it. An uninterned
            // name serializes to id $0, which a device rejects.
            KfxFragment::new(
                KfxSymbol::SectionPositionIdMap,
                rec.section_name.clone(),
                ion,
            )
        })
        .collect()
}

/// Navigation fragments for the PDF TOC in Amazon's shape: a separate
/// `nav_container` ($391) entity holding the table of contents and a thin
/// `book_navigation` ($389) referencing it by name. Empty without an outline.
#[cfg(feature = "pdf")]
fn build_pdf_nav_fragments(
    pdf: &crate::import::pdf::PdfDoc,
    recs: &[PdfPageRec],
    ctx: &mut ExportContext,
) -> Vec<KfxFragment> {
    // A named nav_container entity holding `entries` of the given `nav_type`.
    // book_navigation references it by the returned symbol.
    let mut make_container = |name: &str, nav_type: KfxSymbol, entries: Vec<IonValue>| {
        let sym = ctx.symbols.get_or_intern(name);
        let frag = KfxFragment::new(
            KfxSymbol::NavContainer,
            name,
            IonValue::Struct(vec![
                (KfxSymbol::NavType as u64, IonValue::Symbol(nav_type as u64)),
                (KfxSymbol::NavContainerName as u64, IonValue::Symbol(sym)),
                (KfxSymbol::Entries as u64, IonValue::List(entries)),
            ]),
        );
        (sym, frag)
    };

    let mut fragments = Vec::new();
    let mut container_syms = Vec::new();

    // page_list first (Amazon's order): page-number nav, one flat entry per page.
    let page_entries = build_pdf_page_list_entries(&pdf.page_labels, recs);
    if !page_entries.is_empty() {
        let (sym, frag) = make_container("npag", KfxSymbol::PageList, page_entries);
        container_syms.push(sym);
        fragments.push(frag);
    }

    // toc second: nested chapter navigation, only when the PDF has bookmarks.
    let toc_entries = build_pdf_toc_entries(&pdf.outline, recs);
    if !toc_entries.is_empty() {
        let (sym, frag) = make_container("ntoc", KfxSymbol::Toc, toc_entries);
        container_syms.push(sym);
        fragments.push(frag);
    }

    if container_syms.is_empty() {
        return Vec::new();
    }

    fragments.push(KfxFragment::nameless(
        KfxSymbol::BookNavigation,
        IonValue::List(vec![IonValue::Struct(vec![
            (
                KfxSymbol::ReadingOrderName as u64,
                IonValue::Symbol(KfxSymbol::Default as u64),
            ),
            (
                KfxSymbol::NavContainers as u64,
                IonValue::List(container_syms.into_iter().map(IonValue::Symbol).collect()),
            ),
        ])]),
    ));
    fragments
}

/// Flat `page_list` entries — one per page,
/// `{representation:{label}, target_position:{id, offset}}`. The label is the
/// PDF's page label; the target is the page's image EID.
#[cfg(feature = "pdf")]
fn build_pdf_page_list_entries(labels: &[String], recs: &[PdfPageRec]) -> Vec<IonValue> {
    recs.iter()
        .enumerate()
        .map(|(i, rec)| {
            let label = labels
                .get(i)
                .cloned()
                .unwrap_or_else(|| (i + 1).to_string());
            IonValue::Struct(vec![
                (
                    KfxSymbol::Representation as u64,
                    IonValue::Struct(vec![(KfxSymbol::Label as u64, IonValue::String(label))]),
                ),
                (
                    KfxSymbol::TargetPosition as u64,
                    IonValue::Struct(vec![
                        (KfxSymbol::Id as u64, IonValue::Int(rec.image_id as i64)),
                        (KfxSymbol::Offset as u64, IonValue::Int(0)),
                    ]),
                ),
            ])
        })
        .collect()
}

/// Convert resolved outline items into nested KFX TOC entries — plain
/// `{representation:{label}, target_position:{id, offset}, [entries]}` structs.
/// `target_position.id` is the page's image EID; an out-of-range page is skipped.
#[cfg(feature = "pdf")]
fn build_pdf_toc_entries(
    items: &[crate::import::pdf::PdfOutlineItem],
    recs: &[PdfPageRec],
) -> Vec<IonValue> {
    items
        .iter()
        .filter_map(|item| {
            let rec = recs.get(item.page_index)?;
            let mut fields = vec![
                (
                    KfxSymbol::Representation as u64,
                    IonValue::Struct(vec![(
                        KfxSymbol::Label as u64,
                        IonValue::String(item.title.clone()),
                    )]),
                ),
                (
                    KfxSymbol::TargetPosition as u64,
                    IonValue::Struct(vec![
                        (KfxSymbol::Id as u64, IonValue::Int(rec.image_id as i64)),
                        (KfxSymbol::Offset as u64, IonValue::Int(0)),
                    ]),
                ),
            ];
            if !item.children.is_empty() {
                let kids = build_pdf_toc_entries(&item.children, recs);
                if !kids.is_empty() {
                    fields.push((KfxSymbol::Entries as u64, IonValue::List(kids)));
                }
            }
            Some(IonValue::Struct(fields))
        })
        .collect()
}

/// container_entity_map ($419): the entity list plus the dependency graph
/// section → external_resource → shared bcRawMedia. Every page's
/// external_resource depends on the single shared raw-media location.
#[cfg(feature = "pdf")]
fn build_pdf_container_entity_map_fragment(
    container_id: &str,
    fragments: &[KfxFragment],
    recs: &[PdfPageRec],
    raw_location: &str,
    cover_dep: Option<(u64, &str)>,
    ctx: &ExportContext,
) -> KfxFragment {
    let mut entity_names: Vec<IonValue> = Vec::new();
    for frag in fragments {
        if frag.fid.starts_with('$') {
            continue;
        }
        if let Some(sym) = ctx.symbols.get(&frag.fid) {
            entity_names.push(IonValue::Symbol(sym));
        }
    }
    let container_entry = IonValue::Struct(vec![
        (
            KfxSymbol::Id as u64,
            IonValue::String(container_id.to_string()),
        ),
        (KfxSymbol::Contains as u64, IonValue::List(entity_names)),
    ]);

    let Some(raw_sym) = ctx.symbols.get(raw_location) else {
        // `raw_location` interns in the survey pass.
        let ion = IonValue::Struct(vec![(
            KfxSymbol::ContainerList as u64,
            IonValue::List(vec![container_entry]),
        )]);
        return KfxFragment::container_entity_map(ion);
    };

    let mut dependencies: Vec<IonValue> = Vec::with_capacity(recs.len() * 2);
    for rec in recs {
        // section → [external_resource]
        dependencies.push(IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Symbol(rec.section_sym)),
            (
                KfxSymbol::MandatoryDependencies as u64,
                IonValue::List(vec![IonValue::Symbol(rec.res_sym)]),
            ),
        ]));
        // external_resource → [shared bcRawMedia]
        dependencies.push(IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Symbol(rec.res_sym)),
            (
                KfxSymbol::MandatoryDependencies as u64,
                IonValue::List(vec![IonValue::Symbol(raw_sym)]),
            ),
        ]));
    }

    // cover external_resource → [cover bcRawMedia], when a cover is present.
    if let Some((cover_res_sym, cover_location)) = cover_dep
        && let Some(cover_media_sym) = ctx.symbols.get(cover_location)
    {
        dependencies.push(IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Symbol(cover_res_sym)),
            (
                KfxSymbol::MandatoryDependencies as u64,
                IonValue::List(vec![IonValue::Symbol(cover_media_sym)]),
            ),
        ]));
    }

    let ion = IonValue::Struct(vec![
        (
            KfxSymbol::ContainerList as u64,
            IonValue::List(vec![container_entry]),
        ),
        (
            KfxSymbol::EntityDependencies as u64,
            IonValue::List(dependencies),
        ),
    ]);
    KfxFragment::container_entity_map(ion)
}
