//! Export: IR → `TokenStream`.

use super::*;
use crate::model::Generated;

/// True for a `style` whose borders, background or shadow take a `type: container`
/// around a nested `type: text`, the shape a bordered block draws its border
/// in and Kindle Previewer paints a block's `fill_color` on.
pub(super) fn needs_container_wrapper(style: &ComputedStyle) -> bool {
    let shadowed = |s: &crate::style::Shadow| s.color.is_none_or(|c| c.a != 0);
    if style.background_color.is_some_and(|c| c.a != 0) || style.box_shadow.iter().any(shadowed) {
        return true;
    }
    let has_top = style.border_style_top.draws()
        && !matches!(style.border_width_top, Length::Auto | Length::Px(0.0));
    let has_bottom = style.border_style_bottom.draws()
        && !matches!(style.border_width_bottom, Length::Auto | Length::Px(0.0));
    let has_left = style.border_style_left.draws()
        && !matches!(style.border_width_left, Length::Auto | Length::Px(0.0));
    let has_right = style.border_style_right.draws()
        && !matches!(style.border_width_right, Length::Auto | Length::Px(0.0));
    has_top || has_bottom || has_left || has_right
}

/// The strut and the content of a block that centres its content on the page:
/// two inline-blocks set `vertical-align: middle`, the strut empty, as long
/// as the page across the lines, and written along the other axis. Store KFX
/// keep the pair as `render: inline` containers. An HTML strut is a `<span>`,
/// in a block of its own beside the content.
fn page_centring(chapter: &Chapter, block: NodeId) -> Option<(NodeId, NodeId)> {
    use crate::style::{Display, VerticalAlign, WritingMode};
    let style_of = |id: NodeId| chapter.styles.get(chapter.node(id)?.style);
    let mut children = chapter.children(block);
    let (first, content) = (children.next()?, children.next()?);
    if children.next().is_some() {
        return None;
    }
    let mut inside = chapter.children(first);
    let strut = match (inside.next(), inside.next()) {
        (None, _) => first,
        (Some(only), None)
            if chapter.children(only).next().is_none() && chapter.semantics.id(first).is_none() =>
        {
            only
        }
        _ => return None,
    };
    let empty = |id| {
        chapter
            .node(id)
            .is_some_and(|n| matches!(n.role, Role::Inline | Role::Container) && n.text.is_empty())
    };
    let (strut_style, content_style) = (style_of(strut)?, style_of(content)?);
    let centred = |s: &ComputedStyle| {
        s.display == Display::InlineBlock && s.vertical_align == VerticalAlign::Middle
    };
    let across = |mode| mode == WritingMode::HorizontalTb;
    let length = if across(content_style.writing_mode) {
        strut_style.height
    } else {
        strut_style.width
    };
    let holds_blocks = chapter.children(content).next().is_some()
        && chapter.children(content).all(|c| {
            chapter
                .node(c)
                .is_some_and(|n| !is_inline_like_role(n.role))
        });
    (empty(first)
        && empty(strut)
        && centred(strut_style)
        && centred(content_style)
        && length == Length::Percent(100.0)
        && across(strut_style.writing_mode) != across(content_style.writing_mode)
        && chapter.node(content)?.role == Role::Container
        && holds_blocks)
        .then_some((strut, content))
}

/// Make `elem` a `render: inline` container.
fn set_in_line(elem: &mut ElementStart, layout: KfxSymbol) {
    elem.render_inline = true;
    elem.needs_container_wrapper = true;
    elem.has_block_children = true;
    elem.container_layout = Some(layout as u64);
}

/// The `layout` of a container written along `mode`: its children's
/// block-progression axis, `horizontal` for vertical text (縦書き).
fn container_layout(mode: crate::style::WritingMode) -> KfxSymbol {
    use crate::style::WritingMode;
    match mode {
        WritingMode::VerticalRl | WritingMode::VerticalLr => KfxSymbol::Horizontal,
        WritingMode::HorizontalTb => KfxSymbol::Vertical,
    }
}

/// Whether text carrying `style` sets vertically, the axis tate-chu-yoko
/// combines in.
fn sets_vertically(chapter: &Chapter, style: crate::style::StyleId, ctx: &ExportContext) -> bool {
    let authored = chapter
        .styles
        .get(style)
        .map(|s| s.writing_mode)
        .unwrap_or_default();
    matches!(
        ctx.rendered_writing_mode(authored),
        crate::style::WritingMode::VerticalRl | crate::style::WritingMode::VerticalLr
    )
}

/// True for a tate-chu-yoko candidate: `text` of one or two ASCII letters or
/// digits, at least one a digit (`12`, `A1`, `4K`), never `1999` or `OK`.
pub(super) fn is_tatechuyoko_run(text: &str) -> bool {
    matches!(text.len(), 1 | 2)
        && text.bytes().all(|b| b.is_ascii_alphanumeric())
        && text.bytes().any(|b| b.is_ascii_digit())
}

/// Emit a plain (non-tate-chu-yoko) vertical text slice. In Traditional Chinese
/// (`zh-tw`) vertical text, Kindle's line breaker allows breaking before
/// `U+2026` (`…`), stranding `……` at the start of the next line. Wrapping the
/// preceding non-opening, non-whitespace character together with the `…+` run
/// in a native KFX `nobreak: true` (`$45`) inline `style_event` keeps them
/// together without inserting any extra characters.
fn emit_vertical_plain_slice(text: &str, ctx: &mut ExportContext, stream: &mut TokenStream) {
    if ctx.survey.content_language != "zh-tw" || !text.contains('\u{2026}') {
        stream.push(KfxToken::Text(text.to_string()));
        return;
    }

    let mut emitted_to = 0usize;
    let mut prev: Option<(usize, char)> = None;
    let mut iter = text.char_indices().peekable();
    while let Some((at, ch)) = iter.next() {
        if ch == '\u{2026}' {
            // Advance across the whole contiguous `…+` run.
            let mut run_end = at + ch.len_utf8();
            while let Some(&(next_at, next_ch)) = iter.peek() {
                if next_ch == '\u{2026}' {
                    run_end = next_at + next_ch.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
            if let Some((prev_at, p)) = prev
                && prev_at >= emitted_to
                && !p.is_whitespace()
                && !matches!(
                    p,
                    '「' | '『'
                        | '（'
                        | '［'
                        | '｛'
                        | '〈'
                        | '《'
                        | '【'
                        | '〔'
                        | '〖'
                        | '〘'
                        | '〚'
                        | '('
                        | '['
                )
            {
                if emitted_to < prev_at {
                    stream.push(KfxToken::Text(text[emitted_to..prev_at].to_string()));
                }
                let mut span = SpanStart::new(Role::Inline, 0, 0);
                span.style_symbol = Some(ctx.register_nobreak_style());
                stream.push(KfxToken::StartSpan(span));
                stream.push(KfxToken::Text(text[prev_at..run_end].to_string()));
                stream.push(KfxToken::EndSpan);
                emitted_to = run_end;
            }
            prev = Some((at, ch));
        } else {
            prev = Some((at, ch));
        }
    }
    if emitted_to < text.len() {
        stream.push(KfxToken::Text(text[emitted_to..].to_string()));
    }
}

/// The characters set on the line right before and after the text of `leaf`,
/// whatever inline elements they are in. An image is no character, nor is a
/// run set as one glyph.
fn text_beside(chapter: &Chapter, leaf: NodeId) -> (Option<char>, Option<char>) {
    /// The character at one end of `id`; the outer `None` where it sets nothing.
    fn edge(chapter: &Chapter, id: NodeId, last: bool) -> Option<Option<char>> {
        let node = chapter.node(id)?;
        match node.role {
            Role::RubyText => return None,
            Role::Break => return Some(None),
            role if !is_inline_like_role(role) => return Some(None),
            _ => {}
        }
        let one_glyph = chapter
            .styles
            .get(node.style)
            .is_some_and(|s| s.text_combine_upright == crate::style::TextCombineUpright::All);
        if one_glyph {
            return Some(None);
        }
        if node.role == Role::Math {
            return Some(None);
        }
        if node.role == Role::Text {
            let mut chars = chapter.text(node.text).chars();
            let c = if last {
                chars.next_back()
            } else {
                chars.next()
            };
            return c.map(Some);
        }
        let mut kids: Vec<NodeId> = chapter.children(id).collect();
        if last {
            kids.reverse();
        }
        kids.into_iter().find_map(|k| edge(chapter, k, last))
    }
    let beside = |before: bool| {
        let mut at = leaf;
        loop {
            let parent = chapter.node(at)?.parent?;
            let mut kids: Vec<NodeId> = chapter.children(parent).collect();
            if before {
                kids.reverse();
            }
            let found = kids
                .into_iter()
                .skip_while(|&k| k != at)
                .skip(1)
                .find_map(|k| edge(chapter, k, before));
            if let Some(c) = found {
                return c;
            }
            if !is_inline_like_role(chapter.node(parent)?.role) {
                return None;
            }
            at = parent;
        }
    };
    let text = chapter.node(leaf).map_or("", |n| chapter.text(n.text));
    // Only a run at an end of the text can touch what is beside it.
    let at_end = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    (
        at_end(text.chars().next()).then(|| beside(true)).flatten(),
        at_end(text.chars().next_back())
            .then(|| beside(false))
            .flatten(),
    )
}

/// Emit a vertically set text run, each tate-chu-yoko (縦中横) candidate inside it
/// as its own inline element carrying the combine style
/// [`ExportContext::register_tatechuyoko_style`] registers.
///
/// `beside` holds the characters set before and after `text`.
pub(super) fn emit_text_with_tatechuyoko(
    text: &str,
    beside: (Option<char>, Option<char>),
    ctx: &mut ExportContext,
    stream: &mut TokenStream,
) {
    let bytes = text.as_bytes();
    let mut plain_from = 0;
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_alphanumeric() {
            at += 1;
            continue;
        }
        let mut end = at;
        while end < bytes.len() && bytes[end].is_ascii_alphanumeric() {
            end += 1;
        }
        // A run touching other ASCII text (`?s=46`, `v1.2`, `1/2`) belongs to
        // that Latin run, which the line lays sideways as a whole.
        let touches_latin = |c: Option<char>| c.is_some_and(|c| c.is_ascii_graphic());
        let before = text[..at].chars().next_back().or(beside.0);
        let after = text[end..].chars().next().or(beside.1);
        let isolated = !touches_latin(before) && !touches_latin(after);
        if isolated && is_tatechuyoko_run(&text[at..end]) {
            if plain_from < at {
                emit_vertical_plain_slice(&text[plain_from..at], ctx, stream);
            }
            stream.push(KfxToken::InlineElement(InlineElement {
                text: text[at..end].to_string(),
                style_symbol: ctx.register_tatechuyoko_style(),
            }));
            plain_from = end;
        }
        at = end;
    }
    if plain_from < bytes.len() {
        emit_vertical_plain_slice(&text[plain_from..], ctx, stream);
    }
}

/// True for a role that flattens into its parent's inline text run with no
/// KFX structure of its own: `Text` and `Break` become characters, `Link`,
/// `Inline` and `Ruby` become style_events, and `Math` a character's place.
pub(super) fn is_inline_like_role(role: Role) -> bool {
    matches!(
        role,
        Role::Text
            | Role::Inline
            | Role::Link
            | Role::Ruby
            | Role::RubyText
            | Role::Break
            | Role::Math
    )
}

/// The axis `chapter` is written along: the computed writing mode of its
/// outermost styled box.
fn chapter_axis(chapter: &Chapter) -> Option<crate::style::WritingMode> {
    use crate::style::StyleId;
    let node = chapter.iter_dfs().find(|id| {
        chapter
            .node(*id)
            .is_some_and(|n| n.style != StyleId::DEFAULT)
    })?;
    let style = chapter.styles.get(chapter.node(node)?.style)?;
    Some(style.writing_mode)
}

/// The axis the page of `chapter` states: the chapter's own, where the book is
/// set along another.
pub fn page_writing_mode(
    chapter: &Chapter,
    ctx: &ExportContext,
) -> Option<crate::style::WritingMode> {
    chapter_axis(chapter).filter(|axis| {
        *axis != ctx.ir_document_writing_mode() && *axis != ctx.ir_style_baseline_writing_mode()
    })
}

/// Convert an IR chapter to a `TokenStream`, the first stage of export.
pub fn ir_to_tokens(chapter: &Chapter, ctx: &mut ExportContext) -> TokenStream {
    let sch = schema();
    let mut stream = TokenStream::new();
    let chapter = &*super::page_box::settle_page_box(chapter, ctx);

    (ctx.chapter_root_text_align, ctx.chapter_root_direction) = chapter
        .node(chapter.root())
        .and_then(|root| chapter.styles.get(root.style))
        .map(|s| (s.text_align, s.direction))
        .unwrap_or_default();
    ctx.page_writing_mode = page_writing_mode(chapter, ctx);

    let adjust = crate::formats::kfx::collapse::compute_margin_collapse(
        chapter,
        ctx.ir_style_baseline_writing_mode(),
        ctx.ir_document_writing_mode(),
        ctx.survey.normal_line_em,
    );

    walk_node_for_export(
        chapter,
        chapter.root(),
        crate::style::StyleId::DEFAULT,
        &adjust,
        sch,
        ctx,
        &mut stream,
    );
    // The page's own style is built next, against the document's axis.
    ctx.page_writing_mode = None;
    stream
}

/// Walk a node and emit tokens for export, taking every attribute through
/// the schema. `Link` and `Inline` emit `StartSpan` / `EndSpan`, which
/// become style_events.
fn walk_node_for_export(
    chapter: &Chapter,
    node_id: NodeId,
    parent_style: crate::style::StyleId,
    adjust: &crate::formats::kfx::collapse::MarginAdjustMap,
    sch: &crate::formats::kfx::schema::KfxSchema,
    ctx: &mut ExportContext,
    stream: &mut TokenStream,
) {
    let node = match chapter.node(node_id) {
        Some(n) => n,
        None => return,
    };
    // An empty paragraph, or one whose blank lines became the next's margin.
    if adjust.get(&node_id).is_some_and(|a| a.dropped) {
        return;
    }

    // Root node: walk children, wrapping each loose inline child in a
    // synthetic Paragraph; the root `IonBuilder` drops bare text.
    if node.role == Role::Root {
        for child_id in chapter.children(node_id) {
            let Some(child) = chapter.node(child_id) else {
                continue;
            };
            if matches!(
                child.role,
                Role::Text | Role::Break | Role::Inline | Role::Link | Role::Ruby | Role::Math
            ) {
                // Wrap in a synthetic Paragraph, the element holding the run's
                // style_events.
                let mut wrapper = ElementStart::new(Role::Paragraph);
                wrapper.style_symbol =
                    Some(ctx.default_body_text_style(node.style, &chapter.styles));
                stream.push(KfxToken::start_element(wrapper));
                walk_node_for_export(
                    chapter,
                    child_id,
                    crate::style::StyleId::DEFAULT,
                    adjust,
                    sch,
                    ctx,
                    stream,
                );
                stream.push(KfxToken::EndElement);
            } else {
                walk_node_for_export(chapter, child_id, parent_style, adjust, sch, ctx, stream);
            }
        }
        return;
    }

    // Text nodes: emit just the text, not a container
    if node.role == Role::Text {
        if !node.text.is_empty() {
            let text = &*exported_text(chapter, node_id);
            if !text.is_empty() {
                let style = node
                    .parent
                    .and_then(|p| chapter.node(p))
                    .map_or(crate::style::StyleId::DEFAULT, |p| p.style);
                if sets_vertically(chapter, style, ctx) {
                    emit_text_with_tatechuyoko(text, text_beside(chapter, node_id), ctx, stream);
                } else {
                    stream.push(KfxToken::Text(text.to_string()));
                }
            }
        }
        return;
    }

    // Break nodes: emit a newline character
    if node.role == Role::Break {
        stream.push(KfxToken::Text("\n".to_string()));
        return;
    }

    // Inline elements (Link, Inline, Ruby, Math): `emit_inline_content_flat`, each
    // style_event carrying its ancestors' state.
    if matches!(
        node.role,
        Role::Link | Role::Inline | Role::Ruby | Role::Math
    ) {
        emit_inline_content_flat(chapter, node_id, parent_style, adjust, sch, ctx, stream);
        return;
    }

    // `Role::RubyText` belongs to its parent `Role::Ruby`, read there during
    // flattening; outside a `<ruby>` it is dropped.
    if node.role == Role::RubyText {
        return;
    }

    // Build element start with semantics
    // A list with no markers is so many plain blocks.
    let markerless = list_format::is_markerless(chapter, node_id);
    let role = if markerless {
        Role::Container
    } else {
        node.role
    };
    let mut elem = ElementStart::new(role);
    elem.node_id = Some(node_id);
    // The id the source gave this element, handed back out by `claim_id`.
    elem.source_element = chapter.semantics.source_element(node_id);
    // Carry the source's word segmentation back out; `IonBuilder::build`
    // re-emits it where it sums to the element's span.
    if let Some(boundaries) = chapter.semantics.word_boundaries(node_id) {
        elem.word_boundaries = boundaries.to_vec();
    }

    let node_adjust = adjust.get(&node_id).copied().unwrap_or_default();
    let styled =
        block_style::style_block(chapter, node_id, markerless, parent_style, node_adjust, ctx);
    elem.style_symbol = styled.symbol;
    elem.render_inline = styled.render_inline;
    elem.fit_width = chapter.semantics.fit_width(node_id);

    // `needs_container_wrapper`: a bordered element other than `Role::Rule`,
    // `Role::Image`, or a table or part of one, which keeps its own type and
    // draws its border itself.
    elem.needs_container_wrapper = !matches!(
        node.role,
        Role::Rule
            | Role::Image
            | Role::Table
            | Role::TableHead
            | Role::TableBody
            | Role::TableFoot
            | Role::TableRow
            | Role::TableCell
    ) && chapter
        .styles
        .get(node.style)
        .map(needs_container_wrapper)
        .unwrap_or(false);

    // Whether this element has block-level children: a bordered `<div>` of `<p>`
    // lines becomes one bordered `type: container`; a bordered leaf `<p>` keeps
    // the inner-text wrapper.
    elem.has_block_children = chapter.children(node_id).any(|c| {
        chapter
            .node(c)
            .is_some_and(|n| !is_inline_like_role(n.role))
    });

    if !elem.has_block_children
        && let Some(line) = chapter.semantics.first_line(node_id)
        && !ctx.inline_style_adds_nothing(line, node.style, &chapter.styles)
    {
        elem.first_line_style = Some(ctx.register_run_style(
            RunStyle {
                style: line,
                parent: node.style,
                ..Default::default()
            },
            &chapter.styles,
        ));
    }

    // A `type: container` states a `layout`, keyed to the box's own resolved
    // writing mode.
    let layout = container_layout(
        chapter
            .styles
            .get(node.style)
            .map(|s| ctx.rendered_writing_mode(s.writing_mode))
            .unwrap_or_else(|| ctx.ir_document_writing_mode()),
    );
    if elem.needs_container_wrapper || node.role == Role::TableCell {
        elem.container_layout = Some(layout as u64);
    }
    if node
        .parent
        .and_then(|p| page_centring(chapter, p))
        .is_some_and(|(_, content)| content == node_id)
    {
        set_in_line(&mut elem, layout);
    }

    // Attribute export through the schema
    let export_ctx = crate::formats::kfx::transforms::ExportContext {
        spine_map: None,
        resource_registry: Some(&ctx.resource_registry),
    };
    let mut kfx_attrs = sch.export_attributes(
        role,
        |target| match target {
            SemanticTarget::Href => chapter.semantics.href(node_id).map(|s| s.to_string()),
            SemanticTarget::Src => chapter.semantics.src(node_id).map(|s| s.to_string()),
            SemanticTarget::Alt => chapter.semantics.alt(node_id).map(|s| s.to_string()),
            SemanticTarget::Id => chapter.semantics.id(node_id).map(|s| s.to_string()),
            SemanticTarget::EpubType => chapter.semantics.epub_type(node_id).map(|s| s.to_string()),
        },
        &export_ctx,
    );

    // A `link_to` carries the anchor symbol its href reaches; an href that
    // reaches nothing carries no link.
    kfx_attrs.retain_mut(|(field_id, value)| {
        if *field_id != sym!(LinkTo) {
            return true;
        }
        match ctx.anchor_registry.link_symbol(value) {
            Some(symbol) => {
                *value = symbol;
                true
            }
            None => false,
        }
    });

    // Store the transformed KFX attributes for tokens_to_ion
    elem.kfx_attrs = kfx_attrs;

    // The element's own semantic map, beside the KFX attributes above.
    if let Some(href) = chapter.semantics.href(node_id) {
        elem.set_semantic(SemanticTarget::Href, href.to_string());
    }
    if let Some(src) = chapter.semantics.src(node_id) {
        elem.set_semantic(SemanticTarget::Src, src.to_string());
        // Intern any referenced resources.
        ctx.resource_registry.register(src, &mut ctx.symbols);
    }
    if let Some(alt) = chapter.semantics.alt(node_id) {
        elem.set_semantic(SemanticTarget::Alt, alt.to_string());
    }
    if let Some(id) = chapter.semantics.id(node_id) {
        elem.set_semantic(SemanticTarget::Id, id.to_string());
    }
    if let Some(epub_type) = chapter.semantics.epub_type(node_id) {
        elem.set_semantic(SemanticTarget::EpubType, epub_type.to_string());
    }

    elem.table_caption = node.role == Role::Caption
        && node
            .parent
            .and_then(|p| chapter.node(p))
            .is_some_and(|p| p.role == Role::Table);

    // A `Role::Table` carries viewer features, border collapsing, and its
    // column widths as `column_format`: the `<col>`s', else its cells', else
    // text-volume heuristic widths when none are authored.
    if node.role == Role::Table {
        ctx.has_tables = true;
        elem.table_features = true;
        elem.table_border_collapse = chapter
            .styles
            .get(node.style)
            .is_some_and(|s| s.border_collapse == crate::style::BorderCollapse::Collapse);
        elem.column_format = collect_column_format(chapter, node_id, ctx);
        if elem.column_format.iter().all(|c| c.fields.is_empty())
            && let Some(widths) = cell_column_widths(chapter, node_id)
        {
            elem.column_format = widths
                .into_iter()
                .map(|w| ColumnFormat {
                    fields: w
                        .map(|w| {
                            (
                                KfxSymbol::Width as u64,
                                crate::formats::kfx::style_schema::KfxValue::Dimensioned {
                                    value: (w * 1e3).round() / 1e3,
                                    unit: KfxSymbol::Percent,
                                },
                            )
                        })
                        .into_iter()
                        .collect(),
                    span: None,
                })
                .collect();
        }
        if elem.column_format.is_empty() {
            elem.column_format = table_column_widths(chapter, node_id)
                .into_iter()
                .map(|w| ColumnFormat {
                    fields: vec![(
                        KfxSymbol::Width as u64,
                        crate::formats::kfx::style_schema::KfxValue::Dimensioned {
                            value: (w * 1e4).round() / 1e4,
                            unit: KfxSymbol::Percent,
                        },
                    )],
                    span: None,
                })
                .collect();
        }
    }

    if !markerless {
        let wm = chapter
            .styles
            .get(node.style)
            .map(|s| ctx.rendered_writing_mode(s.writing_mode))
            .unwrap_or_default();
        elem.list_format = list_format::list_format(chapter, node_id, wm).unwrap_or_default();
        elem.list_start = chapter.semantics.list_start(node_id);
    }

    stream.push(KfxToken::start_element(elem));

    if node.role == Role::TableCell {
        // Table cells are `$270` containers: any inline flow must live inside a
        // default-styled `$269` text run child so containers carry no bare text
        // ref and cell borders are not drawn twice.
        let mut run_open = false;
        let open_run = |ctx: &mut ExportContext, stream: &mut TokenStream, run_open: &mut bool| {
            if !*run_open {
                let mut run = ElementStart::new(Role::Paragraph);
                run.style_symbol = Some(ctx.default_text_style(node.style, &chapter.styles));
                stream.push(KfxToken::start_element(run));
                *run_open = true;
            }
        };
        if !node.text.is_empty() {
            let text = chapter.text(node.text);
            if !text.is_empty() {
                open_run(ctx, stream, &mut run_open);
                if sets_vertically(chapter, node.style, ctx) {
                    emit_vertical_plain_slice(text, ctx, stream);
                } else {
                    stream.push(KfxToken::Text(text.to_string()));
                }
            }
        }
        for child in chapter.children(node_id) {
            let Some(child_node) = chapter.node(child) else {
                continue;
            };
            if child_node.role == Role::ColumnGroup {
                continue;
            }
            if matches!(
                child_node.role,
                Role::Text | Role::Break | Role::Inline | Role::Link | Role::Ruby | Role::Math
            ) {
                open_run(ctx, stream, &mut run_open);
            } else if run_open {
                stream.push(KfxToken::EndElement);
                run_open = false;
            }
            walk_node_for_export(chapter, child, node.style, adjust, sch, ctx, stream);
        }
        if run_open {
            stream.push(KfxToken::EndElement);
        }
    } else {
        // Emit text content if present
        if !node.text.is_empty() {
            let text = chapter.text(node.text);
            if !text.is_empty() {
                if sets_vertically(chapter, node.style, ctx) {
                    emit_vertical_plain_slice(text, ctx, stream);
                } else {
                    stream.push(KfxToken::Text(text.to_string()));
                }
            }
        }

        let mut children = chapter.children(node_id);
        if let Some((strut, _)) = page_centring(chapter, node_id) {
            children.next();
            let mut elem = ElementStart::new(Role::Container);
            elem.node_id = Some(strut);
            elem.source_element = chapter.semantics.source_element(strut);
            elem.style_symbol = block_style::style_block(
                chapter,
                strut,
                false,
                node.style,
                Default::default(),
                ctx,
            )
            .symbol;
            let mode = chapter
                .node(strut)
                .and_then(|n| chapter.styles.get(n.style))
                .map(|s| ctx.rendered_writing_mode(s.writing_mode))
                .unwrap_or_default();
            set_in_line(&mut elem, container_layout(mode));
            stream.push(KfxToken::start_element(elem));
            stream.push(KfxToken::EndElement);
        }

        // Walk children, the column group excepted: its table's `column_format`
        // consumes it.
        for child in children {
            if chapter
                .node(child)
                .is_some_and(|n| n.role == Role::ColumnGroup)
            {
                continue;
            }
            let parent = match styled.folded_run {
                Some((run, run_style)) if run == child => run_style,
                _ => node.style,
            };
            walk_node_for_export(chapter, child, parent, adjust, sch, ctx, stream);
        }
    }

    stream.push(KfxToken::EndElement);
}

/// Per-column widths (percent) for a table's `column_format` when no `<colgroup>`
/// is authored, estimated from non-spanning text volume per column.
fn table_column_widths(chapter: &Chapter, table_id: NodeId) -> Vec<f64> {
    fn subtree_text_chars(chapter: &Chapter, id: NodeId) -> usize {
        let mut n = chapter.leaf_text(id).map_or(0, |t| t.chars().count());
        for child in chapter.children(id) {
            n += subtree_text_chars(chapter, child);
        }
        n
    }
    fn visit_row(chapter: &Chapter, row_id: NodeId, totals: &mut Vec<usize>) {
        let mut col = 0usize;
        for cell in chapter.children(row_id) {
            if chapter.node(cell).map(|n| n.role) != Some(Role::TableCell) {
                continue;
            }
            let span = chapter.semantics.col_span(cell).unwrap_or(1).max(1) as usize;
            if span == 1 {
                if totals.len() <= col {
                    totals.resize(col + 1, 0);
                }
                totals[col] += subtree_text_chars(chapter, cell);
            }
            col += span;
        }
    }

    let mut totals: Vec<usize> = Vec::new();
    for child in chapter.children(table_id) {
        match chapter.node(child).map(|n| n.role) {
            Some(Role::TableRow) => visit_row(chapter, child, &mut totals),
            Some(Role::TableHead | Role::TableBody | Role::TableFoot) => {
                for row in chapter.children(child) {
                    if chapter.node(row).map(|n| n.role) == Some(Role::TableRow) {
                        visit_row(chapter, row, &mut totals);
                    }
                }
            }
            _ => {}
        }
    }

    if totals.len() < 2 {
        return Vec::new();
    }
    let sum: usize = totals.iter().sum();
    if sum == 0 {
        return vec![90.0 / totals.len() as f64; totals.len()];
    }
    totals
        .iter()
        .map(|&t| (90.0 * t as f64 / sum as f64).max(8.0))
        .collect()
}

/// Every row of a table, in its sections or loose, in order.
fn table_rows(chapter: &Chapter, table_id: NodeId) -> Vec<NodeId> {
    let is = |id: NodeId, role: Role| chapter.node(id).is_some_and(|n| n.role == role);
    let mut rows = Vec::new();
    for child in chapter.children(table_id) {
        if is(child, Role::TableRow) {
            rows.push(child);
        } else if is(child, Role::TableHead)
            || is(child, Role::TableBody)
            || is(child, Role::TableFoot)
        {
            rows.extend(chapter.children(child).filter(|r| is(*r, Role::TableRow)));
        }
    }
    rows
}

/// Column widths in percent from the widths authored on a table's cells: each
/// column takes the first one a cell spanning only it states, whichever row
/// holds the cell. The list ends at the last column with a width. `None`
/// when no cell states one.
///
/// Where every column states an absolute length, each is its share of the
/// table those lengths make, spacing, padding and borders included (100px
/// beside 5em is 52.632% and 42.105%), as Kindle Previewer writes them.
fn cell_column_widths(chapter: &Chapter, table_id: NodeId) -> Option<Vec<Option<f64>>> {
    use crate::formats::kfx::collapse::{font_size_abs_em, inline_length_root_em};
    // CSS px, for a length that states its own size.
    let px = |len: Length, style: &ComputedStyle| match len {
        Length::Px(v) => Some(v),
        Length::Pt(v) => Some(v * 4.0 / 3.0),
        Length::Em(v) => Some(v * 16.0 * font_size_abs_em(style)),
        Length::Rem(v) => Some(v * 16.0),
        Length::Viewport(..) => inline_length_root_em(len, 1.0).map(|em| em * 16.0),
        Length::Auto | Length::Percent(_) => None,
    };
    let mut columns: Vec<Option<&ComputedStyle>> = Vec::new();
    // Rows a cell above still covers, per column.
    let mut covered: Vec<u32> = Vec::new();
    for row in table_rows(chapter, table_id) {
        let mut col = 0usize;
        let mut next = vec![0u32; covered.len()];
        for (at, rows) in covered.iter().enumerate() {
            next[at] = rows.saturating_sub(1);
        }
        for cell in chapter.children(row) {
            let Some(node) = chapter.node(cell).filter(|n| n.role == Role::TableCell) else {
                continue;
            };
            while covered.get(col).is_some_and(|rows| *rows > 0) {
                col += 1;
            }
            // HTML caps a cell at 1000 columns.
            let span = chapter.semantics.col_span(cell).unwrap_or(1).clamp(1, 1000) as usize;
            let rows = chapter.semantics.row_span(cell).unwrap_or(1).max(1);
            if columns.len() < col + span {
                columns.resize(col + span, None);
                next.resize(col + span, 0);
            }
            next[col..col + span].fill(rows - 1);
            if span == 1
                && columns[col].is_none()
                && let Some(style) = chapter.styles.get(node.style)
                && style.width != Length::Auto
            {
                columns[col] = Some(style);
            }
            col += span;
        }
        covered = next;
    }
    let last = columns.iter().rposition(|c| c.is_some())?;

    let absolute: Option<Vec<f32>> = columns
        .iter()
        .map(|c| c.and_then(|s| px(s.width, s)))
        .collect();
    if let Some(widths) = absolute {
        let edges: f32 = columns
            .iter()
            .flatten()
            .map(|s| {
                let border = |style: crate::style::BorderStyle, width| {
                    if style.draws() { px(width, s) } else { None }
                };
                [
                    px(s.padding_left, s),
                    px(s.padding_right, s),
                    border(s.border_style_left, s.border_width_left),
                    border(s.border_style_right, s.border_width_right),
                ]
                .into_iter()
                .flatten()
                .sum::<f32>()
            })
            .sum();
        let gaps = chapter
            .node(table_id)
            .and_then(|n| chapter.styles.get(n.style))
            .filter(|s| s.border_collapse != crate::style::BorderCollapse::Collapse)
            .and_then(|s| px(s.border_spacing, s))
            .unwrap_or(0.0)
            * (columns.len() + 1) as f32;
        let total = widths.iter().sum::<f32>() + edges + gaps;
        return Some(
            widths
                .iter()
                .map(|w| Some(*w as f64 / total as f64 * 100.0))
                .collect(),
        );
    }
    columns.truncate(last + 1);
    Some(
        columns
            .into_iter()
            .map(|c| {
                let style = c?;
                match style.width {
                    Length::Percent(p) => Some(p as f64),
                    // Beside a percentage or an open column: of a 512px page.
                    len => px(len, style).map(|v| (v as f64 / 5.12).min(100.0)),
                }
            })
            .collect(),
    )
}

/// Read `$148 table_column_span` / `$149 table_row_span` out of a named
/// style's properties. A span of one is the absent case.
pub(super) fn cell_spans_from_style(props: &[(u64, IonValue)]) -> (Option<u32>, Option<u32>) {
    let span_of = |field: u64| {
        get_field(props, field)
            .and_then(|v| v.as_int())
            .filter(|n| *n > 1)
            .map(|n| n as u32)
    };
    (span_of(sym!(TableColumnSpan)), span_of(sym!(TableRowSpan)))
}

/// Find a table's column group: a direct child, or one level down inside a row
/// section.
fn find_column_group(chapter: &Chapter, table: NodeId) -> Option<NodeId> {
    let is_group = |id: NodeId| {
        chapter
            .node(id)
            .is_some_and(|n| n.role == Role::ColumnGroup)
            .then_some(id)
    };
    chapter.children(table).find_map(|child| {
        is_group(child).or_else(|| {
            matches!(
                chapter.node(child).map(|n| n.role),
                Some(Role::TableHead | Role::TableBody | Role::TableFoot)
            )
            .then(|| chapter.children(child).find_map(is_group))
            .flatten()
        })
    })
}

/// Collect a table's `<col>` entries into KFX `column_format` entries. A
/// column's width arrives as the node's computed style; the entry takes the
/// geometry properties, and a `<col>` inherits the rest from the table.
fn collect_column_format(
    chapter: &Chapter,
    table: NodeId,
    ctx: &ExportContext,
) -> Vec<ColumnFormat> {
    const GEOMETRY: &[KfxSymbol] = &[KfxSymbol::Width, KfxSymbol::SizingBounds];
    let Some(group) = find_column_group(chapter, table) else {
        return Vec::new();
    };
    // One entry per `<col>`, placeholders included: the list is positional.
    chapter
        .children(group)
        .map(|col| {
            let fields = chapter
                .node(col)
                .and_then(|n| chapter.styles.get(n.style))
                .map(|ir_style| {
                    ctx.kfx_properties(ir_style)
                        .into_iter()
                        .filter(|(sym, _)| GEOMETRY.contains(sym))
                        .map(|(sym, value)| (sym as u64, value))
                        .collect()
                })
                .unwrap_or_default();
            ColumnFormat {
                fields,
                span: chapter.semantics.col_span(col),
            }
        })
        .collect()
}

// Inline flattening: nested Link/Inline/Text become KFX style_events over
// disjoint text ranges, one per text leaf, each carrying its ancestors'
// attributes. An inline with an edge (a border, padding, a side margin) over
// several leaves has one event more, over all of them, as Kindle Previewer
// writes it: an edge on each leaf would box each on its own.

/// Active state during inline flattening - accumulated from ancestors.
#[derive(Clone, Default)]
pub(super) struct InlineState {
    /// Active link target (from Link ancestor), as anchor symbol string
    pub(super) link_to: Option<String>,
    /// The node `link_to` came from, keying `ExportContext::note_role`.
    link_node: Option<NodeId>,
    /// Active style (innermost wins)
    pub(super) style: Option<crate::style::StyleId>,
    /// Active epub:type for noteref detection
    epub_type: Option<String>,
    /// Active element ID (for anchor creation)
    pub(super) element_id: Option<String>,
    /// Active node ID (for anchor creation with GlobalNodeId)
    pub(super) node_id: Option<NodeId>,
    /// Source `class` attribute of the inline node owning the active style,
    /// innermost wins: the registered style's name (`bold`, `tcy`) over an
    /// `s<N>`.
    class_hint: Option<String>,
    /// Ruby annotation text from a Ruby ancestor (the `<rt>` content), emitted
    /// as a `ruby_name` + `ruby_id` style_event on each base segment.
    ruby_annotation: Option<String>,
    /// `super` or `sub` from the nearest inline (self included) that sets it.
    /// `vertical-align` is not inherited, but text nested in a raised inline
    /// is raised with it: `<sup><a>1</a></sup>` keeps the link superscript.
    raised: Option<crate::style::VerticalAlign>,
    /// Inside a drop cap's span, whose size and place its block states.
    drop_cap: bool,
    /// Styles of the inlines around the active one whose background or edge
    /// the run draws, innermost first: CSS does not inherit them.
    around: Vec<crate::style::StyleId>,
    /// The active style is drawn by a `FlatSegment::BoxStart` around the run.
    boxed: bool,
}

impl InlineState {
    /// Give the span over a run the link, note, reading and anchor it stands in.
    pub(super) fn describe(&self, span: &mut SpanStart, ctx: &mut ExportContext) {
        // Add link_to when the href reaches an anchor this book holds
        if let Some(ref href) = self.link_to
            && let Some(anchor_symbol) = ctx.anchor_registry.link_symbol(href)
        {
            span.kfx_attrs.push((sym!(LinkTo), anchor_symbol));
        }

        // `yj.display: yj.note` marks a note reference.
        if is_note_reference(self, ctx) {
            span.kfx_attrs
                .push((sym!(YjDisplay), (KfxSymbol::YjNote as u64).to_string()));
        }

        if let Some(ref annotation) = self.ruby_annotation {
            span.kfx_attrs.extend(ruby_attrs(annotation, ctx));
        }

        // Store element ID and node_id for anchor creation
        if let Some(ref id) = self.element_id {
            span.set_semantic(SemanticTarget::Id, id.clone());
        }
        span.node_id = self.node_id;
    }
}

/// True when `state` names a `noteref` `epub:type` or a `NoteRole::Reference`.
fn is_note_reference(state: &InlineState, ctx: &ExportContext) -> bool {
    if let Some(epub_type) = &state.epub_type
        && epub_type.split_whitespace().any(|t| t == "noteref")
    {
        return true;
    }
    state
        .link_node
        .and_then(|node_id| ctx.note_role(node_id))
        .is_some_and(|role| role == NoteRole::Reference)
}

/// A flattened segment with its computed state: text, an inline `<img>`
/// (`Image`), or a textless id (`Marker`).
pub(super) enum FlatSegment {
    Text {
        text: String,
        state: InlineState,
        /// The node the text is from.
        leaf: NodeId,
    },
    // `walk_node_for_export` reads the image's src, alt and style; of the
    // state around it a link, a note and a reading apply.
    Image {
        node_id: NodeId,
        state: InlineState,
    },
    Math {
        node_id: NodeId,
        state: InlineState,
    },
    /// An id with no text of its own (an empty `<a id=…>`, an id on an inline
    /// element around only an image), emitted as a zero-length span at its
    /// offset.
    Marker {
        state: InlineState,
    },
    /// Opens the event over an inline with an edge, up to its `BoxEnd`.
    BoxStart {
        state: InlineState,
    },
    BoxEnd,
}

/// The most characters taken for a drop cap: as many as Kindle Previewer was
/// seen to take. A longer float is read as a passage of its own.
const DROP_CAP_CHARS: usize = 8;

/// True for a floated (`float: left`) inline that opens its block with one to
/// [`DROP_CAP_CHARS`] characters set larger than the block's text: the CSS drop cap,
/// which Kindle Previewer turns into the block's native `dropcap_*`.
pub(super) fn is_drop_cap_span(chapter: &Chapter, node_id: NodeId) -> bool {
    drop_cap_span_metrics(chapter, node_id).is_some()
}

/// `(characters, font-size ratio to the block)` of a drop-cap span.
fn drop_cap_span_metrics(chapter: &Chapter, node_id: NodeId) -> Option<(i64, f32)> {
    use crate::formats::kfx::collapse::font_size_abs_em;
    let node = chapter.node(node_id)?;
    if node.role != Role::Inline {
        return None;
    }
    let style = chapter.styles.get(node.style)?;
    if style.float != crate::style::Float::Left {
        return None;
    }
    let parent_id = node.parent?;
    let parent = chapter.node(parent_id)?;
    if is_inline_like_role(parent.role) {
        return None;
    }
    // Only whitespace may come before it in the block.
    for sibling in chapter.children(parent_id) {
        if sibling == node_id {
            break;
        }
        let s = chapter.node(sibling)?;
        if s.role != Role::Text || !chapter.text(s.text).trim().is_empty() {
            return None;
        }
    }
    let mut text = String::new();
    collect_text_recursive(chapter, node_id, &mut text);
    let chars = text.trim().chars().count();
    if !(1..=DROP_CAP_CHARS).contains(&chars) {
        return None;
    }
    let parent_abs = chapter
        .styles
        .get(parent.style)
        .map_or(1.0, font_size_abs_em);
    let ratio = font_size_abs_em(style) / parent_abs;
    (ratio > 1.0).then_some((chars as i64, ratio))
}

/// `(dropcap_chars, dropcap_lines)` for a block opening with a drop-cap span.
/// The lines follow Kindle Previewer's choices for a letter `ratio` times the
/// body size, whatever its line height: `ceil(ratio × 13/24) + 1`, so 2em to
/// 3.6em take 3 lines, 4em and 5em 4, 6em 5.
pub(super) fn drop_cap_of(chapter: &Chapter, block_id: NodeId) -> Option<(i64, i64)> {
    let first = chapter.children(block_id).find(|c| {
        chapter
            .node(*c)
            .is_some_and(|n| n.role != Role::Text || !chapter.text(n.text).trim().is_empty())
    })?;
    let (chars, ratio) = drop_cap_span_metrics(chapter, first)?;
    let lines = (ratio * 13.0 / 24.0 - 1e-4).ceil() as i64 + 1;
    Some((chars, lines.max(2)))
}

/// The text a `Text` node exports: a stylesheet's own stands between two
/// U+200B, as Kindle Previewer writes it, but for a drop cap, whose
/// `dropcap_chars` counts from the block's first character. Text a
/// `::first-letter` splits has only the U+200B that ends it.
fn exported_text(chapter: &Chapter, node_id: NodeId) -> std::borrow::Cow<'_, str> {
    let Some(node) = chapter.node(node_id) else {
        return "".into();
    };
    let text = chapter.text(node.text);
    let drop_cap = || node.parent.is_some_and(|p| is_drop_cap_span(chapter, p));
    let Some(part) = chapter.semantics.generated(node_id) else {
        return text.into();
    };
    if text.is_empty() || drop_cap() {
        return text.into();
    }
    match part {
        Generated::Whole => format!("\u{200B}{text}\u{200B}").into(),
        Generated::FirstLetter => text.into(),
        Generated::Rest => format!("{text}\u{200B}").into(),
    }
}

/// Concatenate the text of every descendant of a node into `out`, which the
/// `Role::Ruby` flatten arm reads the annotation content through.
fn collect_text_recursive(chapter: &Chapter, node_id: NodeId, out: &mut String) {
    if let Some(text) = chapter.leaf_text(node_id) {
        out.push_str(&text);
    }
    for cid in chapter.children(node_id) {
        collect_text_recursive(chapter, cid, out);
    }
}

/// Flatten inline content into segments with computed state: a depth-first
/// walk accumulating `link_to` and `style` on the way down and emitting a
/// segment at each `Text` leaf.
pub(super) fn flatten_inline_content(
    chapter: &Chapter,
    node_id: NodeId,
    state: InlineState,
    segments: &mut Vec<FlatSegment>,
) {
    let node = match chapter.node(node_id) {
        Some(n) => n,
        None => return,
    };

    // `effective_state`: this node's merge of `state`, tracking both
    // `element_id` and `node_id` (for `GlobalNodeId` lookup).
    let has_id = chapter.semantics.id(node_id).is_some();
    // A ruby with no class of its own keeps the style of the inline around it,
    // whose background and borders it does not inherit.
    let styles_run = match node.role {
        Role::Inline | Role::Link => true,
        Role::Math => state.style.is_none(),
        Role::Ruby => state.style.is_none() || chapter.semantics.class(node_id).is_some(),
        _ => false,
    };
    let own_style = chapter.styles.get(node.style);
    let has_edge = styles_run
        && node.role != Role::Math
        && own_style.is_some_and(crate::style::ComputedStyle::has_inline_edge);
    let mut around = state.around;
    if styles_run
        && !state.boxed
        && let Some(outer) = state.style
        && chapter
            .styles
            .get(outer)
            .is_some_and(|s| s.background_color.is_some())
    {
        around.insert(0, outer);
    }
    let mut effective_state = InlineState {
        // Links: propagate down (newest wins if nested)
        link_to: chapter
            .semantics
            .href(node_id)
            .map(|s| s.to_string())
            .or(state.link_to),
        link_node: if chapter.semantics.href(node_id).is_some() {
            Some(node_id)
        } else {
            state.link_node
        },
        drop_cap: state.drop_cap || is_drop_cap_span(chapter, node_id),
        // Styles: innermost wins (child overrides parent).
        style: if styles_run {
            Some(node.style)
        } else {
            state.style
        },
        // `class_hint` follows `style`: the innermost inline's class.
        class_hint: if styles_run {
            chapter.semantics.class(node_id).map(|s| s.to_string())
        } else {
            state.class_hint.clone()
        },
        // epub:type: propagate for noteref detection
        epub_type: chapter
            .semantics
            .epub_type(node_id)
            .map(|s| s.to_string())
            .or(state.epub_type),
        // Element ID: for anchor creation (string ID)
        element_id: chapter
            .semantics
            .id(node_id)
            .map(|s| s.to_string())
            .or(state.element_id),
        // Node ID: track which node has the ID (for GlobalNodeId lookup)
        node_id: if has_id { Some(node_id) } else { state.node_id },
        // Ruby annotation: set explicitly by the Role::Ruby arm below, and
        // inherited by a nested Inline inside a Ruby down to its Text leaves.
        ruby_annotation: state.ruby_annotation.clone(),
        raised: if node.role == Role::Inline || node.role == Role::Link {
            chapter
                .styles
                .get(node.style)
                .map(|s| s.vertical_align)
                .filter(|va| {
                    matches!(
                        va,
                        crate::style::VerticalAlign::Super | crate::style::VerticalAlign::Sub
                    )
                })
                .or(state.raised)
        } else {
            state.raised
        },
        around,
        boxed: state.boxed && !styles_run,
    };
    // Inside an edge, runs are written as if its event held them already.
    let edge = (has_edge && !effective_state.drop_cap).then(|| {
        let outside = effective_state.clone();
        effective_state.around.clear();
        effective_state.boxed = true;
        (outside, segments.len())
    });

    match node.role {
        // Text leaves: emit a segment with the accumulated state.
        Role::Text => {
            if !node.text.is_empty() {
                let text = exported_text(chapter, node_id);
                if !text.is_empty() {
                    segments.push(FlatSegment::Text {
                        text: text.into_owned(),
                        state: effective_state,
                        leaf: node_id,
                    });
                }
            }
        }
        // Break: emit a newline as text.
        Role::Break => {
            segments.push(FlatSegment::Text {
                text: "\n".to_string(),
                state: effective_state,
                leaf: node_id,
            });
        }
        // A leaf image, emitted as an `Image` segment.
        Role::Image => {
            // An ancestor's `element_id` takes a zero-length `Marker` just
            // before the image.
            if effective_state.element_id.is_some() {
                segments.push(FlatSegment::Marker {
                    state: effective_state.clone(),
                });
            }
            segments.push(FlatSegment::Image {
                node_id,
                state: effective_state,
            });
        }
        Role::Math => segments.push(FlatSegment::Math {
            node_id,
            state: effective_state,
        }),
        // `Role::RubyText`: read by the `Role::Ruby` arm as the annotation;
        // outside a `<ruby>`, dropped.
        Role::RubyText => {}
        // Ruby: split children into (base_run, rt_run) pairs, each base
        // segment taking its rt's text as `ruby_annotation`, compound ruby too.
        Role::Ruby => {
            let children: Vec<NodeId> = chapter.children(node_id).collect();
            let mut i = 0;
            while i < children.len() {
                // Collect consecutive non-rt children as the base for the next pair.
                let mut base_children: Vec<NodeId> = Vec::new();
                while i < children.len() {
                    let cid = children[i];
                    let role = chapter.node(cid).map(|n| n.role).unwrap_or(Role::Text);
                    if role == Role::RubyText {
                        break;
                    }
                    base_children.push(cid);
                    i += 1;
                }
                // Concatenate consecutive rt children into the annotation.
                let mut annotation = String::new();
                while i < children.len() {
                    let cid = children[i];
                    let role = chapter.node(cid).map(|n| n.role).unwrap_or(Role::Text);
                    if role != Role::RubyText {
                        break;
                    }
                    collect_text_recursive(chapter, cid, &mut annotation);
                    i += 1;
                }
                // Recurse into base children with annotation set (if any).
                let mut pair_state = effective_state.clone();
                if !annotation.is_empty() {
                    pair_state.ruby_annotation = Some(annotation);
                }
                for cid in base_children {
                    flatten_inline_content(chapter, cid, pair_state.clone(), segments);
                }
            }
        }
        // Containers (Link, Inline, …): recurse with the accumulated state.
        _ => {
            let children: Vec<_> = chapter.children(node_id).collect();
            if children.is_empty() && effective_state.element_id.is_some() {
                // An empty element with an id: a `Marker` at its position.
                segments.push(FlatSegment::Marker {
                    state: effective_state,
                });
            } else {
                for child_id in children {
                    flatten_inline_content(chapter, child_id, effective_state.clone(), segments);
                }
            }
        }
    }

    if let Some((outside, start)) = edge {
        enclose(outside, start, segments);
    }
}

/// Draw the edge of the inline `outside` is the state of around
/// `segments[start..]`, its content: on the one run or box that is all of it,
/// else as a box over them.
fn enclose(outside: InlineState, start: usize, segments: &mut Vec<FlatSegment>) {
    let content = &mut segments[start..];
    // Runs and boxes not inside another box.
    let mut depth = 0;
    let mut outermost = Vec::new();
    for (i, segment) in content.iter().enumerate() {
        match segment {
            FlatSegment::Marker { .. } => {}
            FlatSegment::BoxEnd => depth -= 1,
            _ => {
                if depth == 0 {
                    outermost.push(i);
                }
                depth += i32::from(matches!(segment, FlatSegment::BoxStart { .. }));
            }
        }
    }
    if let [only] = outermost[..]
        && let FlatSegment::Text { state, .. } | FlatSegment::BoxStart { state } =
            &mut content[only]
    {
        if state.boxed {
            state.boxed = false;
        } else {
            state.around.extend(outside.style);
        }
        state.around.extend(outside.around);
        return;
    }
    // A picture alone has no text to lay an event over.
    if !content
        .iter()
        .any(|s| matches!(s, FlatSegment::Text { .. }))
    {
        return;
    }
    // The box carries the link it stands in. Pictures keep their own: a
    // linked one takes its place in the line from it.
    let linked = outside.link_node.is_some()
        && !content
            .iter()
            .any(|s| matches!(s, FlatSegment::Image { .. }));
    if linked {
        for segment in content {
            if let FlatSegment::Text { state, .. }
            | FlatSegment::Math { state, .. }
            | FlatSegment::BoxStart { state } = segment
                && state.link_node == outside.link_node
            {
                state.link_to = None;
                state.link_node = None;
                state.epub_type = None;
            }
        }
    }
    let mut state = outside;
    // Its first run makes the anchor.
    state.element_id = None;
    state.node_id = None;
    state.ruby_annotation = None;
    if !linked {
        state.link_to = None;
        state.link_node = None;
    }
    segments.insert(start, FlatSegment::BoxStart { state });
    segments.push(FlatSegment::BoxEnd);
}

/// A zero-length span registering `state`'s anchor at the current text offset;
/// its length of 0 adds no style event.
fn push_anchor_marker(state: &InlineState, stream: &mut TokenStream) {
    let role = if state.link_to.is_some() {
        Role::Link
    } else {
        Role::Inline
    };
    let mut span = SpanStart::new(role, 0, 0);
    if let Some(ref id) = state.element_id {
        span.set_semantic(SemanticTarget::Id, id.clone());
    }
    span.node_id = state.node_id;
    stream.push(KfxToken::StartSpan(span));
    stream.push(KfxToken::EndSpan);
}

/// Map a two-character exclamation/question tate-chu-yoko run to its native
/// Unicode upright combined punctuation character (`U` vertical orientation +
/// `NS` line-break class), so Kindle enforces line-start kinsoku natively
/// without wrapping it in an atomic `render: inline` box.
fn combined_punctuation_char(text: &str) -> Option<&'static str> {
    match text {
        "!!" | "！！" => Some("\u{203C}"), // ‼
        "!?" | "！？" => Some("\u{2049}"), // ⁉
        "?!" | "？！" => Some("\u{2048}"), // ⁈
        "??" | "？？" => Some("\u{2047}"), // ⁇
        _ => None,
    }
}

/// The fields giving a run its reading: `ruby_name`, the `ruby_content`
/// fragment that holds the annotation, and `ruby_id`, its 1-based entry there.
fn ruby_attrs(annotation: &str, ctx: &mut ExportContext) -> [(u64, String); 2] {
    let (fragment, id) = ctx.ruby_registry.register(annotation);
    [
        (sym!(RubyName), format!("b_ruby_{fragment}")),
        (sym!(RubyId), id.to_string()),
    ]
}

/// Convert flattened segments into `KfxToken`s: the text, and a `SpanStart`
/// per styled run for its style_event.
fn emit_flattened_segments(
    segments: Vec<FlatSegment>,
    block_style: crate::style::StyleId,
    adjust: &crate::formats::kfx::collapse::MarginAdjustMap,
    chapter: &Chapter,
    sch: &crate::formats::kfx::schema::KfxSchema,
    ctx: &mut ExportContext,
    stream: &mut TokenStream,
) {
    for segment in segments {
        // An equation with something in it no shape is known for is set as text.
        let segment = match segment {
            FlatSegment::Math { node_id, state } => {
                let Some(text) = math::emit(chapter, node_id, &state, block_style, ctx, stream)
                else {
                    continue;
                };
                FlatSegment::Text {
                    text,
                    state,
                    leaf: node_id,
                }
            }
            segment => segment,
        };
        let vertical = match &segment {
            FlatSegment::Text { state, .. } => {
                let style = state.style.unwrap_or(block_style);
                // A tate-chu-yoko run sets its own glyphs horizontally (its
                // style often says `writing-mode: horizontal-tb`) but combines
                // into the paragraph's line, so a vertical paragraph counts.
                sets_vertically(chapter, style, ctx)
                    || (chapter.styles.get(style).is_some_and(|s| {
                        s.text_combine_upright == crate::style::TextCombineUpright::All
                    }) && sets_vertically(chapter, block_style, ctx))
            }
            _ => false,
        };
        match segment {
            FlatSegment::Image { node_id, state } => {
                // Inline image leaf (e.g. gaiji inside `<ruby>`, a note's icon
                // inside `<a>`): `walk_node_for_export` registers its src, alt,
                // style and resource as for a block image.
                let role = if state.link_to.is_some() {
                    Role::Link
                } else {
                    Role::Inline
                };
                let mut span = SpanStart::new(role, 0, 0);
                state.describe(&mut span, ctx);
                let spanned = !span.kfx_attrs.is_empty();
                if spanned {
                    stream.push(KfxToken::StartSpan(span));
                }
                walk_node_for_export(chapter, node_id, block_style, adjust, sch, ctx, stream);
                if spanned {
                    stream.push(KfxToken::EndSpan);
                }
            }
            FlatSegment::Marker { state } => push_anchor_marker(&state, stream),
            FlatSegment::BoxStart { state } => {
                let is_link = state.link_to.is_some();
                let role = if is_link { Role::Link } else { Role::Inline };
                let mut span = SpanStart::new(role, 0, 0);
                span.style_symbol = state.style.map(|style| {
                    ctx.register_run_style(
                        RunStyle {
                            style,
                            parent: block_style,
                            class_hint: state.class_hint.as_deref(),
                            is_link,
                            around: &state.around,
                            ..Default::default()
                        },
                        &chapter.styles,
                    )
                });
                state.describe(&mut span, ctx);
                stream.push(KfxToken::StartSpan(span));
            }
            FlatSegment::BoxEnd => stream.push(KfxToken::EndSpan),
            FlatSegment::Math { .. } => {}
            FlatSegment::Text { text, state, leaf } => {
                // A vertical run whose style is `TextCombineUpright::All`
                // (tate-chu-yoko): an element in the parent's flow.
                if state.link_to.is_none()
                    && state.ruby_annotation.is_none()
                    && vertical
                    && let Some(style_id) = state.style
                    && chapter.styles.get(style_id).is_some_and(|s| {
                        s.text_combine_upright == crate::style::TextCombineUpright::All
                    })
                {
                    if state.element_id.is_some() {
                        push_anchor_marker(&state, stream);
                    }
                    if ctx.survey.content_language == "zh-tw"
                        && let Some(combined) = combined_punctuation_char(&text)
                    {
                        stream.push(KfxToken::Text(combined.to_string()));
                        continue;
                    }
                    let style_symbol = ctx.register_run_style(
                        RunStyle {
                            style: style_id,
                            parent: block_style,
                            class_hint: state.class_hint.as_deref(),
                            ..Default::default()
                        },
                        &chapter.styles,
                    );
                    // The background and edge around it are the line's, drawn
                    // by an event over the element.
                    if let [style, around @ ..] = &state.around[..] {
                        let mut span = SpanStart::new(Role::Inline, 0, 0);
                        span.style_symbol = Some(ctx.register_run_style(
                            RunStyle {
                                style: *style,
                                parent: block_style,
                                around,
                                ..Default::default()
                            },
                            &chapter.styles,
                        ));
                        stream.push(KfxToken::StartSpan(span));
                    }
                    stream.push(KfxToken::InlineElement(InlineElement {
                        text,
                        style_symbol,
                    }));
                    if !state.around.is_empty() {
                        stream.push(KfxToken::EndSpan);
                    }
                    continue;
                }

                // A tate-chu-yoko run inside a link or under a reading: Kindle's
                // own conversions keep it a `render: inline` element and lay
                // the style_event over it, a link's styled as the link itself.
                let spanned_tcy = state
                    .style
                    .filter(|_| {
                        (state.link_to.is_some() || state.ruby_annotation.is_some()) && vertical
                    })
                    .filter(|&id| {
                        chapter.styles.get(id).is_some_and(|s| {
                            s.text_combine_upright == crate::style::TextCombineUpright::All
                        })
                    });

                let needs_style_event = state.link_to.is_some()
                    || state.style.is_some()
                    || state.ruby_annotation.is_some();

                if needs_style_event {
                    // Build span with accumulated state
                    let mut span = SpanStart::new(
                        if state.link_to.is_some() {
                            Role::Link
                        } else {
                            Role::Inline
                        },
                        0,
                        0,
                    );

                    // Register the innermost style under `state.class_hint`, as a
                    // link's inside a link. A tate-chu-yoko run's span takes its
                    // link's own style.
                    if state.drop_cap {
                        span.style_symbol = state.style.and_then(|style| {
                            ctx.register_drop_cap_style(style, block_style, &chapter.styles)
                        });
                    } else if spanned_tcy.is_some() && state.link_to.is_none() {
                        span.style_symbol = None;
                    } else if spanned_tcy.is_some() {
                        let link_style = state
                            .link_node
                            .and_then(|id| chapter.node(id))
                            .map_or(block_style, |n| n.style);
                        span.style_symbol = Some(ctx.register_run_style(
                            RunStyle {
                                style: link_style,
                                parent: block_style,
                                is_link: true,
                                ..Default::default()
                            },
                            &chapter.styles,
                        ));
                    } else if state.boxed {
                        // The box around it holds its style.
                    } else if let Some(style_id) = state.style
                        && let Some(raised) = state.raised.filter(|_| {
                            chapter.styles.get(style_id).is_none_or(|s| {
                                s.vertical_align == crate::style::VerticalAlign::Baseline
                            })
                        })
                    {
                        // An outer `<sup>`/`<sub>` raises this run; its own
                        // style, innermost, does not say so.
                        let raise = crate::style::ComputedStyle {
                            vertical_align: raised,
                            ..Default::default()
                        };
                        let extras = ctx
                            .kfx_properties(&raise)
                            .into_iter()
                            .filter(|(sym, _)| *sym == KfxSymbol::BaselineStyle)
                            .collect();
                        span.style_symbol = Some(ctx.register_run_style(
                            RunStyle {
                                style: style_id,
                                parent: block_style,
                                class_hint: state.class_hint.as_deref(),
                                is_link: state.link_to.is_some(),
                                extras,
                                around: &state.around,
                            },
                            &chapter.styles,
                        ));
                    } else if let Some(style_id) = state.style {
                        let is_link = state.link_to.is_some();
                        // A run styled as its block (a `koboSpan`, a bare
                        // `<span id>`) takes no style_event, as in Kindle
                        // Previewer's conversions.
                        if is_link
                            || !state.around.is_empty()
                            || !ctx.inline_style_adds_nothing(
                                style_id,
                                block_style,
                                &chapter.styles,
                            )
                        {
                            span.style_symbol = Some(ctx.register_run_style(
                                RunStyle {
                                    style: style_id,
                                    parent: block_style,
                                    class_hint: state.class_hint.as_deref(),
                                    is_link,
                                    around: &state.around,
                                    ..Default::default()
                                },
                                &chapter.styles,
                            ));
                        }
                    }

                    state.describe(&mut span, ctx);

                    stream.push(KfxToken::StartSpan(span));
                    if let Some(tcy_style) = spanned_tcy {
                        if ctx.survey.content_language == "zh-tw"
                            && let Some(combined) = combined_punctuation_char(&text)
                        {
                            stream.push(KfxToken::Text(combined.to_string()));
                        } else {
                            let style_symbol = ctx.register_run_style(
                                RunStyle {
                                    style: tcy_style,
                                    parent: block_style,
                                    class_hint: state.class_hint.as_deref(),
                                    ..Default::default()
                                },
                                &chapter.styles,
                            );
                            stream.push(KfxToken::InlineElement(InlineElement {
                                text,
                                style_symbol,
                            }));
                        }
                    } else if vertical {
                        emit_text_with_tatechuyoko(&text, text_beside(chapter, leaf), ctx, stream);
                    } else {
                        stream.push(KfxToken::Text(text));
                    }
                    stream.push(KfxToken::EndSpan);
                } else if vertical {
                    emit_text_with_tatechuyoko(&text, text_beside(chapter, leaf), ctx, stream);
                } else {
                    // Plain text.
                    stream.push(KfxToken::Text(text));
                }
            }
        }
    }
}

/// Emit `Link`, `Inline` and `Text` content through the flattening walk, each
/// style on its innermost run; two style_events overlap only where one is a
/// box around the other.
fn emit_inline_content_flat(
    chapter: &Chapter,
    node_id: NodeId,
    parent_style: crate::style::StyleId,
    adjust: &crate::formats::kfx::collapse::MarginAdjustMap,
    sch: &crate::formats::kfx::schema::KfxSchema,
    ctx: &mut ExportContext,
    stream: &mut TokenStream,
) {
    // Flatten the inline subtree into segments with computed state
    let mut segments = Vec::new();
    flatten_inline_content(chapter, node_id, InlineState::default(), &mut segments);

    emit_flattened_segments(segments, parent_style, adjust, chapter, sch, ctx, stream);
}
