//! EPUB format importer - handles all IO.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use crate::formats::epub::{
    parse_container_xml, parse_nav_landmarks, parse_nav_page_list, parse_nav_toc, parse_ncx,
    parse_ncx_page_list, parse_opf, parse_opf_guide,
    structure::{dir_of, resolve_href},
};
use crate::html::{Stylesheet, inline_css_imports};
use crate::import::{ChapterId, Importer, SpineEntry, resolve_path_based_href, viewport_meta};
use crate::io::{ByteSource, ByteSourceCursor, FileSource, MemorySource};
use crate::model::{AnchorTarget, Chapter, GlobalNodeId, Landmark, Metadata, NodeId, TocEntry};
use crate::util::percent_decode;

/// EPUB format importer with random-access ZIP reading.
pub struct EpubImporter {
    /// Random-access byte source for the ZIP file.
    source: Arc<dyn ByteSource>,

    /// Cached ZIP entry locations: path -> ZipEntryLoc.
    zip_index: HashMap<String, ZipEntryLoc>,

    /// Book metadata.
    metadata: Metadata,

    /// Table of contents.
    toc: Vec<TocEntry>,

    /// Physical page-break list from `<nav epub:type="page-list">` or the NCX
    /// `<pageList>`: each entry's title a printed page number, its href where
    /// that page opens. Flat; empty when the EPUB states none.
    page_list: Vec<TocEntry>,

    /// Landmarks (structural navigation points).
    landmarks: Vec<Landmark>,

    /// Reading order (spine).
    spine: Vec<SpineEntry>,

    /// Maps ChapterId -> ZIP path (e.g., "OEBPS/text/ch01.xhtml").
    spine_paths: Vec<String>,

    /// All asset paths in the ZIP.
    assets: Vec<PathBuf>,

    /// Archive paths of the spine documents the archive does not hold.
    lost_pages: Vec<String>,

    /// Pictures a page embeds as `data:` URIs, and that page with each one
    /// named by path. Read ahead of the archive.
    extracted: HashMap<String, Vec<u8>>,

    /// Resolved path and media type of every picture, stylesheet and font the
    /// manifest declares inside the container.
    declared: Vec<(String, String)>,

    /// Cached parsed stylesheets.
    css_cache: HashMap<String, Stylesheet>,

    /// Fonts listed in `META-INF/encryption.xml` as obfuscated, keyed by
    /// archive path. Deobfuscated transparently in [`load_asset`].
    obfuscated_fonts: HashMap<String, FontObfuscation>,

    // --- Link resolution ---
    path_to_chapter: HashMap<String, ChapterId>,

    /// Maps "path#id" -> GlobalNodeId for fragment resolution
    anchor_map: HashMap<String, GlobalNodeId>,

    /// Chapter path → [(whitespace-stripped heading text, element id)] for every
    /// short id-bearing element. [`resolve_toc`] repairs flat TOCs whose hrefs
    /// dropped the `#fragment` against it.
    toc_heading_ids: HashMap<String, Vec<(String, String)>>,
}

#[derive(Clone, Copy)]
struct ZipEntryLoc {
    data_offset: u64,
    compressed_size: u64,
    uncompressed_size: u64,
    compression: u16, // 0 = Store, 8 = Deflate
}

impl Importer for EpubImporter {
    fn open(path: &Path) -> io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let source = Arc::new(FileSource::new(file)?);
        Self::from_source(source)
    }

    fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    fn toc(&self) -> &[TocEntry] {
        &self.toc
    }

    fn toc_mut(&mut self) -> &mut [TocEntry] {
        &mut self.toc
    }

    fn page_list(&self) -> &[TocEntry] {
        &self.page_list
    }

    fn page_list_mut(&mut self) -> &mut [TocEntry] {
        &mut self.page_list
    }

    fn landmarks(&self) -> &[Landmark] {
        &self.landmarks
    }

    fn landmarks_mut(&mut self) -> &mut [Landmark] {
        &mut self.landmarks
    }

    fn spine(&self) -> &[SpineEntry] {
        &self.spine
    }

    fn source_id(&self, id: ChapterId) -> Option<&str> {
        self.spine_paths.get(id.0 as usize).map(|s| s.as_str())
    }

    fn load_raw(&mut self, id: ChapterId) -> io::Result<Vec<u8>> {
        let path = self.spine_paths.get(id.0 as usize).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("Chapter ID {} not found", id.0),
            )
        })?;
        self.read_entry(path)
    }

    fn list_assets(&self) -> &[PathBuf] {
        &self.assets
    }

    fn load_asset(&mut self, path: &Path) -> io::Result<Vec<u8>> {
        self.load_asset_immutable(path)
    }

    fn lost_pages(&self) -> &[String] {
        &self.lost_pages
    }

    fn lost_resources(&self) -> Vec<String> {
        let mut missing: std::collections::BTreeMap<String, &str> = Default::default();
        let mut lost = Vec::new();
        for (path, media_type) in &self.declared {
            let kind = resource_kind(media_type).unwrap_or("file");
            if !self.zip_index.contains_key(path) {
                missing.insert(path.clone(), kind);
            } else if matches!(
                media_type.as_str(),
                "image/jpeg" | "image/png" | "image/gif" | "image/webp" | "image/bmp"
            ) && !self.read_entry(path).is_ok_and(|data| is_picture(&data))
            {
                lost.push(format!("unreadable image: {path}"));
            }
        }
        for page in &self.spine_paths {
            let Ok(bytes) = self.read_entry(page) else {
                continue;
            };
            let html = crate::util::decode_text(&bytes, crate::util::extract_xml_encoding(&bytes));
            let sheets = crate::html::extract_stylesheets(&html).0;
            let named = picture_refs(&html)
                .into_iter()
                .map(|href| (href, "image"))
                .chain(sheets.into_iter().map(|href| (href, "stylesheet")));
            for (href, kind) in named {
                let href = href.split(['#', '?']).next().unwrap_or_default();
                // A scheme (`data:`, `https:`, `kindle:`) names nothing in the container.
                if href.is_empty() || href.contains(':') {
                    continue;
                }
                let path = resolve_href(&dir_of(page), href);
                if !self.zip_index.contains_key(&path) && !self.extracted.contains_key(&path) {
                    missing.entry(path).or_insert(kind);
                }
            }
        }
        lost.extend(
            missing
                .into_iter()
                .map(|(path, kind)| format!("missing {kind}: {path}")),
        );
        lost.sort();
        lost
    }

    fn load_stylesheet(&mut self, path: &Path) -> Option<Stylesheet> {
        let key = path.to_string_lossy().replace('\\', "/");
        if let Some(sheet) = self.css_cache.get(&key) {
            return Some(sheet.clone());
        }
        let resolved = self.read_css_with_imports(path, &mut HashSet::new())?;
        let sheet = Stylesheet::parse(&resolved);
        self.css_cache.insert(key, sheet.clone());
        Some(sheet)
    }

    fn index_anchors(&mut self, chapters: &[(ChapterId, Arc<Chapter>)]) {
        self.anchor_map.clear();
        self.toc_heading_ids.clear();

        for (chapter_id, chapter) in chapters {
            // Get the chapter's source path
            let chapter_path = match self.spine_paths.get(chapter_id.0 as usize) {
                Some(p) => p.split('#').next().unwrap_or(p),
                None => continue,
            };

            // Walk the chapter and record all nodes with IDs
            for node_id in chapter.iter_dfs() {
                if let Some(id) = chapter.semantics.id(node_id) {
                    let key = format!("{}#{}", chapter_path, id);
                    self.anchor_map
                        .insert(key, GlobalNodeId::new(*chapter_id, node_id));

                    // Index the id-bearing element by its (short) heading text:
                    // the key a fragment-less TOC href is repaired against.
                    let text = collect_node_text(chapter, node_id, HEADING_TEXT_BYTE_CAP);
                    let normalized = strip_whitespace(&text);
                    if !normalized.is_empty() {
                        self.toc_heading_ids
                            .entry(chapter_path.to_string())
                            .or_default()
                            .push((normalized, id.to_string()));
                    }
                }
            }
        }
    }

    /// Repair flat TOCs: match each `#fragment`-less entry's label to a unique
    /// id-bearing element in its target file.
    fn resolve_toc(&mut self) {
        // Disjoint field borrows: `toc` and `toc_heading_ids`.
        let Self {
            toc,
            toc_heading_ids,
            ..
        } = self;
        repair_flat_toc_fragments(toc, toc_heading_ids);
    }

    fn resolve_href(&self, from_chapter: ChapterId, href: &str) -> Option<AnchorTarget> {
        self.resolve_href_impl(from_chapter, href, false)
    }

    fn resolve_toc_href(&self, from_chapter: ChapterId, href: &str) -> Option<AnchorTarget> {
        self.resolve_href_impl(from_chapter, href, true)
    }
}

impl EpubImporter {
    /// Shared href resolver. `chapter_fallback` true lands a dead
    /// `path#fragment` at the chapter start (navigation), false returns `None`.
    fn resolve_href_impl(
        &self,
        from_chapter: ChapterId,
        href: &str,
        chapter_fallback: bool,
    ) -> Option<AnchorTarget> {
        let from_path = self.source_id(from_chapter)?;
        resolve_path_based_href(
            from_path,
            href,
            |p| self.path_to_chapter.get(p).copied(),
            |k| self.anchor_map.get(k).copied(),
            chapter_fallback,
        )
    }
}

impl EpubImporter {
    /// Scan the ZIP central directory and cache each entry's byte location.
    /// [`from_source`] retries it against a repaired in-memory copy when the raw
    /// bytes trip the `zip` crate.
    fn scan_zip(
        source: &Arc<dyn ByteSource>,
    ) -> io::Result<(HashMap<String, ZipEntryLoc>, Vec<PathBuf>)> {
        let cursor = ByteSourceCursor::new(source.clone());
        let mut archive = ZipArchive::new(cursor)?;

        let mut zip_index = HashMap::new();
        let mut assets = Vec::new();

        for i in 0..archive.len() {
            let file = archive.by_index(i)?;

            // Skip ZIP directory entries (names ending in `/`): a directory is
            // not a resource, and one enumerated as an asset lands a bogus
            // `href="OEBPS/"` manifest item (epubcheck RSC-001).
            if file.is_dir() {
                continue;
            }
            let name = file.name()?.into_owned();

            zip_index.insert(
                name.clone(),
                ZipEntryLoc {
                    data_offset: file.data_start().unwrap(),
                    compressed_size: file.compressed_size(),
                    uncompressed_size: file.size(),
                    compression: compression_to_u16(file.compression()),
                },
            );
            assets.push(PathBuf::from(name));
        }

        Ok((zip_index, assets))
    }

    /// Create an importer from a ByteSource.
    pub fn from_source(source: Arc<dyn ByteSource>) -> io::Result<Self> {
        // 1. Scan the ZIP central directory and cache entry locations. A failed
        //    scan retries once on a copy repaired by
        //    `epub::neutralize_spurious_zip64`.
        let (zip_index, assets, source) = match Self::scan_zip(&source) {
            Ok((zip_index, assets)) => (zip_index, assets, source),
            Err(first_err) => {
                let raw = source.read_at(0, source.len() as usize)?;
                match crate::formats::epub::neutralize_spurious_zip64(&raw) {
                    Some(repaired) => {
                        let repaired: Arc<dyn ByteSource> = Arc::new(MemorySource::new(repaired));
                        let (zip_index, assets) = Self::scan_zip(&repaired)?;
                        (zip_index, assets, repaired)
                    }
                    None => return Err(first_err),
                }
            }
        };

        // 2. Find the OPF path from container.xml. The `full-path` is a URI
        //    reference: percent-decode it to the literal zip entry name.
        let container_bytes = read_entry(&source, &zip_index, "META-INF/container.xml")?;
        let opf_path = percent_decode(&parse_container_xml(&container_bytes)?);
        let opf_base = dir_of(&opf_path);

        // 3. Parse OPF
        let opf_bytes = read_entry(&source, &zip_index, &opf_path)?;
        let hint_encoding = crate::util::extract_xml_encoding(&opf_bytes);
        let opf_str = crate::util::decode_text(&opf_bytes, hint_encoding);
        let opf = parse_opf(&opf_str)?;

        // Font obfuscation and DRM manifest (`META-INF/encryption.xml`), if any.
        // Every `dc:identifier` is a key candidate: the obfuscation key derives
        // from the package unique-identifier, which is not always the first (or
        // only) identifier declared.
        let (obfuscated_fonts, encrypted) =
            read_entry(&source, &zip_index, "META-INF/encryption.xml")
                .map(|xml| {
                    let identifiers = collect_identifiers(&opf_str);
                    parse_encryption_xml(&xml, &identifiers, &opf_base)
                })
                .unwrap_or_default();
        let unreadable = |(href, media_type): &(String, String)| {
            let path = resolve_href(&opf_base, href);
            encrypted.contains(&path)
                && zip_index.contains_key(&path)
                && !read_entry(&source, &zip_index, &path)
                    .is_ok_and(|data| is_plain(&data, media_type))
        };
        if !encrypted.is_empty() && opf.manifest.values().any(unreadable) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Encrypted files are not supported. This book is protected with DRM.",
            ));
        }

        // 4. Build spine
        let mut spine = Vec::new();
        let mut spine_paths: Vec<String> = Vec::new();
        let mut lost_pages = Vec::new();
        let mut extracted = HashMap::new();
        let mut embedded = Vec::new();

        for spine_id in &opf.spine_ids {
            if let Some((href, _media_type)) = opf.manifest.get(spine_id) {
                // Manifest hrefs are URI references relative to the OPF's
                // directory. `resolve_href` decodes them and collapses `.`/`..`
                // to the literal zip entry name.
                let full_path = resolve_href(&opf_base, href);
                if !zip_index.contains_key(&full_path) {
                    lost_pages.push(full_path);
                    continue;
                }
                let size_estimate = zip_index
                    .get(&full_path)
                    .map(|loc| loc.compressed_size as usize)
                    .unwrap_or(0);

                // A document's own `<meta name="viewport">` states the pixel box
                // it is drawn to — a full-page illustration or spread carries one
                // whether or not the package declares `rendition:layout`.
                let bytes = read_entry(&source, &zip_index, &full_path).ok();
                if let Some(bytes) = &bytes
                    && let Some((page, pictures)) = extract_data_pictures(bytes, &full_path)
                {
                    extracted.insert(full_path.clone(), page.into_bytes());
                    for (path, data) in pictures {
                        if extracted.insert(path.clone(), data).is_none() {
                            embedded.push(PathBuf::from(path));
                        }
                    }
                }
                let page = bytes.map(|b| String::from_utf8_lossy(&b).into_owned());
                let viewport = page.as_deref().and_then(viewport_meta);

                // A comic's panels state their rectangles in the page's own
                // `<link>`ed sheets, whose `top` / `left` the style model does
                // not carry. The geometry comes off the CSS text.
                let panels = match (&page, viewport.or(opf.metadata.default_viewport)) {
                    (Some(html), Some(box_px)) if html.contains("app-amzn-magnify") => {
                        let (linked, inline) = crate::html::extract_stylesheets(html);
                        let mut sheets: Vec<String> = linked
                            .into_iter()
                            .map(|href| resolve_href(&dir_of(&full_path), &href))
                            .filter_map(|path| read_entry(&source, &zip_index, &path).ok())
                            .map(|b| String::from_utf8_lossy(&b).into_owned())
                            .collect();
                        sheets.extend(inline);
                        crate::html::parse_panels(html, &sheets, box_px)
                    }
                    _ => Vec::new(),
                };

                spine.push(SpineEntry {
                    id: ChapterId(spine_paths.len() as u32),
                    size_estimate,
                    page_spread: opf
                        .spine_properties
                        .get(spine_id)
                        .and_then(|p| crate::model::PageSpread::from_opf_properties(p)),
                    viewport,
                    panels,
                });
                spine_paths.push(full_path);
            }
        }

        if spine.is_empty() && !lost_pages.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "The EPUB holds none of the pages it lists.",
            ));
        }

        // Assets = non-spine resources (images / CSS / fonts / audio): every
        // `scan_zip` entry less the container structure (mimetype, META-INF/*,
        // the OPF), the regenerated NCX and nav doc, and every spine chapter.
        let mut assets = assets;
        {
            let spine_set: HashSet<&str> = spine_paths.iter().map(|s| s.as_str()).collect();
            let ncx_path = opf.ncx_href.as_ref().map(|h| resolve_href(&opf_base, h));
            let nav_path = opf.nav_href.as_ref().map(|h| resolve_href(&opf_base, h));
            assets.retain(|p| {
                // `&str` bound explicitly: another `AsRef`/`Borrow` impl for
                // `Cow<str>` in the dependency graph makes an inferred call
                // ambiguous.
                let name: &str = &p.to_string_lossy();
                name != "mimetype"
                    && !name.starts_with("META-INF/")
                    && name != opf_path
                    && Some(name) != ncx_path.as_deref()
                    && Some(name) != nav_path.as_deref()
                    && !spine_set.contains(name)
            });
        }
        assets.extend(embedded);

        // 5. TOC from both the EPUB 3 nav doc and the EPUB 2 NCX. The richer
        // of the two wins; `parse_nav_toc` takes a tie.
        let read_toc = |href: Option<&String>, parse: fn(&str) -> io::Result<Vec<TocEntry>>| {
            let href = href?;
            let path = resolve_href(&opf_base, href);
            let bytes = read_entry(&source, &zip_index, &path).ok()?;
            let hint_encoding = crate::util::extract_xml_encoding(&bytes);
            let text = crate::util::decode_text(&bytes, hint_encoding);
            let entries = parse(&text).ok()?;
            // Hrefs in a nav doc / NCX are relative to THAT document's
            // directory, not the OPF's; the two coincide only where both
            // documents sit in one directory.
            let doc_base = dir_of(&path);
            (!entries.is_empty()).then(|| prepend_base_to_toc(&entries, &doc_base))
        };
        let toc = {
            let ncx_toc = read_toc(opf.ncx_href.as_ref(), parse_ncx);
            let nav_toc = read_toc(opf.nav_href.as_ref(), parse_nav_toc);
            match (ncx_toc, nav_toc) {
                (Some(ncx), Some(nav)) => {
                    if count_toc_entries(&ncx) > count_toc_entries(&nav) {
                        ncx
                    } else {
                        nav
                    }
                }
                (Some(only), None) | (None, Some(only)) => only,
                (None, None) => Vec::new(),
            }
        };

        // 5b. Page-list: printed page numbers mapped to where each page opens,
        // base-prefixed like the TOC. `parse_nav_page_list` first, then
        // `parse_ncx_page_list`.
        let page_list = read_toc(opf.nav_href.as_ref(), parse_nav_page_list)
            .or_else(|| read_toc(opf.ncx_href.as_ref(), parse_ncx_page_list))
            .unwrap_or_default();

        // 6. Parse landmarks from EPUB 3 nav document
        let mut landmarks = if let Some(nav_href) = &opf.nav_href {
            let nav_path = resolve_href(&opf_base, nav_href);
            // Landmark hrefs are relative to the nav doc's directory, not the
            // OPF's (see the TOC note above).
            let nav_base = dir_of(&nav_path);
            if let Ok(nav_bytes) = read_entry(&source, &zip_index, &nav_path) {
                let hint_encoding = crate::util::extract_xml_encoding(&nav_bytes);
                let nav_str = crate::util::decode_text(&nav_bytes, hint_encoding);
                let mut parsed = parse_nav_landmarks(&nav_str)?;
                // Resolve against the nav doc's directory: the targets match
                // decoded chapter paths.
                for landmark in &mut parsed {
                    if !landmark.href.starts_with('#') && !landmark.href.is_empty() {
                        landmark.href = resolve_href(&nav_base, &landmark.href);
                    } else {
                        landmark.href = percent_decode(&landmark.href);
                    }
                }
                parsed
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        // 6b. Merge EPUB 2.0 `<guide>` landmarks into the nav doc's. Missing
        // types join the union in both directions: a nav doc omitting an
        // EPUB-2-only landmark keeps it, and the reverse holds.
        if let Ok(mut guide_marks) = parse_opf_guide(&opf_str) {
            for landmark in &mut guide_marks {
                if !landmark.href.starts_with('#') && !landmark.href.is_empty() {
                    landmark.href = resolve_href(&opf_base, &landmark.href);
                } else {
                    landmark.href = percent_decode(&landmark.href);
                }
            }
            for g in guide_marks {
                if !landmarks.iter().any(|l| l.landmark_type == g.landmark_type) {
                    landmarks.push(g);
                }
            }
        }

        // Build path -> ChapterId map
        let mut path_to_chapter = HashMap::new();
        for (i, path) in spine_paths.iter().enumerate() {
            // Store path without fragment
            let base_path = path.split('#').next().unwrap_or(path);
            path_to_chapter.insert(base_path.to_string(), ChapterId(i as u32));
        }

        // Resolve `cover_image` to an absolute (zip-relative) path matching the
        // asset keys downstream. The OPF parser leaves it as a manifest href
        // relative to `opf_base`.
        let mut metadata = opf.metadata;
        if let Some(ref href) = metadata.cover_image
            && !href.is_empty()
        {
            let path = resolve_href(&opf_base, href);
            let wrapped = svg_wrapped_image(&source, &zip_index, &path)
                .filter(|inner| zip_index.contains_key(inner));
            metadata.cover_image = Some(wrapped.unwrap_or(path));
        }

        let declared = opf
            .manifest
            .values()
            .filter(|(href, media_type)| {
                !href.contains("://") && resource_kind(media_type).is_some()
            })
            .map(|(href, media_type)| (resolve_href(&opf_base, href), media_type.clone()))
            .collect();

        Ok(Self {
            source,
            zip_index,
            lost_pages,
            extracted,
            declared,
            metadata,
            toc,
            page_list,
            landmarks,
            spine,
            spine_paths,
            assets,
            path_to_chapter,
            anchor_map: HashMap::new(),
            css_cache: HashMap::new(),
            obfuscated_fonts,
            toc_heading_ids: HashMap::new(),
        })
    }

    /// Read and decompress a ZIP entry by path.
    fn read_entry(&self, path: &str) -> io::Result<Vec<u8>> {
        if let Some(data) = self.extracted.get(path) {
            return Ok(data.clone());
        }
        read_entry(&self.source, &self.zip_index, path)
    }

    /// Read a CSS file and inline its `@import` rules into one flat stylesheet.
    /// The CSS parser skips at-rules other than `@font-face`; an un-inlined
    /// `@import`'s rules never reach the cascade.
    fn read_css_with_imports(&self, path: &Path, visited: &mut HashSet<String>) -> Option<String> {
        let key = path.to_string_lossy().replace('\\', "/");
        if !visited.insert(key.clone()) {
            return Some(String::new());
        }
        let bytes = self.load_asset_immutable(path).ok()?;
        let raw = String::from_utf8_lossy(&bytes).into_owned();
        Some(inline_css_imports(&raw, &key, |child| {
            self.read_css_with_imports(Path::new(child), visited)
        }))
    }

    /// `load_asset` over `&self`, for the recursive `@import` resolver and shared
    /// asset loading. Reads immutable state only and deobfuscates listed fonts.
    fn load_asset_immutable(&self, path: &Path) -> io::Result<Vec<u8>> {
        let key = path.to_string_lossy().replace('\\', "/");
        let data = self.read_entry(&key)?;
        if let Some(obfuscation) = self.obfuscated_fonts.get(&key) {
            return Ok(deobfuscate_font(data, obfuscation));
        }
        Ok(data)
    }
}

/// The picture an SVG at `path` frames: the `href` of its one `<image>`,
/// resolved against the SVG's own directory. `None` for anything that is not
/// an SVG holding a single image. A manifest names both the frame and this.
fn svg_wrapped_image(
    source: &Arc<dyn ByteSource>,
    index: &HashMap<String, ZipEntryLoc>,
    path: &str,
) -> Option<String> {
    if !path.to_ascii_lowercase().ends_with(".svg") {
        return None;
    }
    let bytes = read_entry(source, index, path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let base = match path.rfind('/') {
        Some(cut) => &path[..cut],
        None => "",
    };

    let mut reader = Reader::from_str(&text);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut href: Option<String> = None;
    loop {
        let event = reader.read_event_into(&mut buf);
        let (Ok(Event::Start(e)) | Ok(Event::Empty(e))) = event else {
            match event {
                Ok(Event::Eof) | Err(_) => break,
                _ => {
                    buf.clear();
                    continue;
                }
            }
        };
        if local_name_of(e.name().as_ref()) == "image" {
            if href.is_some() {
                return None;
            }
            href = e.attributes().flatten().find_map(|a| {
                (local_name_of(a.key.as_ref()) == "href").then(|| a.value.to_string())
            });
        }
        buf.clear();
    }
    let href = href?;
    (!href.is_empty() && !href.contains("://")).then(|| resolve_href(base, &href))
}

/// What a manifest media type is to a reader, for the types a book looks
/// wrong without.
fn resource_kind(media_type: &str) -> Option<&'static str> {
    match media_type {
        "text/css" => Some("stylesheet"),
        "application/vnd.ms-opentype" => Some("font"),
        t if t.starts_with("image/") => Some("image"),
        t if t.starts_with("font/") || t.starts_with("application/") && t.contains("font") => {
            Some("font")
        }
        _ => None,
    }
}

/// Whether the header of `data` is a picture's. The pixels are not decoded.
fn is_picture(data: &[u8]) -> bool {
    image::ImageReader::new(io::Cursor::new(data))
        .with_guessed_format()
        .is_ok_and(|reader| reader.into_dimensions().is_ok())
}

/// The `src` of every `<img>` and the `href` of every SVG `<image>` in a page,
/// up to where it stops being XML.
fn picture_refs(html: &str) -> Vec<String> {
    let mut reader = Reader::from_str(html);
    let mut refs = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                let wanted = match local_name_of(e.name().as_ref()) {
                    "img" => "src",
                    "image" => "href",
                    _ => continue,
                };
                refs.extend(
                    e.attributes()
                        .flatten()
                        .filter(|a| local_name_of(a.key.as_ref()) == wanted)
                        .filter_map(|a| {
                            quick_xml::escape::unescape(&a.value)
                                .ok()
                                .map(|v| v.into_owned())
                        }),
                );
            }
            Ok(Event::Eof) | Err(_) => return refs,
            Ok(_) => {}
        }
    }
}

/// Pictures' bytes, each under its archive path.
type PathedPictures = Vec<(String, Vec<u8>)>;

/// The page at `path` with each picture its `src` or `href` embeds as a base64
/// `data:` URI named by a path beside it, and those pictures. `None` for a page
/// that embeds none.
fn extract_data_pictures(bytes: &[u8], path: &str) -> Option<(String, PathedPictures)> {
    use base64::Engine;
    const SCHEME: &str = "data:image/";

    memchr::memmem::find(bytes, SCHEME.as_bytes())?;
    let html = crate::util::decode_text(bytes, crate::util::extract_xml_encoding(bytes));
    let mut page = String::new();
    let mut pictures = Vec::new();
    let mut copied = 0;
    for (at, _) in html.match_indices(SCHEME) {
        let before = &html[..at];
        let Some(quote) = before
            .chars()
            .next_back()
            .filter(|c| matches!(c, '"' | '\''))
        else {
            continue;
        };
        let attribute = before[..at - 1].trim_end().strip_suffix('=');
        if !attribute
            .is_some_and(|a| a.trim_end().ends_with("src") || a.trim_end().ends_with("href"))
        {
            continue;
        }
        let Some(len) = html[at..].find(quote) else {
            continue;
        };
        let Some((subtype, data)) = html[at + SCHEME.len()..at + len].split_once(";base64,") else {
            continue;
        };
        let extension = match subtype {
            "jpeg" | "jpg" => "jpg",
            "png" | "gif" | "webp" | "bmp" => subtype,
            "svg+xml" => "svg",
            _ => continue,
        };
        let data: String = percent_decode(data)
            .chars()
            .filter(|c| !c.is_ascii_whitespace() && *c != '=')
            .collect();
        let Ok(data) = base64::engine::general_purpose::STANDARD_NO_PAD.decode(data) else {
            continue;
        };
        let name = format!(
            "embedded-{}.{extension}",
            sha1_smol::Sha1::from(&data).digest()
        );
        page.push_str(&html[copied..at]);
        page.push_str(&name);
        copied = at + len;
        pictures.push((resolve_href(&dir_of(path), &name), data));
    }
    page.push_str(&html[copied..]);
    (!pictures.is_empty()).then_some((page, pictures))
}

/// A qualified XML name without its namespace prefix.
fn local_name_of(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, local)| local)
}

// ----------------------------------------------------------------------------
// Font deobfuscation (OCF §Resource Obfuscation)
// ----------------------------------------------------------------------------

/// How an asset is obfuscated: candidate XOR keys (one per identifier the
/// key could derive from) and how many leading bytes they cover.
struct FontObfuscation {
    candidates: Vec<Vec<u8>>,
    prefix_len: usize,
}

const IDPF_ALGORITHM: &str = "http://www.idpf.org/2008/embedding";
const ADOBE_ALGORITHM: &str = "http://ns.adobe.com/pdf/enc#RC";

/// Collect every `dc:identifier` value in the OPF as a deobfuscation key
/// candidate (validated by font magic on use).
fn collect_identifiers(opf_str: &str) -> Vec<String> {
    let mut reader = Reader::from_str(opf_str);
    let mut identifiers = Vec::new();
    let mut in_identifier = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().local_name().as_ref() == "identifier" => {
                in_identifier = true;
            }
            Ok(Event::Text(t)) if in_identifier => {
                let text = t.xml11_content().trim().to_string();
                if !text.is_empty() {
                    identifiers.push(text);
                }
            }
            Ok(Event::End(e)) if e.name().local_name().as_ref() == "identifier" => {
                in_identifier = false;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    identifiers
}

/// Whether `data`, which `encryption.xml` lists as encrypted, reads as its media
/// type all the same: a DRM remover may leave the listing behind. A type the
/// book is readable without passes.
fn is_plain(data: &[u8], media_type: &str) -> bool {
    match media_type {
        "image/jpeg" | "image/png" | "image/gif" | "image/webp" | "image/bmp" => is_picture(data),
        "application/xhtml+xml"
        | "text/html"
        | "image/svg+xml"
        | "text/css"
        | "application/x-dtbncx+xml" => {
            !crate::util::decode_text(data, crate::util::extract_xml_encoding(data))
                .contains(|c: char| c.is_control() && !c.is_ascii_whitespace())
        }
        _ => true,
    }
}

/// Parse `META-INF/encryption.xml` into a path → obfuscation map, and the paths
/// encrypted by any other algorithm.
fn parse_encryption_xml(
    xml: &[u8],
    identifiers: &[String],
    opf_base: &str,
) -> (HashMap<String, FontObfuscation>, HashSet<String>) {
    let content = String::from_utf8_lossy(xml);
    let mut reader = Reader::from_str(&content);

    let mut fonts = HashMap::new();
    let mut encrypted = HashSet::new();
    let mut current_algorithm: Option<&'static str> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let name = e.name();
                let local = name.local_name();
                if local.as_ref() == "EncryptionMethod" {
                    current_algorithm = e.attributes().flatten().find_map(|a| {
                        if a.key.local_name().as_ref() != "Algorithm" {
                            return None;
                        }
                        match &*a.value {
                            IDPF_ALGORITHM => Some(IDPF_ALGORITHM),
                            ADOBE_ALGORITHM => Some(ADOBE_ALGORITHM),
                            _ => None,
                        }
                    });
                } else if local.as_ref() == "CipherReference"
                    && let Some(uri) = e.attributes().flatten().find_map(|a| {
                        (a.key.local_name().as_ref() == "URI").then(|| a.value.to_string())
                    })
                {
                    let path = percent_encoding::percent_decode_str(&uri)
                        .decode_utf8_lossy()
                        .to_string();
                    let Some(algorithm) = current_algorithm else {
                        encrypted.insert(resolve_href(opf_base, &path));
                        encrypted.insert(path);
                        continue;
                    };
                    let (candidates, prefix_len): (Vec<Vec<u8>>, usize) = match algorithm {
                        IDPF_ALGORITHM => {
                            (identifiers.iter().map(|id| idpf_key(id)).collect(), 1040)
                        }
                        _ => (
                            identifiers.iter().filter_map(|id| adobe_key(id)).collect(),
                            1024,
                        ),
                    };
                    let candidates: Vec<Vec<u8>> =
                        candidates.into_iter().filter(|k| !k.is_empty()).collect();
                    if !candidates.is_empty() {
                        // Index both container-root-relative (spec) and OPF-relative
                        // (real-world deviation).
                        let opf_rel = resolve_href(opf_base, &path);
                        for key_path in [path, opf_rel] {
                            fonts.insert(
                                key_path,
                                FontObfuscation {
                                    candidates: candidates.clone(),
                                    prefix_len,
                                },
                            );
                        }
                    }
                }
            }
            Ok(Event::End(e)) if e.name().local_name().as_ref() == "EncryptedData" => {
                current_algorithm = None;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    (fonts, encrypted)
}

/// IDPF key: SHA-1 of the unique identifier with whitespace removed.
fn idpf_key(identifier: &str) -> Vec<u8> {
    let cleaned: String = identifier
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'))
        .collect();
    if cleaned.is_empty() {
        return Vec::new();
    }
    sha1_smol::Sha1::from(cleaned.as_bytes())
        .digest()
        .bytes()
        .to_vec()
}

/// Adobe key: the 16 bytes of the identifier's UUID (hex digits only).
fn adobe_key(identifier: &str) -> Option<Vec<u8>> {
    let hex: String = identifier
        .rsplit(':')
        .next()
        .unwrap_or(identifier)
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect();
    if hex.len() != 32 {
        return None;
    }
    (0..16)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

const FONT_MAGICS: [&[u8]; 6] = [
    &[0x00, 0x01, 0x00, 0x00], // TrueType
    b"OTTO",                   // CFF OpenType
    b"true",                   // legacy TrueType
    b"ttcf",                   // TrueType collection
    b"wOFF",
    b"wOF2",
];

/// XOR the obfuscated prefix back to plain bytes, trying each candidate key
/// until the result looks like a font. Leaves bytes unchanged on mismatch.
fn deobfuscate_font(data: Vec<u8>, obfuscation: &FontObfuscation) -> Vec<u8> {
    if FONT_MAGICS.iter().any(|magic| data.starts_with(magic)) {
        return data;
    }
    let end = obfuscation.prefix_len.min(data.len());
    for key in &obfuscation.candidates {
        let mut attempt = data.clone();
        for (i, byte) in attempt[..end].iter_mut().enumerate() {
            *byte ^= key[i % key.len()];
        }
        if FONT_MAGICS.iter().any(|magic| attempt.starts_with(magic)) {
            return attempt;
        }
    }
    data
}

// ----------------------------------------------------------------------------
// ZIP IO Helpers
// ----------------------------------------------------------------------------

fn read_entry(
    source: &Arc<dyn ByteSource>,
    index: &HashMap<String, ZipEntryLoc>,
    path: &str,
) -> io::Result<Vec<u8>> {
    let loc = index.get(path).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("File not found in ZIP: {}", path),
        )
    })?;

    // Read compressed data via random access
    let compressed = source.read_at(loc.data_offset, loc.compressed_size as usize)?;

    // Decompress
    match loc.compression {
        0 => Ok(compressed), // Stored
        8 => {
            // Deflate
            let mut decoder = flate2::read::DeflateDecoder::new(&compressed[..]);
            let cap = usize::try_from(loc.uncompressed_size).unwrap_or(0);
            let mut out = Vec::with_capacity(cap);
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
        method => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("Unsupported compression method: {}", method),
        )),
    }
}

fn compression_to_u16(method: zip::CompressionMethod) -> u16 {
    match method {
        zip::CompressionMethod::Stored => 0,
        zip::CompressionMethod::Deflated => 8,
        _ => 255,
    }
}

/// Upper bound (in bytes) on the heading text indexed for TOC repair. Long
/// enough for any real chapter title, short enough that an id sitting on a
/// chapter-sized wrapper is rejected without walking its whole subtree.
const HEADING_TEXT_BYTE_CAP: usize = 400;

/// Concatenate the text of the subtree rooted at `node`, in document order,
/// stopping once `cap` bytes have been collected.
fn collect_node_text(chapter: &Chapter, node: NodeId, cap: usize) -> String {
    let mut out = String::new();
    collect_subtree_text(chapter, node, cap, &mut out);
    out
}

fn collect_subtree_text(chapter: &Chapter, node: NodeId, cap: usize, out: &mut String) {
    if out.len() >= cap {
        return;
    }
    let Some(n) = chapter.node(node) else {
        return;
    };
    // A TOC label repeats the document's text, not its stylesheet's.
    if !chapter.semantics.is_generated(node)
        && let Some(text) = chapter.leaf_text(node)
    {
        out.push_str(&text);
    }
    let mut child = n.first_child;
    while let Some(c) = child {
        if out.len() >= cap {
            break;
        }
        collect_subtree_text(chapter, c, cap, out);
        child = chapter.node(c).and_then(|cn| cn.next_sibling);
    }
}

/// Strip every Unicode whitespace char, the ideographic space U+3000 included.
/// A TOC label and a heading differing only in spacing then compare equal.
fn strip_whitespace(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Repair fragment-less TOC entries in place, matching each entry's label to a
/// unique id-bearing element in its target file. An entry carrying a
/// `#fragment`, or matching no heading or several, stays untouched.
fn repair_flat_toc_fragments(
    entries: &mut [TocEntry],
    heading_ids: &HashMap<String, Vec<(String, String)>>,
) {
    for entry in entries {
        if !entry.href.is_empty()
            && !entry.href.contains('#')
            && let Some(candidates) = heading_ids.get(entry.href.as_str())
        {
            let needle = strip_whitespace(&entry.title);
            if !needle.is_empty() {
                let mut matched: Option<&str> = None;
                let mut ambiguous = false;
                for (text, id) in candidates {
                    if *text == needle {
                        if matched.is_some() {
                            ambiguous = true;
                            break;
                        }
                        matched = Some(id);
                    }
                }
                if let Some(id) = matched
                    && !ambiguous
                {
                    entry.href = format!("{}#{}", entry.href, id);
                }
            }
        }
        repair_flat_toc_fragments(&mut entry.children, heading_ids);
    }
}

/// Total entries in a TOC tree, counting nested children. Picks the richer of a
/// book's NCX vs nav-doc TOC when it ships both.
fn count_toc_entries(entries: &[TocEntry]) -> usize {
    entries
        .iter()
        .map(|e| 1 + count_toc_entries(&e.children))
        .sum()
}

/// Resolve TOC entry hrefs against `base`. A URI reference is percent-decoded
/// and its `.`/`..` segments collapsed, matching the chapter paths and
/// anchor-map keys; an anchor-only href stays as it is.
fn prepend_base_to_toc(entries: &[TocEntry], base: &str) -> Vec<TocEntry> {
    entries
        .iter()
        .map(|entry| {
            let decoded = percent_decode(&entry.href);
            let href = if decoded.starts_with('#') || decoded.is_empty() {
                decoded
            } else {
                resolve_href(base, &entry.href)
            };
            TocEntry {
                title: entry.title.clone(),
                href,
                children: prepend_base_to_toc(&entry.children, base),
                play_order: entry.play_order,
                target: None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An EPUB whose declared cover is an SVG framing `image/pic.jpg`, the
    /// shape a converter writes for a cover page. `trailing` appends bytes past
    /// the closing tag, which no XML parser accepts.
    fn epub_with_svg_cover(trailing: &[u8]) -> Vec<u8> {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opt = SimpleFileOptions::default();
            let mut put = |name: &str, body: &[u8]| {
                zip.start_file(name, opt).unwrap();
                zip.write_all(body).unwrap();
            };
            put("mimetype", b"application/epub+zip");
            put(
                "META-INF/container.xml",
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            );
            put(
                "OEBPS/content.opf",
                br#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">x</dc:identifier><dc:title>t</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="cov" href="cover.svg" media-type="image/svg+xml" properties="cover-image"/><item id="pic" href="image/pic.jpg" media-type="image/jpeg"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
            );
            put(
                "OEBPS/ch1.xhtml",
                br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>c1</title></head><body><p>one</p></body></html>"#,
            );
            let mut svg = br#"<?xml version="1.0" encoding="UTF-8"?><svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 640 920"><image xlink:href="image/pic.jpg" width="640" height="920"/></svg>"#.to_vec();
            svg.extend_from_slice(trailing);
            put("OEBPS/cover.svg", &svg);
            put("OEBPS/image/pic.jpg", b"\xFF\xD8\xFFnot-really-a-jpeg");
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    /// The cover of a book whose manifest names an SVG frame is the picture
    /// inside it: KFX carries no vector resource format, and the frame
    /// reaches a device as a resource that draws nothing.
    #[test]
    fn a_cover_svg_resolves_to_the_picture_it_frames() {
        for trailing in [b"".as_slice(), b"\x88\x99\x26\xd6".as_slice()] {
            let bytes = epub_with_svg_cover(trailing);
            let importer =
                EpubImporter::from_source(Arc::new(MemorySource::new(bytes))).expect("opens");
            assert_eq!(
                importer.metadata().cover_image.as_deref(),
                Some("OEBPS/image/pic.jpg"),
                "trailing bytes: {}",
                trailing.len()
            );
        }
    }

    /// A minimal EPUB (mimetype, container, OPF, one spine doc) plus an
    /// explicit `OEBPS/` directory entry.
    fn epub_with_directory_entry() -> Vec<u8> {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opt = SimpleFileOptions::default();
            zip.start_file("mimetype", opt).unwrap();
            zip.write_all(b"application/epub+zip").unwrap();
            zip.start_file("META-INF/container.xml", opt).unwrap();
            zip.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
            // An explicit directory entry: a zip member with no bytes, which
            // must not be collected as an asset.
            zip.add_directory("OEBPS", opt).unwrap();
            zip.start_file("OEBPS/content.opf", opt).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">x</dc:identifier><dc:title>t</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
            )
            .unwrap();
            zip.start_file("OEBPS/ch1.xhtml", opt).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>c1</title></head><body><p>x</p></body></html>"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    /// A Sigil-authored EPUB whose OPF sits in `OEBPS/` but keeps a spine doc,
    /// the nav, and the NCX at the archive root, referencing each with a `../`
    /// href. Real books ship this shape. The spine also lists a document the
    /// archive lacks, and `ch2.xhtml` embeds a picture as a `data:` URI.
    fn epub_with_parent_escaping_hrefs() -> Vec<u8> {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opt = SimpleFileOptions::default();
            let mut put = |name: &str, body: &[u8]| {
                zip.start_file(name, opt).unwrap();
                zip.write_all(body).unwrap();
            };
            put("mimetype", b"application/epub+zip");
            put(
                "META-INF/container.xml",
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            );
            put(
                "OEBPS/content.opf",
                br#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">x</dc:identifier><dc:title>t</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="Text/ch1.xhtml" media-type="application/xhtml+xml"/><item id="gone" href="Text/gone.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="../ch2.xhtml" media-type="application/xhtml+xml"/><item id="nav" href="../nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="ncx" href="../toc.ncx" media-type="application/x-dtbncx+xml"/><item id="cov" href="../cover.jpg" media-type="image/jpeg" properties="cover-image"/></manifest><spine toc="ncx"><itemref idref="c1"/><itemref idref="gone"/><itemref idref="c2"/></spine></package>"#,
            );
            put(
                "OEBPS/Text/ch1.xhtml",
                br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>c1</title></head><body><p>one</p></body></html>"#,
            );
            put(
                "ch2.xhtml",
                br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>c2</title></head><body><p>two</p><p>src="data:image/png;base64</p><img alt="" src="data:image/gif;base64,R0lG
 ODlh"/></body></html>"#,
            );
            // Root-level nav: its own hrefs are written relative to the root,
            // resolving against the nav's directory, not the OPF's.
            put(
                "nav.xhtml",
                br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="OEBPS/Text/ch1.xhtml">One</a></li><li><a href="ch2.xhtml">Two</a></li></ol></nav></body></html>"#,
            );
            put(
                "toc.ncx",
                br#"<?xml version="1.0" encoding="utf-8"?><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1"><navMap><navPoint id="n1" playOrder="1"><navLabel><text>One</text></navLabel><content src="OEBPS/Text/ch1.xhtml"/></navPoint></navMap></ncx>"#,
            );
            put("cover.jpg", b"\xFF\xD8\xFFnot-really-a-jpeg");
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn manifest_hrefs_that_escape_the_opf_directory_resolve() {
        // Joining `opf_base` to the href by concatenation produces
        // `OEBPS/../ch2.xhtml`, which names no zip entry and kills the whole
        // conversion with "File not found in ZIP". `..` has to be collapsed.
        let bytes = epub_with_parent_escaping_hrefs();
        let mut importer =
            EpubImporter::from_source(Arc::new(MemorySource::new(bytes))).expect("opens");

        assert_eq!(importer.spine().len(), 2);
        assert_eq!(
            importer.source_id(ChapterId(0)),
            Some("OEBPS/Text/ch1.xhtml")
        );
        assert_eq!(importer.source_id(ChapterId(1)), Some("ch2.xhtml"));
        // Every spine doc must actually read back — the failure mode was a path
        // that resolved to nothing.
        for id in 0..2u32 {
            assert!(
                importer.load_raw(ChapterId(id)).is_ok(),
                "spine doc {id} unreadable"
            );
        }
        // A listed document the archive lacks is skipped and named, and the
        // chapters after it keep their ids.
        assert_eq!(importer.lost_pages(), ["OEBPS/Text/gone.xhtml"]);
        assert_eq!(
            importer.resolve_href(ChapterId(0), "ch2.xhtml"),
            Some(AnchorTarget::Chapter(ChapterId(1)))
        );
        // A `data:` picture becomes an asset its page names.
        let picture = importer.list_assets().last().unwrap().clone();
        let page = String::from_utf8(importer.load_raw(ChapterId(1)).unwrap()).unwrap();
        assert!(
            page.contains(&format!(r#"src="{}""#, picture.display())),
            "{page}"
        );
        assert_eq!(importer.load_asset(&picture).unwrap(), b"GIF89a");
        assert!(
            !importer
                .lost_resources()
                .iter()
                .any(|l| l.contains("embedded"))
        );
        // The nav doc lives at the root; its own hrefs resolve against the
        // root, not against `OEBPS/`.
        let toc = importer.toc();
        assert_eq!(toc.len(), 2, "nav doc at `../nav.xhtml` was not read");
        assert_eq!(toc[0].href, "OEBPS/Text/ch1.xhtml");
        assert_eq!(toc[1].href, "ch2.xhtml");
        assert_eq!(
            importer.metadata().cover_image.as_deref(),
            Some("cover.jpg")
        );
    }

    #[test]
    fn directory_entries_are_not_treated_as_assets() {
        let bytes = epub_with_directory_entry();
        let importer = EpubImporter::from_source(Arc::new(MemorySource::new(bytes))).unwrap();
        // The bare `OEBPS/` directory must not appear as an asset — enumerating
        // it produced a bogus `href="OEBPS/"` manifest item (RSC-001) on export.
        for asset in importer.list_assets() {
            let name = asset.to_string_lossy();
            assert!(
                !name.ends_with('/'),
                "directory entry leaked into assets: {name:?}"
            );
        }
        // The one real content doc is the spine chapter (not an asset), leaving
        // the asset list empty: the directory was the only other entry.
        assert!(
            importer.list_assets().is_empty(),
            "only entries were the spine doc + a directory; got assets: {:?}",
            importer.list_assets()
        );
    }

    #[test]
    fn test_dir_of() {
        // Root-level document → empty base.
        assert_eq!(dir_of("9781668011799.opf"), "");
        assert_eq!(dir_of("toc.ncx"), "");
        // Subdirectory document → its directory, trailing slash.
        assert_eq!(
            dir_of("e9781668011799/xhtml/nav.xhtml"),
            "e9781668011799/xhtml/"
        );
        assert_eq!(dir_of("OEBPS/content.opf"), "OEBPS/");
    }

    #[test]
    fn test_toc_base_is_document_dir_not_opf_dir() {
        // A nav doc in a subdirectory (OPF+NCX at the archive root, nav at
        // `xhtml/nav.xhtml`) resolves its fragment-less chapter hrefs against
        // the nav doc's own directory, not the OPF's.
        let nav_path = "e9781668011799/xhtml/nav.xhtml";
        let doc_base = dir_of(nav_path);
        let entries = vec![
            TocEntry::new("Chapter One", "ch01.xhtml"),
            TocEntry::new("Copyright", "copyright.xhtml"),
        ];
        let result = prepend_base_to_toc(&entries, &doc_base);
        assert_eq!(result[0].href, "e9781668011799/xhtml/ch01.xhtml");
        assert_eq!(result[1].href, "e9781668011799/xhtml/copyright.xhtml");
    }

    #[test]
    fn test_prepend_base_to_toc_simple() {
        let entries = vec![
            TocEntry::new("Chapter 1", "text/ch1.xhtml"),
            TocEntry::new("Chapter 2", "text/ch2.xhtml"),
        ];

        let result = prepend_base_to_toc(&entries, "OEBPS/");

        assert_eq!(result.len(), 2);
        assert_eq!(result[0].href, "OEBPS/text/ch1.xhtml");
        assert_eq!(result[1].href, "OEBPS/text/ch2.xhtml");
    }

    #[test]
    fn test_prepend_base_to_toc_with_fragments() {
        let entries = vec![
            TocEntry::new("Section 1", "text/ch1.xhtml#section1"),
            TocEntry::new("Section 2", "text/ch1.xhtml#section2"),
        ];

        let result = prepend_base_to_toc(&entries, "epub/");

        assert_eq!(result[0].href, "epub/text/ch1.xhtml#section1");
        assert_eq!(result[1].href, "epub/text/ch1.xhtml#section2");
    }

    #[test]
    fn test_prepend_base_to_toc_preserves_anchor_only() {
        let entries = vec![
            TocEntry::new("Internal Link", "#footnote1"),
            TocEntry::new("Empty", ""),
        ];

        let result = prepend_base_to_toc(&entries, "OEBPS/");

        // Anchor-only hrefs should not be modified
        assert_eq!(result[0].href, "#footnote1");
        // Empty hrefs should not be modified
        assert_eq!(result[1].href, "");
    }

    #[test]
    fn test_prepend_base_to_toc_nested() {
        let mut parent = TocEntry::new("Part I", "text/part1.xhtml");
        parent.children = vec![
            TocEntry::new("Chapter 1", "text/ch1.xhtml"),
            TocEntry::new("Chapter 2", "text/ch2.xhtml"),
        ];
        let entries = vec![parent];

        let result = prepend_base_to_toc(&entries, "epub/");

        assert_eq!(result[0].href, "epub/text/part1.xhtml");
        assert_eq!(result[0].children.len(), 2);
        assert_eq!(result[0].children[0].href, "epub/text/ch1.xhtml");
        assert_eq!(result[0].children[1].href, "epub/text/ch2.xhtml");
    }

    #[test]
    fn test_prepend_base_to_toc_deeply_nested() {
        let grandchild = TocEntry::new("Section", "text/ch1.xhtml#sec1");
        let mut child = TocEntry::new("Chapter 1", "text/ch1.xhtml");
        child.children = vec![grandchild];
        let mut parent = TocEntry::new("Part I", "text/part1.xhtml");
        parent.children = vec![child];
        let entries = vec![parent];

        let result = prepend_base_to_toc(&entries, "content/");

        assert_eq!(result[0].href, "content/text/part1.xhtml");
        assert_eq!(result[0].children[0].href, "content/text/ch1.xhtml");
        assert_eq!(
            result[0].children[0].children[0].href,
            "content/text/ch1.xhtml#sec1"
        );
    }

    /// A book whose pages are encrypted fails to open. A listing alone does not
    /// refuse a book that reads.
    #[test]
    fn a_book_with_encrypted_pages_does_not_open() {
        use std::io::Write;
        let ciphertext: Vec<u8> = (0..64u8)
            .flat_map(|i| sha1_smol::Sha1::from([i]).digest().bytes())
            .collect();
        let page = br#"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>one</p></body></html>"#;
        for (listed, chapter, opens) in [
            ("O/c.xhtml", ciphertext.as_slice(), false),
            ("O/c.xhtml", page.as_slice(), true),
            ("O/gone.xhtml", page.as_slice(), true),
            ("O/f.ttf", page.as_slice(), true),
        ] {
            let encryption = format!(
                r#"<encryption xmlns:enc="http://www.w3.org/2001/04/xmlenc#"><enc:EncryptedData><enc:EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/><enc:CipherData><enc:CipherReference URI="{listed}"/></enc:CipherData></enc:EncryptedData></encryption>"#
            );
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for (name, body) in [
                ("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="O/p.opf"/></rootfiles></container>"#.as_slice()),
                ("META-INF/encryption.xml", encryption.as_bytes()),
                ("O/p.opf", br#"<package><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/><item id="g" href="gone.xhtml" media-type="application/xhtml+xml"/><item id="f" href="f.ttf" media-type="font/ttf"/></manifest><spine><itemref idref="c"/></spine></package>"#),
                ("O/c.xhtml", chapter),
                ("O/f.ttf", &ciphertext),
            ] {
                zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(body).unwrap();
            }
            let bytes = zip.finish().unwrap().into_inner();
            let opened = EpubImporter::from_source(Arc::new(MemorySource::new(bytes)));
            match opened {
                Ok(_) => assert!(opens, "{listed} opened"),
                Err(e) => assert!(!opens && e.to_string().contains("DRM"), "{listed}: {e}"),
            }
        }
    }

    #[test]
    fn obfuscated_fonts_are_deobfuscated_at_import() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        const UUID_ID: &str = "urn:uuid:12345678-1234-1234-1234-123456789abc";

        let mut plain = vec![0x00, 0x01, 0x00, 0x00];
        plain.extend((0..2000u32).map(|i| (i % 251) as u8));

        let idpf_obfuscate = |mut data: Vec<u8>, id: &str| -> Vec<u8> {
            let cleaned: String = id.split_whitespace().collect();
            let key = sha1_smol::Sha1::from(cleaned.as_bytes()).digest().bytes();
            let end = 1040.min(data.len());
            for (i, b) in data[..end].iter_mut().enumerate() {
                *b ^= key[i % key.len()];
            }
            data
        };
        let adobe_obfuscate = |mut data: Vec<u8>, id: &str| -> Vec<u8> {
            let uuid = id.rsplit(':').next().unwrap();
            let hex: String = uuid.chars().filter(|c| c.is_ascii_hexdigit()).collect();
            let key: Vec<u8> = (0..16)
                .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
                .collect();
            let end = 1024.min(data.len());
            for (i, b) in data[..end].iter_mut().enumerate() {
                *b ^= key[i % key.len()];
            }
            data
        };

        let build_epub = |idpf_font: &[u8], adobe_font: &[u8]| -> Vec<u8> {
            let mut buf = std::io::Cursor::new(Vec::new());
            {
                let mut zip = zip::ZipWriter::new(&mut buf);
                let stored =
                    SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
                let deflated = SimpleFileOptions::default();

                zip.start_file("mimetype", stored).unwrap();
                zip.write_all(b"application/epub+zip").unwrap();

                zip.start_file("META-INF/container.xml", deflated).unwrap();
                zip.write_all(br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#).unwrap();

                zip.start_file("META-INF/encryption.xml", deflated).unwrap();
                zip.write_all(
                    br#"<?xml version="1.0"?>
<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"
            xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
  <enc:EncryptedData>
    <enc:EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/>
    <enc:CipherData><enc:CipherReference URI="OEBPS/fonts/one.ttf"/></enc:CipherData>
  </enc:EncryptedData>
  <enc:EncryptedData>
    <enc:EncryptionMethod Algorithm="http://ns.adobe.com/pdf/enc#RC"/>
    <enc:CipherData><enc:CipherReference URI="fonts/two.ttf"/></enc:CipherData>
  </enc:EncryptedData>
</encryption>"#,
                )
                .unwrap();

                zip.start_file("OEBPS/content.opf", deflated).unwrap();
                zip.write_all(
                    format!(
                        r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier>urn:isbn:9999999999</dc:identifier>
    <dc:identifier id="uid">{UUID_ID}</dc:identifier>
    <dc:title>Font Book</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="f1" href="fonts/one.ttf" media-type="font/ttf"/>
    <item id="f2" href="fonts/two.ttf" media-type="font/ttf"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"#
                    )
                    .as_bytes(),
                )
                .unwrap();

                zip.start_file("OEBPS/text/ch1.xhtml", deflated).unwrap();
                zip.write_all(br#"<?xml version="1.0"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>c</title></head><body><p>text</p></body></html>"#).unwrap();

                zip.start_file("OEBPS/fonts/one.ttf", deflated).unwrap();
                zip.write_all(idpf_font).unwrap();
                zip.start_file("OEBPS/fonts/two.ttf", deflated).unwrap();
                zip.write_all(adobe_font).unwrap();
                zip.finish().unwrap();
            }
            buf.into_inner()
        };

        // 1. Both IDPF (container-root-relative) and Adobe (OPF-relative) deobfuscate.
        let epub = build_epub(
            &idpf_obfuscate(plain.clone(), UUID_ID),
            &adobe_obfuscate(plain.clone(), UUID_ID),
        );
        let mut importer =
            EpubImporter::from_source(Arc::new(MemorySource::new(epub))).expect("import epub");
        assert_eq!(
            importer
                .load_asset(Path::new("OEBPS/fonts/one.ttf"))
                .unwrap(),
            plain
        );
        assert_eq!(
            importer
                .load_asset(Path::new("OEBPS/fonts/two.ttf"))
                .unwrap(),
            plain
        );

        // 2. Wrong key leaves obfuscated bytes untouched; plain font passes through.
        let scrambled = idpf_obfuscate(
            plain.clone(),
            "urn:uuid:ffffffff-ffff-ffff-ffff-ffffffffffff",
        );
        let epub2 = build_epub(&scrambled, &plain);
        let mut importer2 =
            EpubImporter::from_source(Arc::new(MemorySource::new(epub2))).expect("import epub2");
        assert_eq!(
            importer2
                .load_asset(Path::new("OEBPS/fonts/one.ttf"))
                .unwrap(),
            scrambled
        );
        assert_eq!(
            importer2
                .load_asset(Path::new("OEBPS/fonts/two.ttf"))
                .unwrap(),
            plain
        );
    }
}
