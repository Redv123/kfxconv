//! Export: `TokenStream` → KFX storyline Ion.

use super::*;

/// The note classification of `elem`, from its `epub:type` or its `NoteRole`,
/// as Kindle Previewer classifies notes. A note body known from its links
/// (`NoteRole::Body`) is `yj.chapternote` when a reference in its own chapter
/// cites it, else `yj.endnote`; neither takes the `position: footer` a
/// `footnote` does. An `epub:type="footnote"` body found by its links is a
/// `footnote` only when a reference marked `noteref` cites it (InDesign marks
/// its references with `role="doc-noteref"` alone).
fn element_note_classification(elem: &ElementStart, ctx: &ExportContext) -> Option<u64> {
    let found_by_links = elem
        .node_id
        .is_some_and(|id| ctx.note_role(id) == Some(NoteRole::Body));
    if let Some(classification) = elem
        .get_semantic(SemanticTarget::EpubType)
        .and_then(note_classification)
    {
        let unmarked_footnote = classification == KfxSymbol::Footnote as u64
            && found_by_links
            && !elem.node_id.is_some_and(|id| ctx.note_cited_by_noteref(id));
        if !unmarked_footnote {
            return Some(classification);
        }
    }
    let node_id = elem.node_id.filter(|_| found_by_links)?;
    Some(if ctx.note_cited_from_own_chapter(node_id) {
        KfxSymbol::YjChapternote as u64
    } else {
        KfxSymbol::YjEndnote as u64
    })
}

/// Write the marker, its position and the indent of a list or an item.
fn push_list_format(elem: &ElementStart, fields: &mut Vec<(u64, IonValue)>) {
    let format = &elem.list_format;
    if let Some(marker) = format.marker {
        fields.push((sym!(ListStyle), IonValue::Symbol(marker as u64)));
    }
    if let Some(position) = format.position {
        fields.push((sym!(ListStylePosition), IonValue::Symbol(position as u64)));
    }
    if let Some(em) = format.indent_em {
        fields.push((
            sym!(ListIndent),
            IonValue::Struct(vec![
                (sym!(Value), IonValue::Decimal(format!("{em}"))),
                (sym!(Unit), IonValue::Symbol(sym!(Em))),
            ]),
        ));
    }
}

/// Push `$615 yj.classification` for a table's caption or a note body, and
/// `$183 position` = `footer` when that classification is `footnote`.
fn push_classification(
    elem: &ElementStart,
    ctx: &ExportContext,
    fields: &mut Vec<(u64, IonValue)>,
) {
    if elem.table_caption {
        let caption = IonValue::Symbol(KfxSymbol::Caption as u64);
        fields.push((sym!(YjClassification), caption));
        return;
    }
    let Some(classification) = element_note_classification(elem, ctx) else {
        return;
    };
    fields.push((sym!(YjClassification), IonValue::Symbol(classification)));
    if classification == KfxSymbol::Footnote as u64 {
        fields.push((sym!(Position), IonValue::Symbol(KfxSymbol::Footer as u64)));
    }
}

/// `yj.first_line_style`: the style of the text's first line.
fn push_first_line(elem: &ElementStart, fields: &mut Vec<(u64, IonValue)>) {
    let Some(style) = elem.first_line_style else {
        return;
    };
    let lines = vec![(sym!(YjNumberOfLines), IonValue::Int(1))];
    fields.push((
        sym!(YjFirstLineStyle),
        IonValue::Struct(vec![
            (sym!(StyleName), IonValue::Symbol(style)),
            (sym!(YjFirstLineStyleType), IonValue::Struct(lines)),
        ]),
    ));
}

/// The KFX note classification for an `epub:type`, the inverse of
/// [`note_epub_type`]: the most specific note kind among its tokens, `None`
/// for tokens naming no note.
pub(super) fn note_classification(epub_type: &str) -> Option<u64> {
    let tokens: Vec<&str> = epub_type.split_whitespace().collect();
    let has = |t: &str| tokens.contains(&t);
    if has("rearnote") {
        Some(KfxSymbol::YjEndnote as u64)
    } else if has("endnote") {
        Some(KfxSymbol::YjChapternote as u64)
    } else if has("sidebar") || has("marginalia") {
        Some(KfxSymbol::YjSidenote as u64)
    } else if has("footnote") {
        Some(KfxSymbol::Footnote as u64)
    } else {
        None
    }
}

/// Convert a `TokenStream` into the KFX Ion a storyline's `content_list`
/// holds: containers as Ion, text into `ctx.text_accumulator`, and each
/// `StartSpan` / `EndSpan` pair as one `style_events` entry.
pub fn tokens_to_ion(tokens: &TokenStream, ctx: &mut ExportContext) -> IonValue {
    let mut stack: Vec<IonBuilder> = vec![IonBuilder::new()];

    // Span stack: (start offset, style_events before it, SpanStart info)
    let mut span_stack: Vec<(usize, usize, SpanStart)> = Vec::new();

    for token in tokens {
        match token {
            KfxToken::StartElement(elem) => {
                // A bordered leaf: a `type: container` around a nested `type:
                // text`; one with block children takes the path below.
                if elem.needs_container_wrapper && !elem.has_block_children {
                    // `outer_fields`: a writing-mode keyed layout and the
                    // semantic and style fields; the inner text holds the content.
                    let mut outer_fields = Vec::new();

                    // `outer_id` is fresh: the source's id goes to the inner
                    // element, holding the text a stored `(eid, offset)` names.
                    let outer_id = ctx.claim_id(None);
                    outer_fields.push((sym!(Id), IonValue::Int(outer_id as i64)));

                    // Record this content ID for position_map
                    ctx.record_content_id(outer_id);

                    // Create chapter-start anchor with first content fragment ID (if pending)
                    ctx.resolve_pending_chapter_anchor(outer_id);

                    // Create fragment-based anchor if this element is a link/TOC target
                    if let Some(node_id) = elem.node_id {
                        let has_id = elem.get_semantic(SemanticTarget::Id).is_some();
                        let is_target = ctx.is_registered_target(node_id);
                        if has_id || is_target {
                            ctx.create_anchor_if_needed(node_id, outer_id, 0);
                        }
                    }

                    // Style reference - outer container gets full style with borders
                    let style_sym = match elem.style_symbol {
                        Some(sym) => sym,
                        None => ctx.cite_default_style(),
                    };
                    outer_fields.push((sym!(Style), IonValue::Symbol(style_sym)));

                    // Type: container (not text), the box borders render on
                    outer_fields.push((sym!(Type), IonValue::Symbol(KfxSymbol::Container as u64)));

                    // Layout: block-progression axis, keyed to the box's own
                    // writing mode (horizontal for 縦書き), computed in
                    // ir_to_tokens; falls back to the document axis.
                    let layout = elem
                        .container_layout
                        .unwrap_or(ctx.container_layout_symbol() as u64);
                    outer_fields.push((sym!(Layout), IonValue::Symbol(layout)));

                    // Add semantic type annotation if the strategy specifies one
                    if let Some(strategy) = schema().export_strategy(elem.role)
                        && let Some(semantic_type) = strategy.semantic_type()
                    {
                        let field_id = ctx.symbols.get_or_intern("yj.semantics.type");
                        let value_id = ctx.symbols.get_or_intern(semantic_type);
                        outer_fields.push((field_id, IonValue::Symbol(value_id)));
                    }

                    // Add heading level if this is a heading
                    if let Role::Heading(level) = elem.role {
                        outer_fields
                            .push((sym!(YjSemanticsHeadingLevel), IonValue::Int(level as i64)));
                        ctx.record_heading_with_id(level, outer_id);
                    }

                    push_list_format(elem, &mut outer_fields);

                    // Add layout_hints
                    let layout_hint = match elem.role {
                        Role::Heading(_) => Some(KfxSymbol::TreatAsTitle),
                        Role::Figure => Some(KfxSymbol::Figure),
                        Role::Caption => Some(KfxSymbol::Caption),
                        _ => {
                            if let Some(epub_type) = elem.get_semantic(SemanticTarget::EpubType) {
                                let has_title_type = epub_type.split_whitespace().any(|t| {
                                    matches!(
                                        t,
                                        "title"
                                            | "fulltitle"
                                            | "subtitle"
                                            | "covertitle"
                                            | "halftitle"
                                    )
                                });
                                let has_caption_type = epub_type
                                    .split_whitespace()
                                    .any(|t| matches!(t, "caption" | "figcaption"));

                                if has_title_type {
                                    Some(KfxSymbol::TreatAsTitle)
                                } else if has_caption_type {
                                    Some(KfxSymbol::Caption)
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        }
                    };

                    if let Some(hint) = layout_hint {
                        outer_fields.push((
                            sym!(LayoutHints),
                            IonValue::List(vec![IonValue::Symbol(hint as u64)]),
                        ));
                    }

                    push_classification(elem, ctx, &mut outer_fields);

                    // Add schema-driven attributes from kfx_attrs
                    for (field_id, value_str) in &elem.kfx_attrs {
                        let is_symbol_field = *field_id == sym!(ResourceName)
                            || *field_id == sym!(LinkTo)
                            || value_str.starts_with('#')
                            || value_str.contains('/');

                        if is_symbol_field {
                            let sym_id = ctx.symbols.get_or_intern(value_str);
                            outer_fields.push((*field_id, IonValue::Symbol(sym_id)));
                        } else {
                            outer_fields.push((*field_id, IonValue::String(value_str.clone())));
                        }
                    }

                    // A cell's spans go on the outer container, the cell box.
                    push_structural_fields(&mut outer_fields, elem);

                    // Push outer container builder
                    stack.push(IonBuilder::with_fields(outer_fields, outer_id));

                    // Create inner text element
                    let mut inner_fields = Vec::new();

                    // `inner_id`: the source's id.
                    let inner_id = ctx.claim_id(elem.source_element);
                    inner_fields.push((sym!(Id), IonValue::Int(inner_id as i64)));

                    // Record inner content ID too
                    ctx.record_content_id(inner_id);

                    // `inner_style`: the default style, no borders.
                    let inner_style = ctx.default_style_within(elem.style_symbol);
                    inner_fields.push((sym!(Style), IonValue::Symbol(inner_style)));

                    // Type: text - inner element holds the actual content
                    inner_fields.push((sym!(Type), IonValue::Symbol(KfxSymbol::Text as u64)));
                    push_first_line(elem, &mut inner_fields);

                    // `inner_builder` carries `outer_id`, the container an anchor
                    // inside it navigates to.
                    let mut inner_builder = IonBuilder::with_fields(inner_fields, inner_id);
                    inner_builder.is_inner_wrapper_text = true;
                    inner_builder.outer_container_id = Some(outer_id);
                    inner_builder.is_chinese = states_chinese(inner_style, ctx);
                    // `inner_builder` takes the word segmentation with the text.
                    inner_builder.word_boundaries = elem.word_boundaries.clone();
                    stack.push(inner_builder);
                } else {
                    // Normal element path
                    let mut fields = Vec::new();

                    // The source's own id where it stated one, else a fresh one
                    // past every source id.
                    let container_id = ctx.claim_id(elem.source_element);
                    fields.push((sym!(Id), IonValue::Int(container_id as i64)));

                    // The content id a position_map entry resolves a nav target through.
                    ctx.record_content_id(container_id);

                    // Create chapter-start anchor with first content fragment ID (if pending)
                    ctx.resolve_pending_chapter_anchor(container_id);

                    // Create a fragment-based anchor at offset 0 for an element
                    // with an id or a registered link/TOC target.
                    if let Some(node_id) = elem.node_id {
                        let has_id = elem.get_semantic(SemanticTarget::Id).is_some();
                        let is_target = ctx.is_registered_target(node_id);
                        if has_id || is_target {
                            ctx.create_anchor_if_needed(node_id, container_id, 0);
                        }
                    }

                    // Style reference - use per-element style if available, else default
                    let style_sym = match elem.style_symbol {
                        Some(sym) => sym,
                        None => ctx.cite_default_style(),
                    };
                    fields.push((sym!(Style), IonValue::Symbol(style_sym)));

                    // `needs_container_wrapper` with block children: `type:
                    // container` and an explicit `layout`, a list keeping its own
                    // type over its `listitem` children.
                    if elem.needs_container_wrapper {
                        let bordered = match elem.role {
                            Role::OrderedList | Role::UnorderedList => schema()
                                .kfx_type_for_role(elem.role)
                                .unwrap_or(KfxSymbol::Container),
                            _ => KfxSymbol::Container,
                        };
                        fields.push((sym!(Type), IonValue::Symbol(bordered as u64)));
                        let layout = elem
                            .container_layout
                            .unwrap_or(ctx.container_layout_symbol() as u64);
                        fields.push((sym!(Layout), IonValue::Symbol(layout)));
                        if elem.render_inline {
                            fields.push((sym!(Render), IonValue::Symbol(KfxSymbol::Inline as u64)));
                        }
                    } else if let Some(kfx_type) = schema().kfx_type_for_role(elem.role) {
                        fields.push((sym!(Type), IonValue::Symbol(kfx_type as u64)));
                    }

                    // Table cells are `$270` containers and require an explicit `layout`.
                    if elem.role == Role::TableCell && !elem.needs_container_wrapper {
                        let layout = elem
                            .container_layout
                            .unwrap_or(ctx.container_layout_symbol() as u64);
                        fields.push((sym!(Layout), IonValue::Symbol(layout)));
                    }

                    // Table elements carry viewer features, selection mode, and
                    // border-collapse flags for Kindle's native table renderer.
                    if elem.table_features {
                        fields.push((
                            sym!(YjTableFeatures),
                            IonValue::List(vec![
                                IonValue::Symbol(sym!(PanZoom)),
                                IonValue::Symbol(sym!(ScaleFit)),
                            ]),
                        ));
                        fields.push((
                            sym!(YjTableSelectionMode),
                            IonValue::Symbol(sym!(YjRegional)),
                        ));
                        if elem.table_border_collapse {
                            fields.push((sym!(TableBorderCollapse), IonValue::Bool(true)));
                            for spacing in [
                                KfxSymbol::BorderSpacingVertical,
                                KfxSymbol::BorderSpacingHorizontal,
                            ] {
                                fields.push((
                                    spacing as u64,
                                    IonValue::Struct(vec![
                                        (sym!(Value), IonValue::Decimal("0".to_string())),
                                        (sym!(Unit), IonValue::Symbol(sym!(Pt))),
                                    ]),
                                ));
                            }
                        }
                    }

                    // Add semantic type annotation if the strategy specifies one
                    // (e.g., BlockQuote → yj.semantics.type: block_quote)
                    if let Some(strategy) = schema().export_strategy(elem.role)
                        && let Some(semantic_type) = strategy.semantic_type()
                    {
                        // `field_id` and `value_id`: local symbols.
                        let field_id = ctx.symbols.get_or_intern("yj.semantics.type");
                        let value_id = ctx.symbols.get_or_intern(semantic_type);
                        fields.push((field_id, IonValue::Symbol(value_id)));
                    }

                    // Add heading level if this is a heading
                    if let Role::Heading(level) = elem.role {
                        fields.push((sym!(YjSemanticsHeadingLevel), IonValue::Int(level as i64)));

                        // Record heading position with the content fragment ID
                        ctx.record_heading_with_id(level, container_id);
                    }

                    push_list_format(elem, &mut fields);

                    // Add layout_hints based on element role and semantics
                    let layout_hint = match elem.role {
                        // Headings (h1-h6) → treat_as_title
                        Role::Heading(_) => Some(KfxSymbol::TreatAsTitle),
                        // <figure> → figure
                        Role::Figure => Some(KfxSymbol::Figure),
                        // <figcaption>/<caption> → caption
                        Role::Caption => Some(KfxSymbol::Caption),
                        _ => {
                            // Check epub:type for additional semantic hints
                            if let Some(epub_type) = elem.get_semantic(SemanticTarget::EpubType) {
                                // Check each epub:type value (space-separated)
                                let has_title_type = epub_type.split_whitespace().any(|t| {
                                    matches!(
                                        t,
                                        "title"
                                            | "fulltitle"
                                            | "subtitle"
                                            | "covertitle"
                                            | "halftitle"
                                    )
                                });
                                let has_caption_type = epub_type
                                    .split_whitespace()
                                    .any(|t| matches!(t, "caption" | "figcaption"));

                                if has_title_type {
                                    Some(KfxSymbol::TreatAsTitle)
                                } else if has_caption_type {
                                    Some(KfxSymbol::Caption)
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        }
                    };

                    if let Some(hint) = layout_hint {
                        fields.push((
                            sym!(LayoutHints),
                            IonValue::List(vec![IonValue::Symbol(hint as u64)]),
                        ));
                    }

                    push_classification(elem, ctx, &mut fields);

                    // Add `kfx_attrs`: Image src→resource_name, Link href→link_to,
                    // and the rest the schema maps.
                    for (field_id, value_str) in &elem.kfx_attrs {
                        // `is_symbol_field`: `ResourceName`, `LinkTo`, and a value
                        // starting `#` or holding `/`; alt text and the rest
                        // stay strings.
                        let is_symbol_field = *field_id == sym!(ResourceName)
                            || *field_id == sym!(LinkTo)
                            || value_str.starts_with('#')
                            || value_str.contains('/');

                        if is_symbol_field {
                            let sym_id = ctx.symbols.get_or_intern(value_str);
                            fields.push((*field_id, IonValue::Symbol(sym_id)));
                        } else {
                            fields.push((*field_id, IonValue::String(value_str.clone())));
                        }
                    }

                    push_structural_fields(&mut fields, elem);
                    push_first_line(elem, &mut fields);
                    if elem.fit_width {
                        fields.push((sym!(FitWidth), IonValue::Bool(true)));
                    }

                    let mut builder = IonBuilder::with_fields(fields, container_id);
                    builder.is_image = elem.role == Role::Image;
                    builder.render_inline = elem.render_inline;
                    builder.is_chinese = states_chinese(style_sym, ctx);
                    builder.word_boundaries = elem.word_boundaries.clone();
                    stack.push(builder);
                }
            }
            KfxToken::EndElement => {
                if let Some(completed) = stack.pop() {
                    let is_inner = completed.is_inner_wrapper_text;
                    let inline_image = completed.is_image;
                    let in_line = completed.render_inline;
                    if let Some(parent) = stack.last_mut() {
                        let built = completed.build(ctx);
                        let spanned = span_stack.last().is_some_and(|(.., s)| takes_a_place(s));
                        if inline_image && (spanned || parent.has_real_text_so_far()) {
                            // `absorb_inline_image` for an image closing inside a
                            // text-bearing element (`（河出<img/>文庫）`) or under
                            // a link or a reading, at its own position in the
                            // parent's `content_list`.
                            parent.absorb_inline_image(built);
                        } else if inline_image && in_line && parent.holds_only_images() {
                            // `inline_leading_images`: earlier images share this one's line.
                            parent.inline_leading_images();
                            parent.absorb_inline_image(built);
                        } else {
                            parent.add_child(built);
                        }
                    }

                    // `is_inner`: the same EndElement closes the outer
                    // container too.
                    if is_inner
                        && let Some(outer_completed) = stack.pop()
                        && let Some(outer_parent) = stack.last_mut()
                    {
                        outer_parent.add_child(outer_completed.build(ctx));
                    }
                }
            }
            KfxToken::Text(text) => {
                // Append text to the current element's accumulated content
                if let Some(current) = stack.last_mut() {
                    current.append_text(text);
                }
            }
            KfxToken::StartSpan(span) => {
                // Push the span onto the stack with current text offset
                if takes_a_place(span)
                    && let Some(current) = stack.last_mut()
                {
                    current.inline_leading_images();
                }
                let current_offset = stack.last().map(|b| b.text_len()).unwrap_or(0);

                // Create anchor for inline elements with IDs or that are link/TOC targets
                if let Some(node_id) = span.node_id
                    && let Some(parent) = stack.last()
                {
                    let has_id = span.get_semantic(SemanticTarget::Id).is_some();
                    let is_target = ctx.is_registered_target(node_id);
                    if has_id || is_target {
                        // Prefer outer_container_id (for wrapped elements) over container_id
                        let target_id = parent.outer_container_id.or(parent.container_id);
                        if let Some(container_id) = target_id {
                            ctx.create_anchor_if_needed(node_id, container_id, current_offset);
                        }
                    }
                }

                let events = stack.last().map_or(0, |b| b.style_events.len());
                span_stack.push((current_offset, events, span.clone()));
            }
            KfxToken::EndSpan => {
                // Pop the span and calculate its length
                if let Some((start_offset, events, mut span_info)) = span_stack.pop() {
                    // Calculate length based on accumulated text in the current element
                    let current_offset = stack.last().map(|b| b.text_len()).unwrap_or(0);
                    let length = current_offset.saturating_sub(start_offset);

                    // Update the span with calculated offset and length
                    span_info.offset = start_offset;
                    span_info.length = length;

                    // Add a non-empty span as a style_event, unless it states
                    // nothing: no style over its block's and no link, note or
                    // ruby (its anchor, if any, was made at its start).
                    if length > 0
                        && (span_info.style_symbol.is_some() || !span_info.kfx_attrs.is_empty())
                        && let Some(current) = stack.last_mut()
                    {
                        current.add_style_event(span_info, events, ctx);
                    }
                }
            }
            KfxToken::Math(element) => {
                if let Some(ion) = math::to_ion(element, ctx)
                    && let Some(current) = stack.last_mut()
                {
                    current.inline_leading_images();
                    current.absorb_inline_element(ion);
                }
            }
            KfxToken::InlineElement(inline) => {
                let id = ctx.claim_id(None);
                ctx.record_content_id(id);
                let (index, _) = ctx.append_text(&inline.text);
                let chars = inline.text.chars().count();
                ctx.record_content_length(id, chars, inline.text.len());

                let mut fields = vec![
                    (sym!(Id), IonValue::Int(id as i64)),
                    (
                        sym!(WordBoundaryList),
                        IonValue::List(vec![IonValue::Int(0), IonValue::Int(chars as i64)]),
                    ),
                ];
                fields.push((sym!(Render), IonValue::Symbol(KfxSymbol::Inline as u64)));
                fields.push((sym!(Style), IonValue::Symbol(inline.style_symbol)));
                fields.push((sym!(Type), IonValue::Symbol(KfxSymbol::Text as u64)));
                fields.push((
                    sym!(Content),
                    IonValue::Struct(vec![
                        (sym!(Name), IonValue::Symbol(ctx.current_content_name)),
                        (sym!(Index), IonValue::Int(index as i64)),
                    ]),
                ));

                if let Some(current) = stack.last_mut() {
                    current.absorb_inline_element(IonValue::Struct(fields));
                }
            }
        }
    }

    // Return the root children as a list (the storyline content_list)
    if let Some(root) = stack.pop() {
        root.build(ctx)
    } else {
        IonValue::List(vec![])
    }
}

/// Whether a span links its run or gives it a reading: its event covers a
/// place in the line, which an image under it takes even alone in its block.
fn takes_a_place(span: &SpanStart) -> bool {
    span.kfx_attrs
        .iter()
        .any(|(id, _)| *id == sym!(LinkTo) || *id == sym!(RubyName))
}

/// True when `value`, a built `content_list` child, is an image element
/// struct (`type: image`).
fn is_image_struct(value: &IonValue) -> bool {
    matches!(value, IonValue::Struct(fields) if fields.iter().any(|(id, val)| {
        *id == sym!(Type)
            && matches!(val, IonValue::Symbol(s) if *s == KfxSymbol::Image as u64)
    }))
}

/// Whether the style named `style` states Chinese, which takes no Japanese
/// word segmentation.
fn states_chinese(style: u64, ctx: &ExportContext) -> bool {
    ctx.style_registry
        .language(style)
        .is_some_and(crate::formats::kfx::metadata::is_chinese)
}

fn valid_word_boundaries(list: &[i64], span: i64, trimmed_span: i64) -> bool {
    if list.is_empty() || !list.len().is_multiple_of(2) || list.iter().any(|&n| n < 0) {
        return false;
    }
    let sum: i64 = list.iter().sum();
    sum == span || sum == trimmed_span
}

pub(super) struct IonBuilder {
    fields: Vec<(u64, IonValue)>,
    children: Vec<IonValue>,
    /// Accumulated text content for this element (concatenated during build)
    pub(super) accumulated_text: String,
    /// Character count of accumulated text (for style event offsets)
    pub(super) accumulated_char_count: usize,
    /// UTF-8 byte count of the real text, for the location stride; an absorbed
    /// inline element takes a character slot and no bytes.
    accumulated_byte_count: usize,
    /// Collected style events for this element (inline spans)
    style_events: Vec<IonValue>,
    /// Container ID for this element (set during StartElement, used for length tracking)
    container_id: Option<u64>,
    /// True if this is an inner text element inside a container wrapper.
    /// EndElement for this builder takes an extra EndElement
    /// to close the outer container.
    is_inner_wrapper_text: bool,
    /// For inner wrapper text elements, the outer container's ID: the one an
    /// anchor inside the wrapped element targets.
    outer_container_id: Option<u64>,
    /// Completed inline-content runs in document order: bare text strings
    /// interleaved with `render: inline` image structs. Non-empty once an
    /// inline image splits the element's text, which `build` emits from.
    inline_runs: Vec<IonValue>,
    /// Positions of `inline_runs` held by nested elements, one apiece, in the
    /// style_event offset space; `build` subtracts them from the recorded
    /// length.
    inline_foreign_chars: usize,
    /// True when this element is a plain (non-wrapped) image — lets
    /// EndElement route it into a text-bearing parent's inline runs.
    is_image: bool,
    /// True for an image set in a line, text or none: EndElement routes it into the parent's runs.
    render_inline: bool,
    /// The source's `$696 word_boundary_list`, carried through from the IR; `build`
    /// re-emits it where it sums to the element's span.
    word_boundaries: Vec<i64>,
    /// True where the element's style states Chinese.
    is_chinese: bool,
}

impl IonBuilder {
    pub(super) fn new() -> Self {
        Self {
            fields: Vec::new(),
            children: Vec::new(),
            accumulated_text: String::new(),
            accumulated_char_count: 0,
            accumulated_byte_count: 0,
            style_events: Vec::new(),
            container_id: None,
            is_inner_wrapper_text: false,
            outer_container_id: None,
            inline_runs: Vec::new(),
            inline_foreign_chars: 0,
            is_image: false,
            render_inline: false,
            word_boundaries: Vec::new(),
            is_chinese: false,
        }
    }

    fn with_fields(fields: Vec<(u64, IonValue)>, container_id: u64) -> Self {
        Self {
            fields,
            children: Vec::new(),
            accumulated_text: String::new(),
            accumulated_char_count: 0,
            accumulated_byte_count: 0,
            style_events: Vec::new(),
            container_id: Some(container_id),
            is_inner_wrapper_text: false,
            outer_container_id: None,
            inline_runs: Vec::new(),
            inline_foreign_chars: 0,
            is_image: false,
            render_inline: false,
            word_boundaries: Vec::new(),
            is_chinese: false,
        }
    }

    fn add_child(&mut self, child: IonValue) {
        self.children.push(child);
    }

    /// Append text to this element's accumulated content, returning the
    /// character offset (not byte) where it starts.
    pub(super) fn append_text(&mut self, text: &str) -> usize {
        // `inline_leading_images`: image-only children before this text join its line.
        self.inline_leading_images();
        let offset = self.accumulated_char_count;
        self.accumulated_text.push_str(text);
        self.accumulated_char_count += text.chars().count();
        self.accumulated_byte_count += text.len();
        offset
    }

    /// True when the element carries inline content, which interleaves an
    /// in-run image in place of appending it as a block child.
    fn has_real_text_so_far(&self) -> bool {
        !self.inline_runs.is_empty() || !self.accumulated_text.is_empty()
    }

    /// True when every one of `children` is an image, or `children` is empty.
    fn holds_only_images(&self) -> bool {
        self.children.iter().all(is_image_struct)
    }

    /// Move image-only children into the inline interleave, in place.
    fn inline_leading_images(&mut self) {
        if !self.children.is_empty() && self.holds_only_images() {
            let migrated: Vec<IonValue> = self.children.drain(..).collect();
            for img in migrated {
                self.absorb_inline_image(img);
            }
        }
    }

    /// Absorb a nested element into the inline interleave: flush the pending text
    /// as a bare `content_list` string and append the element, one character
    /// position of the parent's style-event offset space.
    fn absorb_inline_element(&mut self, element: IonValue) {
        if !self.accumulated_text.is_empty() {
            let run = std::mem::take(&mut self.accumulated_text);
            self.inline_runs.push(IonValue::String(run));
        }
        self.inline_runs.push(element);
        self.inline_foreign_chars += 1;
        self.accumulated_char_count += 1;
    }

    /// Absorb an image struct into the inline interleave, stamping
    /// `render: inline` on a struct without one.
    fn absorb_inline_image(&mut self, mut image: IonValue) {
        if let IonValue::Struct(ref mut fields) = image
            && !fields.iter().any(|(id, _)| *id == sym!(Render))
        {
            fields.push((sym!(Render), IonValue::Symbol(KfxSymbol::Inline as u64)));
        }
        self.absorb_inline_element(image);
    }

    /// Get the accumulated text length in characters (not bytes).
    pub(super) fn text_len(&self) -> usize {
        self.accumulated_char_count
    }

    /// Add an inline span to this element, converting a `SpanStart` into the
    /// style_event struct `{ offset, length, style [, link_to] }`, at `index`
    /// among the element's: ahead of the events inside it.
    fn add_style_event(&mut self, span: SpanStart, index: usize, ctx: &mut ExportContext) {
        let mut event_fields = Vec::new();

        // Offset and length (required)
        event_fields.push((sym!(Offset), IonValue::Int(span.offset as i64)));
        event_fields.push((sym!(Length), IonValue::Int(span.length as i64)));

        // Style reference (required for rendering)
        if let Some(style_sym) = span.style_symbol {
            event_fields.push((sym!(Style), IonValue::Symbol(style_sym)));
        } else {
            // Use default style if no specific style
            let default_style = ctx.cite_default_style();
            event_fields.push((sym!(Style), IonValue::Symbol(default_style)));
        }

        // Add span-specific attributes (e.g., link_to for links, yj.display for noterefs)
        for (field_id, value_str) in &span.kfx_attrs {
            if *field_id == sym!(LinkTo) {
                // LinkTo is always a symbol reference (anchor symbol)
                let sym_id = ctx.symbols.get_or_intern(value_str);
                event_fields.push((*field_id, IonValue::Symbol(sym_id)));
            } else if *field_id == sym!(YjDisplay) {
                // YjDisplay value is a symbol ID (e.g., YjNote = 617)
                if let Ok(sym_id) = value_str.parse::<u64>() {
                    event_fields.push((*field_id, IonValue::Symbol(sym_id)));
                }
            } else if *field_id == sym!(RubyName) {
                // RubyName is a symbol reference to a ruby_content fragment kfx_id
                let sym_id = ctx.symbols.get_or_intern(value_str);
                event_fields.push((*field_id, IonValue::Symbol(sym_id)));
            } else if *field_id == sym!(RubyId) {
                // RubyId is a 1-indexed integer entry within the fragment
                if let Ok(n) = value_str.parse::<i64>() {
                    event_fields.push((*field_id, IonValue::Int(n)));
                }
            } else {
                event_fields.push((*field_id, IonValue::String(value_str.clone())));
            }
        }

        let index = index.min(self.style_events.len());
        self.style_events
            .insert(index, IonValue::Struct(event_fields));
    }

    /// Finalize and build the Ion struct, creating content reference if text was accumulated.
    fn build(mut self, ctx: &mut ExportContext) -> IonValue {
        // An element builder (with `fields`) builds a struct; the root, a list.
        if !self.fields.is_empty() {
            // Record the content's length in characters, less
            // `inline_foreign_chars`: the slots inline elements fill under
            // their own eids.
            if let Some(container_id) = self.container_id {
                ctx.record_content_length(
                    container_id,
                    self.accumulated_char_count - self.inline_foreign_chars,
                    self.accumulated_byte_count,
                );
            }

            // Re-emit the source's word segmentation where it matches the span
            // (or the span excluding trailing newlines and trailing inline
            // elements); otherwise, for Japanese content, derive IPADIC word
            // boundaries. A Chinese element states none, as in a Chinese book.
            let span = self.accumulated_char_count as i64;
            let mut trailing_skipped: i64 = 0;
            let trailing_runs = self
                .inline_runs
                .iter()
                .map(|v| match v {
                    IonValue::String(s) => Some(s.as_str()),
                    _ => None,
                })
                .chain(
                    (!self.accumulated_text.is_empty())
                        .then_some(Some(self.accumulated_text.as_str())),
                );
            for run in trailing_runs.rev() {
                match run {
                    Some(text) => {
                        let trimmed = text.trim_end_matches(['\n', '\r']);
                        trailing_skipped += text[trimmed.len()..].chars().count() as i64;
                        if !trimmed.is_empty() {
                            break;
                        }
                    }
                    None => trailing_skipped += 1,
                }
            }
            let trimmed_span = span - trailing_skipped;

            let boundaries = if valid_word_boundaries(&self.word_boundaries, span, trimmed_span) {
                Some(std::mem::take(&mut self.word_boundaries))
            } else {
                #[cfg(feature = "ja-segment")]
                {
                    if crate::text::ja_segment::is_japanese_lang(&ctx.survey.content_language)
                        && !self.is_chinese
                        && (!self.accumulated_text.is_empty() || !self.inline_runs.is_empty())
                    {
                        let generated = if self.inline_runs.is_empty() {
                            crate::text::ja_segment::word_boundaries(&self.accumulated_text)
                        } else {
                            let runs = self
                                .inline_runs
                                .iter()
                                .map(|v| match v {
                                    IonValue::String(s) => Some(s.as_str()),
                                    _ => None,
                                })
                                .chain(
                                    (!self.accumulated_text.is_empty())
                                        .then_some(Some(self.accumulated_text.as_str())),
                                );
                            crate::text::ja_segment::word_boundaries_for_runs(runs)
                        };
                        valid_word_boundaries(&generated, span, trimmed_span).then_some(generated)
                    } else {
                        None
                    }
                }
                #[cfg(not(feature = "ja-segment"))]
                {
                    None
                }
            };
            if let Some(list) = boundaries {
                self.fields.push((
                    sym!(WordBoundaryList),
                    IonValue::List(list.into_iter().map(IonValue::Int).collect()),
                ));
            }

            if !self.inline_runs.is_empty() {
                // Interleave shape (in-run images): bare strings and
                // `render: inline` image structs mixed in `content_list`, no
                // content entity, each image one character of offset space.
                if !self.accumulated_text.is_empty() {
                    self.inline_runs
                        .push(IonValue::String(std::mem::take(&mut self.accumulated_text)));
                }
                if !self.style_events.is_empty() {
                    self.fields
                        .push((sym!(StyleEvents), IonValue::List(self.style_events)));
                }
                let mut list = std::mem::take(&mut self.inline_runs);
                // Append stray block children after the runs.
                list.append(&mut self.children);
                self.fields.push((sym!(ContentList), IonValue::List(list)));
                return IonValue::Struct(self.fields);
            }

            let has_real_text = !self.accumulated_text.is_empty();

            // §7.4 — `content` or `content_list`, never both: text beside
            // block children goes in as a bare string ahead of them.
            if has_real_text && !self.children.is_empty() {
                if !self.style_events.is_empty() {
                    self.fields
                        .push((sym!(StyleEvents), IonValue::List(self.style_events)));
                }
                let mut list = vec![IonValue::String(std::mem::take(&mut self.accumulated_text))];
                list.append(&mut self.children);
                self.fields.push((sym!(ContentList), IonValue::List(list)));
                return IonValue::Struct(self.fields);
            }

            if has_real_text {
                let (content_idx, _offset) = ctx.append_text(&self.accumulated_text);
                let content_ref = IonValue::Struct(vec![
                    (sym!(Name), IonValue::Symbol(ctx.current_content_name)),
                    (sym!(Index), IonValue::Int(content_idx as i64)),
                ]);
                self.fields.push((sym!(Content), content_ref));
            }

            // `style_events` go in beside real text, the content their offsets
            // index.
            if !self.style_events.is_empty() && has_real_text {
                self.fields
                    .push((sym!(StyleEvents), IonValue::List(self.style_events)));
            }

            // Add nested children as content_list if present
            if !self.children.is_empty() {
                self.fields
                    .push((sym!(ContentList), IonValue::List(self.children)));
            }

            IonValue::Struct(self.fields)
        } else {
            // Root level: return the children as the storyline content_list.
            // An empty chapter must still yield an empty list — a null
            // content_list is rejected by KFX consumers.
            IonValue::List(self.children)
        }
    }
}
