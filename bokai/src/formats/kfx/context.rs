//! KFX export context: `ExportContext` holds symbol tables, fragment ids, anchors.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::model::ChapterId;
use crate::model::{GlobalNodeId, LandmarkType, NodeId, NoteRole, TocEntry};
use crate::style::StyleId;

use super::style_registry::StyleRegistry;
use super::symbols::{KFX_SYMBOL_TABLE_SIZE, KfxSymbol};
use super::transforms::encode_base32;

/// Symbol table for KFX export: string ↔ symbol ID for the exported file.
/// Local symbols start after the shared YJ_symbols table.
pub struct SymbolTable {
    /// Local symbols (book-specific IDs)
    local_symbols: Vec<String>,
    /// Map from symbol name to ID
    symbol_map: HashMap<String, u64>,
    /// Next local symbol ID (starts after YJ_symbols max_id)
    next_id: u64,
}

impl SymbolTable {
    /// Local symbol IDs start here (after YJ_symbols shared table).
    pub const LOCAL_MIN_ID: u64 = KFX_SYMBOL_TABLE_SIZE as u64;

    /// Create a new empty symbol table.
    pub fn new() -> Self {
        Self {
            local_symbols: Vec::new(),
            symbol_map: HashMap::new(),
            next_id: Self::LOCAL_MIN_ID,
        }
    }

    /// Get or create a symbol ID for a name. A `$`-and-number name is a shared
    /// symbol reference; its number is returned directly.
    pub fn get_or_intern(&mut self, name: &str) -> u64 {
        // Check if it's a shared symbol reference (starts with $)
        if let Some(id_str) = name.strip_prefix('$')
            && let Ok(id) = id_str.parse::<u64>()
        {
            return id;
        }

        // An interned name keeps its id
        if let Some(&id) = self.symbol_map.get(name) {
            return id;
        }

        // Create new local symbol
        let id = self.next_id;
        self.next_id += 1;
        self.local_symbols.push(name.to_string());
        self.symbol_map.insert(name.to_string(), id);
        id
    }

    /// Get symbol ID without interning (returns None if not found).
    pub fn get(&self, name: &str) -> Option<u64> {
        if let Some(id_str) = name.strip_prefix('$')
            && let Ok(id) = id_str.parse::<u64>()
        {
            return Some(id);
        }
        self.symbol_map.get(name).copied()
    }

    /// Get local symbols for $ion_symbol_table fragment.
    pub fn local_symbols(&self) -> &[String] {
        &self.local_symbols
    }

    /// Get the number of local symbols.
    pub fn len(&self) -> usize {
        self.local_symbols.len()
    }

    /// Check if the symbol table is empty.
    pub fn is_empty(&self) -> bool {
        self.local_symbols.is_empty()
    }
}

impl Default for SymbolTable {
    fn default() -> Self {
        Self::new()
    }
}

/// Fragment ID generator, starting at [`Self::FRAGMENT_MIN_ID`].
pub struct IdGenerator {
    next_id: u64,
}

impl IdGenerator {
    /// Fragment IDs start here (matching reference KFX format).
    pub const FRAGMENT_MIN_ID: u64 = 866;

    /// Create a new ID generator.
    pub fn new() -> Self {
        Self {
            next_id: Self::FRAGMENT_MIN_ID,
        }
    }

    /// Generate the next unique ID.
    pub fn next_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Get the current next ID without incrementing.
    pub fn peek(&self) -> u64 {
        self.next_id
    }

    /// Raise the floor: every id from here on is at least `floor`.
    pub fn advance_to(&mut self, floor: u64) {
        self.next_id = self.next_id.max(floor);
    }
}

impl Default for IdGenerator {
    fn default() -> Self {
        Self::new()
    }
}

/// Resource registry for tracking resources (images, fonts, etc.).
#[derive(Debug)]
pub struct ResourceRegistry {
    /// href → resource symbol ID
    resources: HashMap<String, u64>,
    /// href → short resource name (e.g., "e0", "e1")
    resource_names: HashMap<String, String>,
    /// Counter for generating unique names
    next_resource_id: usize,
}

impl ResourceRegistry {
    /// Create a new empty resource registry.
    pub fn new() -> Self {
        Self {
            resources: HashMap::new(),
            resource_names: HashMap::new(),
            next_resource_id: 0,
        }
    }

    /// Register a resource and get its symbol ID.
    pub fn register(&mut self, href: &str, symbols: &mut SymbolTable) -> u64 {
        if let Some(&id) = self.resources.get(href) {
            return id;
        }

        let symbol_name = format!("resource:{}", href);
        let id = symbols.get_or_intern(&symbol_name);
        self.resources.insert(href.to_string(), id);
        id
    }

    /// Get or generate a short resource name (e.g., "e0", "e1").
    ///
    /// Returns the same name for the same href on subsequent calls.
    pub fn get_or_create_name(&mut self, href: &str) -> String {
        if let Some(name) = self.resource_names.get(href) {
            return name.clone();
        }

        let name = format!("e{:X}", self.next_resource_id);
        self.next_resource_id += 1;
        self.resource_names.insert(href.to_string(), name.clone());
        name
    }

    /// Bind `href` to a caller-chosen resource name, outside the generated
    /// `e{N}` sequence.
    pub fn assign_name(&mut self, href: &str, name: &str) {
        self.resource_names
            .insert(href.to_string(), name.to_string());
    }

    /// Get the symbol ID for a resource (if registered).
    pub fn get(&self, href: &str) -> Option<u64> {
        self.resources.get(href).copied()
    }

    /// Get the short name for a resource (if assigned).
    pub fn get_name(&self, href: &str) -> Option<&str> {
        self.resource_names.get(href).map(|s| s.as_str())
    }

    /// Iterate over all registered resources.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &u64)> {
        self.resources.iter()
    }

    /// Get the number of resources registered.
    pub fn len(&self) -> usize {
        self.resource_names.len()
    }

    /// Check if the registry is empty.
    pub fn is_empty(&self) -> bool {
        self.resource_names.is_empty()
    }
}

impl Default for ResourceRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Text accumulator for content entities: the text seen during export and the
/// offsets a position map needs.
#[derive(Default)]
pub struct TextAccumulator {
    /// Accumulated text segments
    segments: Vec<String>,
    /// Total accumulated length
    total_len: usize,
}

impl TextAccumulator {
    /// Create a new empty text accumulator.
    pub fn new() -> Self {
        Self::default()
    }

    /// Push text and return the segment index.
    pub fn push(&mut self, text: &str) -> usize {
        let index = self.segments.len();
        self.total_len += text.len();
        self.segments.push(text.to_string());
        index
    }

    /// Get the total accumulated length.
    pub fn len(&self) -> usize {
        self.total_len
    }

    /// Check if the accumulator is empty.
    pub fn is_empty(&self) -> bool {
        self.total_len == 0
    }

    /// Get all accumulated text segments.
    pub fn segments(&self) -> &[String] {
        &self.segments
    }

    /// Clear the accumulator and return the segments.
    pub fn drain(&mut self) -> Vec<String> {
        self.total_len = 0;
        std::mem::take(&mut self.segments)
    }
}

/// Resolved anchor with position information (for internal links).
#[derive(Debug, Clone)]
pub struct AnchorPosition {
    /// The anchor symbol name (e.g., "a0", "a1")
    pub symbol: String,
    /// Content fragment ID where this anchor points (for anchor.position.id)
    pub fragment_id: u64,
    /// Section's page_template ID (for position_map grouping)
    pub section_id: u64,
    /// Byte offset within the fragment (0 if at start)
    pub offset: usize,
}

/// External anchor with URI (for external links like http/https URLs).
#[derive(Debug, Clone)]
pub struct ExternalAnchor {
    /// The anchor symbol name (e.g., "a0", "a1")
    pub symbol: String,
    /// The external URI (e.g., `https://standardebooks.org/`)
    pub uri: String,
}

/// Anchor registry for link resolution: KFX links point to anchor symbols and
/// anchor entities ($266) resolve them. One symbol per target, reachable by
/// `GlobalNodeId` (internal targets) and by href string (`link_to` lookups).
#[derive(Debug, Default)]
pub struct AnchorRegistry {
    /// GlobalNodeId → anchor symbol name (e.g., "a0", "a1")
    node_to_symbol: HashMap<GlobalNodeId, String>,

    /// ChapterId → anchor symbol (for chapter-level targets)
    chapter_to_symbol: HashMap<ChapterId, String>,

    /// href string → anchor symbol, filled alongside `node_to_symbol`
    href_to_symbol: HashMap<String, String>,

    /// Symbols that have been resolved to positions (for deduplication)
    resolved_symbols: HashSet<String>,

    /// Resolved internal anchors ready for entity emission
    resolved: Vec<AnchorPosition>,

    /// External anchors ready for entity emission
    external_anchors: Vec<ExternalAnchor>,

    /// Counter for generating unique anchor symbols
    next_anchor_id: usize,

    /// Node positions for TOC lookup: GlobalNodeId → (content_fragment_id, offset)
    node_positions: HashMap<GlobalNodeId, (u64, usize)>,

    /// Chapter positions for TOC lookup: ChapterId → content_fragment_id
    chapter_positions: HashMap<ChapterId, u64>,
}

impl AnchorRegistry {
    /// Create a new empty anchor registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register an internal link target and its href. Returns the anchor symbol
    /// a `link_to` style event carries.
    pub fn register_internal_target(&mut self, target: GlobalNodeId, href: &str) -> String {
        if let Some(symbol) = self.node_to_symbol.get(&target) {
            // Ensure href is also mapped
            self.href_to_symbol.insert(href.to_string(), symbol.clone());
            return symbol.clone();
        }

        let symbol = format!("a{:X}", self.next_anchor_id);
        self.next_anchor_id += 1;
        self.node_to_symbol.insert(target, symbol.clone());
        self.href_to_symbol.insert(href.to_string(), symbol.clone());
        symbol
    }

    /// Register a chapter-level link target and its href. Returns the anchor
    /// symbol a `link_to` style event carries.
    pub fn register_chapter_target(&mut self, chapter: ChapterId, href: &str) -> String {
        if let Some(symbol) = self.chapter_to_symbol.get(&chapter) {
            self.href_to_symbol.insert(href.to_string(), symbol.clone());
            return symbol.clone();
        }

        let symbol = format!("a{:X}", self.next_anchor_id);
        self.next_anchor_id += 1;
        self.chapter_to_symbol.insert(chapter, symbol.clone());
        self.href_to_symbol.insert(href.to_string(), symbol.clone());
        symbol
    }

    /// Register an external link target (http/https URL).
    ///
    /// Returns the anchor symbol for use in `link_to` style events.
    pub fn register_external(&mut self, url: &str) -> String {
        if let Some(symbol) = self.href_to_symbol.get(url) {
            return symbol.clone();
        }

        let symbol = format!("a{:X}", self.next_anchor_id);
        self.next_anchor_id += 1;

        self.href_to_symbol.insert(url.to_string(), symbol.clone());
        self.external_anchors.push(ExternalAnchor {
            symbol: symbol.clone(),
            uri: url.to_string(),
        });

        symbol
    }

    /// The anchor symbol a `link_to` carries for `href`: a registered target's
    /// symbol, or a fresh one for an external URL. `None` for an href reaching
    /// nothing the book holds, whose `link_to` is dropped.
    pub fn link_symbol(&mut self, href: &str) -> Option<String> {
        if let Some(symbol) = self.href_to_symbol.get(href) {
            return Some(symbol.clone());
        }
        if href.starts_with("http://") || href.starts_with("https://") {
            return Some(self.register_external(href));
        }
        None
    }

    /// Get the anchor symbol for a node target (if registered).
    pub fn get_symbol(&self, target: GlobalNodeId) -> Option<&str> {
        self.node_to_symbol.get(&target).map(|s| s.as_str())
    }

    /// Get the anchor symbol for a chapter target (if registered).
    pub fn get_chapter_symbol(&self, chapter: ChapterId) -> Option<&str> {
        self.chapter_to_symbol.get(&chapter).map(|s| s.as_str())
    }

    /// Get the anchor symbol for an href (if registered).
    pub fn get_href_symbol(&self, href: &str) -> Option<&str> {
        self.href_to_symbol.get(href).map(|s| s.as_str())
    }

    /// Check if a node is a registered internal target.
    pub fn is_internal_target(&self, target: GlobalNodeId) -> bool {
        self.node_to_symbol.contains_key(&target)
    }

    /// Check if a chapter is a registered target.
    pub fn is_chapter_target(&self, chapter: ChapterId) -> bool {
        self.chapter_to_symbol.contains_key(&chapter)
    }

    /// Create an anchor entity for a node target, during Pass 2. Returns the
    /// symbol for a created anchor, `None` for a resolved one.
    pub fn create_anchor(
        &mut self,
        target: GlobalNodeId,
        content_fragment_id: u64,
        section_id: u64,
        offset: usize,
    ) -> Option<String> {
        let symbol = self.node_to_symbol.get(&target)?.clone();

        if self.resolved_symbols.contains(&symbol) {
            return None;
        }

        self.resolved_symbols.insert(symbol.clone());
        self.resolved.push(AnchorPosition {
            symbol: symbol.clone(),
            fragment_id: content_fragment_id,
            section_id,
            offset,
        });

        // Record position for TOC lookup
        self.node_positions
            .insert(target, (content_fragment_id, offset));

        Some(symbol)
    }

    /// Create an anchor entity for a chapter-level target, during Pass 2 as the
    /// chapter's first content is generated.
    pub fn create_chapter_anchor(
        &mut self,
        chapter: ChapterId,
        content_fragment_id: u64,
        section_id: u64,
    ) -> Option<String> {
        let symbol = self.chapter_to_symbol.get(&chapter)?.clone();

        if self.resolved_symbols.contains(&symbol) {
            return None;
        }

        self.resolved_symbols.insert(symbol.clone());
        self.resolved.push(AnchorPosition {
            symbol: symbol.clone(),
            fragment_id: content_fragment_id,
            section_id,
            offset: 0,
        });

        // Record position for TOC lookup
        self.chapter_positions.insert(chapter, content_fragment_id);

        Some(symbol)
    }

    /// Record the position of a node (for TOC/navigation lookup).
    ///
    /// This stores the position without creating an anchor entity.
    pub fn record_node_position(&mut self, target: GlobalNodeId, fragment_id: u64, offset: usize) {
        self.node_positions
            .entry(target)
            .or_insert((fragment_id, offset));
    }

    /// Record the position of a chapter start.
    pub fn record_chapter_position(&mut self, chapter: ChapterId, fragment_id: u64) {
        self.chapter_positions.entry(chapter).or_insert(fragment_id);
    }

    /// Get the content position for a node (for TOC resolution).
    pub fn get_node_position(&self, target: GlobalNodeId) -> Option<(u64, usize)> {
        self.node_positions.get(&target).copied()
    }

    /// Get the content position for a chapter (for TOC resolution).
    pub fn get_chapter_position(&self, chapter: ChapterId) -> Option<u64> {
        self.chapter_positions.get(&chapter).copied()
    }

    /// Targets carrying a symbol that Pass 2 placed nowhere — an id on a node
    /// the export flattens into its parent, whose `link_to` names an anchor no
    /// fragment defines. Each is paired with the chapter it sits in, in chapter
    /// order and then the order registered, so a book converts the same twice.
    pub fn stranded_targets(&self) -> Vec<(ChapterId, String)> {
        let nodes = self
            .node_to_symbol
            .iter()
            .map(|(target, symbol)| (target.chapter, symbol));
        let chapters = self
            .chapter_to_symbol
            .iter()
            .map(|(c, symbol)| (*c, symbol));
        let mut stranded: Vec<(ChapterId, String)> = nodes
            .chain(chapters)
            .filter(|(_, symbol)| !self.resolved_symbols.contains(*symbol))
            .map(|(chapter, symbol)| (chapter, symbol.clone()))
            .collect();
        // Symbols count up in unpadded hex: a shorter one came first.
        stranded.sort_by(|(ca, a), (cb, b)| (ca, a.len(), a).cmp(&(cb, b.len(), b)));
        stranded
    }

    /// Place `symbol` at `fragment_id` within `section_id`, offset 0.
    pub fn place_anchor(&mut self, symbol: String, fragment_id: u64, section_id: u64) {
        if self.resolved_symbols.insert(symbol.clone()) {
            self.resolved.push(AnchorPosition {
                symbol,
                fragment_id,
                section_id,
                offset: 0,
            });
        }
    }

    /// Drain all resolved internal anchors for entity emission.
    pub fn drain_anchors(&mut self) -> Vec<AnchorPosition> {
        std::mem::take(&mut self.resolved)
    }

    /// Drain all external anchors for entity emission.
    pub fn drain_external_anchors(&mut self) -> Vec<ExternalAnchor> {
        std::mem::take(&mut self.external_anchors)
    }

    /// Get the number of registered targets.
    pub fn len(&self) -> usize {
        self.node_to_symbol.len() + self.chapter_to_symbol.len() + self.external_anchors.len()
    }

    /// Check if the registry is empty.
    pub fn is_empty(&self) -> bool {
        self.node_to_symbol.is_empty()
            && self.chapter_to_symbol.is_empty()
            && self.external_anchors.is_empty()
    }
}

/// `(StyleId, parent StyleId, class hint, is_link, inline box)`, the box as its
/// inset's bits and left flag.
type IrStyleKey = (StyleId, StyleId, Option<String>, bool, (u32, bool));

/// What the whole book says ahead of its export: read off the source once, and the
/// same for every chapter.
#[derive(Debug, Clone)]
pub struct BookSurvey {
    /// `document_data` writing mode, from the style registry. `HorizontalTb`.
    pub document_writing_mode: KfxSymbol,

    /// `document_data` `direction`; a `-rl` writing mode overrides it. `Ltr`.
    pub document_direction: KfxSymbol,

    /// The SOURCE's dominant mode, which a per-style override is compared against
    pub style_writing_mode_baseline: KfxSymbol,

    /// `16px` over the book's dominant computed font size (by characters):
    /// every absolute `rem` font size is scaled by it, so the size most of the
    /// text is set in reads at the reader's chosen size, as Kindle Previewer
    /// writes it. `1.0` for a book set at the 16px default.
    pub font_scale: f64,

    /// The line height, in `lh`, most of the text is set in: it becomes 1lh.
    pub body_line_height_lh: f64,

    /// The body-text `font-family` stack; `None` leaves every family untouched
    pub reader_font_family: Option<String>,

    /// The embedded family the body is set in, lowercased: `document_data`
    /// `font_family`, which `default` resolves to under "Publisher Font"
    pub publisher_default_font: Option<String>,

    /// Content language stamped on every reflowable `$style` (`zh-tw`)
    pub content_language: String,

    /// Whether the book ships typefaces of its own — `override_kindle_font`
    pub has_publisher_fonts: bool,

    /// The book's chapters are HTML, laid out by what a browser defaults to
    /// where they state nothing; a KFX source states what it means.
    pub html_source: bool,

    /// Pixel box a spine page declares (`<meta name="viewport">`)
    pub page_viewports: HashMap<ChapterId, (u32, u32)>,

    /// Pixel size per image href, for a book whose source is HTML: what an
    /// image with no authored size is sized from. Empty for a KFX source,
    /// whose styles already state the sizes it means.
    pub image_dimensions: HashMap<String, (u32, u32)>,
}

impl Default for BookSurvey {
    /// A horizontal book set at the CSS defaults.
    fn default() -> Self {
        Self {
            document_writing_mode: KfxSymbol::HorizontalTb,
            document_direction: KfxSymbol::Ltr,
            style_writing_mode_baseline: KfxSymbol::HorizontalTb,
            font_scale: 1.0,
            body_line_height_lh: 1.0,
            reader_font_family: None,
            publisher_default_font: None,
            content_language: String::new(),
            has_publisher_fonts: false,
            html_source: false,
            page_viewports: HashMap::new(),
            image_dimensions: HashMap::new(),
        }
    }
}

/// Central context for KFX export: symbols, fragment ids, resources, section
/// ids, position map. `tokens_to_ion` captures text into `text_accumulator`,
/// which the assembler packages into Content entities.
pub struct ExportContext {
    /// What the book as a whole says, settled before the first fragment.
    pub survey: BookSurvey,

    /// Global symbol table - strings → symbol IDs.
    pub symbols: SymbolTable,

    /// Fragment ID generator.
    pub fragment_ids: IdGenerator,

    /// Resource tracking: href → resource symbol.
    pub resource_registry: ResourceRegistry,

    /// Section IDs in spine order (for reading order).
    pub section_ids: Vec<u64>,

    /// Text accumulator for the current content entity
    text_accumulator: TextAccumulator,

    /// Current content entity name (symbol ID), set before `tokens_to_ion`
    pub current_content_name: u64,

    /// Chapter → fragment ID, filled in Pass 1 for section references
    pub chapter_fragments: HashMap<ChapterId, u64>,

    /// Every element id this export has handed out, preserved or fresh; a taken
    /// source id yields a fresh one.
    claimed_ids: HashSet<u64>,

    /// The highest element id the source stated, learned in the Pass 1 survey.
    /// [`Self::reserve_beyond_source_ids`] lifts the generator past it.
    max_source_id: u64,

    /// Current chapter being processed.
    current_chapter: Option<ChapterId>,

    /// Current fragment ID being built.
    current_fragment_id: u64,

    /// Source file path (`chapter1.xhtml`) → fragment ID
    pub path_to_fragment: HashMap<String, u64>,

    /// The symbol for `"s0"`, read through [`Self::cite_default_style`], which puts
    /// the fragment in the container.
    pub default_style_symbol: u64,

    /// Style registry for deduplicating and tracking KFX styles.
    pub style_registry: StyleRegistry,

    /// Memo for the `register_style_id` family. Cleared per chapter: a StyleId
    /// names one chapter's `StylePool`.
    pub(super) ir_style_memo:
        HashMap<IrStyleKey, crate::formats::kfx::style_registry::ComputedStyle>,

    /// Anchor registry for link target resolution.
    pub anchor_registry: AnchorRegistry,

    /// LandmarkType → (fragment ID, offset, label), filled during the survey
    pub landmark_fragments: HashMap<LandmarkType, LandmarkTarget>,

    /// Nav container name symbols (registered during Pass 1).
    pub nav_container_symbols: NavContainerSymbols,

    /// Heading positions tracked during survey for headings navigation.
    pub heading_positions: Vec<HeadingPosition>,

    /// Fragment ID for standalone cover section (if EPUB has cover image not in spine).
    pub cover_fragment_id: Option<u64>,

    /// Content fragment ID for standalone cover.
    pub cover_content_id: Option<u64>,

    /// Set once an in-spine chapter takes the cover storyline path
    pub inline_cover_emitted: bool,

    /// Cover pixel size from Pass 1: the cover `page_template`'s fixed box
    pub cover_dimensions: Option<(u32, u32)>,

    /// Fixed-layout image book, keying `kindle_capability_metadata`.
    pub fixed_layout_book: bool,

    /// Any section holds a facing pair — the `yj_double_page_spread` key.
    pub double_page_spread: bool,

    /// Author-drawn comic panels in the book — `yj_publisher_panels`.
    pub publisher_panels: bool,

    /// Chapters that need chapter-start anchors.
    chapters_needing_anchor: HashSet<ChapterId>,

    /// Current pending chapter-start anchor.
    pending_chapter_anchor: Option<ChapterId>,

    /// First content fragment ID for each chapter.
    pub first_content_ids: HashMap<ChapterId, u64>,

    /// All content fragment IDs for each chapter.
    pub content_ids_by_chapter: HashMap<ChapterId, Vec<u64>>,

    /// Text length in characters for each content fragment ID — the unit
    /// `location_map` offsets and `section_position_id_map` spans are stated in.
    pub content_id_lengths: HashMap<u64, usize>,

    /// The same text in UTF-8 bytes; its ratio to `content_id_lengths` turns the
    /// byte-per-location budget into a character stride.
    pub content_id_bytes: HashMap<u64, usize>,

    /// section_name → its resource short names, for `container_entity_map`
    pub section_resource_deps: BTreeMap<String, BTreeSet<String>>,

    /// Ruby annotations, drained after the storylines into `ruby_content`
    pub ruby_registry: RubyContentRegistry,

    /// The current chapter's `body` alignment. `body` is no KFX element, so a
    /// top-level block diffs against the default style; where `body` is not
    /// `start`, a block that resets to `start` must still say so.
    pub chapter_root_text_align: crate::style::TextAlign,

    /// `NoteRole` per node, read through [`Self::note_role`].
    note_roles: HashMap<GlobalNodeId, NoteRole>,
    note_citations: crate::model::NoteCitations,

    /// Set when any exported storyline contains a `Role::Table`.
    pub has_tables: bool,
}

/// Ruby annotation string → `(ruby_name, ruby_id)`. Annotations group into
/// fragments of `ENTRIES_PER_FRAGMENT`, one Ion entity each; a base text's
/// style_event names the fragment kfx_id and the 1-indexed id within it.
#[derive(Debug, Clone, Default)]
pub struct RubyContentRegistry {
    /// Annotations in the order they were registered.
    pub annotations: Vec<String>,
    /// Dedup index: annotation text → position in `annotations`.
    by_text: HashMap<String, usize>,
}

impl RubyContentRegistry {
    /// Max content_list entries per ruby_content fragment.
    pub const ENTRIES_PER_FRAGMENT: usize = 250;

    pub fn new() -> Self {
        Self::default()
    }

    /// Register an annotation string; returns (fragment_index, ruby_id).
    /// ruby_id is 1-indexed within the fragment.
    pub fn register(&mut self, annotation: &str) -> (usize, u64) {
        let idx = if let Some(&existing) = self.by_text.get(annotation) {
            existing
        } else {
            let new_idx = self.annotations.len();
            self.annotations.push(annotation.to_string());
            self.by_text.insert(annotation.to_string(), new_idx);
            new_idx
        };
        let frag_idx = idx / Self::ENTRIES_PER_FRAGMENT;
        let ruby_id = (idx % Self::ENTRIES_PER_FRAGMENT) as u64 + 1;
        (frag_idx, ruby_id)
    }

    /// Total fragment count needed to hold all registered annotations.
    pub fn fragment_count(&self) -> usize {
        if self.annotations.is_empty() {
            0
        } else {
            self.annotations.len().div_ceil(Self::ENTRIES_PER_FRAGMENT)
        }
    }

    /// Annotation entries for the given fragment.
    pub fn fragment_entries(&self, frag_idx: usize) -> &[String] {
        let start = frag_idx * Self::ENTRIES_PER_FRAGMENT;
        let end = (start + Self::ENTRIES_PER_FRAGMENT).min(self.annotations.len());
        &self.annotations[start..end]
    }
}

/// Position of a heading element for navigation.
#[derive(Debug, Clone)]
pub struct HeadingPosition {
    /// Heading level (1-6).
    pub level: u8,
    /// Fragment ID containing the heading.
    pub fragment_id: u64,
    /// Byte offset within the fragment.
    pub offset: usize,
}

/// Target position for a landmark.
#[derive(Debug, Clone)]
pub struct LandmarkTarget {
    /// Fragment ID containing the landmark target.
    pub fragment_id: u64,
    /// Byte offset within the fragment (0 for chapter start).
    pub offset: u64,
    /// Display label for the landmark.
    pub label: String,
}

/// Pre-registered symbol IDs for nav container names.
#[derive(Debug, Clone, Default)]
pub struct NavContainerSymbols {
    pub toc: u64,
    pub headings: u64,
    pub landmarks: u64,
    pub page_list: u64,
}

impl ExportContext {
    /// Create a new export context.
    pub fn new() -> Self {
        let mut symbols = SymbolTable::new();
        let default_style_symbol = symbols.get_or_intern("s0");

        Self {
            survey: BookSurvey::default(),
            symbols,
            fragment_ids: IdGenerator::new(),
            resource_registry: ResourceRegistry::new(),
            section_ids: Vec::new(),
            text_accumulator: TextAccumulator::new(),
            current_content_name: 0,
            chapter_fragments: HashMap::new(),
            claimed_ids: HashSet::new(),
            max_source_id: 0,
            current_chapter: None,
            current_fragment_id: 0,
            path_to_fragment: HashMap::new(),
            default_style_symbol,
            style_registry: StyleRegistry::new(default_style_symbol),
            ir_style_memo: HashMap::new(),
            anchor_registry: AnchorRegistry::new(),
            landmark_fragments: HashMap::new(),
            nav_container_symbols: NavContainerSymbols::default(),
            heading_positions: Vec::new(),
            cover_fragment_id: None,
            cover_content_id: None,
            inline_cover_emitted: false,
            cover_dimensions: None,
            fixed_layout_book: false,
            double_page_spread: false,
            publisher_panels: false,
            chapters_needing_anchor: HashSet::new(),
            pending_chapter_anchor: None,
            first_content_ids: HashMap::new(),
            content_ids_by_chapter: HashMap::new(),
            content_id_lengths: HashMap::new(),
            content_id_bytes: HashMap::new(),
            section_resource_deps: BTreeMap::new(),
            ruby_registry: RubyContentRegistry::new(),
            chapter_root_text_align: crate::style::TextAlign::Start,
            note_roles: HashMap::new(),
            note_citations: Default::default(),
            has_tables: false,
        }
    }

    /// A context for the book `survey` describes.
    pub fn for_book(survey: BookSurvey) -> Self {
        Self {
            survey,
            ..Self::new()
        }
    }

    /// Record that a section references a given image resource (by short name).
    pub fn record_section_image_ref(&mut self, section_name: &str, short_name: &str) {
        self.section_resource_deps
            .entry(section_name.to_string())
            .or_default()
            .insert(short_name.to_string());
    }

    /// Prepare context for processing a new chapter.
    pub fn begin_chapter(&mut self, content_name: &str) -> u64 {
        self.text_accumulator = TextAccumulator::new();
        // StyleIds are chapter-local; `ir_style_memo` never crosses a chapter.
        self.ir_style_memo.clear();
        self.current_content_name = self.symbols.get_or_intern(content_name);
        self.current_content_name
    }

    /// Begin Pass 2 export for a chapter.
    pub fn begin_chapter_export(&mut self, chapter_id: ChapterId) {
        self.ir_style_memo.clear();
        self.current_chapter = Some(chapter_id);

        // Check if this chapter needs a chapter-start anchor
        if self.chapters_needing_anchor.contains(&chapter_id) {
            self.pending_chapter_anchor = Some(chapter_id);
        } else {
            self.pending_chapter_anchor = None;
        }
    }

    /// Intern a string into the symbol table, returning its ID.
    pub fn intern(&mut self, s: &str) -> u64 {
        self.symbols.get_or_intern(s)
    }

    /// Track text and return (segment_index, offset).
    pub fn append_text(&mut self, text: &str) -> (usize, usize) {
        let offset = self.text_accumulator.len();
        let index = self.text_accumulator.push(text);
        (index, offset)
    }

    /// Get the text accumulator.
    pub fn text_accumulator(&self) -> &TextAccumulator {
        &self.text_accumulator
    }

    /// Drain the text accumulator.
    pub fn drain_text(&mut self) -> Vec<String> {
        self.text_accumulator.drain()
    }

    /// Generate a new unique fragment ID.
    pub fn next_fragment_id(&mut self) -> u64 {
        self.claim_id(None)
    }

    /// The element id to emit for a node: `preferred` when untaken, else a fresh one
    /// past the source's highest.
    pub fn claim_id(&mut self, preferred: Option<i64>) -> u64 {
        if let Some(id) = preferred.and_then(|e| u64::try_from(e).ok())
            && self.claimed_ids.insert(id)
        {
            return id;
        }
        loop {
            let id = self.fragment_ids.next_id();
            if self.claimed_ids.insert(id) {
                return id;
            }
        }
    }

    /// Note the element ids a source chapter states, during the Pass 1 survey.
    pub fn note_source_ids(&mut self, ids: impl IntoIterator<Item = i64>) {
        for id in ids {
            if let Ok(id) = u64::try_from(id) {
                self.max_source_id = self.max_source_id.max(id);
            }
        }
    }

    /// Lift the id generator past every id the source stated, between the survey and
    /// Pass 2.
    pub fn reserve_beyond_source_ids(&mut self) {
        self.fragment_ids.advance_to(self.max_source_id + 1);
    }

    /// Register a section and return its symbol ID.
    pub fn register_section(&mut self, name: &str) -> u64 {
        let id = self.intern(name);
        self.section_ids.push(id);
        id
    }

    /// Begin surveying a chapter.
    pub fn begin_chapter_survey(
        &mut self,
        chapter_id: ChapterId,
        path: &str,
        source_element: Option<i64>,
    ) -> u64 {
        let fragment_id = self.claim_id(source_element);
        self.chapter_fragments.insert(chapter_id, fragment_id);
        self.path_to_fragment.insert(path.to_string(), fragment_id);
        self.current_chapter = Some(chapter_id);
        self.current_fragment_id = fragment_id;

        // Mark chapter-start anchor if this chapter is a target
        if self.anchor_registry.is_chapter_target(chapter_id) {
            self.chapters_needing_anchor.insert(chapter_id);
        }

        fragment_id
    }

    /// End surveying a chapter.
    pub fn end_chapter_survey(&mut self) {
        self.current_chapter = None;
    }

    /// Get the fragment ID for a given source path.
    pub fn get_fragment_for_path(&self, path: &str) -> Option<u64> {
        self.path_to_fragment.get(path).copied()
    }

    /// Record heading position during Pass 2 with actual content fragment ID.
    pub fn record_heading_with_id(&mut self, level: u8, fragment_id: u64) {
        self.heading_positions.push(HeadingPosition {
            level,
            fragment_id,
            offset: 0,
        });
    }

    /// Create the pending chapter-start anchor with the first content fragment ID.
    pub fn resolve_pending_chapter_anchor(&mut self, first_content_id: u64) {
        // Record first content ID for this chapter
        if let Some(chapter_id) = self.current_chapter {
            self.first_content_ids
                .entry(chapter_id)
                .or_insert(first_content_id);

            // Record chapter position for TOC lookup
            self.anchor_registry
                .record_chapter_position(chapter_id, first_content_id);
        }

        // Get section ID for position_map grouping
        let section_id = self
            .current_chapter
            .and_then(|ch| self.chapter_fragments.get(&ch).copied())
            .unwrap_or(first_content_id);

        // Create chapter-start anchor if pending
        if let Some(chapter_id) = self.pending_chapter_anchor.take()
            && let Some(symbol) =
                self.anchor_registry
                    .create_chapter_anchor(chapter_id, first_content_id, section_id)
        {
            self.symbols.get_or_intern(&symbol);
        }
    }

    /// Process a node during storyline building.
    ///
    /// If the node is a link target, creates an anchor entity.
    pub fn create_anchor_if_needed(&mut self, node_id: NodeId, content_id: u64, offset: usize) {
        let Some(chapter_id) = self.current_chapter else {
            return;
        };

        let gid = GlobalNodeId::new(chapter_id, node_id);

        // Get section ID for position_map grouping
        let section_id = self
            .chapter_fragments
            .get(&chapter_id)
            .copied()
            .unwrap_or(content_id);

        // Always record position for TOC/navigation lookup
        self.anchor_registry
            .record_node_position(gid, content_id, offset);

        // Only create anchor entity if this is a link target
        if let Some(symbol) = self
            .anchor_registry
            .create_anchor(gid, content_id, section_id, offset)
        {
            self.symbols.get_or_intern(&symbol);
        }
    }

    /// Record a content fragment ID for the current chapter.
    pub fn record_content_id(&mut self, content_id: u64) {
        if let Some(chapter_id) = self.current_chapter {
            self.content_ids_by_chapter
                .entry(chapter_id)
                .or_default()
                .push(content_id);
        }
    }

    /// Record a content fragment's text length, in characters and in UTF-8
    /// bytes. Both come from the same text; see [`Self::content_id_bytes`].
    pub fn record_content_length(&mut self, content_id: u64, chars: usize, bytes: usize) {
        self.content_id_lengths.insert(content_id, chars);
        self.content_id_bytes.insert(content_id, bytes);
    }

    /// Record an element that carries no text of its own (an image, a wrapper): one
    /// position on the axis, nothing to the location stride.
    pub fn record_content_slot(&mut self, content_id: u64) {
        self.record_content_length(content_id, 1, 0);
    }

    /// Get the current fragment ID being surveyed.
    pub fn current_fragment_id(&self) -> u64 {
        self.current_fragment_id
    }

    /// Get fragment ID for a chapter.
    pub fn get_chapter_fragment(&self, chapter_id: ChapterId) -> Option<u64> {
        self.chapter_fragments.get(&chapter_id).copied()
    }

    /// Get the maximum EID used.
    pub fn max_eid(&self) -> u64 {
        if self.fragment_ids.peek() > IdGenerator::FRAGMENT_MIN_ID {
            self.fragment_ids.peek() - 1
        } else {
            0
        }
    }

    /// Format a position as a Kindle position string.
    pub fn format_kindle_pos(fragment_id: u64, offset: usize) -> String {
        let fid_encoded = encode_base32(fragment_id as u32, 4);
        let off_encoded = encode_base32(offset as u32, 10);
        format!("kindle:pos:fid:{}:off:{}", fid_encoded, off_encoded)
    }

    // TOC Anchor Management

    /// Register TOC entries to mark their targets for anchor creation.
    ///
    /// Uses the pre-resolved `target` field from `ResolvedLinks`.
    pub fn register_toc_targets(&mut self, entries: &[TocEntry]) {
        for entry in entries {
            // `resolve_links` owns target resolution; this registers the entry.

            // Recurse into children
            if !entry.children.is_empty() {
                self.register_toc_targets(&entry.children);
            }
        }
    }

    /// Update landmark fragment IDs to use storyline content IDs.
    pub fn fix_landmark_content_ids(&mut self) {
        for (landmark_type, target) in self.landmark_fragments.iter_mut() {
            // The cover landmark stays at the section's page-template id.
            if *landmark_type == LandmarkType::Cover {
                continue;
            }
            // Try to find which chapter this fragment_id belongs to
            let mut found_chapter = None;
            for (cid, &fid) in &self.chapter_fragments {
                if fid == target.fragment_id {
                    found_chapter = Some(*cid);
                    break;
                }
            }

            // A located chapter yields its first content ID
            if let Some(chapter_id) = found_chapter
                && let Some(&content_id) = self.first_content_ids.get(&chapter_id)
            {
                target.fragment_id = content_id;
            }
        }
    }

    /// Get the current chapter ID.
    pub fn current_chapter(&self) -> Option<ChapterId> {
        self.current_chapter
    }

    /// Set the `NoteRole` map for this export.
    pub fn set_note_roles(&mut self, roles: HashMap<GlobalNodeId, NoteRole>) {
        self.note_roles = roles;
    }

    /// Record how each note body is cited (see `crate::model::NoteCitations`).
    pub fn set_note_citations(&mut self, citations: crate::model::NoteCitations) {
        self.note_citations = citations;
    }

    /// Whether a reference in the current chapter cites the note body `node`.
    pub fn note_cited_from_own_chapter(&self, node_id: NodeId) -> bool {
        self.current_chapter.is_some_and(|c| {
            self.note_citations
                .from_own_chapter
                .contains(&GlobalNodeId::new(c, node_id))
        })
    }

    /// Whether a link marked `epub:type` `noteref` lands in `node`.
    pub fn note_cited_by_noteref(&self, node_id: NodeId) -> bool {
        self.current_chapter.is_some_and(|c| {
            self.note_citations
                .by_noteref
                .contains(&GlobalNodeId::new(c, node_id))
        })
    }

    /// The `NoteRole` of `node_id` within `current_chapter`.
    pub fn note_role(&self, node_id: NodeId) -> Option<NoteRole> {
        let chapter_id = self.current_chapter?;
        self.note_roles
            .get(&GlobalNodeId::new(chapter_id, node_id))
            .copied()
    }

    /// Check if a node is a registered link/TOC target.
    pub fn is_registered_target(&self, node_id: NodeId) -> bool {
        let Some(chapter_id) = self.current_chapter else {
            return false;
        };
        let gid = GlobalNodeId::new(chapter_id, node_id);
        self.anchor_registry.is_internal_target(gid)
    }
}

impl Default for ExportContext {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stranded_targets_come_in_the_order_registered() {
        let mut anchors = AnchorRegistry::new();
        for n in 0..40 {
            let target = GlobalNodeId::new(ChapterId(1 - n / 20), NodeId(n));
            anchors.register_internal_target(target, &format!("c.xhtml#n{n}"));
        }
        let symbols: Vec<String> = anchors
            .stranded_targets()
            .into_iter()
            .map(|t| t.1)
            .collect();
        let expected: Vec<String> = (20..40).chain(0..20).map(|n| format!("a{n:X}")).collect();
        assert_eq!(symbols, expected);
    }

    #[test]
    fn test_symbol_table_shared_symbols() {
        let mut symtab = SymbolTable::new();
        assert_eq!(symtab.get_or_intern("$260"), 260);
        assert_eq!(symtab.get_or_intern("$145"), 145);
    }

    #[test]
    fn test_symbol_table_local_symbols() {
        let mut symtab = SymbolTable::new();
        let id1 = symtab.get_or_intern("section-1");
        let id2 = symtab.get_or_intern("section-2");
        assert!(id1 >= SymbolTable::LOCAL_MIN_ID);
        assert_eq!(id2, id1 + 1);
        assert_eq!(symtab.get_or_intern("section-1"), id1);
    }

    #[test]
    fn test_id_generator() {
        let mut id_gen = IdGenerator::new();
        assert_eq!(id_gen.next_id(), 866);
        assert_eq!(id_gen.next_id(), 867);
        assert_eq!(id_gen.next_id(), 868);
    }

    #[test]
    fn test_resource_registry() {
        let mut symbols = SymbolTable::new();
        let mut registry = ResourceRegistry::new();

        let id1 = registry.register("images/cover.jpg", &mut symbols);
        let id2 = registry.register("images/cover.jpg", &mut symbols);
        let id3 = registry.register("images/other.jpg", &mut symbols);

        assert_eq!(id1, id2);
        assert_ne!(id1, id3);
    }

    #[test]
    fn test_anchor_registry_internal() {
        let mut registry = AnchorRegistry::new();

        let target = GlobalNodeId::new(ChapterId(1), NodeId(42));
        let symbol = registry.register_internal_target(target, "chapter.xhtml#id42");

        assert_eq!(symbol, "a0");
        assert!(registry.is_internal_target(target));
        assert_eq!(registry.get_symbol(target), Some("a0"));
        // Also accessible by href
        assert_eq!(registry.get_href_symbol("chapter.xhtml#id42"), Some("a0"));
    }

    #[test]
    fn test_anchor_registry_chapter() {
        let mut registry = AnchorRegistry::new();

        let chapter = ChapterId(5);
        let symbol = registry.register_chapter_target(chapter, "chapter5.xhtml");

        assert_eq!(symbol, "a0");
        assert!(registry.is_chapter_target(chapter));
        assert_eq!(registry.get_chapter_symbol(chapter), Some("a0"));
        // Also accessible by href
        assert_eq!(registry.get_href_symbol("chapter5.xhtml"), Some("a0"));
    }

    #[test]
    fn test_anchor_registry_external() {
        let mut registry = AnchorRegistry::new();

        let url = "https://example.com/";
        let symbol = registry.register_external(url);

        assert_eq!(symbol, "a0");
        assert_eq!(registry.get_href_symbol(url), Some("a0"));

        let externals = registry.drain_external_anchors();
        assert_eq!(externals.len(), 1);
        assert_eq!(externals[0].uri, url);
    }

    /// An href reaches a symbol when it names a registered target or an
    /// external URL, and none when it names an internal target the registry
    /// has no entry for.
    #[test]
    fn link_symbol_only_names_a_target_that_exists() {
        let mut registry = AnchorRegistry::new();
        let target = GlobalNodeId::new(ChapterId(1), NodeId(42));
        registry.register_internal_target(target, "chapter.xhtml#id42");

        assert_eq!(
            registry.link_symbol("chapter.xhtml#id42"),
            Some("a0".to_string())
        );
        assert_eq!(registry.link_symbol("chapter.xhtml#gone"), None);
        assert_eq!(
            registry.link_symbol("https://example.com/"),
            Some("a1".to_string())
        );
    }

    #[test]
    fn test_anchor_registry_create_anchor() {
        let mut registry = AnchorRegistry::new();

        let target = GlobalNodeId::new(ChapterId(1), NodeId(42));
        registry.register_internal_target(target, "chapter.xhtml#id42");

        // Create anchor
        let symbol = registry.create_anchor(target, 100, 200, 50);
        assert_eq!(symbol, Some("a0".to_string()));

        // A resolved anchor returns None on a second call
        let symbol2 = registry.create_anchor(target, 100, 200, 50);
        assert_eq!(symbol2, None);

        assert_eq!(registry.get_node_position(target), Some((100, 50)));
    }

    #[test]
    fn test_export_context() {
        let mut ctx = ExportContext::new();

        let id1 = ctx.intern("section-1");
        let id2 = ctx.intern("section-1");
        assert_eq!(id1, id2);

        let fid1 = ctx.next_fragment_id();
        let fid2 = ctx.next_fragment_id();
        assert_eq!(fid1, 866);
        assert_eq!(fid2, 867);
    }
}
