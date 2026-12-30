//! Fixed-layout image books (manga, picture books) → KFX, with their pages, spreads, thumbnails and panels.

use super::*;

// Fixed-layout image manga → KFX (yj_non_pdf_fixed_layout): a cover section
// (page box + scale_fit + float:center, bare image storyline), then one section
// per 1–2 facing pages. See [`is_fixed_layout_image_book`].

/// Downscaled page-thumbnail box (Amazon uses ~270×384 for a portrait manga
/// page; `yj_thumbnails_present`). Aspect is preserved within this box.
const MANGA_THUMB_W: u32 = 270;
const MANGA_THUMB_H: u32 = 384;
/// Quality of a black-and-white page's thumbnail.
const GRAY_THUMB_QUALITY: u8 = 75;

/// Source pages read ahead for each worker.
const PAGES_PER_WORKER: usize = 4;

/// True when the book is emitted as a fixed-layout image manga: the metadata
/// marks it fixed-layout AND every spine page is a single image. Anything else
/// falls through to `build_kfx_container`.
pub(super) fn is_fixed_layout_image_book(book: &mut Book) -> bool {
    if !book.metadata().fixed_layout {
        return false;
    }
    let ids: Vec<_> = book.spine().iter().map(|e| e.id).collect();
    if ids.is_empty() {
        return false;
    }
    ids.iter().all(|&id| {
        book.load_chapter(id)
            .ok()
            .and_then(|c| get_chapter_image_path(&c))
            .is_some()
    })
}

/// One page image in a fixed-layout manga: its resource symbols (full + optional
/// thumbnail), the index of its encoded bytes in the survey's `encs`, and the
/// content EIDs it occupies in its storyline.
struct MangaPage {
    res_name: String,
    res_sym: u64,
    thumb_name: String,
    /// Thumbnail resource-name symbol; `0` when this page has no thumbnail.
    thumb_sym: u64,
    /// Index into the survey's encoded-bytes vector (`encs`).
    enc: usize,
    /// Nested content EIDs. The cover uses only `image_id` (a bare image); every
    /// other page uses the outer→inner→image trio.
    outer_id: u64,
    inner_id: u64,
    image_id: u64,
    /// One `PanelElements` per author-drawn panel; empty when the source
    /// declared none.
    panels: Vec<PanelElements>,
}

/// A `Panel` plus the EIDs of the four elements it emits: `region_id`,
/// `target_id`, `window_id`, `image_id`.
struct PanelElements {
    panel: crate::model::Panel,
    region_id: u64,
    target_id: u64,
    window_id: u64,
    image_id: u64,
}

/// One reading unit = one section + one storyline: a solo page (the cover, or
/// every page of a landscape-canvas book) or a facing spread of 1–2 pages.
struct MangaUnit {
    section_name: String,
    section_sym: u64,
    story_sym: u64,
    /// EID of the section's single page_template container.
    pt_id: u64,
    /// `true` → fixed-box page_template + bare image; `false` → page_spread.
    solo: bool,
    pages: Vec<MangaPage>,
}

/// Encoded bytes + dimensions for one page (full image and its thumbnail),
/// gathered in the survey pass. `img`/`thumb` are moved into `bcRawMedia`
/// fragments during synthesis.
struct MangaEnc {
    img: Vec<u8>,
    w: u32,
    h: u32,
    thumb: Vec<u8>,
    tw: u32,
    th: u32,
}

/// Convert a fixed-layout image book (manga/comic) into a `yj_non_pdf_fixed_layout`
/// KFX. See the module section comment above for the emitted structure. The
/// caller confirms [`is_fixed_layout_image_book`] first.
pub(super) fn image_fxl_to_kfx(
    book: &mut Book,
    on_progress: &dyn Fn(&str, usize, usize, &str),
) -> io::Result<Vec<u8>> {
    let container_id = generate_container_id(&book.metadata().title);
    // Book-level layout signals: `document_direction` is the inline axis
    // (`$ltr` for `vertical_rl`, `$rtl` only for horizontal RTL), while
    // `turns_rtl` tracks page-turn progression for spread pairing, spread-image
    // splitting, and `reading_orders[0].page_progression_direction`.
    let writing_mode = stated_writing_mode(book).unwrap_or_else(|| {
        TextTally::of(book, crate::formats::kfx::collapse::NORMAL_LINE_EM)
            .writing_mode(turns_rtl(book))
    });
    let direction = document_direction(book, writing_mode);
    let turns_rtl = turns_rtl(book) || writing_mode == KfxSymbol::VerticalRl;
    let silent_fonts = fonts_drawing_nothing(book);
    let mut ctx = ExportContext::for_book(BookSurvey {
        document_writing_mode: writing_mode,
        // No reflowable text style overrides it: the per-style baseline tracks the
        // document mode.
        style_writing_mode_baseline: writing_mode,
        document_direction: direction,
        has_publisher_fonts: has_publisher_fonts(book, &silent_fonts),
        ..Default::default()
    });
    let ppd_sym = if writing_mode == KfxSymbol::VerticalRl && turns_rtl {
        None
    } else if turns_rtl {
        Some(KfxSymbol::Rtl)
    } else {
        Some(direction)
    };

    let color_mode = book.image_color_mode();
    let language = book.metadata().language.clone();
    let pictures = Pictures {
        mode: color_mode,
        limit: book.image_limit(),
        quality: book.image_quality(),
        language: &language,
    };
    let mut box_dims = book.metadata().default_viewport;

    // ---- Load the per-page image href for every spine page ----
    let mut spine_ids: Vec<_> = book.spine().iter().map(|e| e.id).collect();
    // The source's declared facing-page pairing, one entry per spine page.
    let mut sides: Vec<Option<crate::model::PageSpread>> =
        book.spine().iter().map(|e| e.page_spread).collect();
    let mut viewports: Vec<Option<(u32, u32)>> = book.spine().iter().map(|e| e.viewport).collect();
    // `page_panels[i]` pairs with `sides[i]` and `viewports[i]`.
    let mut page_panels: Vec<Vec<crate::model::Panel>> =
        book.spine().iter().map(|e| e.panels.clone()).collect();
    let mut hrefs: Vec<String> = Vec::with_capacity(spine_ids.len());
    for &id in &spine_ids {
        let chapter = book.load_chapter(id)?;
        let href = get_chapter_image_path(&chapter).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "fixed-layout page is not a single image",
            )
        })?;
        hrefs.push(href);
    }

    // Resolve each IR image href against the asset list (exact path, else by
    // file name): an `images/x.jpg` src finds its bytes either way.
    let assets: Vec<std::path::PathBuf> = book.list_assets().to_vec();
    let resolve = |href: &str| -> Option<std::path::PathBuf> {
        let want = std::path::Path::new(href);
        if assets.iter().any(|a| a.as_path() == want) {
            return Some(want.to_path_buf());
        }
        let fname = want.file_name()?;
        assets
            .iter()
            .find(|a| a.file_name() == Some(fname))
            .cloned()
    };

    // A synthetic title page at `spine[0]` drawing the same image as
    // `spine[1]` is dropped, leaving one cover.
    if spine_ids.len() >= 2
        && let (Some(a), Some(b)) = (resolve(&hrefs[0]), resolve(&hrefs[1]))
        && a == b
    {
        spine_ids.remove(0);
        hrefs.remove(0);
        sides.remove(0);
        viewports.remove(0);
        page_panels.remove(0);
    }
    sides.resize(hrefs.len(), None);
    viewports.resize(hrefs.len(), None);
    page_panels.resize(hrefs.len(), Vec::new());

    // Fallback page box when no viewport was declared: the largest page image.
    if box_dims.is_none() {
        let mut mx = 0;
        let mut my = 0;
        for href in &hrefs {
            let Some((w, h)) = resolve(href)
                .and_then(|p| book.load_asset(&p).ok())
                .and_then(|raw| crate::util::extract_image_dimensions(&raw))
            else {
                continue;
            };
            mx = mx.max(w);
            my = my.max(h);
        }
        if mx > 0 && my > 0 {
            box_dims = Some((mx, my));
        }
    }
    let (box_w, box_h) = box_dims.unwrap_or((1, 1));
    // Facing-page pairing applies to a portrait canvas only.
    let portrait_canvas = box_h > box_w;

    // ---- Encode pages, splitting a page that is itself a facing spread ----
    // A wide page image in a portrait-canvas book carries one spread; its halves
    // fill the two slots of one `page_spread` section.
    let mut encs: Vec<MangaEnc> = Vec::with_capacity(hrefs.len());
    // Emitted page → (source spine index, declared side).
    let mut origin: Vec<(usize, Option<crate::model::PageSpread>)> =
        Vec::with_capacity(hrefs.len());
    let total = hrefs.len();
    let workers =
        crate::util::resolve_workers(book.max_workers()).min(crate::image::shrink::MAX_WORKERS);
    let spine_pages: Vec<usize> = (0..total).collect();
    for batch in spine_pages.chunks(workers * PAGES_PER_WORKER) {
        let mut sources: Vec<(usize, Vec<u8>)> = Vec::with_capacity(batch.len());
        for &i in batch {
            let href = &hrefs[i];
            let path = resolve(href).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("fixed-layout page image not found: {href}"),
                )
            })?;
            let raw = book.load_asset(&path)?;
            reject_unrasterizable_svg(href, &raw)?;
            sources.push((i, raw));
        }
        let encoded = crate::util::parallel_map(&sources, workers, |(i, raw)| {
            let (w, h) = crate::util::extract_image_dimensions(raw).unwrap_or((0, 0));
            let split = *i > 0
                && portrait_canvas
                && is_facing_spread_image(w, h, box_w, box_h, viewports[*i]);
            encode_page(raw, (w, h), split, turns_rtl, &pictures)
        });
        for ((&i, page), (_, raw)) in batch.iter().zip(encoded).zip(&sources) {
            on_progress("images", i + 1, total, "Encoding pages");
            let written = match &page {
                EncodedPage::Whole(enc) => enc.img.len(),
                EncodedPage::Spread(first, second) => first.img.len() + second.img.len(),
            };
            book.count_image(raw.len(), written);
            match page {
                EncodedPage::Whole(enc) => {
                    encs.push(enc);
                    origin.push((i, sides[i]));
                }
                EncodedPage::Spread(first, second) => {
                    use crate::model::PageSpread::{Left, Right};
                    let (first_side, second_side) = if turns_rtl {
                        (Right, Left)
                    } else {
                        (Left, Right)
                    };
                    encs.push(first);
                    origin.push((i, Some(first_side)));
                    encs.push(second);
                    origin.push((i, Some(second_side)));
                }
            }
        }
    }
    let n = encs.len();

    // The declared cover, resolved by `build_book_metadata_fragment` for the
    // library tile. A cover that is page 0 shares that page's `e0`; one the
    // spine never shows becomes a resource of its own.
    let cover_href = book.metadata().cover_image.clone();
    let cover_is_page0 = match (&cover_href, hrefs.first()) {
        (Some(c), Some(p0)) => resolve(c) == resolve(p0),
        _ => false,
    };
    if cover_is_page0 {
        let href = hrefs[0].clone();
        ctx.resource_registry.register(&href, &mut ctx.symbols);
    }
    // `standalone_cover` is the cover's own JPEG copy, emitted beside the page
    // resources under `MANGA_COVER_RSRC`. When page 0 is already a JPEG cover
    // (as in JPEG manga), `e0` itself serves as the cover.
    let page0_is_jpeg = encs.first().is_some_and(|e| {
        crate::image::ImageFormat::sniff(&e.img) == Some(crate::image::ImageFormat::Jpeg)
    });
    let standalone_cover: Option<MangaEnc> = if cover_is_page0 && page0_is_jpeg {
        None
    } else {
        cover_href
            .as_deref()
            .and_then(|c| Some((c.to_string(), resolve(c)?)))
            .and_then(|(c, path)| {
                let raw = book.load_asset(&path).ok()?;
                let source_size = crate::util::extract_image_dimensions(&raw)?;
                let img = pictures.cover(&raw);
                let (w, h) = crate::util::extract_image_dimensions(&img).unwrap_or(source_size);
                book.count_image(raw.len(), img.len());
                ctx.resource_registry.assign_name(&c, MANGA_COVER_RSRC);
                ctx.symbols.get_or_intern(MANGA_COVER_RSRC);
                ctx.symbols
                    .get_or_intern(&format!("resource/{MANGA_COVER_RSRC}"));
                ctx.symbols.get_or_intern(MANGA_COVER_THUMB);
                ctx.symbols
                    .get_or_intern(&format!("resource/{MANGA_COVER_THUMB}"));
                let (thumb, tw, th) =
                    make_cover_thumbnail(&raw, color_mode).unwrap_or((Vec::new(), 0, 0));
                Some(MangaEnc {
                    img,
                    w,
                    h,
                    thumb,
                    tw,
                    th,
                })
            })
    };

    // The cover resource a fixed-layout book names in its `$258 metadata`:
    // `MANGA_COVER_RSRC` for a standalone cover, or page 0's `e0`.
    let cover_resource_sym = if standalone_cover.is_some() {
        Some(ctx.symbols.get_or_intern(MANGA_COVER_RSRC))
    } else if cover_is_page0 {
        Some(ctx.symbols.get_or_intern("e0"))
    } else {
        None
    };

    // Shared image styles (the reference KFX's `sJ` inner-container fill and
    // `sG` page-box image placement), interned once up front.
    let sj_sym = ctx.symbols.get_or_intern("sJ");
    let sg_sym = ctx.symbols.get_or_intern("sG");

    // ---- Group pages into units, allocate section / story / EIDs ----
    let groups = manga_page_groups(&origin, portrait_canvas, turns_rtl);

    // Emitted page index → its image EID (nav targets) and spine ChapterId → page
    // index (TOC target resolution), filled as units are built.
    let mut page_image_id = vec![0u64; n];
    // A split spread emits two pages from one spine entry; the TOC lands on the
    // first of them.
    let mut chapter_to_index: std::collections::HashMap<ChapterId, usize> =
        std::collections::HashMap::new();
    for (emitted, &(src, _)) in origin.iter().enumerate() {
        if let Some(&id) = spine_ids.get(src) {
            chapter_to_index.entry(id).or_insert(emitted);
        }
    }

    // Emitted pages per source page; a split spread yields two.
    let mut emitted_per_source = vec![0usize; hrefs.len()];
    for &(src, _) in &origin {
        emitted_per_source[src] += 1;
    }

    let mut units: Vec<MangaUnit> = Vec::with_capacity(groups.len());
    let mut any_spread = false;
    let mut any_thumb = false;
    for (u, group) in groups.iter().enumerate() {
        let section_name = format!("c{u}");
        let section_sym = ctx.register_section(&section_name);
        let story_sym = ctx.symbols.get_or_intern(&format!("story_c{u}"));
        // The cover opens alone; on a landscape canvas every page does.
        let solo = u == 0 || !portrait_canvas;
        let pt_id = ctx.next_fragment_id();
        if group.len() > 1 {
            any_spread = true;
        }
        let mut pages = Vec::with_capacity(group.len());
        for &pi in group {
            let res_name = format!("e{pi}");
            let res_sym = ctx.symbols.get_or_intern(&res_name);
            ctx.symbols.get_or_intern(&format!("resource/{res_name}"));
            ctx.record_section_image_ref(&section_name, &res_name);
            let (thumb_name, thumb_sym) = if encs[pi].thumb.is_empty() {
                (String::new(), 0)
            } else {
                any_thumb = true;
                let tn = format!("e{pi}-thumb");
                let ts = ctx.symbols.get_or_intern(&tn);
                ctx.symbols.get_or_intern(&format!("resource/{tn}"));
                (tn, ts)
            };
            // EIDs: solo = bare image; facing = outer→inner→image.
            let (outer_id, inner_id, image_id) = if solo {
                (0, 0, ctx.next_fragment_id())
            } else {
                let o = ctx.next_fragment_id();
                let inr = ctx.next_fragment_id();
                let im = ctx.next_fragment_id();
                (o, inr, im)
            };
            ctx.record_content_slot(image_id);
            page_image_id[pi] = image_id;
            // `panels` ride only a source page that stayed whole.
            let source = origin[pi].0;
            let panels = if emitted_per_source[source] == 1 {
                page_panels[source]
                    .iter()
                    .map(|&panel| PanelElements {
                        panel,
                        region_id: ctx.next_fragment_id(),
                        target_id: ctx.next_fragment_id(),
                        window_id: ctx.next_fragment_id(),
                        image_id: ctx.next_fragment_id(),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            pages.push(MangaPage {
                res_name,
                res_sym,
                thumb_name,
                thumb_sym,
                enc: pi,
                outer_id,
                inner_id,
                image_id,
                panels,
            });
        }
        units.push(MangaUnit {
            section_name,
            section_sym,
            story_sym,
            pt_id,
            solo,
            pages,
        });
    }

    // ---- Synthesis (reference entity order) ----
    let mut fragments: Vec<KfxFragment> = Vec::new();
    // 1. content_features ($585). Its media entries describe plates encoded
    //    further down: this holds the slot and is rebuilt from the finished
    //    fragments; the entity order is part of the format.
    let content_features_index = fragments.len();
    fragments.push(build_manga_content_features_fragment(
        any_spread,
        any_thumb,
        ContentFacts::default(),
    ));
    // 2. book_metadata ($490) — reuse the reflowable builder (reads Book metadata)
    ctx.fixed_layout_book = true;
    ctx.double_page_spread = any_spread;
    ctx.publisher_panels = units
        .iter()
        .any(|u| u.pages.iter().any(|p| !p.panels.is_empty()));
    fragments.push(build_book_metadata_fragment(book, &container_id, &ctx));
    // 3. metadata ($258) — reading order + page-progression-direction
    fragments.push(build_fxl_metadata_fragment(
        &ctx,
        ppd_sym,
        cover_resource_sym,
    ));
    // 4. document_data ($538) — inserted here later, once max_id is known.
    let document_data_index = fragments.len();

    // 5. sections ($260) + 6. storylines ($259). A solo page_template is sized to
    // its own image (shown full-screen, no letterbox); facing pages share the
    // uniform page box and align.
    let mut sections = Vec::with_capacity(units.len());
    let mut storylines = Vec::with_capacity(units.len());
    for unit in &units {
        let solo_dims = unit
            .solo
            .then(|| unit.pages.first())
            .flatten()
            .map(|p| &encs[p.enc])
            .filter(|e| e.w > 0 && e.h > 0)
            .map(|e| (e.w, e.h));
        let (sw, sh) = solo_dims.unwrap_or((box_w, box_h));
        sections.push(build_manga_section(unit, sw, sh));
        storylines.push(build_manga_storyline(unit, box_w, box_h, sj_sym, sg_sym));
    }
    fragments.extend(sections);
    fragments.extend(storylines);

    // 7. styles ($157) — sJ inner fill + sG page-box image placement
    fragments.push(build_manga_style_sj(sj_sym, &language));
    fragments.push(build_manga_style_sg(sg_sym, box_w, box_h));

    // 8. external_resource ($164) — full images (with `thumbnails` link) then
    // thumbs, plus a cover the spine never shows, which belongs to no section.
    if let Some(MangaEnc {
        img: bytes,
        w,
        h,
        thumb,
        tw,
        th,
    }) = &standalone_cover
    {
        let sym = ctx.symbols.get_or_intern(MANGA_COVER_RSRC);
        let fmt_sym = detect_format_symbol(MANGA_COVER_RSRC, bytes);
        let mut fields = vec![
            (KfxSymbol::ResourceName as u64, IonValue::Symbol(sym)),
            (
                KfxSymbol::Location as u64,
                IonValue::String(format!("resource/{MANGA_COVER_RSRC}")),
            ),
            (KfxSymbol::Format as u64, IonValue::Symbol(fmt_sym)),
            (KfxSymbol::ResourceWidth as u64, IonValue::Int(*w as i64)),
            (KfxSymbol::ResourceHeight as u64, IonValue::Int(*h as i64)),
        ];
        if !thumb.is_empty() {
            let tsym = ctx.symbols.get_or_intern(MANGA_COVER_THUMB);
            fields.push((KfxSymbol::Thumbnails as u64, IonValue::Symbol(tsym)));
        }
        if let Some(m) = manga_format_mime(fmt_sym) {
            fields.push((KfxSymbol::Mime as u64, IonValue::String(m.to_string())));
        }
        fragments.push(KfxFragment::new(
            KfxSymbol::ExternalResource,
            MANGA_COVER_RSRC,
            IonValue::Struct(fields),
        ));
        if !thumb.is_empty() {
            let tsym = ctx.symbols.get_or_intern(MANGA_COVER_THUMB);
            let tfmt = detect_format_symbol(MANGA_COVER_THUMB, thumb);
            let mut tfields = vec![
                (KfxSymbol::ResourceName as u64, IonValue::Symbol(tsym)),
                (
                    KfxSymbol::Location as u64,
                    IonValue::String(format!("resource/{MANGA_COVER_THUMB}")),
                ),
                (KfxSymbol::Format as u64, IonValue::Symbol(tfmt)),
                (KfxSymbol::ResourceWidth as u64, IonValue::Int(*tw as i64)),
                (KfxSymbol::ResourceHeight as u64, IonValue::Int(*th as i64)),
            ];
            if let Some(m) = manga_format_mime(tfmt) {
                tfields.push((KfxSymbol::Mime as u64, IonValue::String(m.to_string())));
            }
            fragments.push(KfxFragment::new(
                KfxSymbol::ExternalResource,
                MANGA_COVER_THUMB,
                IonValue::Struct(tfields),
            ));
        }
    }
    for unit in &units {
        for p in &unit.pages {
            let e = &encs[p.enc];
            let fmt_sym = detect_format_symbol(&p.res_name, &e.img);
            fragments.push(build_manga_external_resource(p, e.w, e.h, fmt_sym));
            if p.thumb_sym != 0 {
                let tfmt = detect_format_symbol(&p.thumb_name, &e.thumb);
                fragments.push(build_manga_thumb_external_resource(p, e.tw, e.th, tfmt));
            }
        }
    }
    // 9. bcRawMedia ($417) — the actual bytes (moved out of `encs`)
    if let Some(MangaEnc {
        img: bytes, thumb, ..
    }) = standalone_cover
    {
        fragments.push(KfxFragment::raw(
            KfxSymbol::Bcrawmedia as u64,
            format!("resource/{MANGA_COVER_RSRC}"),
            bytes,
        ));
        if !thumb.is_empty() {
            fragments.push(KfxFragment::raw(
                KfxSymbol::Bcrawmedia as u64,
                format!("resource/{MANGA_COVER_THUMB}"),
                thumb,
            ));
        }
    }
    for unit in &units {
        for p in &unit.pages {
            let img = std::mem::take(&mut encs[p.enc].img);
            fragments.push(KfxFragment::raw(
                KfxSymbol::Bcrawmedia as u64,
                format!("resource/{}", p.res_name),
                img,
            ));
            if p.thumb_sym != 0 {
                let thumb = std::mem::take(&mut encs[p.enc].thumb);
                fragments.push(KfxFragment::raw(
                    KfxSymbol::Bcrawmedia as u64,
                    format!("resource/{}", p.thumb_name),
                    thumb,
                ));
            }
        }
    }

    // 10. navigation — referenced nav_containers (`landmarks` cover_page → the
    // cover's page_template, `toc` mapping the source TOC to page image EIDs)
    // plus a thin book_navigation. A failure yields a landmarks-only nav.
    let _ = book.resolve_links();
    let toc = book.toc().to_vec();
    fragments.extend(build_manga_nav_fragments(
        &units,
        &toc,
        &page_image_id,
        &chapter_to_index,
        &mut ctx,
    ));

    // 11. position system — section-keyed; nav targets resolve on-device. The
    // location scale rides on top of it, one Location per page.
    fragments.push(build_manga_position_map_fragment(&units));
    fragments.push(build_manga_position_id_map_fragment(&units));
    fragments.extend(build_manga_section_position_id_map_fragments(&units));
    fragments.push(build_manga_location_map_fragment(&units));

    // With every plate encoded, the real content_features replaces the
    // placeholder pushed at 1, in place.
    fragments[content_features_index] = build_manga_content_features_fragment(
        any_spread,
        any_thumb,
        ContentFacts::from_fragments(&fragments),
    );

    // 12. container metadata
    fragments.push(build_resource_path_fragment());
    fragments.push(build_manga_container_entity_map_fragment(
        &container_id,
        &fragments,
        &units,
        &ctx,
    ));

    // document_data, with every EID allocated (max_id correct).
    fragments.insert(
        document_data_index,
        build_manga_document_data_fragment(&ctx, ppd_sym),
    );

    // ---- Serialize ----
    let symtab_ion = build_symbol_table_ion(ctx.symbols.local_symbols());
    let format_caps_ion = build_format_capabilities_ion(&fragments);
    let entities = serialize_fragments(&fragments, &ctx.symbols)?;
    on_progress("finalize", 1, 1, "Finalizing");
    Ok(serialize_container(
        &container_id,
        &entities,
        &symtab_ion,
        &format_caps_ion,
    ))
}

/// Partition emitted pages into reading units: page 0 solo, then facing pairs
/// keyed on the declared `page-spread-left` / `-right`, consecutive where none
/// is declared, every page solo on a landscape canvas. Groups are page indices.
fn manga_page_groups(
    origin: &[(usize, Option<crate::model::PageSpread>)],
    portrait_canvas: bool,
    turns_rtl: bool,
) -> Vec<Vec<usize>> {
    use crate::model::PageSpread;
    let n = origin.len();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    if n == 0 {
        return groups;
    }
    if !portrait_canvas {
        return (0..n).map(|i| vec![i]).collect();
    }
    groups.push(vec![0]);
    let mut i = 1;
    while i < n {
        let pairs = match (origin[i].1, origin.get(i + 1).and_then(|o| o.1)) {
            (Some(PageSpread::Right), Some(PageSpread::Left)) if turns_rtl => true,
            (Some(PageSpread::Left), Some(PageSpread::Right)) if !turns_rtl => true,
            (Some(_), _) => false,
            (None, Some(_)) => false,
            (None, _) => i + 1 < n,
        };
        if pairs {
            groups.push(vec![i, i + 1]);
            i += 2;
        } else {
            groups.push(vec![i]);
            i += 1;
        }
    }
    groups
}

/// Resource name for a cover the spine never shows.
const MANGA_COVER_RSRC: &str = "ecover";

/// Resource name for that cover's downscaled thumbnail.
const MANGA_COVER_THUMB: &str = "ecover-thumb";

/// True when a page image carries one facing spread: at least 1.5× as wide,
/// against the page box, as a single page. A `viewport` half the canvas height
/// states the same shape.
fn is_facing_spread_image(
    w: u32,
    h: u32,
    box_w: u32,
    box_h: u32,
    viewport: Option<(u32, u32)>,
) -> bool {
    if w == 0 || h == 0 || box_w == 0 || box_h == 0 {
        return false;
    }
    if let Some((vw, vh)) = viewport
        && vh > 0
        && u64::from(vw) * u64::from(box_h) >= u64::from(vh) * u64::from(box_w) * 3 / 2
    {
        return true;
    }
    u64::from(w) * u64::from(box_h) * 2 >= u64::from(h) * u64::from(box_w) * 3
}

/// What one spine page encodes to.
enum EncodedPage {
    Whole(MangaEnc),
    /// The halves of a facing spread, in reading order.
    Spread(MangaEnc, MangaEnc),
}

/// Encode one spine page of `w`×`h` pixels, cut in two where `split`. Reads nothing
/// but its arguments, so pages encode side by side.
fn encode_page(
    raw: &[u8],
    source_size: (u32, u32),
    split: bool,
    turns_rtl: bool,
    pictures: &Pictures,
) -> EncodedPage {
    if split && let Some((first, second)) = split_spread_image(raw, pictures, turns_rtl) {
        return EncodedPage::Spread(first, second);
    }
    let img = pictures.interior(raw);
    // Compression may have scaled the page down.
    let (w, h) = crate::util::extract_image_dimensions(&img).unwrap_or(source_size);
    let (thumb, tw, th) = make_manga_thumbnail(raw, pictures.mode).unwrap_or((Vec::new(), 0, 0));
    EncodedPage::Whole(MangaEnc {
        img,
        w,
        h,
        thumb,
        tw,
        th,
    })
}

/// Cut a facing-spread image down its middle into two page images in reading
/// order: the right half leads an rtl book, the left half an ltr one. `None`
/// when `raw` doesn't decode.
fn split_spread_image(
    raw: &[u8],
    pictures: &Pictures,
    turns_rtl: bool,
) -> Option<(MangaEnc, MangaEnc)> {
    let img = ::image::load_from_memory(raw).ok()?;
    let (w, h) = (img.width(), img.height());
    if w < 2 || h == 0 {
        return None;
    }
    let mid = w / 2;
    let build = |x: u32, cw: u32| -> Option<MangaEnc> {
        let half = img.crop_imm(x, 0, cw, h);
        let (thumb, tw, th) =
            manga_thumbnail_of(&half, pictures.mode).unwrap_or((Vec::new(), 0, 0));
        let half = match pictures.limit {
            Some(limit) => limit.shrink(half),
            None => half,
        };
        let (w, h) = (half.width(), half.height());
        Some(MangaEnc {
            img: pictures.page(half)?,
            w,
            h,
            thumb,
            tw,
            th,
        })
    };
    let left = build(0, mid)?;
    let right = build(mid, w - mid)?;
    Some(if turns_rtl {
        (right, left)
    } else {
        (left, right)
    })
}

/// Downscale a page image to a thumbnail (aspect preserved, within
/// [`MANGA_THUMB_W`]×[`MANGA_THUMB_H`]) and JPEG-encode it. `None` for an
/// undecodable raster or a rejected encode; the page ships without one.
fn make_manga_thumbnail(data: &[u8], mode: crate::jxr::ColorMode) -> Option<(Vec<u8>, u32, u32)> {
    manga_thumbnail_of(&::image::load_from_memory(data).ok()?, mode)
}

/// A cover's downscaled thumbnail, JPEG-encoded like the cover itself. The
/// library-gallery and sleep-screen thumbnailer reads JPEG only.
fn make_cover_thumbnail(data: &[u8], mode: crate::jxr::ColorMode) -> Option<(Vec<u8>, u32, u32)> {
    let img = ::image::load_from_memory(data).ok()?;
    let thumb = img.thumbnail(MANGA_THUMB_W, MANGA_THUMB_H);
    let (tw, th) = (thumb.width(), thumb.height());
    let bytes = encode_page_jpeg(&thumb, mode, GRAY_JPEG_QUALITY)?;
    Some((bytes, tw, th))
}

/// [`make_manga_thumbnail`] over a decoded image.
fn manga_thumbnail_of(
    img: &::image::DynamicImage,
    mode: crate::jxr::ColorMode,
) -> Option<(Vec<u8>, u32, u32)> {
    let thumb = img.thumbnail(MANGA_THUMB_W, MANGA_THUMB_H);
    let (tw, th) = (thumb.width(), thumb.height());
    let bytes = encode_page_jpeg(&thumb, mode, GRAY_THUMB_QUALITY)
        .or_else(|| encode_dynimg_jxr(thumb, mode))?;
    Some((bytes, tw, th))
}

/// content_features ($585) for a fixed-layout image manga: `CanonicalFormat`,
/// `yj_non_pdf_fixed_layout` (v2), `yj_double_page_spread` on `any_spread`,
/// `yj_thumbnails_present` on `any_thumb`, and `facts`' media declarations.
fn build_manga_content_features_fragment(
    any_spread: bool,
    any_thumb: bool,
    facts: ContentFacts,
) -> KfxFragment {
    const YJ: &str = "com.amazon.yjconversion";
    let mut feats = vec![content_feature("SDK.Marker", "CanonicalFormat", 2)];
    if any_spread {
        feats.push(content_feature(YJ, "yj_double_page_spread", 1));
    }
    feats.push(content_feature(YJ, "yj_non_pdf_fixed_layout", 2));
    if any_thumb {
        feats.push(content_feature(YJ, "yj_thumbnails_present", 1));
    }
    feats.extend(media_feature_entries(facts));
    let ion = IonValue::Struct(vec![(KfxSymbol::Features as u64, IonValue::List(feats))]);
    KfxFragment::nameless(KfxSymbol::ContentFeatures, ion)
}

/// document_data ($538) for a fixed-layout image manga: the book-level
/// writing_mode + direction (the device's page-turn signal), max_id,
/// spacing_percent_base, and the reading order.
fn build_manga_document_data_fragment(
    ctx: &ExportContext,
    ppd_sym: Option<KfxSymbol>,
) -> KfxFragment {
    let reading_order = default_reading_order(ctx, ppd_sym);
    let fields = vec![
        (
            KfxSymbol::WritingMode as u64,
            IonValue::Symbol(ctx.survey.document_writing_mode as u64),
        ),
        (
            KfxSymbol::Direction as u64,
            IonValue::Symbol(ctx.survey.document_direction as u64),
        ),
        (KfxSymbol::MaxId as u64, IonValue::Int(ctx.max_eid() as i64)),
        (
            KfxSymbol::SpacingPercentBase as u64,
            IonValue::Symbol(KfxSymbol::Width as u64),
        ),
        (
            KfxSymbol::ReadingOrders as u64,
            IonValue::List(vec![reading_order]),
        ),
    ];
    KfxFragment::nameless(KfxSymbol::DocumentData, IonValue::Struct(fields))
}

/// section ($260) for a manga unit. A solo page_template carries the page box +
/// scale_fit; a facing one is `layout:page_spread`, its dimensions held by the
/// storyline's page containers. Both enable `virtual_panel` (Kindle Panel View).
fn build_manga_section(unit: &MangaUnit, box_w: u32, box_h: u32) -> KfxFragment {
    let template = if unit.solo {
        IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Int(unit.pt_id as i64)),
            (
                KfxSymbol::StoryName as u64,
                IonValue::Symbol(unit.story_sym),
            ),
            (KfxSymbol::FixedWidth as u64, IonValue::Int(box_w as i64)),
            (KfxSymbol::FixedHeight as u64, IonValue::Int(box_h as i64)),
            (
                KfxSymbol::Layout as u64,
                IonValue::Symbol(KfxSymbol::ScaleFit as u64),
            ),
            (
                KfxSymbol::Float as u64,
                IonValue::Symbol(KfxSymbol::Center as u64),
            ),
            (
                KfxSymbol::VirtualPanel as u64,
                IonValue::Symbol(KfxSymbol::Enabled as u64),
            ),
            (
                KfxSymbol::Type as u64,
                IonValue::Symbol(KfxSymbol::Container as u64),
            ),
        ])
    } else {
        IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Int(unit.pt_id as i64)),
            (
                KfxSymbol::StoryName as u64,
                IonValue::Symbol(unit.story_sym),
            ),
            (
                KfxSymbol::VirtualPanel as u64,
                IonValue::Symbol(KfxSymbol::Enabled as u64),
            ),
            (
                KfxSymbol::Layout as u64,
                IonValue::Symbol(KfxSymbol::PageSpread as u64),
            ),
            (
                KfxSymbol::Type as u64,
                IonValue::Symbol(KfxSymbol::Container as u64),
            ),
        ])
    };
    let ion = IonValue::Struct(vec![
        (
            KfxSymbol::SectionName as u64,
            IonValue::Symbol(unit.section_sym),
        ),
        (
            KfxSymbol::PageTemplates as u64,
            IonValue::List(vec![template]),
        ),
    ]);
    KfxFragment::new(KfxSymbol::Section, &unit.section_name, ion)
}

/// A KFX length in percent: `{ value, unit: percent }`.
fn percent(fraction: f32) -> IonValue {
    IonValue::Struct(vec![
        (
            KfxSymbol::Value as u64,
            IonValue::Decimal(format!("{:.4}", fraction * 100.0)),
        ),
        (
            KfxSymbol::Unit as u64,
            IonValue::Symbol(KfxSymbol::Percent as u64),
        ),
    ])
}

/// A KFX length in CSS pixels: `{ value, unit: px }`.
fn px(value: i64) -> IonValue {
    IonValue::Struct(vec![
        (KfxSymbol::Value as u64, IonValue::Int(value)),
        (
            KfxSymbol::Unit as u64,
            IonValue::Symbol(KfxSymbol::Px as u64),
        ),
    ])
}

/// `position: fixed` plus the four sides of a rect, as page-box percentages.
/// `Fixed` is KFX's name for CSS `absolute`.
fn positioned(rect: crate::model::PanelRect) -> Vec<(u64, IonValue)> {
    vec![
        (
            KfxSymbol::Position as u64,
            IonValue::Symbol(KfxSymbol::Fixed as u64),
        ),
        (KfxSymbol::Left as u64, percent(rect.left)),
        (KfxSymbol::Top as u64, percent(rect.top)),
        (KfxSymbol::Width as u64, percent(rect.width)),
        (KfxSymbol::Height as u64, percent(rect.height)),
    ]
}

/// The two elements one panel adds to a page's content list: the region
/// carrying `ordinal` and `activate`, then the `zoom_target` it names.
fn build_panel_content(p: &PanelElements, res_sym: u64) -> [IonValue; 2] {
    let mut region = positioned(p.panel.source);
    region.extend([
        (KfxSymbol::Id as u64, IonValue::Int(p.region_id as i64)),
        (
            KfxSymbol::Type as u64,
            IonValue::Symbol(KfxSymbol::Container as u64),
        ),
        (
            KfxSymbol::Ordinal as u64,
            IonValue::Int(p.panel.ordinal as i64),
        ),
        (
            KfxSymbol::Activate as u64,
            IonValue::List(vec![IonValue::Struct(vec![
                (
                    KfxSymbol::Action as u64,
                    IonValue::Symbol(KfxSymbol::ZoomIn as u64),
                ),
                (KfxSymbol::Target as u64, IonValue::Int(p.target_id as i64)),
                (KfxSymbol::Source as u64, IonValue::Int(p.region_id as i64)),
            ])]),
        ),
        (KfxSymbol::ContentList as u64, IonValue::List(Vec::new())),
    ]);

    let mut image = positioned(p.panel.image);
    image.extend([
        (KfxSymbol::Id as u64, IonValue::Int(p.image_id as i64)),
        (
            KfxSymbol::Type as u64,
            IonValue::Symbol(KfxSymbol::Image as u64),
        ),
        (KfxSymbol::ResourceName as u64, IonValue::Symbol(res_sym)),
    ]);

    let mut window = positioned(p.panel.window);
    window.extend([
        (KfxSymbol::Id as u64, IonValue::Int(p.window_id as i64)),
        (
            KfxSymbol::Type as u64,
            IonValue::Symbol(KfxSymbol::Container as u64),
        ),
        (
            KfxSymbol::ContentList as u64,
            IonValue::List(vec![IonValue::Struct(image)]),
        ),
    ]);

    let target = IonValue::Struct(vec![
        (KfxSymbol::Id as u64, IonValue::Int(p.target_id as i64)),
        (
            KfxSymbol::Type as u64,
            IonValue::Symbol(KfxSymbol::ZoomTarget as u64),
        ),
        (
            KfxSymbol::Layout as u64,
            IonValue::Symbol(KfxSymbol::Vertical as u64),
        ),
        (
            KfxSymbol::ContentList as u64,
            IonValue::List(vec![IonValue::Struct(window)]),
        ),
    ]);

    [IonValue::Struct(region), target]
}

/// storyline ($259) for a manga unit: a solo unit's is the bare image; a
/// facing unit's holds one scale_fit/float:center page container per page,
/// each an inner vertical container (`sJ`) around the page image (`sG`).
fn build_manga_storyline(
    unit: &MangaUnit,
    box_w: u32,
    box_h: u32,
    sj_sym: u64,
    sg_sym: u64,
) -> KfxFragment {
    let content: Vec<IonValue> = if unit.solo {
        unit.pages
            .iter()
            .flat_map(|p| {
                let image = IonValue::Struct(vec![
                    (KfxSymbol::Id as u64, IonValue::Int(p.image_id as i64)),
                    (
                        KfxSymbol::Type as u64,
                        IonValue::Symbol(KfxSymbol::Image as u64),
                    ),
                    (KfxSymbol::ResourceName as u64, IonValue::Symbol(p.res_sym)),
                ]);
                std::iter::once(image).chain(
                    p.panels
                        .iter()
                        .flat_map(|panel| build_panel_content(panel, p.res_sym)),
                )
            })
            .collect()
    } else {
        unit.pages
            .iter()
            .map(|p| {
                let image = IonValue::Struct(vec![
                    (KfxSymbol::Id as u64, IonValue::Int(p.image_id as i64)),
                    (
                        KfxSymbol::Type as u64,
                        IonValue::Symbol(KfxSymbol::Image as u64),
                    ),
                    (KfxSymbol::Style as u64, IonValue::Symbol(sg_sym)),
                    (KfxSymbol::ResourceName as u64, IonValue::Symbol(p.res_sym)),
                ]);
                let inner = IonValue::Struct(vec![
                    (KfxSymbol::Id as u64, IonValue::Int(p.inner_id as i64)),
                    (
                        KfxSymbol::Layout as u64,
                        IonValue::Symbol(KfxSymbol::Vertical as u64),
                    ),
                    (KfxSymbol::Style as u64, IonValue::Symbol(sj_sym)),
                    (
                        KfxSymbol::Type as u64,
                        IonValue::Symbol(KfxSymbol::Container as u64),
                    ),
                    (KfxSymbol::ContentList as u64, IonValue::List(vec![image])),
                ]);
                IonValue::Struct(vec![
                    (KfxSymbol::Id as u64, IonValue::Int(p.outer_id as i64)),
                    (
                        KfxSymbol::WritingMode as u64,
                        IonValue::Symbol(KfxSymbol::HorizontalTb as u64),
                    ),
                    (
                        KfxSymbol::Direction as u64,
                        IonValue::Symbol(KfxSymbol::Ltr as u64),
                    ),
                    (KfxSymbol::FontSize as u64, px(16)),
                    (KfxSymbol::FixedWidth as u64, IonValue::Int(box_w as i64)),
                    (KfxSymbol::FixedHeight as u64, IonValue::Int(box_h as i64)),
                    (
                        KfxSymbol::Layout as u64,
                        IonValue::Symbol(KfxSymbol::ScaleFit as u64),
                    ),
                    (
                        KfxSymbol::Float as u64,
                        IonValue::Symbol(KfxSymbol::Center as u64),
                    ),
                    (
                        KfxSymbol::Type as u64,
                        IonValue::Symbol(KfxSymbol::Container as u64),
                    ),
                    (
                        KfxSymbol::ContentList as u64,
                        IonValue::List(
                            std::iter::once(inner)
                                .chain(
                                    p.panels
                                        .iter()
                                        .flat_map(|panel| build_panel_content(panel, p.res_sym)),
                                )
                                .collect(),
                        ),
                    ),
                ])
            })
            .collect()
    };
    let ion = IonValue::Struct(vec![
        (
            KfxSymbol::StoryName as u64,
            IonValue::Symbol(unit.story_sym),
        ),
        (KfxSymbol::ContentList as u64, IonValue::List(content)),
    ]);
    KfxFragment::new(
        KfxSymbol::Storyline,
        format!("story_{}", unit.section_name),
        ion,
    )
}

/// style ($157) `sJ`: the inner container fill — 100%×100%, tagged with the
/// book language (mirrors the reference manga's shared inner-container style).
fn build_manga_style_sj(sj_sym: u64, language: &str) -> KfxFragment {
    let mut fields = vec![
        (KfxSymbol::Width as u64, percent_100()),
        (KfxSymbol::Height as u64, percent_100()),
    ];
    if !language.is_empty() {
        fields.push((
            KfxSymbol::Language as u64,
            IonValue::String(language.to_string()),
        ));
    }
    fields.push((KfxSymbol::StyleName as u64, IonValue::Symbol(sj_sym)));
    KfxFragment::new(KfxSymbol::Style, "sJ", IonValue::Struct(fields))
}

/// style ($157) `sG`: the page-box image placement — the uniform page box,
/// top-left origin, centered.
fn build_manga_style_sg(sg_sym: u64, box_w: u32, box_h: u32) -> KfxFragment {
    let ion = IonValue::Struct(vec![
        (KfxSymbol::Width as u64, IonValue::Int(box_w as i64)),
        (KfxSymbol::Height as u64, IonValue::Int(box_h as i64)),
        (KfxSymbol::Top as u64, IonValue::Int(0)),
        (KfxSymbol::Left as u64, IonValue::Int(0)),
        (
            KfxSymbol::BoxAlign as u64,
            IonValue::Symbol(KfxSymbol::Center as u64),
        ),
        (KfxSymbol::StyleName as u64, IonValue::Symbol(sg_sym)),
    ]);
    KfxFragment::new(KfxSymbol::Style, "sG", ion)
}

/// A resource mime string for a KFX image-format symbol (descriptive; the device
/// resolves by the `format` symbol). `None` for formats without a stable mime.
fn manga_format_mime(fmt_sym: u64) -> Option<&'static str> {
    if fmt_sym == KfxSymbol::Jpg as u64 {
        Some("image/jpeg")
    } else if fmt_sym == KfxSymbol::Jxr as u64 {
        Some("image/vnd.ms-photo")
    } else if fmt_sym == KfxSymbol::Png as u64 {
        Some("image/png")
    } else {
        None
    }
}

/// external_resource ($164) for a page's full image, carrying the `thumbnails`
/// link to its thumbnail resource when present.
fn build_manga_external_resource(p: &MangaPage, w: u32, h: u32, fmt_sym: u64) -> KfxFragment {
    let mut fields = vec![
        (KfxSymbol::ResourceName as u64, IonValue::Symbol(p.res_sym)),
        (
            KfxSymbol::Location as u64,
            IonValue::String(format!("resource/{}", p.res_name)),
        ),
        (KfxSymbol::Format as u64, IonValue::Symbol(fmt_sym)),
        (KfxSymbol::ResourceWidth as u64, IonValue::Int(w as i64)),
        (KfxSymbol::ResourceHeight as u64, IonValue::Int(h as i64)),
    ];
    if p.thumb_sym != 0 {
        fields.push((KfxSymbol::Thumbnails as u64, IonValue::Symbol(p.thumb_sym)));
    }
    if let Some(m) = manga_format_mime(fmt_sym) {
        fields.push((KfxSymbol::Mime as u64, IonValue::String(m.to_string())));
    }
    KfxFragment::new(
        KfxSymbol::ExternalResource,
        &p.res_name,
        IonValue::Struct(fields),
    )
}

/// external_resource ($164) for a page's downscaled thumbnail.
fn build_manga_thumb_external_resource(
    p: &MangaPage,
    tw: u32,
    th: u32,
    fmt_sym: u64,
) -> KfxFragment {
    let mut fields = vec![
        (
            KfxSymbol::ResourceName as u64,
            IonValue::Symbol(p.thumb_sym),
        ),
        (
            KfxSymbol::Location as u64,
            IonValue::String(format!("resource/{}", p.thumb_name)),
        ),
        (KfxSymbol::Format as u64, IonValue::Symbol(fmt_sym)),
        (KfxSymbol::ResourceWidth as u64, IonValue::Int(tw as i64)),
        (KfxSymbol::ResourceHeight as u64, IonValue::Int(th as i64)),
    ];
    if let Some(m) = manga_format_mime(fmt_sym) {
        fields.push((KfxSymbol::Mime as u64, IonValue::String(m.to_string())));
    }
    KfxFragment::new(
        KfxSymbol::ExternalResource,
        &p.thumb_name,
        IonValue::Struct(fields),
    )
}

/// Navigation for a fixed-layout manga, in the referenced form: a `landmarks`
/// nav_container (cover_page → the cover's page_template), a `toc` container
/// mapping the source TOC onto page image EIDs, and a thin `book_navigation`.
fn build_manga_nav_fragments(
    units: &[MangaUnit],
    toc: &[crate::model::TocEntry],
    page_image_id: &[u64],
    chapter_to_index: &std::collections::HashMap<ChapterId, usize>,
    ctx: &mut ExportContext,
) -> Vec<KfxFragment> {
    let Some(cover) = units.first() else {
        return Vec::new();
    };
    let mut fragments = Vec::new();
    let mut container_syms = Vec::new();

    // landmarks: cover_page → the cover section's page_template (full-screen).
    let landmark = IonValue::Annotated(
        vec![KfxSymbol::NavUnit as u64],
        Box::new(IonValue::Struct(vec![
            (
                KfxSymbol::LandmarkType as u64,
                IonValue::Symbol(KfxSymbol::CoverPage as u64),
            ),
            (
                KfxSymbol::Representation as u64,
                IonValue::Struct(vec![(
                    KfxSymbol::Label as u64,
                    IonValue::String("cover-nav-unit".to_string()),
                )]),
            ),
            (
                KfxSymbol::TargetPosition as u64,
                IonValue::Struct(vec![
                    (KfxSymbol::Id as u64, IonValue::Int(cover.pt_id as i64)),
                    (KfxSymbol::Offset as u64, IonValue::Int(0)),
                ]),
            ),
        ])),
    );
    let lmk_sym = ctx.symbols.get_or_intern("nlmk");
    fragments.push(KfxFragment::new(
        KfxSymbol::NavContainer,
        "nlmk",
        IonValue::Struct(vec![
            (
                KfxSymbol::NavType as u64,
                IonValue::Symbol(KfxSymbol::Landmarks as u64),
            ),
            (
                KfxSymbol::NavContainerName as u64,
                IonValue::Symbol(lmk_sym),
            ),
            (KfxSymbol::Entries as u64, IonValue::List(vec![landmark])),
        ]),
    ));
    container_syms.push(lmk_sym);

    // toc: the source table of contents, each entry retargeted to its page's
    // image EID, which `position_id_map` registers.
    let toc_entries = build_manga_toc_entries(toc, page_image_id, chapter_to_index);
    if !toc_entries.is_empty() {
        let toc_sym = ctx.symbols.get_or_intern("ntoc");
        fragments.push(KfxFragment::new(
            KfxSymbol::NavContainer,
            "ntoc",
            IonValue::Struct(vec![
                (
                    KfxSymbol::NavType as u64,
                    IonValue::Symbol(KfxSymbol::Toc as u64),
                ),
                (
                    KfxSymbol::NavContainerName as u64,
                    IonValue::Symbol(toc_sym),
                ),
                (KfxSymbol::Entries as u64, IonValue::List(toc_entries)),
            ]),
        ));
        container_syms.push(toc_sym);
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

/// Resolve a source TOC entry's target to the spine page index it lands on
/// (either a chapter start or an intra-chapter anchor — both name a page).
fn toc_target_index(
    entry: &crate::model::TocEntry,
    chapter_to_index: &std::collections::HashMap<ChapterId, usize>,
) -> Option<usize> {
    match entry.target.as_ref()? {
        crate::model::AnchorTarget::Internal(gid) => chapter_to_index.get(&gid.chapter).copied(),
        crate::model::AnchorTarget::Chapter(cid) => chapter_to_index.get(cid).copied(),
        crate::model::AnchorTarget::External(_) => None,
    }
}

/// Convert source TOC entries into referenced-form KFX toc `nav_unit` entries,
/// each `target_position` retargeted to its page's image EID. An entry whose
/// target resolves to no page is dropped with its subtree.
fn build_manga_toc_entries(
    entries: &[crate::model::TocEntry],
    page_image_id: &[u64],
    chapter_to_index: &std::collections::HashMap<ChapterId, usize>,
) -> Vec<IonValue> {
    entries
        .iter()
        .filter_map(|e| {
            let idx = toc_target_index(e, chapter_to_index)?;
            let image_id = *page_image_id.get(idx)?;
            if image_id == 0 {
                return None;
            }
            let mut fields = vec![
                (
                    KfxSymbol::Representation as u64,
                    IonValue::Struct(vec![(
                        KfxSymbol::Label as u64,
                        IonValue::String(e.title.clone()),
                    )]),
                ),
                (
                    KfxSymbol::TargetPosition as u64,
                    IonValue::Struct(vec![
                        (KfxSymbol::Id as u64, IonValue::Int(image_id as i64)),
                        (KfxSymbol::Offset as u64, IonValue::Int(0)),
                    ]),
                ),
            ];
            let children = build_manga_toc_entries(&e.children, page_image_id, chapter_to_index);
            if !children.is_empty() {
                fields.push((KfxSymbol::Entries as u64, IonValue::List(children)));
            }
            Some(IonValue::Annotated(
                vec![KfxSymbol::NavUnit as u64],
                Box::new(IonValue::Struct(fields)),
            ))
        })
        .collect()
}

/// The content EIDs of a manga unit in document order, the page_template first:
/// per page the bare image (solo) or outer→inner→image (facing), then each
/// panel's region→target→window→image. Every storyline element is a position.
fn manga_unit_eids(unit: &MangaUnit) -> Vec<u64> {
    let mut ids = vec![unit.pt_id];
    for p in &unit.pages {
        if !unit.solo {
            ids.push(p.outer_id);
            ids.push(p.inner_id);
        }
        ids.push(p.image_id);
        for panel in &p.panels {
            ids.push(panel.region_id);
            ids.push(panel.target_id);
            ids.push(panel.window_id);
            ids.push(panel.image_id);
        }
    }
    ids
}

/// position_map ($264): one entry per section listing the EIDs it contains.
fn build_manga_position_map_fragment(units: &[MangaUnit]) -> KfxFragment {
    let entries: Vec<IonValue> = units
        .iter()
        .map(|unit| {
            let ids = manga_unit_eids(unit)
                .into_iter()
                .map(|id| IonValue::Int(id as i64))
                .collect();
            IonValue::Struct(vec![
                (KfxSymbol::Contains as u64, IonValue::List(ids)),
                (
                    KfxSymbol::SectionName as u64,
                    IonValue::Symbol(unit.section_sym),
                ),
            ])
        })
        .collect();
    KfxFragment::nameless(KfxSymbol::PositionMap, IonValue::List(entries))
}

/// position_id_map ($265): section-keyed `{section_name, pid, length}` — the
/// fixed-layout form the device resolves nav targets through. `length` is the
/// section's EID count (each EID is one reading position).
fn build_manga_position_id_map_fragment(units: &[MangaUnit]) -> KfxFragment {
    let mut entries = Vec::with_capacity(units.len());
    let mut pid = 0i64;
    for unit in units {
        let length = manga_unit_eids(unit).len() as i64;
        entries.push(IonValue::Struct(vec![
            (
                KfxSymbol::SectionName as u64,
                IonValue::Symbol(unit.section_sym),
            ),
            (KfxSymbol::Pid as u64, IonValue::Int(pid)),
            (KfxSymbol::Length as u64, IonValue::Int(length)),
        ]));
        pid += length;
    }
    let ion = IonValue::Struct(vec![(KfxSymbol::Contains as u64, IonValue::List(entries))]);
    KfxFragment::nameless(KfxSymbol::PositionIdMap, ion)
}

/// section_position_id_map ($609): one entity per section walking its EIDs (span
/// 1 each), keyed by the section-name symbol. A bare int continues from the
/// previous EID + 1, else `[advance, eid]`; `[1, 0]` terminates at `length`.
fn build_manga_section_position_id_map_fragments(units: &[MangaUnit]) -> Vec<KfxFragment> {
    units
        .iter()
        .map(|unit| {
            let order = manga_unit_eids(unit);
            let mut contains: Vec<IonValue> = Vec::with_capacity(order.len() + 1);
            let mut prev: Option<u64> = None;
            for &eid in &order {
                let advance = prev.map_or(0, |_| 1);
                let consecutive = prev.is_some_and(|p| eid == p + 1);
                if consecutive {
                    contains.push(IonValue::Int(advance));
                } else {
                    contains.push(IonValue::List(vec![
                        IonValue::Int(advance),
                        IonValue::Int(eid as i64),
                    ]));
                }
                prev = Some(eid);
            }
            contains.push(IonValue::List(vec![IonValue::Int(1), IonValue::Int(0)]));
            let ion = IonValue::Struct(vec![
                (
                    KfxSymbol::SectionName as u64,
                    IonValue::Symbol(unit.section_sym),
                ),
                (KfxSymbol::Contains as u64, IonValue::List(contains)),
            ]);
            KfxFragment::new(
                KfxSymbol::SectionPositionIdMap,
                unit.section_name.clone(),
                ion,
            )
        })
        .collect()
}

/// location_map ($550): one Location per page, each addressing the first EID
/// its page occupies — a facing page's `scale_fit` container, a solo page's
/// `pt_id`. The first entry repeats, placing Location 1 at the book's start.
fn build_manga_location_map_fragment(units: &[MangaUnit]) -> KfxFragment {
    let mut eids: Vec<u64> = Vec::new();
    for unit in units {
        if unit.solo {
            eids.push(unit.pt_id);
        } else {
            eids.extend(unit.pages.iter().map(|p| p.outer_id));
        }
    }
    if let Some(&first) = eids.first() {
        eids.insert(0, first);
    }
    let entries: Vec<IonValue> = eids
        .into_iter()
        .map(|eid| {
            IonValue::Struct(vec![
                (KfxSymbol::Id as u64, IonValue::Int(eid as i64)),
                (KfxSymbol::Offset as u64, IonValue::Int(0)),
            ])
        })
        .collect();
    let ion = IonValue::List(vec![IonValue::Struct(vec![(
        KfxSymbol::Locations as u64,
        IonValue::List(entries),
    )])]);
    KfxFragment::nameless(KfxSymbol::LocationMap, ion)
}

/// container_entity_map ($419): the container's entity list + per-section
/// mandatory dependencies on its page resources (thumbnail then full, the pair
/// listed twice as the reference manga does).
fn build_manga_container_entity_map_fragment(
    container_id: &str,
    fragments: &[KfxFragment],
    units: &[MangaUnit],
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

    let dependencies: Vec<IonValue> = units
        .iter()
        .map(|unit| {
            let mut pair: Vec<IonValue> = Vec::new();
            for p in &unit.pages {
                if p.thumb_sym != 0 {
                    pair.push(IonValue::Symbol(p.thumb_sym));
                }
                pair.push(IonValue::Symbol(p.res_sym));
            }
            let mut deps = pair.clone();
            deps.extend(pair);
            IonValue::Struct(vec![
                (KfxSymbol::Id as u64, IonValue::Symbol(unit.section_sym)),
                (
                    KfxSymbol::MandatoryDependencies as u64,
                    IonValue::List(deps),
                ),
            ])
        })
        .collect();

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

/// A percent dimension struct: `{ value: 100, unit: percent }`.
pub(super) fn percent_100() -> IonValue {
    IonValue::Struct(vec![
        (KfxSymbol::Value as u64, IonValue::Int(100)),
        (
            KfxSymbol::Unit as u64,
            IonValue::Symbol(KfxSymbol::Percent as u64),
        ),
    ])
}

/// Build a default reading order over all sections, appending the
/// `page_progression_direction` ($425) symbol when `ppd_sym` is set.
pub(super) fn default_reading_order(ctx: &ExportContext, ppd_sym: Option<KfxSymbol>) -> IonValue {
    let sections: Vec<IonValue> = ctx
        .section_ids
        .iter()
        .map(|&id| IonValue::Symbol(id))
        .collect();
    let mut fields = vec![
        (
            KfxSymbol::ReadingOrderName as u64,
            IonValue::Symbol(KfxSymbol::Default as u64),
        ),
        (KfxSymbol::Sections as u64, IonValue::List(sections)),
    ];
    if let Some(sym) = ppd_sym {
        fields.push((
            KfxSymbol::PageProgressionDirection as u64,
            IonValue::Symbol(sym as u64),
        ));
    }
    IonValue::Struct(fields)
}

/// metadata ($258): the default reading order over all sections.
pub(super) fn build_fxl_metadata_fragment(
    ctx: &ExportContext,
    ppd_sym: Option<KfxSymbol>,
    cover_resource: Option<u64>,
) -> KfxFragment {
    // A fixed-layout book's cover rides here, ahead of the reading order — the
    // slot Amazon's own manga uses, and the one its comic reader reads.
    let mut fields = Vec::new();
    if let Some(sym) = cover_resource {
        fields.push((KfxSymbol::CoverImage as u64, IonValue::Symbol(sym)));
    }
    fields.push((
        KfxSymbol::ReadingOrders as u64,
        IonValue::List(vec![default_reading_order(ctx, ppd_sym)]),
    ));
    KfxFragment::nameless(KfxSymbol::Metadata, IonValue::Struct(fields))
}

#[cfg(test)]
mod manga_fxl_tests {
    use super::*;
    use crate::formats::kfx::fragment::FragmentData;

    /// Pages carrying no declared side, as a source without `page-spread-*`
    /// gives them.
    fn undeclared(n: usize) -> Vec<(usize, Option<crate::model::PageSpread>)> {
        (0..n).map(|i| (i, None)).collect()
    }

    /// The cover is a solo unit; the rest pair into consecutive spreads with an
    /// odd tail page standing alone. Every page index appears exactly once, in
    /// order — the facing order the device reads.
    #[test]
    fn page_groups_cover_solo_then_pairs_with_odd_tail() {
        let g = |n: usize| manga_page_groups(&undeclared(n), true, false);
        assert!(g(0).is_empty());
        assert_eq!(g(1), vec![vec![0]]);
        assert_eq!(g(2), vec![vec![0], vec![1]]);
        assert_eq!(g(3), vec![vec![0], vec![1, 2]]);
        assert_eq!(g(4), vec![vec![0], vec![1, 2], vec![3]]);
        assert_eq!(g(5), vec![vec![0], vec![1, 2], vec![3, 4]]);
        let flat: Vec<usize> = g(11).into_iter().flatten().collect();
        assert_eq!(flat, (0..11).collect::<Vec<_>>());
    }

    /// A source that states each page's side pairs on that statement, not on
    /// position: in LTR a left page opens a facing pair and the right page
    /// closes it; in RTL a right page opens the pair and the left page closes
    /// it. A page whose partner is missing stands alone.
    #[test]
    fn page_groups_follow_the_declared_spread_sides() {
        use crate::model::PageSpread::{Left, Right};
        let ltr_pages = [
            (0, Some(Right)),
            (1, Some(Left)),
            (2, Some(Right)),
            (3, Some(Left)),
            (4, Some(Left)),
            (5, Some(Right)),
        ];
        assert_eq!(
            manga_page_groups(&ltr_pages, true, false),
            vec![vec![0], vec![1, 2], vec![3], vec![4, 5]]
        );

        let rtl_pages = [
            (0, Some(Left)),
            (1, Some(Right)),
            (2, Some(Left)),
            (3, Some(Right)),
            (4, Some(Right)),
            (5, Some(Left)),
        ];
        assert_eq!(
            manga_page_groups(&rtl_pages, true, true),
            vec![vec![0], vec![1, 2], vec![3], vec![4, 5]]
        );
    }

    /// A landscape canvas carries one whole view per page; nothing pairs.
    #[test]
    fn a_landscape_canvas_pairs_nothing() {
        assert_eq!(
            manga_page_groups(&undeclared(4), false, false),
            vec![vec![0], vec![1], vec![2], vec![3]]
        );
    }

    /// A page image twice as wide, against the page box, as a single page is one
    /// facing spread shipped whole; a page matching the box is not.
    #[test]
    fn a_double_wide_page_reads_as_a_facing_spread() {
        assert!(is_facing_spread_image(3600, 2700, 1800, 2700, None));
        assert!(!is_facing_spread_image(1800, 2700, 1800, 2700, None));
        assert!(!is_facing_spread_image(1146, 1719, 1800, 2700, None));
        // A viewport half the canvas height states the same fact.
        assert!(is_facing_spread_image(
            1800,
            1350,
            1800,
            2700,
            Some((1800, 1350))
        ));
    }

    /// Each `categorised_metadata` category name with its keys, in order.
    fn metadata_categories(frag: &KfxFragment) -> Vec<(String, Vec<String>)> {
        let crate::formats::kfx::fragment::FragmentData::Ion(IonValue::Struct(fields)) = &frag.data
        else {
            panic!("expected an Ion struct");
        };
        let Some((_, IonValue::List(categories))) = fields
            .iter()
            .find(|(id, _)| *id == KfxSymbol::CategorisedMetadata as u64)
        else {
            panic!("expected categorised_metadata");
        };
        categories
            .iter()
            .map(|cat| {
                let IonValue::Struct(cat_fields) = cat else {
                    panic!("expected a category struct");
                };
                let name = match cat_fields
                    .iter()
                    .find(|(id, _)| *id == KfxSymbol::Category as u64)
                {
                    Some((_, IonValue::String(s))) => s.clone(),
                    _ => panic!("expected a category name"),
                };
                let entries = match cat_fields
                    .iter()
                    .find(|(id, _)| *id == KfxSymbol::Metadata as u64)
                {
                    Some((_, IonValue::List(list))) => list
                        .iter()
                        .map(|entry| {
                            let IonValue::Struct(kv) = entry else {
                                panic!("expected a key/value struct");
                            };
                            match kv.iter().find(|(id, _)| *id == KfxSymbol::Key as u64) {
                                Some((_, IonValue::String(k))) => k.clone(),
                                _ => panic!("expected a key"),
                            }
                        })
                        .collect(),
                    _ => panic!("expected a metadata list"),
                };
                (name, entries)
            })
            .collect()
    }

    /// `OrientationLock::Landscape` emits `kindle_ebook_metadata` holding
    /// `book_orientation_lock` alone.
    #[test]
    fn fixed_layout_book_states_its_orientation_lock() {
        let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
        let mut meta = book.metadata().clone();
        meta.fixed_layout = true;
        meta.orientation_lock = Some(crate::model::OrientationLock::Landscape);
        book.set_metadata_override(meta);

        let mut ctx = ExportContext::new();
        ctx.fixed_layout_book = true;
        let container_id = generate_container_id("test");
        let categories =
            metadata_categories(&build_book_metadata_fragment(&book, &container_id, &ctx));

        let ebook = categories
            .iter()
            .find(|(name, _)| name == "kindle_ebook_metadata")
            .expect("a locked fixed-layout book carries an ebook category");
        assert_eq!(ebook.1, vec!["book_orientation_lock".to_string()]);
    }

    /// `fixed_layout_book` without `orientation_lock` emits three categories.
    #[test]
    fn fixed_layout_book_without_a_lock_has_no_ebook_category() {
        let mut book = Book::open("tests/fixtures/[太宰 治] 人間失格.epub").unwrap();
        let mut meta = book.metadata().clone();
        meta.fixed_layout = true;
        book.set_metadata_override(meta);

        let mut ctx = ExportContext::new();
        ctx.fixed_layout_book = true;
        let container_id = generate_container_id("test");
        let categories =
            metadata_categories(&build_book_metadata_fragment(&book, &container_id, &ctx));

        let names: Vec<&str> = categories.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "kindle_audit_metadata",
                "kindle_capability_metadata",
                "kindle_title_metadata",
            ]
        );
    }

    /// `fixed_layout_capabilities` emits Ion ints, `yj_double_page_spread`
    /// only alongside a spread.
    #[test]
    fn fixed_layout_capabilities_state_the_comic_reader_keys() {
        use crate::formats::kfx::metadata::MetadataValue::Int;
        assert_eq!(
            fixed_layout_capabilities(true, true),
            vec![
                ("continuous_popup_progression", Int(0)),
                ("yj_double_page_spread", Int(1)),
                ("yj_fixed_layout", Int(1)),
                ("yj_publisher_panels", Int(1)),
            ]
        );
        assert_eq!(
            fixed_layout_capabilities(false, false),
            vec![
                ("continuous_popup_progression", Int(0)),
                ("yj_fixed_layout", Int(1)),
            ]
        );
    }

    fn unit(is_cover: bool, pages: &[(u64, u64, u64)]) -> MangaUnit {
        MangaUnit {
            section_name: "c0".into(),
            section_sym: 1,
            story_sym: 2,
            pt_id: 100,
            solo: is_cover,
            pages: pages
                .iter()
                .map(|&(o, i, im)| MangaPage {
                    res_name: "e0".into(),
                    res_sym: 3,
                    thumb_name: String::new(),
                    thumb_sym: 0,
                    enc: 0,
                    outer_id: o,
                    inner_id: i,
                    image_id: im,
                    panels: Vec::new(),
                })
                .collect(),
        }
    }

    /// A section's reading-position span drives both position maps and matches
    /// the EIDs laid down: page_template + 1 per solo page, + 3 per facing page,
    /// + 4 per panel.
    #[test]
    fn unit_eids_span_cover_vs_spread() {
        let cover = unit(true, &[(0, 0, 101)]);
        assert_eq!(manga_unit_eids(&cover), vec![100, 101]);

        let spread = unit(false, &[(101, 102, 103), (104, 105, 106)]);
        assert_eq!(
            manga_unit_eids(&spread),
            vec![100, 101, 102, 103, 104, 105, 106]
        );

        let mut panelled = unit(true, &[(0, 0, 101)]);
        panelled.pages[0].panels = vec![PanelElements {
            panel: crate::model::Panel {
                ordinal: 1,
                source: crate::model::PanelRect {
                    left: 0.0,
                    top: 0.0,
                    width: 1.0,
                    height: 1.0,
                },
                window: crate::model::PanelRect {
                    left: 0.0,
                    top: 0.0,
                    width: 1.0,
                    height: 1.0,
                },
                image: crate::model::PanelRect {
                    left: 0.0,
                    top: 0.0,
                    width: 1.0,
                    height: 1.0,
                },
            },
            region_id: 102,
            target_id: 103,
            window_id: 104,
            image_id: 105,
        }];
        assert_eq!(
            manga_unit_eids(&panelled),
            vec![100, 101, 102, 103, 104, 105]
        );
    }

    /// The EIDs a location_map fragment addresses, in order.
    fn location_eids(frag: &KfxFragment) -> Vec<i64> {
        let FragmentData::Ion(IonValue::List(outer)) = &frag.data else {
            panic!("location_map is not an Ion list");
        };
        let IonValue::Struct(fields) = &outer[0] else {
            panic!("location_map holds no struct");
        };
        let Some((_, IonValue::List(entries))) = fields
            .iter()
            .find(|(k, _)| *k == KfxSymbol::Locations as u64)
        else {
            panic!("location_map holds no locations");
        };
        entries
            .iter()
            .map(|e| {
                let IonValue::Struct(fs) = e else {
                    panic!("a location is not a struct");
                };
                assert!(matches!(
                    fs.iter().find(|(k, _)| *k == KfxSymbol::Offset as u64),
                    Some((_, IonValue::Int(0)))
                ));
                match fs.iter().find(|(k, _)| *k == KfxSymbol::Id as u64) {
                    Some((_, IonValue::Int(id))) => *id,
                    _ => panic!("a location names no EID"),
                }
            })
            .collect()
    }

    /// One location per page — a facing page's `outer_id`, a solo page's
    /// `pt_id` — with the first entry repeated. A facing unit holding a single
    /// page contributes one.
    #[test]
    fn every_page_gets_its_own_location() {
        let mut cover = unit(true, &[(0, 0, 101)]);
        cover.pt_id = 100;
        let mut spread = unit(false, &[(201, 202, 203), (204, 205, 206)]);
        spread.pt_id = 200;
        let mut tail = unit(false, &[(301, 302, 303)]);
        tail.pt_id = 300;

        let frag = build_manga_location_map_fragment(&[cover, spread, tail]);
        assert_eq!(location_eids(&frag), vec![100, 100, 201, 204, 301]);
    }

    /// Collect the feature keys of a content_features fragment.
    fn feature_keys(frag: &KfxFragment) -> Vec<String> {
        let FragmentData::Ion(IonValue::Struct(fields)) = &frag.data else {
            panic!("content_features is not an Ion struct");
        };
        let mut keys = Vec::new();
        for (k, v) in fields {
            if *k == KfxSymbol::Features as u64
                && let IonValue::List(feats) = v
            {
                for feat in feats {
                    if let IonValue::Struct(fs) = feat {
                        for (fk, fv) in fs {
                            if *fk == KfxSymbol::Key as u64
                                && let IonValue::String(s) = fv
                            {
                                keys.push(s.clone());
                            }
                        }
                    }
                }
            }
        }
        keys
    }

    /// `yj_non_pdf_fixed_layout` is always advertised; `yj_double_page_spread`
    /// only with a real spread and `yj_thumbnails_present` only with a page
    /// thumbnail.
    #[test]
    fn content_features_gate_spread_and_thumbnails() {
        let full = feature_keys(&build_manga_content_features_fragment(
            true,
            true,
            ContentFacts::default(),
        ));
        assert!(full.iter().any(|k| k == "yj_non_pdf_fixed_layout"));
        assert!(full.iter().any(|k| k == "yj_double_page_spread"));
        assert!(full.iter().any(|k| k == "yj_thumbnails_present"));

        let minimal = feature_keys(&build_manga_content_features_fragment(
            false,
            false,
            ContentFacts::default(),
        ));
        assert!(minimal.iter().any(|k| k == "yj_non_pdf_fixed_layout"));
        assert!(!minimal.iter().any(|k| k == "yj_double_page_spread"));
        assert!(!minimal.iter().any(|k| k == "yj_thumbnails_present"));
    }

    /// document_data carries the book-level page-turn signal: horizontal_tb text
    /// axis + rtl direction for a manga.
    #[test]
    fn document_data_is_horizontal_rtl() {
        let mut ctx = ExportContext::new();
        ctx.register_section("c0");
        ctx.survey.document_writing_mode = KfxSymbol::HorizontalTb;
        ctx.survey.document_direction = KfxSymbol::Rtl;
        let frag = build_manga_document_data_fragment(&ctx, Some(KfxSymbol::Rtl));
        let FragmentData::Ion(IonValue::Struct(fields)) = &frag.data else {
            panic!("document_data is not an Ion struct");
        };
        let get = |sym: KfxSymbol| {
            fields
                .iter()
                .find(|(k, _)| *k == sym as u64)
                .map(|(_, v)| v)
        };
        assert!(matches!(
            get(KfxSymbol::WritingMode),
            Some(IonValue::Symbol(s)) if *s == KfxSymbol::HorizontalTb as u64
        ));
        assert!(matches!(
            get(KfxSymbol::Direction),
            Some(IonValue::Symbol(s)) if *s == KfxSymbol::Rtl as u64
        ));
        assert!(matches!(
            get(KfxSymbol::SpacingPercentBase),
            Some(IonValue::Symbol(s)) if *s == KfxSymbol::Width as u64
        ));
    }
}

#[cfg(test)]
mod panel_export_tests {
    use super::*;
    use crate::model::{Panel, PanelRect};

    fn rect(left: f32, top: f32, width: f32, height: f32) -> PanelRect {
        PanelRect {
            left,
            top,
            width,
            height,
        }
    }

    /// A field of a struct, by symbol.
    fn field(v: &IonValue, sym: KfxSymbol) -> Option<&IonValue> {
        match v {
            IonValue::Struct(fields) => fields
                .iter()
                .find(|(id, _)| *id == sym as u64)
                .map(|(_, v)| v),
            _ => None,
        }
    }

    /// An `Int` field's value.
    fn int_of(v: Option<&IonValue>) -> Option<i64> {
        match v? {
            IonValue::Int(n) => Some(*n),
            _ => None,
        }
    }

    /// A `Symbol` field's id.
    fn sym_of(v: Option<&IonValue>) -> Option<u64> {
        match v? {
            IonValue::Symbol(s) => Some(*s),
            _ => None,
        }
    }

    /// A `{value, unit: percent}` length's value.
    fn pct_of(v: Option<&IonValue>) -> Option<String> {
        let value = field(v?, KfxSymbol::Value)?;
        assert_eq!(
            sym_of(field(v?, KfxSymbol::Unit)),
            Some(KfxSymbol::Percent as u64)
        );
        match value {
            IonValue::Decimal(d) => Some(d.clone()),
            _ => None,
        }
    }

    /// A panel emits a tappable region carrying its ordinal and a `zoom_in`
    /// activate, plus the `zoom_target` that activate names.
    #[test]
    fn a_panel_emits_a_region_and_the_target_it_activates() {
        let p = PanelElements {
            panel: Panel {
                ordinal: 3,
                source: rect(0.0445, 0.0771, 0.4171, 0.409),
                window: rect(0.0234, 0.0374, 0.8335, 0.8169),
                image: rect(-0.106, -0.1878, 2.0, 2.0),
            },
            region_id: 900,
            target_id: 901,
            window_id: 902,
            image_id: 903,
        };
        let [region, target] = build_panel_content(&p, 42);

        assert_eq!(int_of(field(&region, KfxSymbol::Id)), Some(900));
        assert_eq!(int_of(field(&region, KfxSymbol::Ordinal)), Some(3));
        assert_eq!(
            sym_of(field(&region, KfxSymbol::Position)),
            Some(KfxSymbol::Fixed as u64)
        );
        assert_eq!(
            pct_of(field(&region, KfxSymbol::Left)).as_deref(),
            Some("4.4500")
        );

        let Some(IonValue::List(activate)) = field(&region, KfxSymbol::Activate) else {
            panic!("the region activates nothing");
        };
        assert_eq!(activate.len(), 1);
        assert_eq!(
            sym_of(field(&activate[0], KfxSymbol::Action)),
            Some(KfxSymbol::ZoomIn as u64)
        );
        assert_eq!(int_of(field(&activate[0], KfxSymbol::Target)), Some(901));

        assert_eq!(
            sym_of(field(&target, KfxSymbol::Type)),
            Some(KfxSymbol::ZoomTarget as u64)
        );
        let Some(IonValue::List(windows)) = field(&target, KfxSymbol::ContentList) else {
            panic!("the target holds no window");
        };
        let Some(IonValue::List(images)) = field(&windows[0], KfxSymbol::ContentList) else {
            panic!("the window holds no image");
        };
        assert_eq!(sym_of(field(&images[0], KfxSymbol::ResourceName)), Some(42));
        assert_eq!(
            pct_of(field(&images[0], KfxSymbol::Width)).as_deref(),
            Some("200.0000")
        );
    }
}
