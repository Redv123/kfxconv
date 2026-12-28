//! KFX format exporter: `KfxExporter` implements `Exporter` for Amazon's KFX.
//!
//! `build_kfx_container` is the reflowable route and reads as a table of
//! contents: it surveys the book, then builds each fragment family in turn and
//! serializes the container. The submodules follow that order:
//!
//! - `survey`: whole-book passes ahead of the build (link targets, writing
//!   mode, body font, dominant font size).
//! - `metadata_frags`: style, metadata, `book_metadata`, `content_features`
//!   and `document_data` fragments.
//! - `content`: per-chapter content, storyline and section entities; the
//!   storyline Ion itself comes from `formats::kfx::storyline`.
//! - `resources`: images (JPEG, JXR, rasterized SVG), fonts and anchors.
//! - `navigation`: `book_navigation` (TOC, landmarks, headings, page lists).
//! - `positions`: position, position-id and location maps.
//! - `tests`: the reflowable route's tests.
//!
//! Two fixed-layout routes are bokai's own, absent upstream:
//!
//! - `manga_fxl`: image-only fixed-layout books (manga, picture books), which
//!   `build_kfx_container` hands to `image_fxl_to_kfx`; its tests sit beside it.
//! - `pdf` (feature `pdf`): `pdf_to_kfx`, a PDF-backed PDOC, called directly
//!   rather than through `KfxExporter`. The FXL helpers the two routes share
//!   live in `manga_fxl`, so a build without `pdf` keeps them.
//!
//! This file keeps the exporter, the container orchestration, and the
//! container-level fragments (symbol table, format capabilities, entity map).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{self, Seek, Write};

use crate::export::Exporter;
use crate::formats::kfx::auxiliary::{build_auxiliary_data_fragment, build_ruby_content_fragments};
use crate::formats::kfx::container::get_field;
use crate::formats::kfx::context::{ExportContext, LandmarkTarget};
use crate::formats::kfx::cover::{
    COVER_SECTION_NAME, build_cover_section, get_chapter_image_path, is_image_only_chapter,
    needs_standalone_cover, normalize_cover_path,
};
use crate::formats::kfx::fragment::{FragmentData, KfxFragment};
use crate::formats::kfx::ion::IonValue;
use crate::formats::kfx::metadata::{
    MetadataCategory, MetadataContext, build_category_entries, generate_book_id,
};
use crate::formats::kfx::serialization::{
    SerializedEntity, create_entity_data, generate_container_id, serialize_annotated_ion,
    serialize_container,
};
use crate::formats::kfx::style_export::BlockStyle;
use crate::formats::kfx::symbols::KfxSymbol;
use crate::formats::kfx::transforms::format_to_kfx_symbol;
use crate::import::ChapterId;
use crate::model::{
    AnchorTarget, Book, Chapter, GlobalNodeId, LandmarkType, NodeId, ResolvedLinks, Role,
};
use crate::util::detect_media_format;

mod content;
mod manga_fxl;
mod metadata_frags;
mod navigation;
#[cfg(feature = "pdf")]
mod pdf;
mod positions;
mod resources;
mod survey;
#[cfg(test)]
mod tests;

use content::*;
use manga_fxl::*;
use metadata_frags::*;
use navigation::*;
#[cfg(feature = "pdf")]
pub use pdf::{PdfKfxMeta, pdf_to_kfx};
use positions::*;
use resources::*;
use survey::*;

/// KFX export configuration.
#[derive(Debug, Clone, Default)]
pub struct KfxConfig {
    // Future: compression, DRM settings, etc.
}

/// KFX format exporter.
///
/// Converts books to Amazon's KFX format for Kindle devices.
pub struct KfxExporter {
    #[allow(dead_code)]
    config: KfxConfig,
}

impl KfxExporter {
    /// Create a new KfxExporter with default configuration.
    pub fn new() -> Self {
        Self {
            config: KfxConfig::default(),
        }
    }

    /// Create a new KfxExporter with custom configuration.
    pub fn with_config(config: KfxConfig) -> Self {
        Self { config }
    }

    /// Export with coarse progress reporting; see
    /// [`crate::Book::export_with_progress`]. `on_progress` is called as
    /// `(phase_key, current, total, human_label)` as the container is built.
    pub fn export_with_progress<W: Write + Seek>(
        &self,
        book: &mut Book,
        writer: &mut W,
        on_progress: &dyn Fn(&str, usize, usize, &str),
    ) -> io::Result<()> {
        let data = build_kfx_container(book, on_progress)?;
        writer.write_all(&data)?;
        Ok(())
    }
}

impl Default for KfxExporter {
    fn default() -> Self {
        Self::new()
    }
}

impl Exporter for KfxExporter {
    fn export<W: Write + Seek>(&self, book: &mut Book, writer: &mut W) -> io::Result<()> {
        self.export_with_progress(book, writer, &|_, _, _, _| {})
    }
}

/// Build a complete KFX container from a book, in two passes: Pass 1 walks the
/// IR building the position map and interning symbols, emitting no Ion; Pass 2
/// generates Ion against those positions.
fn build_kfx_container(
    book: &mut Book,
    on_progress: &dyn Fn(&str, usize, usize, &str),
) -> io::Result<Vec<u8>> {
    // A pre-paginated image book (manga/comic) takes the fixed-layout
    // `yj_non_pdf_fixed_layout` route. See [`image_fxl_to_kfx`].
    if is_fixed_layout_image_book(book) {
        return image_fxl_to_kfx(book, on_progress);
    }

    let container_id = generate_container_id(&book.metadata().title);
    let mut ctx = ExportContext::new();

    // PASS 1: SURVEY — fill ctx.symbols, ctx.position_map, ctx.chapter_fragments.
    // No Ion generation.

    // A standalone cover section: the EPUB cover image differs from the first
    // spine chapter's image.
    let asset_paths: Vec<_> = book.list_assets().to_vec();
    let cover_image = book.metadata().cover_image.clone();
    let first_chapter_id = book.spine().first().map(|e| e.id);

    let (standalone_cover_path, cover_path): (Option<String>, Option<String>) = first_chapter_id
        .and_then(|first_id| book.load_chapter_cached(first_id).ok())
        .map(|first_chapter| {
            let in_spine_image = get_chapter_image_path(&first_chapter);
            let Some(cover_img) = cover_image else {
                // Metadata names no cover: the first chapter's own image is
                // what a reader shows in its place.
                return (None, in_spine_image);
            };
            let normalized = normalize_cover_path(&cover_img, &asset_paths);
            let needs_standalone = needs_standalone_cover(&normalized, &first_chapter);
            // The file that renders as the cover: the metadata cover on the
            // standalone path, the chapter's single image on the in-spine
            // titlepage path.
            let rendered = if needs_standalone {
                Some(normalized.clone())
            } else {
                in_spine_image.or(Some(normalized.clone()))
            };
            (needs_standalone.then_some(normalized), rendered)
        })
        .unwrap_or((None, None));
    // Probe the cover image's pixel dimensions once, for both emission paths
    // (`build_cover_section` and `build_chapter_entities_grouped`) to size the
    // page_template's `fixed_width` / `fixed_height` to the image.
    if let Some(ref p) = cover_path
        && let Ok(bytes) = book.load_asset(std::path::Path::new(p))
        && let Some(dims) = crate::util::extract_image_dimensions(&bytes)
    {
        ctx.cover_dimensions = Some(dims);
    }

    // Per-page pixel boxes, for the sections built from image-only pages.
    ctx.page_viewports = book
        .spine()
        .iter()
        .filter_map(|e| Some((e.id, e.viewport?)))
        .collect();

    // If standalone cover needed, section offset starts at 1 (c0 reserved for cover)
    let section_offset = if standalone_cover_path.is_some() {
        1
    } else {
        0
    };

    // Collect spine info with appropriate offset
    // Generate clean short section names (like 'c0', 'c1', etc.)
    let spine_info: Vec<_> = book
        .spine()
        .iter()
        .enumerate()
        .map(|(idx, entry)| {
            // Use short identifiers like the reference KFX files do
            let section_name = format!("c{}", idx + section_offset);
            (entry.id, section_name)
        })
        .collect();

    // `COVER_SECTION_NAME` registers in pass 1: `reading_orders.sections` and
    // the landmarks both name it.
    if standalone_cover_path.is_some() {
        ctx.register_section(COVER_SECTION_NAME);
        // Fragment ID for the cover section, keyed by landmarks
        let cover_section_id = ctx.next_fragment_id();
        ctx.cover_fragment_id = Some(cover_section_id);
        // Register Cover landmark pointing to the standalone cover section
        ctx.landmark_fragments.insert(
            LandmarkType::Cover,
            LandmarkTarget {
                fragment_id: cover_section_id,
                offset: 0,
                label: "cover-nav-unit".to_string(),
            },
        );
    }

    // 1a. Resolve links: forward/reverse maps, TOC targets, note roles
    let resolved = book.resolve_links()?;
    ctx.set_note_roles(resolved.note_roles().clone());
    ctx.set_note_citations(resolved.note_citations().clone());

    // 1b. Register link targets: href → target, for storyline `link_to`
    register_link_targets(book, &spine_info, &resolved, &mut ctx)?;

    // 1c. Survey chapters: fragment IDs, position map, source path → chapter
    let mut source_to_chapter: HashMap<String, ChapterId> = HashMap::new();

    let n_chapters = spine_info.len();
    for (i, (chapter_id, section_name)) in spine_info.iter().enumerate() {
        on_progress("survey", i + 1, n_chapters, "Analyzing chapters");
        // Register section name as symbol
        let _section_id = ctx.register_section(section_name);

        // Get the source path for this chapter (for TOC resolution)
        let source_path = book.source_id(*chapter_id).unwrap_or("").to_string();

        // Map source path to chapter ID for landmark resolution
        if !source_path.is_empty() {
            source_to_chapter.insert(source_path.clone(), *chapter_id);
        }

        // Load and survey chapter
        if let Ok(chapter) = book.load_chapter_cached(*chapter_id) {
            survey_chapter(&chapter, *chapter_id, &source_path, &mut ctx);
        }
    }

    // 1c-2. The survey has now seen every chapter, so lift the id generator
    // past every element id the source stated. From here a freshly allocated
    // id and one Pass 2 preserves can never be the same number.
    ctx.reserve_beyond_source_ids();

    // 1d. Resolve landmarks: IR landmarks, then Cover/StartReading heuristics
    resolve_landmarks_from_ir(book, &source_to_chapter, &mut ctx);

    // Fall back to heuristics if IR didn't provide Cover or StartReading
    let has_cover = ctx.landmark_fragments.contains_key(&LandmarkType::Cover);
    let has_srl = ctx
        .landmark_fragments
        .contains_key(&LandmarkType::StartReading);

    if !has_cover || !has_srl {
        for (chapter_id, _section_name) in &spine_info {
            if let Ok(chapter) = book.load_chapter_cached(*chapter_id) {
                let is_cover = is_image_only_chapter(&chapter);
                let fragment_id = ctx.chapter_fragments.get(chapter_id).copied();

                if let Some(fid) = fragment_id {
                    if is_cover && !ctx.landmark_fragments.contains_key(&LandmarkType::Cover) {
                        ctx.landmark_fragments.insert(
                            LandmarkType::Cover,
                            LandmarkTarget {
                                fragment_id: fid,
                                offset: 0,
                                label: "cover-nav-unit".to_string(),
                            },
                        );
                    } else if !is_cover
                        && !ctx
                            .landmark_fragments
                            .contains_key(&LandmarkType::StartReading)
                    {
                        ctx.landmark_fragments.insert(
                            LandmarkType::StartReading,
                            LandmarkTarget {
                                fragment_id: fid,
                                offset: 0,
                                label: book.metadata().title.clone(),
                            },
                        );
                    }
                }

                // Stop once both are present
                if ctx.landmark_fragments.contains_key(&LandmarkType::Cover)
                    && ctx
                        .landmark_fragments
                        .contains_key(&LandmarkType::StartReading)
                {
                    break;
                }
            }
        }
    }

    // 1c. TOC strings are used directly in Ion output, no symbol interning needed

    // 1d. Register nav container names as symbols
    ctx.nav_container_symbols.toc = ctx.symbols.get_or_intern("toc");
    ctx.nav_container_symbols.headings = ctx.symbols.get_or_intern("headings");
    ctx.nav_container_symbols.landmarks = ctx.symbols.get_or_intern("landmarks");
    ctx.nav_container_symbols.page_list = ctx.symbols.get_or_intern("page_list");

    // 1e. Register resource paths and create short names
    let asset_paths: Vec<_> = book.list_assets().to_vec();
    let silent_fonts = fonts_drawing_nothing(book);
    for asset_path in &asset_paths {
        if is_media_asset(asset_path) && !silent_fonts.contains(asset_path) {
            let href = asset_path.to_string_lossy().to_string();
            ctx.resource_registry.register(&href, &mut ctx.symbols);
            // Create and intern the short name (e.g., "e0")
            let short_name = ctx.resource_registry.get_or_create_name(&href);
            ctx.symbols.get_or_intern(&short_name);
        }
    }

    // 1f. Pixel sizes, which an HTML source's images take their own from.
    ctx.html_source = !book.requires_normalized_export();
    if ctx.html_source {
        for asset_path in asset_paths.iter().filter(|p| !is_font_asset(p)) {
            if is_media_asset(asset_path)
                && let Ok(bytes) = book.load_asset(asset_path)
                && let Some(dims) = crate::util::extract_image_dimensions(&bytes)
            {
                let href = asset_path.to_string_lossy().to_string();
                ctx.image_dimensions.insert(href, dims);
            }
        }
    }

    // After Pass 1 ctx.symbols is complete and ctx.position_map holds every EID.
    // Pass 2 content generation creates the anchors, and TOC anchor entity IDs
    // follow it.

    // The document-level writing mode, scanned from every chapter's IR style
    // pool ahead of Pass 2 style registration: `extract_ir_field` reads it to
    // tell an explicit `horizontal-tb` override from the spec default.
    ctx.document_writing_mode = book_writing_mode(book);
    ctx.document_direction = document_direction(book, ctx.document_writing_mode);
    // A per-style `writing_mode` override compares against the SOURCE's
    // content-derived mode, not the document mode above, which
    // `primary-writing-mode` may force. Unforced, the two coincide.
    ctx.style_writing_mode_baseline = dominant_writing_mode_from_ir(book);
    let body = body_text_from_ir(book);
    ctx.font_scale = 16.0 / body.font_px;
    ctx.body_line_height_lh = body.line_height_lh;
    // A `default`-headed stack defers the body font — see `reader_font_family`.
    ctx.reader_font_family = body_font_stack(book);
    // A body set in the book's own typeface names it in `document_data`: that is
    // what `default` resolves to under "Publisher Font".
    ctx.publisher_default_font = ctx.reader_font_family.as_deref().and_then(|stack| {
        let face = crate::style::preferred_font_face(stack);
        book.font_faces()
            .iter()
            .any(|f| f.font_family.trim_matches('"').eq_ignore_ascii_case(face))
            .then(|| face.to_lowercase())
    });
    // A device-recognized content language on every reflowable style, Amazon's
    // own shape (`zh-tw`).
    ctx.content_language =
        crate::formats::kfx::metadata::kfx_content_language(&book.metadata().language);

    // PASS 2: SYNTHESIS — ctx.position_map is populated; links resolve against it.

    let mut fragments = Vec::new();

    // Entity order matches reference KFX: content_features ($585), book_metadata
    // ($490), metadata ($258), document_data ($538), book_navigation ($389),
    // then sections ($260), storylines ($259) and content ($145) in runs.

    // 2a. Content features ($585). Its conditional entries describe resources
    // and section lengths built further down; this holds the slot and is rebuilt
    // from the finished fragments.
    let content_features_index = fragments.len();
    fragments.push(build_content_features_fragment(
        &ctx,
        ContentFacts::default(),
    ));

    // Offering the publisher's typefaces is a metadata claim, settled first
    ctx.has_publisher_fonts = has_publisher_fonts(book, &silent_fonts);

    // 2b. Book metadata fragment ($490) - contains categorised_metadata
    fragments.push(build_book_metadata_fragment(book, &container_id, &ctx));

    // 2c. Metadata fragment ($258) - contains reading_orders
    fragments.push(build_metadata_fragment(book.metadata(), &ctx));

    // document_data ($538) is built after chapters and lands at this index
    let document_data_index = fragments.len();

    // 2g. Chapter entities - collect separately for proper grouping
    let mut section_fragments = Vec::new();
    let mut storyline_fragments = Vec::new();
    let mut content_fragments = Vec::new();

    // Generate standalone cover section if needed (c0)
    if let Some(ref cover_path) = standalone_cover_path {
        let section_id = ctx
            .cover_fragment_id
            .expect("cover_fragment_id should be set in Pass 1");
        // Get the next fragment ID which will be the cover's content ID
        let cover_content_id = ctx.fragment_ids.peek();
        // Cover content ID for position_map: c0 carries section and content IDs
        ctx.cover_content_id = Some(cover_content_id);
        // The cover image's pixel dimensions, sizing the cover page_template's
        // fixed_width / fixed_height to the resource. A failed probe falls back
        // to a book-cover aspect.
        let (section, storyline) = build_cover_section(cover_path, section_id, &mut ctx);
        section_fragments.push(section);
        storyline_fragments.push(storyline);

        // The cover landmark targets the section's page-template id (== section_id),
        // NOT the content/storyline id — a real Amazon KFX's `cover_page` target.
        // `cover_content_id` is kept for the position map.
        if let Some(target) = ctx.landmark_fragments.get_mut(&LandmarkType::Cover) {
            target.fragment_id = section_id;
        }
    }

    for (i, (chapter_id, section_name)) in spine_info.iter().enumerate() {
        on_progress("chapters", i + 1, n_chapters, "Converting text");
        if let Ok(chapter) = book.load_chapter_cached(*chapter_id) {
            // Set up chapter-start anchor before generating content
            ctx.begin_chapter_export(*chapter_id);

            let (section, storyline, content) =
                build_chapter_entities_grouped(&chapter, *chapter_id, section_name, &mut ctx);
            section_fragments.push(section);
            storyline_fragments.push(storyline);
            if let Some(c) = content {
                content_fragments.push(c);
            }

            // The image resources this section depends on, for the
            // container_entity_map dependency graph. Pass 1 names a path the
            // book holds an asset for, and no other.
            for node_id in chapter.iter_dfs() {
                let Some(node) = chapter.node(node_id) else {
                    continue;
                };
                if node.role == crate::model::Role::Image
                    && let Some(src) = chapter.semantics.src(node_id)
                    && let Some(short_name) = ctx.resource_registry.get_name(src)
                {
                    let short_name = short_name.to_string();
                    ctx.record_section_image_ref(section_name, &short_name);
                }
                // A picture reached through the stylesheet counts as much as one
                // in an `<img>`: an `<hr>` background ornament is a dependency.
                if let Some(src) = chapter
                    .styles
                    .get(node.style)
                    .and_then(|s| s.background_image.as_deref())
                    && let Some(short_name) = ctx.resource_registry.get_name(src)
                {
                    let short_name = short_name.to_string();
                    ctx.record_section_image_ref(section_name, &short_name);
                }
            }
        }
    }

    // Landmark IDs take storyline content IDs, not section IDs
    ctx.fix_landmark_content_ids();

    // The per-section position layout, final once every chapter is built.
    // `section_names` is the per-section name in `section_ids` order, cover
    // first when standalone.
    let section_names: Vec<String> = ctx
        .cover_fragment_id
        .map(|_| COVER_SECTION_NAME.to_string())
        .into_iter()
        .chain(spine_info.iter().map(|(_, n)| n.clone()))
        .collect();
    let sec_pos = section_positions(&ctx, &section_names);

    // 2e. Book navigation, built after chapters: heading/anchor positions exist
    fragments.push(build_book_navigation_fragment_with_positions(
        book, &ctx, &sec_pos,
    ));

    // Add chapter content in reference order: sections, then storylines, then content
    fragments.extend(section_fragments);
    fragments.extend(storyline_fragments);
    fragments.extend(content_fragments);

    // 2g. Style entities ($157) - generated AFTER chapters since styles are collected during token generation
    let style_fragments = build_style_fragments(&mut ctx);
    fragments.extend(style_fragments);

    // 2g-2. Ruby content fragments ($756) - grouped annotation tables referenced
    // by storyline style_events via ruby_name/ruby_id pairs.
    let ruby_fragments = build_ruby_content_fragments(&mut ctx);
    fragments.extend(ruby_fragments);

    // 2h. Anchor fragments - must come after sections/storylines/content/styles
    let (anchor_frags, anchor_ids_by_fragment) = build_anchor_fragments(&mut ctx);
    fragments.extend(anchor_frags);

    // 2i. Auxiliary data fragments - mark sections as navigation targets
    if standalone_cover_path.is_some() {
        fragments.push(build_auxiliary_data_fragment(COVER_SECTION_NAME, &mut ctx));
    }
    for (_, section_name) in &spine_info {
        fragments.push(build_auxiliary_data_fragment(section_name, &mut ctx));
    }

    // 2j. Resource fragments: external_resource (metadata) + bcRawMedia (bytes)
    // each. Interior images take `encode_asset_for_kfx` (a JPEG stays one, other
    // rasters become JXR plates); the cover stays JPEG for the sleep-screen thumbnailer.
    let cover_filename = cover_path.as_ref().and_then(|c| {
        std::path::Path::new(c)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
    });
    // Interior plates become JXR in the book's color mode, captured ahead of the
    // loop to free the `book` borrow inside.
    let color_mode = book.image_color_mode();
    let language = book.metadata().language.clone();
    // Bundle only loadable resources: images a section references
    // (`section_resource_deps`), the metadata cover, and fonts matched to
    // @font-face in `build_font_fragments`.
    let referenced_names: HashSet<String> = ctx
        .section_resource_deps
        .values()
        .flat_map(|names| names.iter().cloned())
        .collect();
    let bundle_paths: Vec<std::path::PathBuf> = asset_paths
        .iter()
        .filter(|p| {
            if !is_media_asset(p) || silent_fonts.contains(*p) {
                return false;
            }
            if is_font_asset(p)
                || cover_filename.as_deref() == p.file_name().and_then(|s| s.to_str())
            {
                return true;
            }
            ctx.resource_registry
                .get_name(&p.to_string_lossy())
                .is_some_and(|n| referenced_names.contains(n))
        })
        .cloned()
        .collect();
    let n_media = bundle_paths.len();
    // Ask for each asset as the source stores it: a KFX already holds device-ready
    // JPEG-XR plates, and `load_asset` would hand back a transcoded JPEG.
    let stored = book.load_assets_stored(&bundle_paths);
    for (i, (asset_path, loaded)) in bundle_paths.iter().zip(stored).enumerate() {
        on_progress("images", i + 1, n_media, "Encoding images");
        if let Ok((data, stored_format)) = loaded {
            let href = asset_path.to_string_lossy().to_string();
            // A typeface is not a picture: it skips the image transcode and the
            // external_resource description, and lands in bcRawFont ($418).
            if is_font_asset(asset_path) {
                fragments.push(build_font_resource_fragment(&href, &data, &mut ctx));
                continue;
            }
            reject_unrasterizable_svg(&href, &data)?;
            let is_cover =
                cover_filename.as_deref() == asset_path.file_name().and_then(|s| s.to_str());
            let bundled = if is_cover {
                // The cover stays JPEG whatever the source holds: the
                // sleep-screen thumbnailer does not read JPEG-XR.
                cover_jpeg_for_kfx(&data, color_mode, &language).unwrap_or(data)
            } else if color_mode == crate::jxr::ColorMode::Color
                && stored_format.as_deref() == Some("jxr")
                && crate::util::detect_media_format(&href, &data) == crate::util::MediaFormat::Jxr
            {
                data
            } else {
                encode_asset_for_kfx(&data, color_mode, &language)
            };
            // external_resource ($164) - metadata about the resource
            fragments.push(build_external_resource_fragment(&href, &bundled, &mut ctx));
            // bcRawMedia ($417) - the actual bytes
            fragments.push(build_resource_fragment(&href, &bundled, &mut ctx));
        }
    }

    // 2j-2. Font entity fragments ($262)
    // These link font_family names to resource locations (from @font-face rules)
    let font_frags = build_font_fragments(book, &mut ctx);
    fragments.extend(font_frags);

    // 2k. Navigation maps: `position_id_map` plus one `section_position_id_map`
    // per section, Amazon's section-keyed shape.
    fragments.push(build_position_map_fragment(&ctx, &anchor_ids_by_fragment));
    fragments.push(build_position_id_map_fragment(&sec_pos));
    fragments.extend(build_section_position_id_map_fragments(&sec_pos));
    let locations = location_boundaries(&ctx, &sec_pos);
    fragments.push(build_location_map_fragment(&locations));
    fragments.push(build_location_pid_map_fragment(&locations));

    // With every resource and section length in hand, the real content_features
    // replaces the placeholder pushed at 2a, in place: the entity order is part
    // of the format.
    let facts = ContentFacts {
        max_section_pids: sec_pos
            .iter()
            .map(|s| s.eids.iter().map(|&(_, span)| span).sum::<i64>())
            .max()
            .unwrap_or(0),
        ..ContentFacts::from_fragments(&fragments)
    };
    fragments[content_features_index] = build_content_features_fragment(&ctx, facts);

    // 2l. Container metadata entities
    fragments.push(build_resource_path_fragment());
    fragments.push(build_container_entity_map_fragment(
        &container_id,
        &fragments,
        &ctx,
    ));

    // 2d. Document data ($538) at index 3, with every ID assigned
    fragments.insert(document_data_index, build_document_data_fragment(&ctx));

    // Build symbol table ION using context
    let local_syms = ctx.symbols.local_symbols();
    let symtab_ion = build_symbol_table_ion(local_syms);

    // Build format capabilities ION
    let format_caps_ion = build_format_capabilities_ion(&fragments);

    // Serialize fragments to entities
    let entities = serialize_fragments(&fragments, ctx.symbols.local_symbols())?;

    // PASS 3: SERIALIZATION

    on_progress("finalize", 1, 1, "Finalizing");
    Ok(serialize_container(
        &container_id,
        &entities,
        &symtab_ion,
        &format_caps_ion,
    ))
}

/// Build the document symbols section — the local symbol table as
/// `$ion_symbol_table::{imports: [{name, version, max_id}], symbols: [...]}`.
/// Symbol order IS identity: symbol ID = KFX_SYMBOL_TABLE_SIZE + index.
fn build_symbol_table_ion(local_symbols: &[String]) -> Vec<u8> {
    use crate::formats::kfx::ion::IonWriter;
    use crate::formats::kfx::symbols::KFX_MAX_SYMBOL_ID;

    let mut writer = IonWriter::new();
    writer.write_bvm();

    // Build the import entry for YJ_symbols (Amazon's KFX symbol table)
    let import_entry = IonValue::Struct(vec![
        (4, IonValue::String("YJ_symbols".to_string())), // $4 = name
        (5, IonValue::Int(10)),                          // $5 = version
        (8, IonValue::Int(KFX_MAX_SYMBOL_ID as i64)),    // $8 = max_id
    ]);

    // Build the symbols list with local symbols
    let symbols_list: Vec<IonValue> = local_symbols
        .iter()
        .map(|s| IonValue::String(s.clone()))
        .collect();

    // Build the $ion_symbol_table struct
    let symbol_table = IonValue::Struct(vec![
        (6, IonValue::List(vec![import_entry])), // $6 = imports
        (7, IonValue::List(symbols_list)),       // $7 = symbols
    ]);

    // Write with $ion_symbol_table annotation ($3)
    writer.write_annotated(&[3], &symbol_table);

    writer.into_bytes()
}

/// Build format capabilities ION ($593).
///
/// The shape Amazon's tooling writes, in store books and Kindle Previewer
/// output alike: a LIST of `{$492: <capability key>, version: <int>}` structs,
/// which readers walk with per-entry key lookups. `kfxgen.textBlock 1` says the
/// text lives in $145 content fragments, so a book with none (image-only)
/// declares nothing. The flat $264/$265 position maps this exporter writes
/// carry no eid offsets, so neither `kfxgen.positionMaps` nor
/// `kfxgen.pidMapWithOffset` applies.
fn build_format_capabilities_ion(fragments: &[KfxFragment]) -> Vec<u8> {
    let has_text_content = fragments
        .iter()
        .any(|f| f.ftype == KfxSymbol::Content as u64);
    let mut caps = Vec::new();
    if has_text_content {
        caps.push(IonValue::Struct(vec![
            (
                KfxSymbol::Key as u64,
                IonValue::String("kfxgen.textBlock".to_string()),
            ),
            (KfxSymbol::Version as u64, IonValue::Int(1)),
        ]));
    }
    serialize_annotated_ion(KfxSymbol::FormatCapabilities as u64, &IonValue::List(caps))
}

/// Build container_entity_map fragment ($419): the container's entities plus an
/// `entity_dependencies` graph — section → external_resource → bcRawMedia
/// location.
fn build_container_entity_map_fragment(
    container_id: &str,
    fragments: &[KfxFragment],
    ctx: &ExportContext,
) -> KfxFragment {
    // Every named entity's name symbol, bcRawMedia locations included
    let mut entity_names: Vec<IonValue> = Vec::new();

    for frag in fragments {
        if frag.fid.starts_with('$') {
            continue;
        }
        if let Some(symbol_id) = ctx.symbols.get(&frag.fid) {
            entity_names.push(IonValue::Symbol(symbol_id));
        }
    }

    let container_entry = IonValue::Struct(vec![
        (
            KfxSymbol::Id as u64,
            IonValue::String(container_id.to_string()),
        ),
        (KfxSymbol::Contains as u64, IonValue::List(entity_names)),
    ]);

    // entity_dependencies: section → resource names, external_resource → location
    let mut dependencies: Vec<IonValue> = Vec::new();

    for (section_name, short_names) in &ctx.section_resource_deps {
        if short_names.is_empty() {
            continue;
        }
        let Some(section_sym) = ctx.symbols.get(section_name) else {
            continue;
        };
        let deps: Vec<IonValue> = short_names
            .iter()
            .filter_map(|n| ctx.symbols.get(n).map(IonValue::Symbol))
            .collect();
        if deps.is_empty() {
            continue;
        }
        dependencies.push(IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Symbol(section_sym)),
            (
                KfxSymbol::MandatoryDependencies as u64,
                IonValue::List(deps),
            ),
        ]));
    }

    // Collect every distinct resource short name actually used and emit its
    // bcRawMedia location as a dependency.
    let mut all_short_names: BTreeSet<&String> = BTreeSet::new();
    for short_names in ctx.section_resource_deps.values() {
        for n in short_names {
            all_short_names.insert(n);
        }
    }
    for short_name in all_short_names {
        let Some(resource_sym) = ctx.symbols.get(short_name) else {
            continue;
        };
        let raw_name = format!("resource/{short_name}");
        let Some(raw_sym) = ctx.symbols.get(&raw_name) else {
            continue;
        };
        dependencies.push(IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Symbol(resource_sym)),
            (
                KfxSymbol::MandatoryDependencies as u64,
                IonValue::List(vec![IonValue::Symbol(raw_sym)]),
            ),
        ]));
    }

    let mut ion_fields = vec![(
        KfxSymbol::ContainerList as u64,
        IonValue::List(vec![container_entry]),
    )];
    if !dependencies.is_empty() {
        ion_fields.push((
            KfxSymbol::EntityDependencies as u64,
            IonValue::List(dependencies),
        ));
    }
    let ion = IonValue::Struct(ion_fields);

    KfxFragment::container_entity_map(ion)
}

/// Serialize fragments to entities. A named fragment's `fid` must be in
/// `local_symbols`; a `fid` absent from that table is an error, not entity id `$0`.
fn serialize_fragments(
    fragments: &[KfxFragment],
    local_symbols: &[String],
) -> io::Result<Vec<SerializedEntity>> {
    fragments
        .iter()
        .map(|frag| {
            let id = if frag.is_nameless() {
                KfxSymbol::Null as u32
            } else {
                let position = local_symbols.iter().position(|s| s == &frag.fid);
                let Some(i) = position else {
                    return Err(io::Error::other(format!(
                        "fragment \"{}\" (${}) was never interned in the local symbol table",
                        frag.fid, frag.ftype
                    )));
                };
                (crate::formats::kfx::symbols::KFX_SYMBOL_TABLE_SIZE + i) as u32
            };

            let data = match &frag.data {
                crate::formats::kfx::fragment::FragmentData::Ion(value) => {
                    create_entity_data(value)
                }
                crate::formats::kfx::fragment::FragmentData::Raw(bytes) => {
                    crate::formats::kfx::serialization::create_raw_media_data(bytes)
                }
            };

            Ok(SerializedEntity {
                id,
                entity_type: frag.ftype as u32,
                data,
            })
        })
        .collect()
}
