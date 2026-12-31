//! Import: KFX storyline Ion → `TokenStream` → IR.

use super::*;
use crate::style::{ComputedStyle, StyleId};

/// Context for tokenization including anchor resolution.
struct TokenizeContext<'a> {
    symbols: &'a SymbolTable,
    anchors: Option<&'a HashMap<String, String>>,
    /// `ruby_name` (e.g. "b_ruby_0") → its `ruby_content` annotation texts, in
    /// order: a style event's `ruby_name` and `ruby_id` resolve to
    /// `ruby_index[name][ruby_id - 1]`.
    ruby_index: Option<&'a HashMap<String, Vec<String>>>,
}

/// The styles a storyline names, and the axis `document_data` states — which
/// a style that declares no `writing_mode` of its own inherits. The pages of a
/// `fixed_layout` book size their own pictures.
#[derive(Clone, Copy, Default)]
pub struct Styles<'a> {
    pub by_name: Option<&'a HashMap<String, Vec<(u64, IonValue)>>>,
    pub writing_mode: crate::style::WritingMode,
    pub fixed_layout: bool,
}

impl Styles<'_> {
    /// The properties `name` stands for.
    pub(super) fn get(&self, name: &str) -> Option<&Vec<(u64, IonValue)>> {
        self.by_name?.get(name)
    }
}

/// Tokenize a KFX storyline into a flat token stream for the stack builder.
/// `anchors` resolves an external link's `anchor_name` → uri; `styles`
/// passes through to the IR build.
pub fn tokenize_storyline(
    storyline: &IonValue,
    symbols: &SymbolTable,
    anchors: Option<&HashMap<String, String>>,
    _styles: Option<&HashMap<String, Vec<(u64, IonValue)>>>,
    ruby_index: Option<&HashMap<String, Vec<String>>>,
) -> TokenStream {
    let mut stream = TokenStream::new();

    let fields = match storyline.as_struct() {
        Some(f) => f,
        None => return stream,
    };

    let content_list = match get_field(fields, sym!(ContentList)) {
        Some(list) => list,
        None => return stream,
    };

    let ctx = TokenizeContext {
        symbols,
        anchors,
        ruby_index,
    };
    tokenize_content_list(content_list, &ctx, &mut stream);
    stream
}

/// Tokenize a content_list array.
fn tokenize_content_list(list: &IonValue, ctx: &TokenizeContext, stream: &mut TokenStream) {
    let items = match list.as_list() {
        Some(l) => l,
        None => return,
    };

    for item in items {
        tokenize_content_item(item, ctx, stream);
    }
}

/// Tokenize a single content item: read its type symbol, resolve the role
/// through the schema strategy, and extract every attribute the schema's
/// `AttrRule` list names, applying each transformer.
fn tokenize_content_item(item: &IonValue, ctx: &TokenizeContext, stream: &mut TokenStream) {
    // Unwrap annotation if present
    let inner = item.unwrap_annotated();
    // `IonValue::String`: an inline text run, interleaved in `content_list`
    // with the structs of a paragraph's `render: inline` elements.
    if let IonValue::String(text) = inner {
        stream.push(KfxToken::Text(text.clone()));
        return;
    }
    let fields = match inner.as_struct() {
        Some(f) => f,
        None => return,
    };

    // Get element type symbol ID (u64 from IonValue, cast to u32 for schema)
    let kfx_type_id = get_field(fields, sym!(Type))
        .and_then(|v| v.as_symbol())
        .unwrap_or(sym!(Container)) as u32;

    // An equation is what its annotations say: its content only draws it.
    if get_field(fields, sym!(YjClassification)).and_then(|v| v.as_symbol()) == Some(sym!(Math)) {
        stream.push(KfxToken::Math(Box::new(math::annotations(
            fields,
            ctx.symbols,
        ))));
        return;
    }

    // Use schema to resolve role with attribute lookup closure
    let mut role = schema().resolve_element_role(kfx_type_id, |symbol| {
        get_field(fields, symbol as u64)
            .and_then(|v| v.as_int().or_else(|| v.as_symbol().map(|s| s as i64)))
    });

    // Map a `yj.semantics.type` annotation, a local symbol, through
    // `role_for_semantic_type`.
    if let Some(semantic_type) = get_semantic_type_annotation(fields, ctx.symbols)
        && let Some(mapped_role) = schema().role_for_semantic_type(&semantic_type)
    {
        role = mapped_role;
    }

    // Check for layout_hints to detect Figure and Caption elements (schema-driven).
    if let Some(layout_hints) = get_field(fields, sym!(LayoutHints))
        && let Some(hints_list) = layout_hints.as_list()
    {
        for hint in hints_list {
            if let Some(hint_id) = hint.as_symbol()
                && let Some(mapped_role) = schema().role_for_layout_hint(hint_id as u32)
            {
                role = mapped_role;
                break;
            }
        }
    }

    // Check for span indicators on elements (e.g., link_to → Link)
    if let Some(override_role) =
        schema().check_span_role_override(|sym| get_field(fields, sym as u64).is_some())
    {
        role = override_role;
    }

    // `$104 list_start_offset` — where this list, or this item, resumes
    // counting.
    let list_start = get_field(fields, sym!(ListStartOffset))
        .and_then(|v| v.as_int())
        .filter(|n| *n > 0)
        .map(|n| n as u32);

    // §7.7 — `list_style` names the marker: an `<ol>` for one
    // `list_style_numbers_items` accepts, or for a stated `list_start_offset`.
    if matches!(role, Role::OrderedList | Role::UnorderedList) {
        let style = get_field(fields, sym!(ListStyle))
            .and_then(|v| ctx.symbols.text_of(v))
            .unwrap_or("");
        role = if list_style_numbers_items(style) || list_start.is_some() {
            Role::OrderedList
        } else {
            Role::UnorderedList
        };
    }

    // Get element ID
    let id = get_field(fields, sym!(Id)).and_then(|v| v.as_int());

    // Extract every semantic attribute through the schema's rules.
    let mut semantics = extract_all_element_attrs(fields, kfx_type_id, ctx);

    // `YjClassification` names a note body's kind, kept as an `epub:type`.
    if let Some(epub_type) = get_field(fields, sym!(YjClassification))
        .and_then(|v| v.as_symbol())
        .and_then(note_epub_type)
    {
        semantics
            .entry(SemanticTarget::EpubType)
            .or_insert_with(|| epub_type.to_string());
    }

    // Get content reference (for text)
    let content_ref = get_field(fields, sym!(Content)).and_then(|v| content_ref_of(v, ctx.symbols));

    // Get style events (inline spans) - fully schema-driven
    let style_events = get_field(fields, sym!(StyleEvents))
        .and_then(|v| v.as_list())
        .map(|events| parse_style_events(events, ctx))
        .unwrap_or_default();

    // Get nested children
    let has_children = get_field(fields, sym!(ContentList)).is_some();

    // Get style reference (symbol ID or name) for later lookup
    let style_name =
        get_field(fields, sym!(Style)).and_then(|v| resolve_symbol_or_string(v, ctx.symbols));

    // The element's own convertible properties (writing-mode resets,
    // per-image sizing, …) — the inline half of its styling, alongside the
    // named `$style` above.
    let mut inline_style =
        crate::formats::kfx::yj_properties::convert_yj_properties(fields, ctx.symbols).items;

    // `render: inline` — an inline-flow replaced element (glyph image).
    let render_inline = get_field(fields, sym!(Render))
        .and_then(|v| v.as_symbol())
        .is_some_and(|s| s == sym!(Inline));
    // A container in a line is a box: the strut and the content a page centres.
    if render_inline && kfx_type_id == KfxSymbol::Container as u32 {
        inline_style.push(("display".to_string(), "inline-block".to_string()));
    }

    // `fit_width`: a picture held to the page it stands on.
    let fit_width = get_field(fields, sym!(FitWidth)).and_then(|v| v.as_bool()) == Some(true);

    // Element-side `$761 layout_hints` / `$790 heading_level` — merged with
    // the named style's hints by the IR builder to settle the role.
    let (mut layout_hints, heading_level) =
        crate::formats::kfx::yj_properties::layout_hints_from_element_fields(fields);
    // A table's caption says so by its classification, with or without a hint.
    if get_field(fields, sym!(YjClassification)).and_then(|v| v.as_symbol()) == Some(sym!(Caption))
        && !layout_hints.iter().any(|h| h == "caption")
    {
        layout_hints.push("caption".to_string());
    }

    // `$696 word_boundary_list` — the source's own word segmentation, carried
    // through as opaque provenance.
    let word_boundaries: Vec<i64> = get_field(fields, sym!(WordBoundaryList))
        .and_then(|v| v.as_list())
        .map(|items| items.iter().filter_map(|v| v.as_int()).collect())
        .unwrap_or_default();

    // `span_of`: a cell span field above 1, the absent case.
    let span_of = |field: u64| {
        get_field(fields, field)
            .and_then(|v| v.as_int())
            .filter(|n| *n > 1)
            .map(|n| n as u32)
    };
    let column_span = span_of(sym!(TableColumnSpan));
    let row_span = span_of(sym!(TableRowSpan));

    // Emit StartElement token
    stream.push(KfxToken::start_element(ElementStart {
        id,
        semantics,
        content_ref,
        style_events,
        style_name, // Style name (for import lookup)
        inline_style,
        render_inline,
        fit_width,
        is_image: kfx_type_id == KfxSymbol::Image as u32,
        layout_hints,
        heading_level,
        // Importing from KFX: the element's own `$155 id` is its source id.
        source_element: id,
        word_boundaries,
        column_span,
        row_span,
        list_start,
        ..ElementStart::new(role)
    }));

    // `tokenize_column_format` emits a table's `<colgroup>` ahead of its rows.
    if role == Role::Table {
        tokenize_column_format(fields, ctx, stream);
    }

    // Recurse into children
    if has_children && let Some(children) = get_field(fields, sym!(ContentList)) {
        tokenize_content_list(children, ctx, stream);
    }

    // Emit EndElement token
    stream.push(KfxToken::EndElement);
}

/// The `{name, index}` a `$145 content` states its text by.
pub(super) fn content_ref_of(value: &IonValue, symbols: &SymbolTable) -> Option<ContentRef> {
    let fields = value.as_struct()?;
    let name = get_field(fields, sym!(Name)).and_then(|v| resolve_symbol_or_string(v, symbols))?;
    let index = get_field(fields, sym!(Index))
        .and_then(|v| v.as_int())
        .map(|n| n as usize)?;
    Some(ContentRef { name, index })
}

/// Turn a table's `$152 column_format` list into a `<colgroup>`, one `<col>`
/// per entry carrying its width as a length property and its `column_span`;
/// none for a list of bare placeholders.
fn tokenize_column_format(
    fields: &[(u64, IonValue)],
    ctx: &TokenizeContext,
    stream: &mut TokenStream,
) {
    let Some(entries) = get_field(fields, sym!(ColumnFormat)).and_then(|v| v.as_list()) else {
        return;
    };
    // `columns`: a `<col>` per entry in position order, an empty one included.
    let columns: Vec<ElementStart> = entries
        .iter()
        .map(|entry| {
            let mut col = ElementStart::new(Role::Column);
            let Some(entry_fields) = entry.unwrap_annotated().as_struct() else {
                return col;
            };
            col.inline_style = crate::formats::kfx::yj_properties::convert_yj_properties(
                entry_fields,
                ctx.symbols,
            )
            .items;
            col.column_span = get_field(entry_fields, sym!(ColumnSpan))
                .and_then(|v| v.as_int())
                .filter(|n| *n > 1)
                .map(|n| n as u32);
            col
        })
        .collect();
    // No `<colgroup>` for `columns` that carry no geometry.
    if columns
        .iter()
        .all(|c| c.inline_style.is_empty() && c.column_span.is_none())
    {
        return;
    }
    stream.push(KfxToken::start_element(ElementStart::new(
        Role::ColumnGroup,
    )));
    for col in columns {
        stream.push(KfxToken::start_element(col));
        stream.push(KfxToken::EndElement);
    }
    stream.push(KfxToken::EndElement);
}

/// The EPUB structural-semantics token for a KFX note classification.
/// `$615 yj.classification` marks a note's body, and its three kinds each
/// take a token of their own. Inverse of [`note_classification`].
pub(super) fn note_epub_type(classification: u64) -> Option<&'static str> {
    match classification {
        x if x == KfxSymbol::Footnote as u64 => Some("footnote"),
        x if x == KfxSymbol::YjChapternote as u64 => Some("endnote"),
        x if x == KfxSymbol::YjEndnote as u64 => Some("rearnote"),
        x if x == KfxSymbol::YjSidenote as u64 => Some("sidebar"),
        _ => None,
    }
}

/// The `yj.semantics.type` local-symbol field's value as a string, which
/// carries a `BlockQuote` across both directions.
fn get_semantic_type_annotation(
    fields: &[(u64, IonValue)],
    symbols: &SymbolTable,
) -> Option<String> {
    // The field ID of "yj.semantics.type" among the local symbols,
    // `local_symbol_id` applying the container's declared base.
    let field_id = symbols.local_symbol_id("yj.semantics.type")?;
    get_field(fields, field_id).and_then(|v| resolve_symbol_or_string(v, symbols))
}

/// Every semantic attribute an element carries, over the schema's `AttrRule`
/// list with each transformer applied, `span_attr_rules` adding an attribute
/// like `link_to` on a standalone element.
fn extract_all_element_attrs(
    fields: &[(u64, IonValue)],
    kfx_type_id: u32,
    ctx: &TokenizeContext,
) -> HashMap<SemanticTarget, String> {
    let mut result = HashMap::new();
    let import_ctx = ImportContext {
        chapter_id: None,
        anchors: ctx.anchors,
    };

    // Extract using element attr rules
    for rule in schema().element_attr_rules(kfx_type_id) {
        if let Some(raw_value) = get_field(fields, rule.kfx_field as u64)
            .and_then(|v| resolve_symbol_or_string(v, ctx.symbols))
        {
            let parsed = rule.transform.import(&raw_value, &import_ctx);
            let final_value = match parsed {
                crate::formats::kfx::transforms::ParsedAttribute::String(s) => s,
                crate::formats::kfx::transforms::ParsedAttribute::Link(link) => link.to_href(),
                crate::formats::kfx::transforms::ParsedAttribute::Anchor(id) => id,
            };
            result.insert(rule.target, final_value);
        }
    }

    // Also extract using span rules (for attributes like link_to on standalone elements)
    let has_field = |symbol: KfxSymbol| get_field(fields, symbol as u64).is_some();
    for rule in schema().span_attr_rules(has_field) {
        // A `result` entry for this target wins.
        if result.contains_key(&rule.target) {
            continue;
        }
        if let Some(raw_value) = get_field(fields, rule.kfx_field as u64)
            .and_then(|v| resolve_symbol_or_string(v, ctx.symbols))
        {
            let parsed = rule.transform.import(&raw_value, &import_ctx);
            let final_value = match parsed {
                crate::formats::kfx::transforms::ParsedAttribute::String(s) => s,
                crate::formats::kfx::transforms::ParsedAttribute::Link(link) => link.to_href(),
                crate::formats::kfx::transforms::ParsedAttribute::Anchor(id) => id,
            };
            result.insert(rule.target, final_value);
        }
    }

    result
}

/// Parse style events from Ion using schema-driven interpretation.
fn parse_style_events(events: &[IonValue], ctx: &TokenizeContext) -> Vec<SpanStart> {
    events
        .iter()
        .flat_map(|event| style_event_spans(event, ctx))
        .collect()
}

/// The spans one style event makes: one, or for a ruby inside a link the link
/// around the ruby.
fn style_event_spans(event: &IonValue, ctx: &TokenizeContext) -> Vec<SpanStart> {
    let spans = || {
        let fields = event.as_struct()?;
        let offset = get_field(fields, sym!(Offset))
            .and_then(|v| v.as_int())
            .map(|n| n as usize)?;
        let length = get_field(fields, sym!(Length))
            .and_then(|v| v.as_int())
            .map(|n| n as usize)?;

        // Get style symbol ID for later lookup
        let style_symbol = get_field(fields, sym!(Style)).and_then(|v| v.as_symbol());

        // Ruby span: `ruby_name` names a `ruby_content` entry, resolved here
        // to the annotation `build_ir_from_tokens` attaches as an `<rt>`.
        if let Some(ruby_name) =
            get_field(fields, sym!(RubyName)).and_then(|v| resolve_symbol_or_string(v, ctx.symbols))
        {
            let ruby_id_1 = get_field(fields, sym!(RubyId))
                .and_then(|v| v.as_int())
                .map(|n| n as usize)
                .unwrap_or(0);
            // `annotation_for` returns "" on a miss, which builds an empty `<rt>`.
            let annotation_for = |id_1: usize| -> String {
                ctx.ruby_index
                    .and_then(|idx| idx.get(&ruby_name))
                    .and_then(|annotations| annotations.get(id_1.saturating_sub(1)))
                    .cloned()
                    .unwrap_or_default()
            };
            // `ruby_id_list`: per-sub-run pairs (grouped ruby covering
            // several base segments, each with its own annotation).
            let ruby_pairs: Vec<(usize, usize, String)> =
                match get_field(fields, sym!(RubyIdList)).and_then(|v| v.as_list()) {
                    Some(list) => list
                        .iter()
                        .filter_map(|entry| {
                            let f = entry.unwrap_annotated().as_struct()?;
                            let o = get_field(f, sym!(Offset))?.as_int()? as usize;
                            let l = get_field(f, sym!(Length))?.as_int()? as usize;
                            let id_1 = get_field(f, sym!(RubyId))?.as_int()? as usize;
                            Some((o, l, annotation_for(id_1)))
                        })
                        .collect(),
                    None => Vec::new(),
                };
            let ruby_annotation = ruby_pairs.is_empty().then(|| annotation_for(ruby_id_1));
            let link = span_of_event(fields, offset, length, None, ctx);
            let ruby = SpanStart {
                role: Role::Ruby,
                node_id: None,
                semantics: HashMap::new(),
                offset,
                length,
                style_symbol,
                kfx_attrs: Vec::new(),
                ruby_annotation,
                ruby_pairs,
                inline_style: None,
            };
            let link = Some(link).filter(|l| l.role == Role::Link);
            return Some(link.into_iter().chain([ruby]).collect());
        }

        Some(vec![span_of_event(
            fields,
            offset,
            length,
            style_symbol,
            ctx,
        )])
    };
    spans().unwrap_or_default()
}

/// The link, note reference or plain run a style event states, its ruby aside.
fn span_of_event(
    fields: &[(u64, IonValue)],
    offset: usize,
    length: usize,
    style_symbol: Option<u64>,
    ctx: &TokenizeContext,
) -> SpanStart {
    let has_field = |symbol: KfxSymbol| get_field(fields, symbol as u64).is_some();

    // Use schema to determine role
    let role = schema().resolve_span_role(has_field);

    // Extract every semantic attribute through the schema's rules.
    let mut semantics = extract_all_span_attrs(fields, has_field, ctx);

    // `yj.display: yj.note` marks a note reference.
    if get_field(fields, sym!(YjDisplay)).and_then(|v| v.as_symbol())
        == Some(KfxSymbol::YjNote as u64)
    {
        semantics
            .entry(SemanticTarget::EpubType)
            .or_insert_with(|| NoteRole::Reference.epub_type().to_string());
    }

    SpanStart {
        role,
        node_id: None, // Only used during export
        semantics,
        offset,
        length,
        style_symbol,
        kfx_attrs: Vec::new(),
        ruby_annotation: None,
        ruby_pairs: Vec::new(),
        inline_style: None,
    }
}

/// Extract every semantic attribute of a span through the schema's rules.
fn extract_all_span_attrs<F>(
    fields: &[(u64, IonValue)],
    has_field: F,
    ctx: &TokenizeContext,
) -> HashMap<SemanticTarget, String>
where
    F: Fn(KfxSymbol) -> bool,
{
    let mut result = HashMap::new();
    let import_ctx = ImportContext {
        chapter_id: None,
        anchors: ctx.anchors,
    };

    for rule in schema().span_attr_rules(&has_field) {
        if let Some(raw_value) = get_field(fields, rule.kfx_field as u64)
            .and_then(|v| resolve_symbol_or_string(v, ctx.symbols))
        {
            // Apply the transformer to convert the raw value
            let parsed = rule.transform.import(&raw_value, &import_ctx);

            // Convert ParsedAttribute to string for storage
            let final_value = match parsed {
                crate::formats::kfx::transforms::ParsedAttribute::String(s) => s,
                crate::formats::kfx::transforms::ParsedAttribute::Link(link) => link.to_href(),
                crate::formats::kfx::transforms::ParsedAttribute::Anchor(id) => id,
            };

            result.insert(rule.target, final_value);
        }
    }

    result
}

// Token Stream → IR (Stack-based builder)

/// Pending style_events of an open interleave element, whose text arrives as
/// bare-string runs in `content_list`. `cursor` holds the event-offset
/// position: a run advances it by its char count, a child element by one.
struct InterleaveEvents {
    events: Vec<SpanStart>,
    cursor: usize,
}

/// Clamp `events` to the run occupying `[start, end)` of the parent's event
/// offset space: dropping one with no overlap, cutting one that crosses a
/// boundary, and rebasing each offset run-local.
fn clamp_events_to_run(events: &[SpanStart], start: usize, end: usize) -> Vec<SpanStart> {
    let mut out = Vec::new();
    for e in events {
        let e_start = e.offset;
        let e_end = e.offset + e.length;
        let o_start = e_start.max(start);
        let o_end = e_end.min(end);
        if o_start >= o_end {
            continue;
        }
        let mut clamped = e.clone();
        clamped.offset = o_start - start;
        clamped.length = o_end - o_start;
        clamped.ruby_pairs = e
            .ruby_pairs
            .iter()
            .filter(|(sub_off, sub_len, _)| {
                let abs = e_start + sub_off;
                abs >= o_start && abs + sub_len <= o_end
            })
            .map(|(sub_off, sub_len, ann)| (e_start + sub_off - o_start, *sub_len, ann.clone()))
            .collect();
        out.push(clamped);
    }
    out
}

/// A `span.role` node carrying `span`'s style and semantics.
fn span_node(chapter: &mut Chapter, span: &SpanStart, symbols: &SymbolTable) -> NodeId {
    let node = chapter.alloc_node(Node::new(span.role));
    if let Some(style_sym) = span.style_symbol
        && let Some(style_name) = symbols.resolve_opt(style_sym)
    {
        chapter.semantics.set_class(node, style_name);
    }
    if let Some(css) = &span.inline_style {
        chapter.semantics.set_style(node, css);
        chapter.semantics.set_render_inline(node);
    }
    apply_semantics_to_node(chapter, node, &span.semantics);
    node
}

/// The enlarged first letters of a block whose style sets a drop cap. CSS has
/// no line count: a letter close to `dropcap_lines` em, floated, takes as many.
fn drop_cap_span(
    props: &[(u64, IonValue)],
    writing_mode: crate::style::WritingMode,
) -> Option<SpanStart> {
    let count = |field: KfxSymbol| get_field(props, field as u64).and_then(|v| v.as_int());
    let lines = count(KfxSymbol::DropcapLines).filter(|n| *n > 1)?;
    let chars = count(KfxSymbol::DropcapChars).unwrap_or(1).max(1);
    let after = match writing_mode {
        crate::style::WritingMode::HorizontalTb => "right",
        _ => "bottom",
    };
    let mut span = SpanStart::new(Role::Inline, 0, chars as usize);
    span.inline_style = Some(format!(
        "float: left; font-size: {:.1}em; line-height: 1; margin-{after}: 0.1em",
        lines as f64 - 0.2
    ));
    Some(span)
}

/// Nest a span node per event of `events` under `parent`, the first link
/// outermost and rubies skipped, and return the innermost: the parent for the
/// child element those events cover.
fn wrap_in_spans(
    chapter: &mut Chapter,
    parent: NodeId,
    events: &[SpanStart],
    symbols: &SymbolTable,
) -> NodeId {
    let mut ordered: Vec<&SpanStart> = events.iter().filter(|e| e.role != Role::Ruby).collect();
    ordered.sort_by_key(|e| e.role != Role::Link);
    let mut linked = false;
    let mut host = parent;
    for event in ordered {
        if event.role == Role::Link {
            if linked {
                continue;
            }
            linked = true;
        }
        let node = span_node(chapter, event, symbols);
        chapter.append_child(host, node);
        host = node;
    }
    host
}

/// Append a `<rt>` child holding the annotation.
fn append_ruby_text(chapter: &mut Chapter, ruby_node: NodeId, annotation: &str) {
    let range = chapter.append_text(annotation);
    let text_node = chapter.alloc_node(Node::text(range));
    let rt_node = chapter.alloc_node(Node::new(Role::RubyText));
    chapter.append_child(rt_node, text_node);
    chapter.append_child(ruby_node, rt_node);
}

/// The reading `events` give the one position `at`, with the event stating it.
/// A reading over more than that position belongs to no single child.
fn ruby_over(events: &[SpanStart], at: usize) -> Option<(&SpanStart, &str)> {
    events
        .iter()
        .filter(|e| e.role == Role::Ruby)
        .find_map(|e| {
            let whole = (e.offset == at && e.length == 1)
                .then_some(e.ruby_annotation.as_deref())
                .flatten();
            let part = || {
                let mut pairs = e.ruby_pairs.iter();
                pairs.find(|(off, len, _)| e.offset + off == at && *len == 1)
            };
            whole
                .or_else(|| part().map(|(_, _, text)| text.as_str()))
                .map(|text| (e, text))
        })
}

/// Build an IR chapter from a token stream over a stack of open elements,
/// applying each token's semantics map. `styles` looks a style definition up
/// by name and `symbols` resolves a style symbol id to one.
#[cfg(test)]
pub fn build_ir_from_tokens<F>(
    tokens: &TokenStream,
    symbols: &SymbolTable,
    styles: Styles<'_>,
    content_lookup: F,
) -> Chapter
where
    F: FnMut(&str, usize) -> Option<String>,
{
    build_ir_from_tokens_anchored(tokens, symbols, styles, None, content_lookup)
}

/// [`build_ir_from_tokens`] stamping `anchor_table`'s ids: an `(eid, 0)` anchor
/// as the element's `semantics.id`, an offset > 0 as a zero-length span inside
/// its text.
pub fn build_ir_from_tokens_anchored<F>(
    tokens: &TokenStream,
    symbols: &SymbolTable,
    styles: Styles<'_>,
    anchor_table: Option<&AnchorTable>,
    mut content_lookup: F,
) -> Chapter
where
    F: FnMut(&str, usize) -> Option<String>,
{
    let mut chapter = Chapter::new();
    // `stack`: (node, pending render-inline demotion, pending interleave
    // events). `KfxToken::EndElement` runs the demotion over the finished
    // subtree; `KfxToken::Text` applies the interleave events to its run.
    let mut stack: Vec<(NodeId, bool, Option<InterleaveEvents>)> =
        vec![(chapter.root(), false, None)];
    // `eid_nodes`: every element's declared eid, in document order, for
    // `stamp_offset_anchors`.
    let mut eid_nodes: Vec<(i64, NodeId)> = Vec::new();
    // `interleave_roots`: elements whose text arrived as interleave runs, their
    // offset anchors located by `locate_offset_event_space`.
    let mut interleave_roots: std::collections::HashSet<NodeId> = std::collections::HashSet::new();

    for token in tokens {
        match token {
            KfxToken::StartElement(elem) => {
                // `iv.cursor` advances one position per child element, whatever
                // its length; `covering` holds the events over a `render: inline`
                // child's position.
                let mut covering: Vec<SpanStart> = Vec::new();
                let mut reading: Option<(SpanStart, String)> = None;
                if let Some((_, _, Some(iv))) = stack.last_mut() {
                    if elem.render_inline {
                        covering = clamp_events_to_run(&iv.events, iv.cursor, iv.cursor + 1);
                        reading = ruby_over(&iv.events, iv.cursor)
                            .map(|(event, text)| (event.clone(), text.to_string()));
                    }
                    iv.cursor += 1;
                }
                let parent = stack
                    .last()
                    .map(|(n, _, _)| *n)
                    .unwrap_or_else(|| chapter.root());
                let mut host = wrap_in_spans(&mut chapter, parent, &covering, symbols);
                if let Some((event, _)) = &reading {
                    let ruby = span_node(&mut chapter, event, symbols);
                    chapter.append_child(host, ruby);
                    host = ruby;
                }

                // Create the node: `Role::Image` for `elem.is_image`, whatever
                // role override (`link_to`, a figure hint) the element carries.
                let node_role = if elem.is_image {
                    Role::Image
                } else {
                    resolve_hinted_role(elem, styles.by_name, symbols, anchor_table)
                };
                // `Role::TableCell` for a child of a `Role::TableRow`.
                let node_role = if chapter.node(parent).map(|n| n.role) == Some(Role::TableRow)
                    && node_role != Role::Image
                {
                    Role::TableCell
                } else {
                    node_role
                };
                let node_id = chapter.alloc_node(Node::new(node_role));
                if node_role == Role::TableCell
                    && stack.iter().any(|(id, _, _)| {
                        chapter.node(*id).is_some_and(|n| n.role == Role::TableHead)
                    })
                {
                    chapter.semantics.set_header_cell(node_id, true);
                }

                // `linked_image_href`: an image's `link_to`, emitted as an `<a>`
                // around its whole structure.
                let linked_image_href = elem
                    .is_image
                    .then(|| elem.semantics.get(&SemanticTarget::Href))
                    .flatten();
                let attach_parent = match linked_image_href {
                    Some(href) => {
                        let a = chapter.alloc_node(Node::new(Role::Link));
                        chapter.append_child(host, a);
                        chapter.semantics.set_href(a, href);
                        a
                    }
                    None => host,
                };

                // `wrap` for a block image: `$style` merged with
                // `elem.inline_style`, split by `partition_image_style` into a
                // wrapper `<div>`'s half and the image's.
                let mut wrap: Option<(CssDecl, CssDecl)> = None;
                let mut fits_page = false;
                if elem.is_image && !elem.render_inline {
                    let mut merged = CssDecl::new();
                    if let Some(style_name) = &elem.style_name
                        && let Some(kfx_props) = styles.get(style_name)
                    {
                        for (k, v) in convert_yj_properties(kfx_props, symbols).items {
                            merged.set(k, v);
                        }
                    }
                    for (k, v) in &elem.inline_style {
                        merged.set(k.clone(), v.clone());
                    }
                    // A Kindle holds a picture that states no size to the page too.
                    fits_page = !styles.fixed_layout
                        && !["width", "height", "max-width", "max-height"]
                            .iter()
                            .any(|side| merged.get(side).is_some());
                    if fits_page || elem.fit_width {
                        fit_to_page(&mut merged, styles.writing_mode);
                    }
                    if elem.fit_width {
                        chapter.semantics.set_fit_width(node_id);
                        merged.set("object-fit", "contain");
                        // Its class would state both sides again.
                        wrap = partition_image_style(merged.clone())
                            .or(Some((CssDecl::new(), merged)));
                    } else {
                        wrap = partition_image_style(merged);
                    }
                }

                // `anchor_node`: the wrapper where one exists, else the node.
                let anchor_node;
                if let Some((wrapper_decl, img_decl)) = wrap {
                    // `hinted_wrapper_role` promotes the wrapper `<div>` to
                    // `<hN>` / `<figure>` / `<figcaption>` for a hinted image.
                    let wrapper_role =
                        hinted_wrapper_role(elem, styles.by_name, symbols, anchor_table)
                            .unwrap_or(Role::Container);
                    let wrapper = chapter.alloc_node(Node::new(wrapper_role));
                    chapter.append_child(attach_parent, wrapper);
                    chapter.append_child(wrapper, node_id);
                    if !wrapper_decl.is_empty() {
                        chapter
                            .semantics
                            .set_style(wrapper, &wrapper_decl.to_inline());
                    }
                    if !img_decl.is_empty() {
                        chapter.semantics.set_style(node_id, &img_decl.to_inline());
                    }
                    anchor_node = wrapper;
                } else {
                    chapter.append_child(attach_parent, node_id);
                    // `style_name` becomes the node's class, which
                    // `resolve_styles` reads.
                    if let Some(style_name) = &elem.style_name {
                        chapter.semantics.set_class(node_id, style_name);
                    }
                    let mut decl = CssDecl::new();
                    for (k, v) in &elem.inline_style {
                        decl.set(k.clone(), v.clone());
                    }
                    if fits_page {
                        fit_to_page(&mut decl, styles.writing_mode);
                    }
                    if !decl.is_empty() {
                        chapter.semantics.set_style(node_id, &decl.to_inline());
                    }
                    anchor_node = node_id;
                }

                if let Some((_, text)) = &reading {
                    append_ruby_text(&mut chapter, host, text);
                }

                // Apply `elem.semantics`, less the href a linked image's `<a>`
                // carries.
                if linked_image_href.is_some() {
                    let mut rest = elem.semantics.clone();
                    rest.remove(&SemanticTarget::Href);
                    apply_semantics_to_node(&mut chapter, node_id, &rest);
                } else {
                    apply_semantics_to_node(&mut chapter, node_id, &elem.semantics);
                }

                // Cell spans: the element's own field, else its named style's.
                let (style_cols, style_rows) = elem
                    .style_name
                    .as_ref()
                    .and_then(|name| styles.get(name))
                    .map(|props| cell_spans_from_style(props))
                    .unwrap_or_default();
                if let Some(n) = elem.column_span.or(style_cols) {
                    chapter.semantics.set_col_span(node_id, n);
                }
                if let Some(n) = elem.row_span.or(style_rows) {
                    chapter.semantics.set_row_span(node_id, n);
                }

                if let Some(n) = elem.list_start {
                    chapter.semantics.set_list_start(node_id, n);
                }

                // `word_boundaries` ride on the node holding the text, for
                // re-export.
                if !elem.word_boundaries.is_empty() {
                    chapter
                        .semantics
                        .set_word_boundaries(node_id, elem.word_boundaries.clone());
                }

                // Anchored element: stamp the html id registered at
                // `(eid, 0)`, never the raw eid.
                if let Some(eid) = elem.id {
                    eid_nodes.push((eid, anchor_node));
                    // `set_source_element`: the eid as the node's source
                    // identity, apart from any html id.
                    chapter.semantics.set_source_element(anchor_node, eid);
                    if let Some(table) = anchor_table
                        && chapter.semantics.id(anchor_node).is_none()
                        && let Some(anchor_id) = table.id_at(eid, 0)
                    {
                        chapter.semantics.set_id(anchor_node, &anchor_id);
                    }
                }

                // A drop cap goes around the events that start with it.
                let mut style_events = elem.style_events.clone();
                if !elem.is_image
                    && let Some(props) = elem.style_name.as_ref().and_then(|n| styles.get(n))
                    && let Some(cap) = drop_cap_span(props, styles.writing_mode)
                {
                    style_events.insert(0, cap);
                }

                // Handle text content with style events
                if let Some(ref content_ref) = elem.content_ref
                    && let Some(text) = content_lookup(&content_ref.name, content_ref.index)
                {
                    if style_events.is_empty() {
                        // Simple case: no inline styles
                        let range = chapter.append_text(&text);
                        let text_node = chapter.alloc_node(Node::text(range));
                        chapter.append_child(node_id, text_node);
                    } else {
                        // Complex case: apply style events as spans
                        build_text_with_spans(&mut chapter, node_id, &text, &style_events, symbols);
                    }
                }

                // `interleave` for an element without `content_ref`: its text
                // arrives as bare-string runs among its child elements, its
                // `style_events` offsetting into the joined space.
                let interleave =
                    (elem.content_ref.is_none() && !style_events.is_empty()).then(|| {
                        InterleaveEvents {
                            events: style_events,
                            cursor: 0,
                        }
                    });
                if interleave.is_some() {
                    interleave_roots.insert(node_id);
                }

                stack.push((node_id, elem.render_inline && !elem.is_image, interleave));
            }

            KfxToken::EndElement => {
                if let Some((node_id, demote, _)) = stack.pop()
                    && demote
                {
                    // Demote a `render: inline` block container to
                    // `Role::Inline` when `is_inline_only_ir` holds for every child.
                    let all_inline = chapter
                        .children(node_id)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .all(|c| is_inline_only_ir(&chapter, c));
                    if all_inline
                        && matches!(
                            chapter.node(node_id).map(|n| n.role),
                            Some(Role::Paragraph | Role::Container)
                        )
                    {
                        if let Some(n) = chapter.node_mut(node_id) {
                            n.role = Role::Inline;
                        }
                        chapter.semantics.set_render_inline(node_id);
                    }
                }
            }

            KfxToken::Text(text) => {
                // `run_events`: the slice of the parent's `style_events` over
                // this run; the cursor advances past it.
                let mut run_events: Option<Vec<SpanStart>> = None;
                let parent = match stack.last_mut() {
                    Some((n, _, Some(iv))) => {
                        let run_len = text.chars().count();
                        run_events = Some(clamp_events_to_run(
                            &iv.events,
                            iv.cursor,
                            iv.cursor + run_len,
                        ));
                        iv.cursor += run_len;
                        *n
                    }
                    Some((n, _, None)) => *n,
                    None => chapter.root(),
                };
                match run_events {
                    Some(events) if !events.is_empty() => {
                        build_text_with_spans(&mut chapter, parent, text, &events, symbols);
                    }
                    _ => {
                        let range = chapter.append_text(text);
                        let text_node = chapter.alloc_node(Node::text(range));
                        chapter.append_child(parent, text_node);
                    }
                }
            }

            KfxToken::StartSpan(_) | KfxToken::EndSpan => {
                // `ElementStart.style_events` carries the spans.
            }
            KfxToken::InlineElement(_) => {
                // Emitted only on export.
            }
            KfxToken::Math(element) => {
                let mut covering = Vec::new();
                if let Some((_, _, Some(iv))) = stack.last_mut() {
                    covering = clamp_events_to_run(&iv.events, iv.cursor, iv.cursor + 1);
                    iv.cursor += 1;
                }
                covering.retain(|e| !math::is_upright(e, symbols, styles));
                let parent = stack
                    .last()
                    .map(|(n, _, _)| *n)
                    .unwrap_or_else(|| chapter.root());
                let host = wrap_in_spans(&mut chapter, parent, &covering, symbols);
                if let Some(node) = math::read(element, &mut chapter, host, &mut content_lookup)
                    && let Some(eid) = element.id
                {
                    eid_nodes.push((eid, node));
                    chapter.semantics.set_source_element(node, eid);
                    if let Some(id) = anchor_table.and_then(|table| table.id_at(eid, 0)) {
                        chapter.semantics.set_id(node, &id);
                    }
                }
            }
        }
    }

    // Stamp each `(eid, offset > 0)` anchor as a zero-length span at its
    // position in the element's finished subtree.
    if let Some(table) = anchor_table {
        stamp_offset_anchors(&mut chapter, &eid_nodes, table, &interleave_roots);
    }

    resolve_styles(&mut chapter, symbols, styles);
    chapter
}

/// True for an inline `node` whose every descendant is inline, a text run
/// holding `\n` counting as a block.
fn is_inline_only_ir(chapter: &Chapter, node: NodeId) -> bool {
    let Some(n) = chapter.node(node) else {
        return false;
    };
    match n.role {
        Role::Text => !chapter.text(n.text).contains('\n'),
        Role::Math => true,
        Role::Link | Role::Image | Role::Ruby | Role::RubyText | Role::Inline => chapter
            .children(node)
            .collect::<Vec<_>>()
            .into_iter()
            .all(|c| is_inline_only_ir(chapter, c)),
        _ => false,
    }
}

/// Settle a block element's role from the merged `$761 layout_hints` and
/// `$790 heading_level`: a heading needs the "heading" hint, a `$790` level
/// alone promotes nothing, and figure and caption hints settle alike.
fn resolve_hinted_role(
    elem: &ElementStart,
    styles: Option<&HashMap<String, Vec<(u64, IonValue)>>>,
    symbols: &SymbolTable,
    anchor_table: Option<&AnchorTable>,
) -> Role {
    let role = elem.role;
    let (hints, level) = merged_layout_hints(elem, styles, symbols);
    if hints.is_empty() && level.is_none() && !matches!(role, Role::Heading(_)) {
        return role;
    }
    if hints.iter().any(|h| h == "heading") {
        if matches!(
            role,
            Role::Paragraph | Role::Container | Role::Heading(_) | Role::BlockQuote
        ) {
            return Role::Heading(resolve_heading_level(level, elem.id, anchor_table));
        }
        return role;
    }
    if let Role::Heading(_) = role {
        // A `$790` level with no "heading" hint promotes nothing.
        return Role::Paragraph;
    }
    if matches!(role, Role::Paragraph | Role::Container) {
        if hints.iter().any(|h| h == "figure") {
            return Role::Figure;
        }
        if hints.iter().any(|h| h == "caption") {
            return Role::Caption;
        }
    }
    role
}

/// Merge the element's layout hints and heading level: the named style's
/// first, the element's own fields after, whose level fills an unset one.
fn merged_layout_hints(
    elem: &ElementStart,
    styles: Option<&HashMap<String, Vec<(u64, IonValue)>>>,
    symbols: &SymbolTable,
) -> (Vec<String>, Option<String>) {
    let (mut hints, mut level) = match elem
        .style_name
        .as_ref()
        .and_then(|name| styles.and_then(|m| m.get(name)))
    {
        Some(props) => {
            crate::formats::kfx::yj_properties::style_fields_layout_hints(props, symbols)
        }
        None => (Vec::new(), None),
    };
    for h in &elem.layout_hints {
        if !hints.iter().any(|existing| existing == h) {
            hints.push(h.clone());
        }
    }
    if level.is_none() {
        level = elem.heading_level.clone();
    }
    (hints, level)
}

/// Resolve a heading level: the explicit `$790` level, the anchor table's
/// nav-registered level at `(eid, 0)`, then 1.
fn resolve_heading_level(
    level: Option<String>,
    eid: Option<i64>,
    anchor_table: Option<&AnchorTable>,
) -> u8 {
    let anchor_level = anchor_table
        .zip(eid)
        .and_then(|(t, eid)| t.heading_level_at(eid, 0))
        .map(|l| l.to_string());
    level
        .or(anchor_level)
        .and_then(|s| s.parse::<u8>().ok())
        .unwrap_or(1)
}

/// The block role a wrapped block image's `<div>` takes from the image
/// element's merged layout hints. `None` keeps the plain `Container`.
fn hinted_wrapper_role(
    elem: &ElementStart,
    styles: Option<&HashMap<String, Vec<(u64, IonValue)>>>,
    symbols: &SymbolTable,
    anchor_table: Option<&AnchorTable>,
) -> Option<Role> {
    let (hints, level) = merged_layout_hints(elem, styles, symbols);
    if hints.iter().any(|h| h == "heading") {
        Some(Role::Heading(resolve_heading_level(
            level,
            elem.id,
            anchor_table,
        )))
    } else if hints.iter().any(|h| h == "figure") {
        Some(Role::Figure)
    } else if hints.iter().any(|h| h == "caption") {
        Some(Role::Caption)
    } else {
        None
    }
}

/// The main page template's identity within one section: its `$155` id,
/// `$157 style` name and the CSS from its remaining outer fields, carried
/// onto the chapter's root container.
#[derive(Debug, Default, Clone)]
pub struct SectionTemplate {
    pub eid: Option<i64>,
    pub style: Option<String>,
    pub inline_style: Vec<(String, String)>,
}

/// Re-root the chapter under the section's main page-template container,
/// carrying its style, then stamp the template's `(eid, 0)` anchors and the
/// storyline root's, first id winning.
pub fn apply_section_template(
    chapter: &mut Chapter,
    template: &SectionTemplate,
    story_eid: Option<i64>,
    symbols: &SymbolTable,
    styles: Styles<'_>,
    anchor_table: Option<&AnchorTable>,
) {
    let SectionTemplate {
        eid: template_eid,
        style: template_style,
        inline_style: template_inline,
    } = template;
    let (template_eid, template_style) = (*template_eid, template_style.as_deref());
    let root = chapter.root();
    let wrapper = chapter.alloc_node(Node::new(Role::Container));

    if let Some(style_name) = template_style {
        chapter.semantics.set_class(wrapper, style_name);
    }
    if !template_inline.is_empty() {
        let mut decl = CssDecl::new();
        for (k, v) in template_inline {
            decl.set(k.clone(), v.clone());
        }
        chapter.semantics.set_style(wrapper, &decl.to_inline());
    }

    // Re-parent: the root's children become the wrapper's, the wrapper
    // becomes the root's only child.
    let children: Vec<NodeId> = chapter.children(root).collect();
    if let Some(w) = chapter.node_mut(wrapper) {
        w.first_child = children.first().copied();
    }
    for child in &children {
        if let Some(c) = chapter.node_mut(*child) {
            c.parent = Some(wrapper);
        }
    }
    if let Some(r) = chapter.node_mut(root) {
        r.first_child = None;
    }
    chapter.append_child(root, wrapper);
    // The storyline now inherits from the template too.
    resolve_styles(chapter, symbols, styles);

    // `template_eid`: the template container's own `$155 id`, leading the
    // chapter's element order.
    if let Some(eid) = template_eid {
        chapter.semantics.set_source_element(wrapper, eid);
    }

    let Some(table) = anchor_table else {
        return;
    };
    for eid in [template_eid, story_eid].into_iter().flatten() {
        if chapter.semantics.id(wrapper).is_none()
            && let Some(anchor_id) = table.id_at(eid, 0)
        {
            chapter.semantics.set_id(wrapper, &anchor_id);
        }
    }
    if let Some(eid) = template_eid {
        // Offsets under `wrapper`, a container, walk the DOM space.
        stamp_offset_anchors(chapter, &[(eid, wrapper)], table, &Default::default());
    }
}

/// Stamp every registered `(eid, offset > 0)` anchor into the built chapter,
/// in ascending offset per element, each stamp inserting only a zero-length
/// node.
fn stamp_offset_anchors(
    chapter: &mut Chapter,
    eid_nodes: &[(i64, NodeId)],
    table: &AnchorTable,
    interleave_roots: &std::collections::HashSet<NodeId>,
) {
    for &(eid, elem) in eid_nodes {
        let event_space = interleave_roots.contains(&elem);
        for off in table.offsets_beyond_zero(eid) {
            let Some(anchor_id) = table.id_at(eid, off) else {
                continue;
            };
            let target = if event_space {
                locate_offset_event_space(chapter, elem, off)
            } else {
                locate_offset_ir(chapter, elem, off)
            };
            if let Some(target) = target
                && chapter.semantics.id(target).is_none()
            {
                chapter.semantics.set_id(target, &anchor_id);
            }
        }
    }
}

/// Outcome of an offset walk below one node: the located anchor target, or
/// the unconsumed remaining offset.
enum Located {
    Found(NodeId),
    Remaining(i64),
}

/// Locate `offset` code points into `root`'s text and return the node to
/// stamp: a mid-text offset splits the run around a zero-length span, an
/// end offset appends one, an offset past the text stamps nothing.
fn locate_offset_ir(chapter: &mut Chapter, root: NodeId, offset: i64) -> Option<NodeId> {
    let children: Vec<NodeId> = chapter.children(root).collect();
    let mut remaining = offset;
    for child in children {
        match locate_offset_in_ir(chapter, child, remaining) {
            Located::Found(n) => return Some(n),
            Located::Remaining(r) => remaining = r,
        }
    }
    if remaining == 0 {
        // End-of-text position: a zero-length span as the element's last child.
        let span = chapter.alloc_node(Node::new(Role::Inline));
        chapter.append_child(root, span);
        return Some(span);
    }
    None
}

/// [`locate_offset_ir`] over the element's KFX event offset space: every
/// bare-run code point counts, `\n` included, each `content_list` child
/// counts one, ruby base text counts and its annotation does not.
fn locate_offset_event_space(chapter: &mut Chapter, root: NodeId, offset: i64) -> Option<NodeId> {
    let children: Vec<NodeId> = chapter.children(root).collect();
    let mut remaining = offset;
    for child in children {
        match locate_offset_in_event_space(chapter, child, remaining) {
            Located::Found(n) => return Some(n),
            Located::Remaining(r) => remaining = r,
        }
    }
    if remaining == 0 {
        let span = chapter.alloc_node(Node::new(Role::Inline));
        chapter.append_child(root, span);
        return Some(span);
    }
    None
}

/// One node's contribution to the event-space walk (see
/// [`locate_offset_event_space`]).
fn locate_offset_in_event_space(chapter: &mut Chapter, node: NodeId, offset: i64) -> Located {
    if offset < 0 {
        return Located::Remaining(offset);
    }
    let Some(n) = chapter.node(node) else {
        return Located::Remaining(offset);
    };
    match n.role {
        Role::Text => {
            let countable = chapter.text(n.text).chars().count() as i64;
            if countable > 0 {
                if offset == 0 {
                    return Located::Found(wrap_text_run_in_span(chapter, node));
                }
                if offset < countable {
                    return Located::Found(split_text_run(chapter, node, offset));
                }
            }
            Located::Remaining(offset - countable)
        }
        // `Role::RubyText` takes no event-space positions.
        Role::RubyText => Located::Remaining(offset),
        // `Role::Ruby` and `Role::Link` descend: their text counts as the parent's.
        Role::Ruby | Role::Link => descend_event_space(chapter, node, offset),
        Role::Inline => {
            if chapter.semantics.render_inline(node) {
                // A demoted content_list child element (tate-chu-yoko run):
                // one opaque position.
                if offset == 0 {
                    return Located::Found(node);
                }
                Located::Remaining(offset - 1)
            } else if offset == 0
                && chapter.children(node).next().is_some_and(|first| {
                    chapter
                        .node(first)
                        .is_some_and(|f| f.role == Role::Text && !chapter.text(f.text).is_empty())
                })
            {
                // `node`, a span whose text starts at `offset`, carries the id.
                Located::Found(node)
            } else {
                descend_event_space(chapter, node, offset)
            }
        }
        // `_`: a `content_list` child element (image, nested container), one
        // opaque position.
        _ => {
            if offset == 0 {
                return Located::Found(node);
            }
            Located::Remaining(offset - 1)
        }
    }
}

/// Walk `node`'s children in document order in event space.
fn descend_event_space(chapter: &mut Chapter, node: NodeId, mut offset: i64) -> Located {
    let children: Vec<NodeId> = chapter.children(node).collect();
    for child in children {
        match locate_offset_in_event_space(chapter, child, offset) {
            Located::Found(n) => return Located::Found(n),
            Located::Remaining(r) => offset = r,
        }
    }
    Located::Remaining(offset)
}

/// One node's contribution to the offset walk: a text run counts code points,
/// a replaced element one position, ruby annotation and table/list containers
/// nothing, and any other container its children's, in document order.
fn locate_offset_in_ir(chapter: &mut Chapter, node: NodeId, mut offset: i64) -> Located {
    if offset < 0 {
        return Located::Remaining(offset);
    }
    let Some(n) = chapter.node(node) else {
        return Located::Remaining(offset);
    };
    let role = n.role;
    match role {
        Role::Text => {
            // `countable`: the run's chars before its first `\n`, the part
            // ahead of the `<br>`.
            let countable = chapter
                .text(n.text)
                .chars()
                .take_while(|&c| c != '\n')
                .count() as i64;
            if countable > 0 {
                if offset == 0 {
                    // At offset 0, wrap the run in a span carrying the id.
                    return Located::Found(wrap_text_run_in_span(chapter, node));
                }
                if offset < countable {
                    return Located::Found(split_text_run(chapter, node, offset));
                }
            }
            Located::Remaining(offset - countable)
        }
        // An image or an equation counts one position and takes the id itself.
        Role::Image | Role::Math => {
            if offset == 0 {
                return Located::Found(node);
            }
            Located::Remaining(offset - 1)
        }
        // `<br>` contributes nothing (see the text-run rule above).
        Role::Break => Located::Remaining(offset),
        // `Role::Inline` whose own text starts at `offset` carries the id
        // itself; a demoted `render: inline` block descends.
        Role::Inline
            if offset == 0
                && !chapter.semantics.render_inline(node)
                && chapter.children(node).next().is_some_and(|first| {
                    chapter.node(first).is_some_and(|f| {
                        f.role == Role::Text
                            && chapter
                                .text(f.text)
                                .chars()
                                .take_while(|&c| c != '\n')
                                .next()
                                .is_some()
                    })
                }) =>
        {
            Located::Found(node)
        }
        // Opaque subtrees: `Role::Ruby`, tables and lists, never descended.
        Role::Ruby
        | Role::RubyText
        | Role::Table
        | Role::TableHead
        | Role::TableBody
        | Role::TableFoot
        | Role::OrderedList
        | Role::UnorderedList => Located::Remaining(offset),
        // `_`: descend in document order.
        _ => {
            let children: Vec<NodeId> = chapter.children(node).collect();
            for child in children {
                match locate_offset_in_ir(chapter, child, offset) {
                    Located::Found(n) => return Located::Found(n),
                    Located::Remaining(r) => offset = r,
                }
            }
            Located::Remaining(offset)
        }
    }
}

/// Wrap the text run `node` in a fresh anchor span holding it as its only
/// child, in `node`'s place in the sibling chain.
fn wrap_text_run_in_span(chapter: &mut Chapter, node: NodeId) -> NodeId {
    let parent = chapter.node(node).and_then(|n| n.parent);
    let old_next = chapter.node(node).and_then(|n| n.next_sibling);
    let span = chapter.alloc_node(Node::new(Role::Inline));
    if let Some(s) = chapter.node_mut(span) {
        s.parent = parent;
        s.next_sibling = old_next;
        s.first_child = Some(node);
    }
    if let Some(parent) = parent {
        // Relink whichever of `first_child` and the previous sibling points at
        // `node` to `span`.
        let first = chapter.node(parent).and_then(|p| p.first_child);
        if first == Some(node) {
            if let Some(p) = chapter.node_mut(parent) {
                p.first_child = Some(span);
            }
        } else {
            let mut cur = first;
            while let Some(c) = cur {
                let next = chapter.node(c).and_then(|n| n.next_sibling);
                if next == Some(node) {
                    if let Some(prev) = chapter.node_mut(c) {
                        prev.next_sibling = Some(span);
                    }
                    break;
                }
                cur = next;
            }
        }
    }
    if let Some(n) = chapter.node_mut(node) {
        n.parent = Some(span);
        n.next_sibling = None;
    }
    span
}

/// Split the text run `node` at `char_offset` (0 < offset < len) code points:
/// the run keeps the head, a zero-length anchor span and the tail run follow
/// as new siblings. Returns the anchor span.
fn split_text_run(chapter: &mut Chapter, node: NodeId, char_offset: i64) -> NodeId {
    let (range, byte_split) = {
        let n = chapter.node(node).expect("split target exists");
        let text = chapter.text(n.text);
        let byte = text
            .char_indices()
            .nth(char_offset as usize)
            .map(|(b, _)| b)
            .unwrap_or(text.len());
        (n.text, byte as u32)
    };
    let old_next = chapter.node(node).and_then(|n| n.next_sibling);
    let parent = chapter.node(node).and_then(|n| n.parent);

    let span = chapter.alloc_node(Node::new(Role::Inline));
    let tail = chapter.alloc_node(Node::text(crate::model::TextRange::new(
        range.start + byte_split,
        range.len - byte_split,
    )));

    if let Some(n) = chapter.node_mut(node) {
        n.text = crate::model::TextRange::new(range.start, byte_split);
        n.next_sibling = Some(span);
    }
    if let Some(s) = chapter.node_mut(span) {
        s.parent = parent;
        s.next_sibling = Some(tail);
    }
    if let Some(t) = chapter.node_mut(tail) {
        t.parent = parent;
        t.next_sibling = old_next;
    }
    span
}

/// Emit the fields an element states about its place in a structure: a
/// cell's `$148 table_column_span` and `$149 table_row_span`, a table's
/// `$152 column_format`, a list's `$104 list_start_offset`.
pub(super) fn push_structural_fields(fields: &mut Vec<(u64, IonValue)>, elem: &ElementStart) {
    if let Some(n) = elem.column_span.filter(|n| *n > 1) {
        fields.push((sym!(TableColumnSpan), IonValue::Int(n as i64)));
    }
    if let Some(n) = elem.row_span.filter(|n| *n > 1) {
        fields.push((sym!(TableRowSpan), IonValue::Int(n as i64)));
    }
    if let Some(n) = elem.list_start {
        fields.push((sym!(ListStartOffset), IonValue::Int(n as i64)));
    }
    if !elem.column_format.is_empty() {
        let entries = elem
            .column_format
            .iter()
            .map(|entry| {
                let mut entry_fields: Vec<(u64, IonValue)> = entry
                    .fields
                    .iter()
                    .map(|(sym, value)| (*sym, value.to_ion()))
                    .collect();
                if let Some(n) = entry.span.filter(|n| *n > 1) {
                    entry_fields.push((sym!(ColumnSpan), IonValue::Int(n as i64)));
                }
                // An empty `entry_fields` holds its column's place as
                // `{is_empty: false}`.
                if entry_fields.is_empty() {
                    entry_fields.push((sym!(IsEmpty), IonValue::Bool(false)));
                }
                IonValue::Struct(entry_fields)
            })
            .collect();
        fields.push((sym!(ColumnFormat), IonValue::List(entries)));
    }
}

/// Apply semantic attributes to a node, the one dispatcher over
/// `SemanticTarget` → IR.
pub(super) fn apply_semantics_to_node(
    chapter: &mut Chapter,
    node_id: NodeId,
    semantics: &HashMap<SemanticTarget, String>,
) {
    for (target, value) in semantics {
        match target {
            SemanticTarget::Src => chapter.semantics.set_src(node_id, value),
            SemanticTarget::Href => {
                chapter.semantics.set_href(node_id, value);
            }
            SemanticTarget::Alt => chapter.semantics.set_alt(node_id, value),
            SemanticTarget::Id => chapter.semantics.set_id(node_id, value),
            SemanticTarget::EpubType => chapter.semantics.set_epub_type(node_id, value),
        }
    }
}

/// Style every element from its class, and what it states itself, over what it
/// inherits, as KFX lays it out: a property its style leaves out is its container's, down from the axis
/// `document_data` states.
fn resolve_styles(chapter: &mut Chapter, symbols: &SymbolTable, styles: Styles<'_>) {
    let page = chapter.styles.intern(ComputedStyle {
        writing_mode: styles.writing_mode,
        ..ComputedStyle::default()
    });
    let mut resolved: HashMap<(StyleId, Option<String>, Option<String>), StyleId> = HashMap::new();
    let mut stack: Vec<(NodeId, StyleId)> = chapter
        .children(chapter.root())
        .map(|c| (c, page))
        .collect();
    while let Some((id, parent)) = stack.pop() {
        // A text leaf is drawn in its element's style.
        if chapter.node(id).is_none_or(|n| n.role == Role::Text) {
            continue;
        }
        let class = chapter.semantics.class(id).map(str::to_string);
        let own = chapter.semantics.style(id).map(str::to_string);
        let key = (parent, class, own);
        let style = match resolved.get(&key) {
            Some(style) => *style,
            None => {
                let from = chapter.styles.get(parent).cloned().unwrap_or_default();
                let props = key.1.as_deref().and_then(|name| styles.get(name));
                let mut style = kfx_style_to_ir(props.map_or(&[], Vec::as_slice), symbols, &from);
                if let Some(css) = &key.2 {
                    crate::style::apply_inline_style(&mut style, css, &from);
                }
                let style = chapter.styles.intern(style);
                resolved.insert(key.clone(), style);
                style
            }
        };
        // A page container that adds nothing to the page stays unstyled: it
        // is no box.
        if (key.1.is_some() || style != page)
            && let Some(node) = chapter.node_mut(id)
        {
            node.style = style;
        }
        stack.extend(chapter.children(id).map(|c| (c, style)));
    }
}

/// Convert KFX style properties to an IR `ComputedStyle` inside `parent`,
/// through the schema's KFX symbol mappings and inverse transforms.
fn kfx_style_to_ir(
    props: &[(u64, IonValue)],
    symbols: &SymbolTable,
    parent: &ComputedStyle,
) -> ComputedStyle {
    use super::collapse::{NORMAL_LINE_EM, font_size_abs_em, own_line_height_em};
    use crate::formats::kfx::style_schema::{StyleSchema, import_kfx_style};
    use crate::style::Length;

    let schema = StyleSchema::standard();
    let mut style = import_kfx_style(schema, props, crate::style::inherit_from_parent(parent));
    let states = |symbol: u64| get_field(props, symbol).is_some();
    if states(sym!(FontSize)) && matches!(style.font_size, Length::Em(_) | Length::Percent(_)) {
        style.font_size = Length::Em(font_size_abs_em(&style) * font_size_abs_em(parent));
    }
    // The schema reads 1lh as CSS `normal`; a box counts the element's own.
    let own_lh = own_line_height_em(&style, NORMAL_LINE_EM) / NORMAL_LINE_EM;
    for (symbol, length) in [
        (sym!(MarginTop), &mut style.margin_top),
        (sym!(MarginRight), &mut style.margin_right),
        (sym!(MarginBottom), &mut style.margin_bottom),
        (sym!(MarginLeft), &mut style.margin_left),
        (sym!(PaddingTop), &mut style.padding_top),
        (sym!(PaddingRight), &mut style.padding_right),
        (sym!(PaddingBottom), &mut style.padding_bottom),
        (sym!(PaddingLeft), &mut style.padding_left),
    ] {
        let in_lh = get_field(props, symbol)
            .and_then(|v| v.as_struct())
            .and_then(|fields| get_field(fields, sym!(Unit)))
            .and_then(|unit| unit.as_symbol())
            == Some(sym!(Lh));
        if let (true, Length::Em(em)) = (in_lh, &mut *length) {
            *em *= own_lh;
        }
    }
    // `background_image` names an `external_resource` by symbol, which the
    // schema's value transforms leave alone; `style` keeps that name.
    if let Some(name) = get_field(props, sym!(BackgroundImage))
        .and_then(|v| v.as_symbol())
        .and_then(|id| symbols.resolve_opt(id))
    {
        style.background_image = Some(name.to_string());
    }
    let shadows: Vec<(u64, IonValue)> = props
        .iter()
        .filter(|(symbol, _)| [sym!(Shadows), sym!(TextShadows)].contains(symbol))
        .cloned()
        .collect();
    for (name, value) in convert_yj_properties(&shadows, symbols).items {
        crate::style::apply_inline_style(&mut style, &format!("{name}: {value}"), parent);
    }
    style
}

/// Build text nodes with inline spans applied. `symbols` resolves a style
/// symbol id to its name.
fn build_text_with_spans(
    chapter: &mut Chapter,
    parent: NodeId,
    text: &str,
    spans: &[SpanStart],
    symbols: &SymbolTable,
) {
    // `spans` may overlap: links partition the text and never nest, and a mark
    // survives inside one link's range or gap and drops across both.
    let total_chars = text.chars().count();
    // `kept_links`: offset order, event order on ties, skipping one starting
    // inside the previous kept link or running past the text.
    let mut kept_links: Vec<usize> = Vec::new();
    {
        let mut idx: Vec<usize> = (0..spans.len())
            .filter(|&i| {
                spans[i].role == Role::Link && spans[i].offset + spans[i].length <= total_chars
            })
            .collect();
        idx.sort_by_key(|&i| spans[i].offset);
        let mut cursor = 0usize;
        for i in idx {
            if spans[i].offset < cursor {
                continue;
            }
            cursor = spans[i].offset + spans[i].length;
            kept_links.push(i);
        }
    }
    let link_bounds: Vec<(usize, usize)> = kept_links
        .iter()
        .map(|&i| (spans[i].offset, spans[i].offset + spans[i].length))
        .collect();
    let kept_links: std::collections::HashSet<usize> = kept_links.into_iter().collect();
    let fits_segment = |off: usize, end: usize| -> bool {
        // Inside one link's range?
        if link_bounds.iter().any(|&(s, e)| off >= s && end <= e) {
            return true;
        }
        // Inside one inter-link gap?
        let mut gap_start = 0usize;
        for &(s, e) in &link_bounds {
            if off >= gap_start && end <= s {
                return true;
            }
            gap_start = e;
        }
        off >= gap_start && end <= total_chars
    };
    let spans: Vec<&SpanStart> = spans
        .iter()
        .enumerate()
        .filter(|(i, s)| {
            if s.role == Role::Link {
                kept_links.contains(i)
            } else if link_bounds.is_empty() {
                true
            } else {
                s.offset + s.length <= total_chars && fits_segment(s.offset, s.offset + s.length)
            }
        })
        .map(|(_, s)| s)
        .collect();

    // `ruby_bounds` drops a mark starting inside a ruby's range; a mark
    // containing the ruby nests it, and the `<rb>` slices come from the text.
    let ruby_bounds: Vec<(usize, usize)> = spans
        .iter()
        .filter(|s| s.role == Role::Ruby)
        .map(|s| (s.offset, s.length))
        .collect();
    let spans: Vec<&SpanStart> = spans
        .into_iter()
        .filter(|s| {
            !ruby_bounds.iter().any(|&(ro, rl)| {
                let interior = s.offset >= ro && s.offset < ro + rl;
                let is_self = s.role == Role::Ruby && s.offset == ro && s.length == rl;
                let contains_ruby =
                    s.offset == ro && (s.length > rl || s.role == Role::Link && s.length == rl);
                interior && !is_self && !contains_ruby
            })
        })
        .collect();

    // Build a nested span tree: sort by offset, then length DESCENDING
    // (enclosing spans first), which nests containment below; a link ties ahead
    // of an equal-range mark (the mark renders inside the `<a>`).
    let mut sorted_spans: Vec<_> = spans;
    sorted_spans.sort_by(|a, b| {
        a.offset
            .cmp(&b.offset)
            .then_with(|| b.length.cmp(&a.length)) // Larger spans first at same offset
            .then_with(|| (b.role == Role::Link).cmp(&(a.role == Role::Link)))
    });

    let create_span_node =
        |chapter: &mut Chapter, span: &SpanStart| -> NodeId { span_node(chapter, span, symbols) };

    // `span_stack`: (node_id, char_end_offset, ruby annotation) per active
    // span, a `Role::Ruby` span's annotation becoming an `<rt>` when it closes.
    let mut span_stack: Vec<(NodeId, usize, Option<String>)> = vec![(parent, usize::MAX, None)];
    let mut char_pos: usize = 0; // Current position in char offsets

    for span in sorted_spans {
        let span_start = span.offset;
        let span_end = span.offset + span.length;

        // Pop any spans that have ended before this span starts
        while span_stack.len() > 1 {
            let (_, stack_end, _) = span_stack.last().unwrap();
            if *stack_end <= span_start {
                // Add the text remaining in the ended span.
                if char_pos < *stack_end {
                    let byte_start = char_to_byte_offset(text, char_pos);
                    let byte_end = char_to_byte_offset(text, *stack_end);
                    if byte_end > byte_start {
                        let segment = &text[byte_start..byte_end];
                        let range = chapter.append_text(segment);
                        let text_node = chapter.alloc_node(Node::text(range));
                        let (parent_id, _, _) = span_stack.last().unwrap();
                        chapter.append_child(*parent_id, text_node);
                    }
                    char_pos = *stack_end;
                }
                let (closing_node, _, ruby_ann) = span_stack.pop().unwrap();
                if let Some(annotation) = ruby_ann {
                    append_ruby_text(chapter, closing_node, &annotation);
                }
            } else {
                break;
            }
        }

        // Skip a span starting inside a consumed range (a grouped ruby's):
        // malformed nesting.
        if span_start < char_pos {
            continue;
        }

        // Add text between char_pos and span_start to current parent
        if char_pos < span_start {
            let byte_start = char_to_byte_offset(text, char_pos);
            let byte_end = char_to_byte_offset(text, span_start);
            if byte_end > byte_start {
                let before = &text[byte_start..byte_end];
                let range = chapter.append_text(before);
                let text_node = chapter.alloc_node(Node::text(range));
                let (current_parent, _, _) = span_stack.last().unwrap();
                chapter.append_child(*current_parent, text_node);
            }
            char_pos = span_start;
        }

        // Grouped ruby (`ruby_id_list`): one `<ruby>` holding interleaved
        // base-slice / `<rt>` pairs, built whole with nothing nested inside,
        // and the cursor jumps past the event's range.
        if span.role == Role::Ruby && !span.ruby_pairs.is_empty() && span_end > span_start {
            let ruby_node = create_span_node(chapter, span);
            let (current_parent, _, _) = span_stack.last().unwrap();
            chapter.append_child(*current_parent, ruby_node);
            let total_chars = text.chars().count();
            for (sub_off, sub_len, annotation) in &span.ruby_pairs {
                let s = span_start + sub_off;
                let e = s + sub_len;
                if e > total_chars {
                    break;
                }
                let byte_s = char_to_byte_offset(text, s);
                let byte_e = char_to_byte_offset(text, e);
                if byte_e > byte_s {
                    let range = chapter.append_text(&text[byte_s..byte_e]);
                    let text_node = chapter.alloc_node(Node::text(range));
                    chapter.append_child(ruby_node, text_node);
                }
                append_ruby_text(chapter, ruby_node, annotation);
            }
            char_pos = span_end;
            continue;
        }

        // Create this span and push onto stack
        if span_end > span_start {
            let span_node = create_span_node(chapter, span);
            let (current_parent, _, _) = span_stack.last().unwrap();
            chapter.append_child(*current_parent, span_node);
            span_stack.push((span_node, span_end, span.ruby_annotation.clone()));
        }
    }

    // Close all remaining spans and add trailing text
    while let Some((node_id, end_offset, ruby_ann)) = span_stack.pop() {
        let actual_end = end_offset.min(text.chars().count());
        if char_pos < actual_end {
            let byte_start = char_to_byte_offset(text, char_pos);
            let byte_end = char_to_byte_offset(text, actual_end);
            if byte_end > byte_start {
                let segment = &text[byte_start..byte_end];
                let range = chapter.append_text(segment);
                let text_node = chapter.alloc_node(Node::text(range));
                chapter.append_child(node_id, text_node);
            }
            char_pos = actual_end;
        }
        if let Some(annotation) = ruby_ann {
            append_ruby_text(chapter, node_id, &annotation);
        }
    }
}

/// The byte offset of `char_offset` code points into `text`: a style_event
/// counts characters, a `str` slice bytes.
pub(super) fn char_to_byte_offset(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map(|(byte_idx, _)| byte_idx)
        .unwrap_or(text.len())
}

/// Resolve a value that could be either a symbol or string.
fn resolve_symbol_or_string(value: &IonValue, symbols: &SymbolTable) -> Option<String> {
    symbols.text_of_opt(value).map(str::to_string)
}

// High-level API

/// Parse a storyline and build its IR in one step. `anchors` resolves an
/// external link's `anchor_name` → uri, `styles` a `style_name` → its
/// properties, and `anchor_table` stamps ids at anchored `(eid, offset)`.
pub fn parse_storyline_to_ir<F>(
    storyline: &IonValue,
    symbols: &SymbolTable,
    anchors: Option<&HashMap<String, String>>,
    styles: Styles<'_>,
    ruby_index: Option<&HashMap<String, Vec<String>>>,
    anchor_table: Option<&AnchorTable>,
    content_lookup: F,
) -> Chapter
where
    F: FnMut(&str, usize) -> Option<String>,
{
    let tokens = tokenize_storyline(storyline, symbols, anchors, styles.by_name, ruby_index);
    build_ir_from_tokens_anchored(&tokens, symbols, styles, anchor_table, content_lookup)
}
