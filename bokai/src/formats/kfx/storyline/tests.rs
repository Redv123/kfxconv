use super::*;

/// Empty symbol table for tests that carry no doc-local symbols.
fn no_symbols() -> SymbolTable {
    SymbolTable::new(0, Vec::new())
}

/// A table resolving every shared id, and no local symbol.
fn shared_symbols() -> SymbolTable {
    SymbolTable::new(
        crate::formats::kfx::symbols::KFX_SYMBOL_TABLE_SIZE as u64,
        Vec::new(),
    )
}
use crate::model::{ChapterId, GlobalNodeId, Role};
use crate::style::BorderStyle;

#[test]
fn test_is_tatechuyoko_run() {
    // Chapter numbers / short counts → tate-chu-yoko candidates.
    assert!(is_tatechuyoko_run("1"));
    assert!(is_tatechuyoko_run("13"));
    // A letter beside a digit (`A1`, `4K`) combines with it.
    assert!(is_tatechuyoko_run("1a"));
    assert!(is_tatechuyoko_run("A1"));
    // Too long (years), letters alone, empty, or CJK → not combined.
    assert!(!is_tatechuyoko_run("100"));
    assert!(!is_tatechuyoko_run("1999"));
    assert!(!is_tatechuyoko_run("OK"));
    assert!(!is_tatechuyoko_run(""));
    assert!(!is_tatechuyoko_run("一")); // CJK numeral, upright in a vertical line
    assert!(!is_tatechuyoko_run(" 1")); // stray whitespace disqualifies
}

#[test]
fn a_digit_run_inside_a_vertical_line_becomes_its_own_element() {
    let mut ctx = ExportContext::new();
    ctx.document_writing_mode = KfxSymbol::VerticalRl;
    let mut stream = TokenStream::new();
    emit_text_with_tatechuyoko("平成30年に、10人が来た。", &mut ctx, &mut stream);

    let shape: Vec<&str> = stream
        .iter()
        .map(|token| match token {
            KfxToken::Text(t) => t.as_str(),
            KfxToken::InlineElement(e) => e.text.as_str(),
            _ => "?",
        })
        .collect();
    assert_eq!(shape, ["平成", "30", "年に、", "10", "人が来た。"]);
    assert_eq!(
        stream
            .iter()
            .filter(|t| matches!(t, KfxToken::InlineElement(_)))
            .count(),
        2
    );
}

#[test]
fn digits_combine_only_where_the_line_is_set_vertically() {
    use crate::style::{ComputedStyle, TextAlign, WritingMode};
    let combined = |writing_mode: WritingMode| {
        let mut chapter = Chapter::new();
        let mut p = Node::new(Role::Paragraph);
        p.style = chapter.styles.intern(ComputedStyle {
            writing_mode,
            text_align: TextAlign::Left,
            ..Default::default()
        });
        let p = chapter.alloc_node(p);
        chapter.append_child(chapter.root(), p);
        let text = chapter.append_text("2026年6月10日　発行");
        let text = chapter.alloc_node(Node::text(text));
        chapter.append_child(p, text);

        let mut ctx = ExportContext::new();
        ctx.document_writing_mode = KfxSymbol::VerticalRl;
        ctx.style_writing_mode_baseline = KfxSymbol::VerticalRl;
        ir_to_tokens(&chapter, &mut ctx)
            .iter()
            .filter(|t| matches!(t, KfxToken::InlineElement(_)))
            .count()
    };
    assert_eq!(combined(WritingMode::HorizontalTb), 0);
    assert_eq!(combined(WritingMode::VerticalRl), 2);
}

/// Digits inside a Latin run (a URL, `v1.2`, `1/2`) belong to that run,
/// which a vertical line lays sideways; combining them would stand a few
/// digits upright in the middle of it. Kindle's own conversions leave them.
#[test]
fn digits_touching_latin_text_stay_in_the_line() {
    let mut ctx = ExportContext::new();
    ctx.document_writing_mode = KfxSymbol::VerticalRl;
    let mut stream = TokenStream::new();
    let url = "https://x.com/a/status/1?s=46&t=EO-Z25mFRRkE1REg";
    emit_text_with_tatechuyoko(url, &mut ctx, &mut stream);
    emit_text_with_tatechuyoko("v1.2と1/2", &mut ctx, &mut stream);
    assert!(
        !stream
            .iter()
            .any(|t| matches!(t, KfxToken::InlineElement(_))),
        "no digit run touching ASCII text combines"
    );

    let mut stream = TokenStream::new();
    emit_text_with_tatechuyoko("第12話「3」", &mut ctx, &mut stream);
    let combined: Vec<&str> = stream
        .iter()
        .filter_map(|t| match t {
            KfxToken::InlineElement(e) => Some(e.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(combined, ["12", "3"]);
}

/// `A1`, `4K` combine as one unit, as Japanese vertical typesetting sets
/// short alphanumerics; letters alone (`OK`) and longer runs (`A10`,
/// `B1F`) stay in the line.
#[test]
fn short_alphanumerics_with_a_digit_combine_whole() {
    let mut ctx = ExportContext::new();
    ctx.document_writing_mode = KfxSymbol::VerticalRl;
    let mut stream = TokenStream::new();
    emit_text_with_tatechuyoko("A1とB1、4K、OK、A10、B1F", &mut ctx, &mut stream);
    let combined: Vec<&str> = stream
        .iter()
        .filter_map(|t| match t {
            KfxToken::InlineElement(e) => Some(e.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(combined, ["A1", "B1", "4K"]);
}

#[test]
fn a_run_too_long_to_combine_stays_in_the_line() {
    let mut ctx = ExportContext::new();
    ctx.document_writing_mode = KfxSymbol::VerticalRl;
    let mut stream = TokenStream::new();
    emit_text_with_tatechuyoko("平成100年", &mut ctx, &mut stream);

    assert_eq!(stream.len(), 1);
    assert!(matches!(stream.iter().next(), Some(KfxToken::Text(t)) if t == "平成100年"));
}

/// A tate-chu-yoko span authored `writing-mode: horizontal-tb` (as a KFX
/// round trip or a `.tcy` rule writes it) inside a vertical paragraph is
/// still an inline element in the paragraph's flow, as Kindle's own
/// conversions carry it, never a `style_event` Kindle lays sideways.
#[test]
fn horizontal_tcy_span_in_vertical_paragraph_emits_inline_element() {
    let mut chapter = Chapter::new();
    let mut para_style = crate::style::ComputedStyle::default();
    para_style.writing_mode = crate::style::WritingMode::VerticalRl;
    let para_id = chapter.styles.intern(para_style);
    let mut p = Node::new(Role::Paragraph);
    p.style = para_id;
    let p = chapter.alloc_node(p);
    chapter.append_child(chapter.root(), p);
    let before = chapter.append_text("ア〝ッ");
    let before = chapter.alloc_node(Node::text(before));
    chapter.append_child(p, before);

    let mut tcy_style = crate::style::ComputedStyle::default();
    tcy_style.writing_mode = crate::style::WritingMode::HorizontalTb;
    tcy_style.text_combine_upright = crate::style::TextCombineUpright::All;
    let tcy_id = chapter.styles.intern(tcy_style);

    for run in ["!!", "17"] {
        let mut span = Node::new(Role::Inline);
        span.style = tcy_id;
        let span = chapter.alloc_node(span);
        chapter.append_child(p, span);
        let text = chapter.append_text(run);
        let text = chapter.alloc_node(Node::text(text));
        chapter.append_child(span, text);
    }

    let mut ctx = ExportContext::new();
    ctx.document_writing_mode = KfxSymbol::VerticalRl;
    ctx.style_writing_mode_baseline = KfxSymbol::VerticalRl;
    ctx.content_language = "ja".to_string();
    let tokens = ir_to_tokens(&chapter, &mut ctx);

    let inline: Vec<&str> = tokens
        .iter()
        .filter_map(|t| match t {
            KfxToken::InlineElement(e) => Some(e.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(inline, vec!["!!", "17"]);
    assert!(
        !tokens.iter().any(|t| matches!(t, KfxToken::StartSpan(_))),
        "tcy must not fall back to a style_event span"
    );
}

/// A tate-chu-yoko span inside a link (a TOC's `<a><span class="tcy">!!</span>話</a>`)
/// is an inline element under the link's style_event, as Kindle's own
/// conversions carry it, never folded into the link's style_event.
#[test]
fn tcy_span_inside_link_emits_inline_element_under_link_span() {
    let mut chapter = Chapter::new();
    let mut vertical = crate::style::ComputedStyle::default();
    vertical.writing_mode = crate::style::WritingMode::VerticalRl;
    let vertical_id = chapter.styles.intern(vertical.clone());
    let mut p = Node::new(Role::Paragraph);
    p.style = vertical_id;
    let p = chapter.alloc_node(p);
    chapter.append_child(chapter.root(), p);

    let mut link = Node::new(Role::Link);
    link.style = vertical_id;
    let link = chapter.alloc_node(link);
    chapter.append_child(p, link);
    chapter.semantics.set_href(link, "#c1");

    let mut tcy = vertical;
    tcy.text_combine_upright = crate::style::TextCombineUpright::All;
    let tcy_id = chapter.styles.intern(tcy);
    let mut span = Node::new(Role::Inline);
    span.style = tcy_id;
    let span = chapter.alloc_node(span);
    chapter.append_child(link, span);
    let digit = chapter.append_text("!!");
    let digit = chapter.alloc_node(Node::text(digit));
    chapter.append_child(span, digit);
    let rest = chapter.append_text("話");
    let rest = chapter.alloc_node(Node::text(rest));
    chapter.append_child(link, rest);

    let mut ctx = ExportContext::new();
    ctx.document_writing_mode = KfxSymbol::VerticalRl;
    ctx.style_writing_mode_baseline = KfxSymbol::VerticalRl;
    ctx.content_language = "ja".to_string();
    let tokens: Vec<KfxToken> = ir_to_tokens(&chapter, &mut ctx).iter().cloned().collect();

    let at = tokens
        .iter()
        .position(|t| matches!(t, KfxToken::InlineElement(e) if e.text == "!!"))
        .expect("the tcy run is an inline element");
    assert!(
        matches!(&tokens[at - 1], KfxToken::StartSpan(s) if s.role == Role::Link),
        "a link span opens over the tcy element, got {:?}",
        tokens[at - 1]
    );
    assert!(matches!(tokens[at + 1], KfxToken::EndSpan));
}

#[test]
fn zh_tw_punctuation_tcy_emits_native_combined_unicode_char() {
    let mut chapter = Chapter::new();
    let p = chapter.alloc_node(Node::new(Role::Paragraph));
    chapter.append_child(chapter.root(), p);
    let before = chapter.append_text("夢想喔");
    let before = chapter.alloc_node(Node::text(before));
    chapter.append_child(p, before);

    let mut tcy_style = crate::style::ComputedStyle::default();
    tcy_style.writing_mode = crate::style::WritingMode::VerticalRl;
    tcy_style.text_combine_upright = crate::style::TextCombineUpright::All;
    let tcy_id = chapter.styles.intern(tcy_style);

    for punct in ["!!", "!?"] {
        let mut span = Node::new(Role::Inline);
        span.style = tcy_id;
        let span = chapter.alloc_node(span);
        chapter.append_child(p, span);
        let run = chapter.append_text(punct);
        let run = chapter.alloc_node(Node::text(run));
        chapter.append_child(span, run);
    }

    let mut ctx = ExportContext::new();
    ctx.document_writing_mode = KfxSymbol::VerticalRl;
    ctx.style_writing_mode_baseline = KfxSymbol::VerticalRl;
    ctx.content_language = "zh-tw".to_string();
    let tokens = ir_to_tokens(&chapter, &mut ctx);

    assert!(
        !tokens.iter().any(|t| matches!(t, KfxToken::InlineElement(_))),
        "punctuation tcy should emit inline text rather than atomic box"
    );
    let texts: Vec<&str> = tokens
        .iter()
        .filter_map(|t| match t {
            KfxToken::Text(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec!["夢想喔", "\u{203C}", "\u{2049}"]);
}

#[test]
fn zh_tw_vertical_ellipsis_wraps_prev_char_and_ellipsis_in_nobreak_span() {
    let mut ctx = ExportContext::new();
    ctx.document_writing_mode = KfxSymbol::VerticalRl;
    ctx.content_language = "zh-tw".to_string();
    let mut stream = TokenStream::new();
    emit_text_with_tatechuyoko("　　「……所以說，沒事了……」", &mut ctx, &mut stream);

    let mut parts = Vec::new();
    let mut in_nobreak = false;
    for tok in stream.iter() {
        match tok {
            KfxToken::StartSpan(_) => in_nobreak = true,
            KfxToken::EndSpan => in_nobreak = false,
            KfxToken::Text(s) => parts.push((in_nobreak, s.as_str())),
            _ => {}
        }
    }
    assert_eq!(
        parts,
        vec![
            (false, "　　「……所以說，沒事"),
            (true, "了……"),
            (false, "」"),
        ]
    );
}

fn first_word_boundaries(v: &IonValue) -> Option<Vec<i64>> {
    fn find(v: &IonValue, out: &mut Option<Vec<i64>>) {
        if out.is_some() {
            return;
        }
        match v.unwrap_annotated() {
            IonValue::Struct(fields) => {
                for (k, val) in fields {
                    if *k == sym!(WordBoundaryList)
                        && let Some(items) = val.as_list()
                    {
                        *out = Some(items.iter().filter_map(|i| i.as_int()).collect());
                        return;
                    }
                    find(val, out);
                    if out.is_some() {
                        return;
                    }
                }
            }
            IonValue::List(items) => {
                for item in items {
                    find(item, out);
                    if out.is_some() {
                        return;
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = None;
    find(v, &mut out);
    out
}

/// `word_boundaries` survive KFX → IR → KFX where they sum to the element's
/// span (or span excluding trailing newlines).
#[test]
fn word_boundaries_are_carried_through_and_dropped_when_stale() {
    fn emit(boundaries: Vec<i64>) -> Option<Vec<i64>> {
        let mut stream = TokenStream::new();
        let mut elem = ElementStart::new(Role::Paragraph);
        elem.word_boundaries = boundaries;
        stream.push(KfxToken::start_element(elem));
        stream.text("hello"); // 5 characters
        stream.end_element();

        let mut ctx = ExportContext::new();
        let ion = tokens_to_ion(&stream, &mut ctx);
        first_word_boundaries(&ion)
    }

    // Sums to the element's 5 characters — re-emitted verbatim.
    assert_eq!(emit(vec![0, 2, 1, 2]), Some(vec![0, 2, 1, 2]));
    // Describes a longer or shorter run — dropped.
    assert_eq!(emit(vec![0, 9]), None);
    assert_eq!(emit(vec![0, 1]), None);
    // No source list, nothing invented.
    assert_eq!(emit(Vec::new()), None);
}

#[test]
fn word_boundaries_excluding_trailing_newline_are_preserved() {
    let mut stream = TokenStream::new();
    let mut elem = ElementStart::new(Role::Paragraph);
    elem.word_boundaries = vec![0, 5];
    stream.push(KfxToken::start_element(elem));
    stream.text("hello\n"); // 6 characters, trailing '\n' excluded
    stream.end_element();

    let mut ctx = ExportContext::new();
    let ion = tokens_to_ion(&stream, &mut ctx);
    assert_eq!(first_word_boundaries(&ion), Some(vec![0, 5]));
}

#[cfg(feature = "ja-segment")]
#[test]
fn stale_japanese_word_boundaries_fall_back_to_ipadic() {
    let mut stream = TokenStream::new();
    let mut elem = ElementStart::new(Role::Paragraph);
    elem.word_boundaries = vec![0, 99]; // stale / invalid for "私は猫です"
    stream.push(KfxToken::start_element(elem));
    stream.text("私は猫です");
    stream.end_element();

    let mut ctx = ExportContext::new();
    ctx.content_language = "ja".to_string();
    let ion = tokens_to_ion(&stream, &mut ctx);
    let list = first_word_boundaries(&ion)
        .expect("stale Japanese boundaries should fall back to IPADIC");
    assert_eq!(list.iter().sum::<i64>(), 5);
    assert_ne!(list, vec![0, 99]);
}

#[cfg(feature = "ja-segment")]
#[test]
fn japanese_word_boundaries_kept_when_ending_with_inline_element() {
    let emit_with_tail = |trailing_newline: bool| -> Option<Vec<i64>> {
        let mut stream = TokenStream::new();
        stream.start_element(Role::Paragraph);
        stream.text("私は");
        stream.push(KfxToken::InlineElement(InlineElement {
            text: "12".to_string(),
            style_symbol: 0,
        }));
        if trailing_newline {
            stream.text("\n");
        }
        stream.end_element();

        let mut ctx = ExportContext::new();
        ctx.content_language = "ja".to_string();
        let ion = tokens_to_ion(&stream, &mut ctx);
        first_word_boundaries(&ion)
    };

    for trailing_newline in [false, true] {
        let list = emit_with_tail(trailing_newline)
            .expect("trailing inline element must not drop paragraph word_boundary_list");
        assert_eq!(list, vec![0, 1, 0, 1]);
    }
}

#[test]
fn test_tokenize_creates_proper_structure() {
    // `stream` holds the expected token sequence.
    let mut stream = TokenStream::new();
    stream.start_element(Role::Paragraph);
    stream.text("Hello");
    stream.end_element();

    let chapter = build_ir_from_tokens(&stream, &no_symbols(), Styles::default(), |_, _| None);
    assert_eq!(chapter.node_count(), 3); // root + para + text
}

#[test]
fn test_build_ir_with_image() {
    let mut stream = TokenStream::new();
    let mut semantics = HashMap::new();
    semantics.insert(SemanticTarget::Src, "cover.jpg".to_string());

    stream.push(KfxToken::start_element(ElementStart {
        role: Role::Image,
        node_id: None,
        id: Some(123),
        semantics,
        content_ref: None,
        style_events: Vec::new(),
        kfx_attrs: Vec::new(),
        style_symbol: None,
        style_name: None,
        needs_container_wrapper: false,
        has_block_children: false,
        container_layout: None,
        inline_style: Vec::new(),
        render_inline: false,
        is_image: false,
        layout_hints: Vec::new(),
        heading_level: None,
        source_element: None,
        word_boundaries: Vec::new(),
        column_span: None,
        row_span: None,
        column_format: Vec::new(),
        list_start: None,
        table_features: false,
        table_border_collapse: false,
        list_format: Default::default(),
    }));
    stream.end_element();

    let chapter = build_ir_from_tokens(&stream, &no_symbols(), Styles::default(), |_, _| None);

    let children: Vec<_> = chapter.children(chapter.root()).collect();
    assert_eq!(children.len(), 1);

    let image_node = chapter.node(children[0]).unwrap();
    assert_eq!(image_node.role, Role::Image);
    assert_eq!(chapter.semantics.src(children[0]), Some("cover.jpg"));
}

#[test]
fn test_build_ir_with_text_content() {
    let mut stream = TokenStream::new();
    stream.push(KfxToken::start_element(ElementStart {
        role: Role::Paragraph,
        node_id: None,
        id: None,
        semantics: HashMap::new(),
        content_ref: Some(ContentRef {
            name: "content_1".to_string(),
            index: 0,
        }),
        style_events: Vec::new(),
        kfx_attrs: Vec::new(),
        style_symbol: None,
        style_name: None,
        needs_container_wrapper: false,
        has_block_children: false,
        container_layout: None,
        inline_style: Vec::new(),
        render_inline: false,
        is_image: false,
        layout_hints: Vec::new(),
        heading_level: None,
        source_element: None,
        word_boundaries: Vec::new(),
        column_span: None,
        row_span: None,
        column_format: Vec::new(),
        list_start: None,
        table_features: false,
        table_border_collapse: false,
        list_format: Default::default(),
    }));
    stream.end_element();

    let chapter =
        build_ir_from_tokens(&stream, &no_symbols(), Styles::default(), |name, idx| {
            if name == "content_1" && idx == 0 {
                Some("Hello, world!".to_string())
            } else {
                None
            }
        });

    assert_eq!(chapter.node_count(), 3); // root + para + text
    let para_id = chapter.children(chapter.root()).next().unwrap();
    let text_id = chapter.children(para_id).next().unwrap();
    let text_node = chapter.node(text_id).unwrap();
    assert_eq!(chapter.text(text_node.text), "Hello, world!");
}

#[test]
fn test_build_ir_with_heading() {
    let mut stream = TokenStream::new();
    stream.push(KfxToken::start_element(ElementStart {
        role: Role::Heading(2),
        node_id: None,
        id: None,
        semantics: HashMap::new(),
        content_ref: Some(ContentRef {
            name: "content_1".to_string(),
            index: 0,
        }),
        style_events: Vec::new(),
        kfx_attrs: Vec::new(),
        style_symbol: None,
        style_name: None,
        needs_container_wrapper: false,
        has_block_children: false,
        container_layout: None,
        inline_style: Vec::new(),
        render_inline: false,
        is_image: false,
        // A `$790` level alone never promotes; the "heading" hint
        // accompanies it.
        layout_hints: vec!["heading".to_string()],
        heading_level: Some("2".to_string()),
        source_element: None,
        word_boundaries: Vec::new(),
        column_span: None,
        row_span: None,
        column_format: Vec::new(),
        list_start: None,
        table_features: false,
        table_border_collapse: false,
        list_format: Default::default(),
    }));
    stream.end_element();

    let chapter = build_ir_from_tokens(&stream, &no_symbols(), Styles::default(), |_, _| {
        Some("Chapter 1".to_string())
    });

    let heading_id = chapter.children(chapter.root()).next().unwrap();
    let heading = chapter.node(heading_id).unwrap();
    assert_eq!(heading.role, Role::Heading(2));
}

#[test]
fn test_build_ir_with_link_span() {
    let mut stream = TokenStream::new();
    let mut span_semantics = HashMap::new();
    span_semantics.insert(SemanticTarget::Href, "chapter2".to_string());

    stream.push(KfxToken::start_element(ElementStart {
        role: Role::Paragraph,
        node_id: None,
        id: None,
        semantics: HashMap::new(),
        content_ref: Some(ContentRef {
            name: "content_1".to_string(),
            index: 0,
        }),
        style_events: vec![SpanStart {
            role: Role::Link,
            node_id: None,
            semantics: span_semantics,
            offset: 7,
            length: 5,
            style_symbol: None,
            ruby_annotation: None,
            ruby_pairs: Vec::new(),
            kfx_attrs: Vec::new(),
        }],
        kfx_attrs: Vec::new(),
        style_symbol: None,
        style_name: None,
        needs_container_wrapper: false,
        has_block_children: false,
        container_layout: None,
        inline_style: Vec::new(),
        render_inline: false,
        is_image: false,
        layout_hints: Vec::new(),
        heading_level: None,
        source_element: None,
        word_boundaries: Vec::new(),
        column_span: None,
        row_span: None,
        column_format: Vec::new(),
        list_start: None,
        table_features: false,
        table_border_collapse: false,
        list_format: Default::default(),
    }));
    stream.end_element();

    // Text is "Hello, world!" - span at offset 7, length 5 = "world"
    let chapter = build_ir_from_tokens(&stream, &no_symbols(), Styles::default(), |_, _| {
        Some("Hello, world!".to_string())
    });

    let para_id = chapter.children(chapter.root()).next().unwrap();
    let children: Vec<_> = chapter.children(para_id).collect();
    assert_eq!(children.len(), 3);

    // First: plain text "Hello, "
    let first = chapter.node(children[0]).unwrap();
    assert_eq!(first.role, Role::Text);
    assert_eq!(chapter.text(first.text), "Hello, ");

    // Second: link containing "world"
    let link = chapter.node(children[1]).unwrap();
    assert_eq!(link.role, Role::Link);
    assert_eq!(chapter.semantics.href(children[1]), Some("chapter2"));

    // Third: plain text "!"
    let last = chapter.node(children[2]).unwrap();
    assert_eq!(last.role, Role::Text);
    assert_eq!(chapter.text(last.text), "!");
}

/// A paragraph whose text arrives as interleave runs (no content ref):
/// its style_events offset into the joined run space where the nested
/// child element counts ONE position, and apply to the runs they overlap.
#[test]
fn test_interleave_style_events_apply_to_runs() {
    let mut stream = TokenStream::new();
    stream.push(KfxToken::start_element(ElementStart {
        role: Role::Paragraph,
        node_id: None,
        id: Some(50),
        semantics: HashMap::new(),
        content_ref: None,
        // 「いや(3) + child(1) + 　お(2) → 互 sits at offset 6.
        style_events: vec![SpanStart {
            role: Role::Ruby,
            node_id: None,
            semantics: HashMap::new(),
            offset: 6,
            length: 1,
            style_symbol: None,
            ruby_annotation: Some("たが".to_string()),
            ruby_pairs: Vec::new(),
            kfx_attrs: Vec::new(),
        }],
        kfx_attrs: Vec::new(),
        style_symbol: None,
        style_name: None,
        needs_container_wrapper: false,
        has_block_children: false,
        container_layout: None,
        inline_style: Vec::new(),
        render_inline: false,
        is_image: false,
        layout_hints: Vec::new(),
        heading_level: None,
        source_element: None,
        word_boundaries: Vec::new(),
        column_span: None,
        row_span: None,
        column_format: Vec::new(),
        list_start: None,
        table_features: false,
        table_border_collapse: false,
        list_format: Default::default(),
    }));
    stream.push(KfxToken::Text("「いや".to_string()));
    // Nested tate-chu-yoko run: 2 characters of its own, one position
    // in the parent's event space.
    stream.push(KfxToken::start_element(ElementStart {
        role: Role::Paragraph,
        node_id: None,
        id: Some(51),
        semantics: HashMap::new(),
        content_ref: Some(ContentRef {
            name: "content_1".to_string(),
            index: 0,
        }),
        style_events: Vec::new(),
        kfx_attrs: Vec::new(),
        style_symbol: None,
        style_name: None,
        needs_container_wrapper: false,
        has_block_children: false,
        container_layout: None,
        inline_style: Vec::new(),
        render_inline: true,
        is_image: false,
        layout_hints: Vec::new(),
        heading_level: None,
        source_element: None,
        word_boundaries: Vec::new(),
        column_span: None,
        row_span: None,
        column_format: Vec::new(),
        list_start: None,
        table_features: false,
        table_border_collapse: false,
        list_format: Default::default(),
    }));
    stream.end_element();
    stream.push(KfxToken::Text("　お互いです".to_string()));
    stream.end_element();

    let chapter = build_ir_from_tokens(&stream, &no_symbols(), Styles::default(), |_, _| {
        Some("!!".to_string())
    });

    let para_id = chapter.children(chapter.root()).next().unwrap();
    let children: Vec<_> = chapter.children(para_id).collect();
    let roles: Vec<Role> = children
        .iter()
        .map(|c| chapter.node(*c).unwrap().role)
        .collect();
    // [「いや][!! run][　お][ruby 互][です]
    assert_eq!(
        roles,
        vec![Role::Text, Role::Inline, Role::Text, Role::Ruby, Role::Text]
    );
    let ruby = children[3];
    let base = chapter.children(ruby).next().unwrap();
    let base_node = chapter.node(base).unwrap();
    assert_eq!(base_node.role, Role::Text);
    assert_eq!(chapter.text(base_node.text), "互");
    let rt = chapter.children(ruby).nth(1).unwrap();
    assert_eq!(chapter.node(rt).unwrap().role, Role::RubyText);
    let tail = chapter.node(children[4]).unwrap();
    assert_eq!(chapter.text(tail.text), "いです");
}

#[test]
fn a_link_over_an_inline_child_element_wraps_it() {
    let mut marker = SpanStart::new(Role::Link, 3, 1);
    marker.set_semantic(SemanticTarget::Href, "#n1".to_string());
    marker.set_semantic(SemanticTarget::EpubType, "noteref".to_string());
    let mut para = ElementStart::new(Role::Paragraph);
    para.style_events = vec![marker];
    let mut tcy = ElementStart::new(Role::Paragraph);
    tcy.render_inline = true;
    tcy.content_ref = Some(ContentRef {
        name: "content_1".to_string(),
        index: 0,
    });

    let mut stream = TokenStream::new();
    stream.push(KfxToken::start_element(para));
    stream.push(KfxToken::Text("原來是".to_string()));
    stream.push(KfxToken::start_element(tcy));
    stream.end_element();
    stream.push(KfxToken::Text("。".to_string()));
    stream.end_element();

    let chapter = build_ir_from_tokens(&stream, &no_symbols(), Styles::default(), |_, _| {
        Some("1".to_string())
    });

    let para_id = chapter.children(chapter.root()).next().unwrap();
    let children: Vec<_> = chapter.children(para_id).collect();
    let roles: Vec<Role> = children
        .iter()
        .map(|c| chapter.node(*c).unwrap().role)
        .collect();
    assert_eq!(roles, vec![Role::Text, Role::Link, Role::Text]);
    let link = children[1];
    assert_eq!(chapter.semantics.href(link), Some("#n1"));
    assert_eq!(chapter.semantics.epub_type(link), Some("noteref"));
    let inner = chapter.children(link).next().unwrap();
    assert_eq!(chapter.node(inner).unwrap().role, Role::Inline);
    let digit = chapter.children(inner).next().unwrap();
    assert_eq!(chapter.text(chapter.node(digit).unwrap().text), "1");
}

/// `stamp_offset_anchors` resolves an offset into an interleave element in
/// event space: a nested child counts one position, ruby base text counts,
/// its annotation not.
#[test]
fn test_interleave_offset_anchor_stamps_in_event_space() {
    let mut table = AnchorTable::default();
    // Anchor at (eid 50, offset 8): 「いや(3) + child(1) + 　お(2) +
    // 互 base(1) + い(1) → lands before "です".
    let pos = IonValue::Struct(vec![(
        KfxSymbol::Position as u64,
        IonValue::Struct(vec![
            (KfxSymbol::Id as u64, IonValue::Int(50)),
            (KfxSymbol::Offset as u64, IonValue::Int(8)),
        ]),
    )]);
    table.register_anchor_fields("mid", pos.as_struct().unwrap());

    let mut stream = TokenStream::new();
    stream.push(KfxToken::start_element(ElementStart {
        role: Role::Paragraph,
        node_id: None,
        id: Some(50),
        semantics: HashMap::new(),
        content_ref: None,
        style_events: vec![SpanStart {
            role: Role::Ruby,
            node_id: None,
            semantics: HashMap::new(),
            offset: 6,
            length: 1,
            style_symbol: None,
            ruby_annotation: Some("たが".to_string()),
            ruby_pairs: Vec::new(),
            kfx_attrs: Vec::new(),
        }],
        kfx_attrs: Vec::new(),
        style_symbol: None,
        style_name: None,
        needs_container_wrapper: false,
        has_block_children: false,
        container_layout: None,
        inline_style: Vec::new(),
        render_inline: false,
        is_image: false,
        layout_hints: Vec::new(),
        heading_level: None,
        source_element: None,
        word_boundaries: Vec::new(),
        column_span: None,
        row_span: None,
        column_format: Vec::new(),
        list_start: None,
        table_features: false,
        table_border_collapse: false,
        list_format: Default::default(),
    }));
    stream.push(KfxToken::Text("「いや".to_string()));
    stream.push(KfxToken::start_element(ElementStart {
        role: Role::Paragraph,
        node_id: None,
        id: Some(51),
        semantics: HashMap::new(),
        content_ref: Some(ContentRef {
            name: "content_1".to_string(),
            index: 0,
        }),
        style_events: Vec::new(),
        kfx_attrs: Vec::new(),
        style_symbol: None,
        style_name: None,
        needs_container_wrapper: false,
        has_block_children: false,
        container_layout: None,
        inline_style: Vec::new(),
        render_inline: true,
        is_image: false,
        layout_hints: Vec::new(),
        heading_level: None,
        source_element: None,
        word_boundaries: Vec::new(),
        column_span: None,
        row_span: None,
        column_format: Vec::new(),
        list_start: None,
        table_features: false,
        table_border_collapse: false,
        list_format: Default::default(),
    }));
    stream.end_element();
    stream.push(KfxToken::Text("　お互いです".to_string()));
    stream.end_element();

    let chapter = build_ir_from_tokens_anchored(
        &stream,
        &no_symbols(),
        Styles::default(),
        Some(&table),
        |_, _| Some("!!".to_string()),
    );

    // `stamped` splits the tail run between "い" and "です".
    let stamped = table.id_at(50, 8).unwrap();
    let para_id = chapter.children(chapter.root()).next().unwrap();
    let mut found_between = false;
    for c in chapter.children(para_id).collect::<Vec<_>>() {
        if chapter.semantics.id(c) == Some(stamped.as_str()) {
            let next = chapter.node(c).unwrap().next_sibling;
            let next_text = next
                .and_then(|n| chapter.node(n))
                .map(|n| chapter.text(n.text));
            assert_eq!(next_text, Some("です"));
            found_between = true;
        }
    }
    assert!(found_between, "anchor did not stamp in event space");
}

#[test]
fn test_char_to_byte_offset() {
    let text = "Hello ὑπόληψις world";

    // ASCII chars: byte offset = char offset
    assert_eq!(char_to_byte_offset(text, 0), 0); // 'H'
    assert_eq!(char_to_byte_offset(text, 5), 5); // ' '

    // `text`'s Greek run: char 6 at byte 6, three bytes a character, char 7
    // at byte 9, char 14 (the space) at byte 23.
    assert_eq!(char_to_byte_offset(text, 6), 6); // 'ὑ'
    assert_eq!(char_to_byte_offset(text, 7), 9); // 'π'
    assert_eq!(char_to_byte_offset(text, 14), 23); // ' ' after Greek

    // Past end returns text.len()
    assert_eq!(char_to_byte_offset(text, 100), text.len());
}

#[test]
fn test_apply_semantics_generic() {
    let mut chapter = Chapter::new();
    let node = Node::new(Role::Image);
    let node_id = chapter.alloc_node(node);

    let mut semantics = HashMap::new();
    semantics.insert(SemanticTarget::Src, "image.jpg".to_string());
    semantics.insert(SemanticTarget::Alt, "An image".to_string());

    apply_semantics_to_node(&mut chapter, node_id, &semantics);

    assert_eq!(chapter.semantics.src(node_id), Some("image.jpg"));
    assert_eq!(chapter.semantics.alt(node_id), Some("An image"));
}

#[test]
fn test_ir_to_tokens_basic() {
    let mut chapter = Chapter::new();

    // Create a text node with content
    let text_range = chapter.append_text("Hello");
    let mut text_node = Node::new(Role::Text);
    text_node.text = text_range;
    let text_id = chapter.alloc_node(text_node);
    chapter.append_child(chapter.root(), text_id);

    let mut ctx = ExportContext::new();
    let tokens = ir_to_tokens(&chapter, &mut ctx);

    assert!(!tokens.is_empty());
}

#[test]
fn test_build_storyline_ion() {
    let mut chapter = Chapter::new();

    // Create a paragraph with a text child
    let para = Node::new(Role::Paragraph);
    let para_id = chapter.alloc_node(para);
    chapter.append_child(chapter.root(), para_id);

    let text_range = chapter.append_text("Test content");
    let mut text_node = Node::new(Role::Text);
    text_node.text = text_range;
    let text_id = chapter.alloc_node(text_node);
    chapter.append_child(para_id, text_id);

    let mut ctx = ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);

    assert!(!matches!(ion, IonValue::Null));
}

/// Field lookup on an element struct.
fn struct_field(ion: &IonValue, id: KfxSymbol) -> Option<&IonValue> {
    match ion {
        IonValue::Struct(fields) => fields
            .iter()
            .find(|(fid, _)| *fid == id as u64)
            .map(|(_, v)| v),
        _ => None,
    }
}

fn has_symbol_field(ion: &IonValue, id: KfxSymbol, value: KfxSymbol) -> bool {
    matches!(
        struct_field(ion, id),
        Some(IonValue::Symbol(s)) if *s == value as u64
    )
}

#[test]
fn test_inline_image_interleaves_in_content_list() {
    // `<p>（河出<img/>文庫）</p>` — the mid-run image lands BETWEEN the two
    // text runs as a `render: inline` struct.
    let mut chapter = Chapter::new();

    let para_id = chapter.alloc_node(Node::new(Role::Paragraph));
    chapter.append_child(chapter.root(), para_id);

    let before = chapter.append_text("（河出");
    let mut t1 = Node::new(Role::Text);
    t1.text = before;
    let t1_id = chapter.alloc_node(t1);
    chapter.append_child(para_id, t1_id);

    let img_id = chapter.alloc_node(Node::new(Role::Image));
    chapter.semantics.set_src(img_id, "images/gaiji.jpg");
    chapter.append_child(para_id, img_id);

    let after = chapter.append_text("文庫）");
    let mut t2 = Node::new(Role::Text);
    t2.text = after;
    let t2_id = chapter.alloc_node(t2);
    chapter.append_child(para_id, t2_id);

    let mut ctx = ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);

    let IonValue::List(elements) = ion else {
        panic!("storyline root must be a list");
    };
    let para = &elements[0];
    assert!(
        struct_field(para, KfxSymbol::Content).is_none(),
        "interleaved paragraph must not externalize text to the content entity"
    );
    let Some(IonValue::List(content_list)) = struct_field(para, KfxSymbol::ContentList) else {
        panic!("paragraph must carry a content_list");
    };
    assert_eq!(content_list.len(), 3, "string, image, string");
    assert!(
        matches!(&content_list[0], IonValue::String(s) if s == "（河出"),
        "run before the image, got {:?}",
        content_list[0]
    );
    assert!(
        has_symbol_field(&content_list[1], KfxSymbol::Type, KfxSymbol::Image),
        "middle entry must be the image"
    );
    assert!(
        has_symbol_field(&content_list[1], KfxSymbol::Render, KfxSymbol::Inline),
        "in-run image must be stamped render: inline"
    );
    assert!(
        matches!(&content_list[2], IonValue::String(s) if s == "文庫）"),
        "run after the image, got {:?}",
        content_list[2]
    );
}

#[test]
fn test_inline_image_counts_one_position_in_style_events() {
    // `<p>pre<a href>link<img/>tail</a>post</p>` — the image occupies ONE
    // character of offset space, and the link span after it starts one
    // position later ("pre"=3, "link"=4, image=1 → tail at offset 8).
    let mut chapter = Chapter::new();

    let para_id = chapter.alloc_node(Node::new(Role::Paragraph));
    chapter.append_child(chapter.root(), para_id);

    let pre = chapter.append_text("pre");
    let mut t = Node::new(Role::Text);
    t.text = pre;
    let t_id = chapter.alloc_node(t);
    chapter.append_child(para_id, t_id);

    let link_id = chapter.alloc_node(Node::new(Role::Link));
    chapter.semantics.set_href(link_id, "https://example.com/x");
    chapter.append_child(para_id, link_id);

    let ltext = chapter.append_text("link");
    let mut lt = Node::new(Role::Text);
    lt.text = ltext;
    let lt_id = chapter.alloc_node(lt);
    chapter.append_child(link_id, lt_id);

    let img_id = chapter.alloc_node(Node::new(Role::Image));
    chapter.semantics.set_src(img_id, "images/gaiji.jpg");
    chapter.append_child(link_id, img_id);

    let ttext = chapter.append_text("tail");
    let mut tt = Node::new(Role::Text);
    tt.text = ttext;
    let tt_id = chapter.alloc_node(tt);
    chapter.append_child(link_id, tt_id);

    let post = chapter.append_text("post");
    let mut pt = Node::new(Role::Text);
    pt.text = post;
    let pt_id = chapter.alloc_node(pt);
    chapter.append_child(para_id, pt_id);

    let mut ctx = ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);

    let IonValue::List(elements) = ion else {
        panic!("storyline root must be a list");
    };
    let para = &elements[0];
    let Some(IonValue::List(events)) = struct_field(para, KfxSymbol::StyleEvents) else {
        panic!("link spans must produce style_events");
    };
    let spans: Vec<(i64, i64)> = events
        .iter()
        .map(|e| {
            let Some(IonValue::Int(off)) = struct_field(e, KfxSymbol::Offset) else {
                panic!("event offset");
            };
            let Some(IonValue::Int(len)) = struct_field(e, KfxSymbol::Length) else {
                panic!("event length");
            };
            (*off, *len)
        })
        .collect();
    assert!(
        spans.contains(&(3, 4)),
        "link span before the image at offset 3, got {spans:?}"
    );
    assert!(
        spans.contains(&(8, 4)),
        "link span after the image shifted by the image's slot, got {spans:?}"
    );
}

#[test]
fn test_image_only_paragraph_keeps_block_shape() {
    // `<p><img/></p>` with no surrounding text keeps the plain
    // image-child shape — no interleave, no render: inline.
    let mut chapter = Chapter::new();

    let para_id = chapter.alloc_node(Node::new(Role::Paragraph));
    chapter.append_child(chapter.root(), para_id);

    let img_id = chapter.alloc_node(Node::new(Role::Image));
    chapter.semantics.set_src(img_id, "images/plate.jpg");
    chapter.append_child(para_id, img_id);

    let mut ctx = ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);

    let IonValue::List(elements) = ion else {
        panic!("storyline root must be a list");
    };
    let para = &elements[0];
    let Some(IonValue::List(content_list)) = struct_field(para, KfxSymbol::ContentList) else {
        panic!("paragraph must carry the image child");
    };
    assert_eq!(content_list.len(), 1);
    assert!(has_symbol_field(
        &content_list[0],
        KfxSymbol::Type,
        KfxSymbol::Image
    ));
    assert!(
        struct_field(&content_list[0], KfxSymbol::Render).is_none(),
        "a block image must not be stamped render: inline"
    );
}

#[test]
fn pictures_sized_in_ems_share_a_line_with_no_text() {
    // `<p><img/><img/></p>` at 1em: two `render: inline` pictures in order; an
    // unsized image alone in a paragraph stays a block.
    let mut chapter = Chapter::new();
    let glyph = chapter.styles.intern(ComputedStyle {
        height: Length::Em(1.0),
        ..ComputedStyle::default()
    });

    let line = chapter.alloc_node(Node::new(Role::Paragraph));
    chapter.append_child(chapter.root(), line);
    for src in ["images/a.png", "images/b.png"] {
        let mut img = Node::new(Role::Image);
        img.style = glyph;
        let img = chapter.alloc_node(img);
        chapter.semantics.set_src(img, src);
        chapter.append_child(line, img);
    }
    let plate = chapter.alloc_node(Node::new(Role::Paragraph));
    chapter.append_child(chapter.root(), plate);
    let img = chapter.alloc_node(Node::new(Role::Image));
    chapter.semantics.set_src(img, "images/plate.jpg");
    chapter.append_child(plate, img);

    let mut ctx = ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);

    let IonValue::List(elements) = ion else {
        panic!("storyline root must be a list");
    };
    let Some(IonValue::List(pictures)) = struct_field(&elements[0], KfxSymbol::ContentList) else {
        panic!("the line must carry its pictures");
    };
    assert_eq!(pictures.len(), 2);
    assert!(struct_field(&elements[0], KfxSymbol::Content).is_none());
    for picture in pictures {
        assert!(has_symbol_field(picture, KfxSymbol::Type, KfxSymbol::Image));
        assert!(has_symbol_field(
            picture,
            KfxSymbol::Render,
            KfxSymbol::Inline
        ));
    }
    let id = |picture: &IonValue| match struct_field(picture, KfxSymbol::Id) {
        Some(IonValue::Int(id)) => *id,
        other => panic!("a picture must carry its id, got {other:?}"),
    };
    assert!(id(&pictures[0]) < id(&pictures[1]), "in document order");

    let Some(IonValue::List(block)) = struct_field(&elements[1], KfxSymbol::ContentList) else {
        panic!("the plate's paragraph must carry the image");
    };
    assert!(struct_field(&block[0], KfxSymbol::Render).is_none());
}

#[test]
fn test_captioned_figure_migrates_image_into_content_list() {
    // `<div class="pic"><img/>caption</div>`: image first, caption after.
    // The image migrates into the interleave, giving `content_list =
    // [image(render: inline), "caption"]` and no `content` field.
    let mut chapter = Chapter::new();

    let para_id = chapter.alloc_node(Node::new(Role::Paragraph));
    chapter.append_child(chapter.root(), para_id);

    // Image child first — no preceding text.
    let img_id = chapter.alloc_node(Node::new(Role::Image));
    chapter.semantics.set_src(img_id, "images/figure.jpg");
    chapter.append_child(para_id, img_id);

    // Caption text after the image.
    let caption = chapter.append_text("図の説明");
    let mut cap = Node::new(Role::Text);
    cap.text = caption;
    let cap_id = chapter.alloc_node(cap);
    chapter.append_child(para_id, cap_id);

    let mut ctx = ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);

    let IonValue::List(elements) = ion else {
        panic!("storyline root must be a list");
    };
    let para = &elements[0];
    assert!(
        struct_field(para, KfxSymbol::Content).is_none(),
        "captioned figure must NOT externalize the caption to a content entity \
         (that strands the image in an ignored content_list)"
    );
    let Some(IonValue::List(content_list)) = struct_field(para, KfxSymbol::ContentList) else {
        panic!("figure must carry a content_list");
    };
    assert_eq!(
        content_list.len(),
        2,
        "content_list must interleave [image, caption], got {content_list:?}"
    );
    assert!(
        has_symbol_field(&content_list[0], KfxSymbol::Type, KfxSymbol::Image),
        "the image must survive as the first content_list entry"
    );
    assert!(
        has_symbol_field(&content_list[0], KfxSymbol::Render, KfxSymbol::Inline),
        "a migrated in-run image is stamped render: inline (Amazon's shape)"
    );
    assert!(
        matches!(&content_list[1], IonValue::String(s) if s == "図の説明"),
        "the caption run follows the image, got {:?}",
        content_list[1]
    );
}

#[test]
fn test_tokens_to_ion_empty() {
    let tokens = TokenStream::new();
    let mut ctx = ExportContext::new();
    let ion = tokens_to_ion(&tokens, &mut ctx);

    assert_eq!(
        ion,
        IonValue::List(vec![]),
        "empty tokens must yield an empty List (not Null)"
    );
}

#[test]
fn test_empty_chapter_emits_empty_content_list() {
    let chapter = Chapter::new();
    let mut ctx = ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);
    assert_eq!(ion, IonValue::List(vec![]));
}

#[test]
fn test_heading_level_export() {
    use crate::formats::kfx::symbols::KfxSymbol;

    let mut chapter = Chapter::new();

    // Create an H2 heading
    let h2 = Node::new(Role::Heading(2));
    let h2_id = chapter.alloc_node(h2);
    chapter.append_child(chapter.root(), h2_id);

    // Add text content
    let text_range = chapter.append_text("Chapter Title");
    let mut text_node = Node::new(Role::Text);
    text_node.text = text_range;
    let text_id = chapter.alloc_node(text_node);
    chapter.append_child(h2_id, text_id);

    let mut ctx = ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);

    // Find the heading container in the output and verify yj.semantics.heading_level = 2
    fn find_heading_level(ion: &IonValue) -> Option<i64> {
        match ion {
            IonValue::Struct(fields) => {
                for (field_id, value) in fields {
                    if *field_id == KfxSymbol::YjSemanticsHeadingLevel as u64
                        && let IonValue::Int(level) = value
                    {
                        return Some(*level);
                    }
                }
                // Check content_list (children in KFX)
                for (field_id, value) in fields {
                    if *field_id == KfxSymbol::ContentList as u64
                        && let Some(level) = find_heading_level(value)
                    {
                        return Some(level);
                    }
                }
            }
            IonValue::List(items) => {
                for item in items {
                    if let Some(level) = find_heading_level(item) {
                        return Some(level);
                    }
                }
            }
            _ => {}
        }
        None
    }

    let heading_level = find_heading_level(&ion);
    assert_eq!(
        heading_level,
        Some(2),
        "Expected yj.semantics.heading_level = 2, got {:?}",
        heading_level
    );
}

#[test]
fn test_style_event_offsets_use_char_count() {
    // `append_text` counts characters, not bytes: Greek takes two or
    // more bytes a character.
    let mut builder = IonBuilder::new();

    // "Hello " = 6 chars, 6 bytes
    builder.append_text("Hello ");
    assert_eq!(builder.text_len(), 6);

    // "ὑπόληψις" = 8 chars, 17 bytes in UTF-8
    let greek_offset = builder.append_text("ὑπόληψις");
    assert_eq!(greek_offset, 6, "Greek text should start at char offset 6");
    assert_eq!(builder.text_len(), 14, "Total should be 14 chars (6 + 8)");

    // Verify byte length differs from char count
    assert_eq!(builder.accumulated_text.len(), 23); // 6 + 17 bytes
    assert_eq!(builder.accumulated_char_count, 14); // 6 + 8 chars
}

#[test]
fn test_layout_hints_for_heading() {
    let mut chapter = Chapter::new();
    let text_range = chapter.append_text("Chapter 1");
    let mut text_node = Node::new(Role::Text);
    text_node.text = text_range;
    let text_id = chapter.alloc_node(text_node);

    let heading = Node::new(Role::Heading(1));
    let heading_id = chapter.alloc_node(heading);
    chapter.append_child(heading_id, text_id);
    chapter.append_child(chapter.root(), heading_id);

    let mut ctx = crate::formats::kfx::context::ExportContext::new();
    ctx.register_section("test_section");
    let ion = build_storyline_ion(&chapter, &mut ctx);

    // Find layout_hints in the generated Ion
    fn find_layout_hints(ion: &IonValue) -> Option<Vec<u64>> {
        match ion {
            IonValue::Struct(fields) => {
                for (key, value) in fields {
                    if *key == sym!(LayoutHints)
                        && let IonValue::List(items) = value
                    {
                        return Some(
                            items
                                .iter()
                                .filter_map(|v| {
                                    if let IonValue::Symbol(s) = v {
                                        Some(*s)
                                    } else {
                                        None
                                    }
                                })
                                .collect(),
                        );
                    }
                    if let Some(hints) = find_layout_hints(value) {
                        return Some(hints);
                    }
                }
                None
            }
            IonValue::List(items) => {
                for item in items {
                    if let Some(hints) = find_layout_hints(item) {
                        return Some(hints);
                    }
                }
                None
            }
            _ => None,
        }
    }

    let hints = find_layout_hints(&ion);
    assert!(hints.is_some(), "Heading should have layout_hints");
    let hints = hints.unwrap();
    assert!(
        hints.contains(&(KfxSymbol::TreatAsTitle as u64)),
        "Heading layout_hints should contain treat_as_title"
    );
}

#[test]
fn test_layout_hints_for_figure() {
    let mut chapter = Chapter::new();

    let figure = Node::new(Role::Figure);
    let figure_id = chapter.alloc_node(figure);
    chapter.append_child(chapter.root(), figure_id);

    let mut ctx = crate::formats::kfx::context::ExportContext::new();
    ctx.register_section("test_section");
    let ion = build_storyline_ion(&chapter, &mut ctx);

    // Find layout_hints in the generated Ion
    fn find_layout_hints(ion: &IonValue) -> Option<Vec<u64>> {
        match ion {
            IonValue::Struct(fields) => {
                for (key, value) in fields {
                    if *key == sym!(LayoutHints)
                        && let IonValue::List(items) = value
                    {
                        return Some(
                            items
                                .iter()
                                .filter_map(|v| {
                                    if let IonValue::Symbol(s) = v {
                                        Some(*s)
                                    } else {
                                        None
                                    }
                                })
                                .collect(),
                        );
                    }
                    if let Some(hints) = find_layout_hints(value) {
                        return Some(hints);
                    }
                }
                None
            }
            IonValue::List(items) => {
                for item in items {
                    if let Some(hints) = find_layout_hints(item) {
                        return Some(hints);
                    }
                }
                None
            }
            _ => None,
        }
    }

    let hints = find_layout_hints(&ion);
    assert!(hints.is_some(), "Figure should have layout_hints");
    let hints = hints.unwrap();
    assert!(
        hints.contains(&(KfxSymbol::Figure as u64)),
        "Figure layout_hints should contain figure"
    );
}

#[test]
fn test_yj_classification_for_footnote_popup() {
    // `yj.classification` ($615) on a note's body.
    let mut chapter = Chapter::new();

    // Create a list item that represents an endnote
    let text_range = chapter.append_text("This is footnote content");
    let mut text_node = Node::new(Role::Text);
    text_node.text = text_range;
    let text_id = chapter.alloc_node(text_node);

    let endnote = Node::new(Role::ListItem);
    let endnote_id = chapter.alloc_node(endnote);
    chapter.append_child(endnote_id, text_id);
    chapter.append_child(chapter.root(), endnote_id);

    // Set epub:type to indicate this is an endnote
    chapter
        .semantics
        .set_epub_type(endnote_id, "endnote footnote");
    chapter.semantics.set_id(endnote_id, "note-1");

    let mut ctx = crate::formats::kfx::context::ExportContext::new();
    ctx.register_section("test_section");
    let ion = build_storyline_ion(&chapter, &mut ctx);

    // Find yj.classification in the generated Ion and check its value
    fn find_classification(ion: &IonValue) -> Option<u64> {
        match ion {
            IonValue::Struct(fields) => {
                for (key, value) in fields {
                    if *key == sym!(YjClassification)
                        && let IonValue::Symbol(sym) = value
                    {
                        return Some(*sym);
                    }
                    if let Some(found) = find_classification(value) {
                        return Some(found);
                    }
                }
                None
            }
            IonValue::List(items) => {
                for item in items {
                    if let Some(found) = find_classification(item) {
                        return Some(found);
                    }
                }
                None
            }
            _ => None,
        }
    }

    let classification = find_classification(&ion);
    assert!(
        classification.is_some(),
        "Endnote element should have yj.classification attribute"
    );
    assert_eq!(
        classification.unwrap(),
        KfxSymbol::YjChapternote as u64,
        "an endnote is a note at the end of its section"
    );
}

#[test]
fn each_kind_of_note_keeps_its_own_classification() {
    // `note_classification` and `note_epub_type` keep the three distinct.
    for (epub_type, classification) in [
        ("footnote", KfxSymbol::Footnote),
        ("endnote", KfxSymbol::YjChapternote),
        ("rearnote", KfxSymbol::YjEndnote),
        ("sidebar", KfxSymbol::YjSidenote),
    ] {
        assert_eq!(
            note_classification(epub_type),
            Some(classification as u64),
            "{epub_type} exports as its own classification"
        );
        assert_eq!(
            note_epub_type(classification as u64),
            Some(epub_type),
            "{epub_type} comes back from its own classification"
        );
    }
    assert_eq!(note_classification("bodymatter chapter"), None);
    assert_eq!(note_epub_type(KfxSymbol::Text as u64), None);
}

#[test]
fn a_note_body_arrives_as_its_epub_type() {
    let symbols = no_symbols();
    let storyline = IonValue::Struct(vec![(
        sym!(ContentList),
        IonValue::List(vec![IonValue::Struct(vec![
            (sym!(Type), IonValue::Symbol(KfxSymbol::Text as u64)),
            (
                sym!(YjClassification),
                IonValue::Symbol(KfxSymbol::YjChapternote as u64),
            ),
        ])]),
    )]);

    let stream = tokenize_storyline(&storyline, &symbols, None, None, None);
    let Some(KfxToken::StartElement(elem)) = stream.iter().next() else {
        panic!("expected an element");
    };
    assert_eq!(elem.get_semantic(SemanticTarget::EpubType), Some("endnote"));
}

/// [`has_symbol_field`] over the whole tree, not the root struct alone.
fn carries_symbol_field(ion: &IonValue, id: KfxSymbol, value: KfxSymbol) -> bool {
    if has_symbol_field(ion, id, value) {
        return true;
    }
    match ion {
        IonValue::Struct(fields) => fields
            .iter()
            .any(|(_, v)| carries_symbol_field(v, id, value)),
        IonValue::List(items) => items
            .iter()
            .any(|item| carries_symbol_field(item, id, value)),
        _ => false,
    }
}

/// One `Role::Paragraph` of text, wrapped in a `Role::Link` with href
/// `link` when given, with the ids of each.
fn note_chapter(link: Option<&str>) -> (Chapter, NodeId, Option<NodeId>) {
    let mut chapter = Chapter::new();
    let para = chapter.alloc_node(Node::new(Role::Paragraph));
    chapter.append_child(chapter.root(), para);

    let range = chapter.append_text("1. Virginia Woolf, On Being Ill.");
    let mut text = Node::new(Role::Text);
    text.text = range;
    let text_id = chapter.alloc_node(text);

    let link_id = link.map(|href| {
        let link_id = chapter.alloc_node(Node::new(Role::Link));
        chapter.append_child(para, link_id);
        chapter.semantics.set_href(link_id, href);
        chapter.append_child(link_id, text_id);
        link_id
    });
    if link_id.is_none() {
        chapter.append_child(para, text_id);
    }
    (chapter, para, link_id)
}

fn export_ctx_for_chapter() -> ExportContext {
    let mut ctx = ExportContext::new();
    ctx.register_section("test_section");
    ctx.begin_chapter_export(ChapterId(0));
    ctx
}

#[test]
fn a_footnote_body_states_the_page_foot_it_belongs_at() {
    // `footnote` pairs with `position: footer`; other kinds carry none.
    for (epub_type, classification, wants_footer) in [
        ("footnote", KfxSymbol::Footnote, true),
        ("endnote", KfxSymbol::YjChapternote, false),
    ] {
        let (mut chapter, para, _) = note_chapter(None);
        chapter.semantics.set_epub_type(para, epub_type);

        let mut ctx = export_ctx_for_chapter();
        let ion = build_storyline_ion(&chapter, &mut ctx);

        assert!(
            carries_symbol_field(&ion, KfxSymbol::YjClassification, classification),
            "{epub_type} body should carry its classification"
        );
        assert_eq!(
            carries_symbol_field(&ion, KfxSymbol::Position, KfxSymbol::Footer),
            wants_footer,
            "{epub_type} body position: footer"
        );
    }
}

#[test]
fn a_note_the_source_only_links_is_still_marked() {
    // No `epub:type` on the node: the `NoteRole` is the only source.
    let (chapter, para, _) = note_chapter(None);

    let mut ctx = export_ctx_for_chapter();
    ctx.set_note_roles(HashMap::from([(
        GlobalNodeId::new(ChapterId(0), para),
        NoteRole::Body,
    )]));
    let ion = build_storyline_ion(&chapter, &mut ctx);

    assert!(
        carries_symbol_field(&ion, KfxSymbol::YjClassification, KfxSymbol::YjEndnote),
        "an inferred note body is a yj.endnote, as Kindle Previewer has it"
    );
    assert!(!carries_symbol_field(
        &ion,
        KfxSymbol::Position,
        KfxSymbol::Footer
    ));
}

#[test]
fn a_note_reference_opens_the_note_over_the_page() {
    // Declared `epub:type` and `NoteRole` both reach `yj.display`.
    let (mut chapter, _, link) = note_chapter(Some("#note-1"));
    let link = link.expect("chapter built with a link");
    chapter.semantics.set_epub_type(link, "noteref");

    let mut ctx = export_ctx_for_chapter();
    let ion = build_storyline_ion(&chapter, &mut ctx);
    assert!(
        carries_symbol_field(&ion, KfxSymbol::YjDisplay, KfxSymbol::YjNote),
        "a declared noteref opens its note over the page"
    );

    let (chapter, _, link) = note_chapter(Some("#note-1"));
    let link = link.expect("chapter built with a link");
    let mut ctx = export_ctx_for_chapter();
    ctx.set_note_roles(HashMap::from([(
        GlobalNodeId::new(ChapterId(0), link),
        NoteRole::Reference,
    )]));
    let ion = build_storyline_ion(&chapter, &mut ctx);
    assert!(
        carries_symbol_field(&ion, KfxSymbol::YjDisplay, KfxSymbol::YjNote),
        "an inferred noteref opens its note over the page"
    );
}

#[test]
fn an_ordinary_link_navigates() {
    let (chapter, _, _) = note_chapter(Some("#chapter-3"));
    let mut ctx = export_ctx_for_chapter();
    let ion = build_storyline_ion(&chapter, &mut ctx);
    assert!(!carries_symbol_field(
        &ion,
        KfxSymbol::YjDisplay,
        KfxSymbol::YjNote
    ));
}

#[test]
fn a_note_reference_arrives_as_a_noteref() {
    // `yj.display` imports as an `epub:type` of `noteref`.
    let symbols = shared_symbols();
    let storyline = IonValue::Struct(vec![(
        sym!(ContentList),
        IonValue::List(vec![IonValue::Struct(vec![
            (sym!(Type), IonValue::Symbol(KfxSymbol::Text as u64)),
            (sym!(Content), IonValue::String("text".to_string())),
            (
                sym!(StyleEvents),
                IonValue::List(vec![IonValue::Struct(vec![
                    (sym!(Offset), IonValue::Int(0)),
                    (sym!(Length), IonValue::Int(1)),
                    (sym!(LinkTo), IonValue::Symbol(sym!(Anchor))),
                    (sym!(YjDisplay), IonValue::Symbol(KfxSymbol::YjNote as u64)),
                ])]),
            ),
        ])]),
    )]);

    let stream = tokenize_storyline(&storyline, &symbols, None, None, None);
    let Some(KfxToken::StartElement(elem)) = stream.iter().next() else {
        panic!("expected an element");
    };
    let span = elem.style_events.first().expect("expected a style event");
    assert_eq!(
        span.semantics.get(&SemanticTarget::EpubType).map(|s| &**s),
        Some("noteref")
    );
}

#[test]
fn a_list_that_resumes_counting_stays_ordered() {
    // `storyline`: a numbered list broken by prose, one list per item, each
    // with its `list_start_offset`.
    let symbols = no_symbols();
    let storyline = IonValue::Struct(vec![(
        sym!(ContentList),
        IonValue::List(vec![IonValue::Struct(vec![
            (sym!(Type), IonValue::Symbol(KfxSymbol::List as u64)),
            (sym!(ListStyle), IonValue::Symbol(KfxSymbol::Numeric as u64)),
            (sym!(ListStartOffset), IonValue::Int(7)),
        ])]),
    )]);

    let stream = tokenize_storyline(&storyline, &symbols, None, None, None);
    let Some(KfxToken::StartElement(elem)) = stream.iter().next() else {
        panic!("expected an element");
    };
    assert_eq!(elem.role, Role::OrderedList);
    assert_eq!(elem.list_start, Some(7));
}

#[test]
fn test_heading_with_border_exports_as_container() {
    // `build_storyline_ion` wraps a bordered element in `type: container`.
    use crate::style::{BorderStyle, ComputedStyle, Length};

    let mut chapter = Chapter::new();

    // Create a heading with border style
    let mut style = ComputedStyle::default();
    style.border_style_top = BorderStyle::Solid;
    style.border_width_top = Length::Px(2.0);
    let style_id = chapter.styles.intern(style);

    let mut h1 = Node::new(Role::Heading(1));
    h1.style = style_id;
    let h1_id = chapter.alloc_node(h1);
    chapter.append_child(chapter.root(), h1_id);

    // Add text content
    let text_range = chapter.append_text("Title with Border");
    let mut text_node = Node::new(Role::Text);
    text_node.text = text_range;
    let text_id = chapter.alloc_node(text_node);
    chapter.append_child(h1_id, text_id);

    let mut ctx = crate::formats::kfx::context::ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);

    // Helper to find element type and nested content_list structure
    fn find_container_structure(ion: &IonValue) -> Option<(u64, Option<u64>)> {
        match ion {
            IonValue::Struct(fields) => {
                let mut elem_type = None;
                let mut inner_type = None;

                for (key, value) in fields {
                    if *key == KfxSymbol::Type as u64
                        && let IonValue::Symbol(sym) = value
                    {
                        elem_type = Some(*sym);
                    }
                    if *key == KfxSymbol::ContentList as u64
                        && let IonValue::List(items) = value
                    {
                        for item in items {
                            if let Some((inner_elem_type, _)) = find_container_structure(item) {
                                inner_type = Some(inner_elem_type);
                                break;
                            }
                        }
                    }
                }

                if let Some(t) = elem_type {
                    return Some((t, inner_type));
                }
                None
            }
            IonValue::List(items) => {
                for item in items {
                    if let Some(result) = find_container_structure(item) {
                        return Some(result);
                    }
                }
                None
            }
            _ => None,
        }
    }

    let structure = find_container_structure(&ion);
    assert!(structure.is_some(), "Should find element structure");
    let (outer_type, inner_type) = structure.unwrap();

    assert_eq!(
        outer_type,
        KfxSymbol::Container as u64,
        "Heading with border should have type: container (not text)"
    );

    assert!(
        inner_type.is_some(),
        "Container should have nested content_list with inner element"
    );
    assert_eq!(
        inner_type.unwrap(),
        KfxSymbol::Text as u64,
        "Inner element should have type: text"
    );
}

#[test]
fn test_bordered_image_keeps_image_element_type() {
    use crate::style::{BorderStyle, ComputedStyle, Length};

    let mut chapter = Chapter::new();
    let mut style = ComputedStyle::default();
    style.border_style_top = BorderStyle::Solid;
    style.border_width_top = Length::Px(1.0);
    let style_id = chapter.styles.intern(style);

    let mut img = Node::new(Role::Image);
    img.style = style_id;
    let img_id = chapter.alloc_node(img);
    chapter.semantics.set_src(img_id, "images/fig1.png");
    chapter.append_child(chapter.root(), img_id);

    let mut ctx = ExportContext::new();
    ctx.resource_registry
        .register("images/fig1.png", &mut ctx.symbols);
    let ion = build_storyline_ion(&chapter, &mut ctx);

    let items = ion.as_list().expect("root content_list");
    assert_eq!(items.len(), 1);
    let fields = items[0].as_struct().expect("image element struct");
    let elem_type = fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::Type as u64)
        .and_then(|(_, v)| v.as_symbol());
    assert_eq!(
        elem_type,
        Some(KfxSymbol::Image as u64),
        "bordered image must stay type: image, not wrapped in type: container"
    );
}

#[test]
fn test_horizontal_rule_keeps_its_element_type() {
    // An `<hr>`, drawn by its border, exports as the bare `{style: linear,
    // type: horizontal_rule}`, read back as `Role::Rule`.
    use crate::style::{BorderStyle, ComputedStyle, Length};

    let mut chapter = Chapter::new();

    let mut style = ComputedStyle::default();
    style.border_style_top = BorderStyle::Solid;
    style.border_width_top = Length::Px(1.0);
    let style_id = chapter.styles.intern(style);

    let mut rule = Node::new(Role::Rule);
    rule.style = style_id;
    let rule_id = chapter.alloc_node(rule);
    chapter.append_child(chapter.root(), rule_id);

    let mut ctx = crate::formats::kfx::context::ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);

    fn collect_types(ion: &IonValue, out: &mut Vec<u64>) {
        match ion {
            IonValue::Struct(fields) => {
                for (k, v) in fields {
                    if *k == KfxSymbol::Type as u64
                        && let IonValue::Symbol(s) = v
                    {
                        out.push(*s);
                    }
                    collect_types(v, out);
                }
            }
            IonValue::List(items) => items.iter().for_each(|i| collect_types(i, out)),
            _ => {}
        }
    }

    let mut types = Vec::new();
    collect_types(&ion, &mut types);
    assert_eq!(
        types,
        vec![KfxSymbol::HorizontalRule as u64],
        "a bordered <hr> must export as one horizontal_rule element, \
         not a container wrapping an empty text block"
    );
}

/// An `<hr>` drawn by a CSS background picture keeps its
/// `background_image` symbol and `border_style: none` in its KFX style.
#[test]
fn ornament_hr_exports_its_background_and_suppressed_rule() {
    use crate::style::{BackgroundRepeat, BorderStyle, ComputedStyle};

    let mut chapter = Chapter::new();
    let mut style = ComputedStyle {
        background_image: Some("OEBPS/images/asterisks.jpg".to_string()),
        background_repeat: BackgroundRepeat::NoRepeat,
        ..Default::default()
    };
    style.border_style_top = BorderStyle::None;
    style.border_style_bottom = BorderStyle::None;
    let style_id = chapter.styles.intern(style);

    let mut rule = Node::new(Role::Rule);
    rule.style = style_id;
    let rule_id = chapter.alloc_node(rule);
    chapter.append_child(chapter.root(), rule_id);

    let mut ctx = crate::formats::kfx::context::ExportContext::new();
    // Mint the asset's short name and symbol ahead of the style lookup.
    let short = ctx
        .resource_registry
        .get_or_create_name("OEBPS/images/asterisks.jpg");
    let expected = ctx.symbols.get_or_intern(&short);

    let _ = build_storyline_ion(&chapter, &mut ctx);

    let (_, style) = ctx
        .style_registry
        .styles()
        .find(|(_, s)| s.get(KfxSymbol::BackgroundImage).is_some())
        .expect("the ornament's style carries a background_image");
    assert_eq!(
        style.get(KfxSymbol::BackgroundImage),
        Some(&crate::formats::kfx::style_schema::KfxValue::SymbolId(
            expected
        )),
        "background_image must name the external_resource by symbol"
    );
    assert_eq!(
        style.get(KfxSymbol::BackgroundRepeat),
        Some(&crate::formats::kfx::style_schema::KfxValue::Symbol(
            KfxSymbol::NoRepeat
        ))
    );
    assert_eq!(
        style.get(KfxSymbol::BorderStyleTop),
        Some(&crate::formats::kfx::style_schema::KfxValue::Symbol(
            KfxSymbol::None
        )),
        "an <hr> told to draw no border must say so, or the device rules its own line"
    );
}

#[test]
fn test_bordered_container_layout_follows_writing_mode() {
    // A bordered `type: container`'s `layout` is its children's
    // block-progression axis, keyed to the box's own writing mode:
    // `horizontal` for vertical text (縦書き), `vertical` for horizontal-tb.
    use crate::style::{BorderStyle, ComputedStyle, Length, WritingMode};

    fn container_layout_for(wm: WritingMode) -> Option<u64> {
        let mut chapter = Chapter::new();

        let mut style = ComputedStyle::default();
        style.border_style_top = BorderStyle::Solid;
        style.border_width_top = Length::Px(1.0);
        style.writing_mode = wm;
        let style_id = chapter.styles.intern(style);

        let mut boxed = Node::new(Role::Paragraph);
        boxed.style = style_id;
        let boxed_id = chapter.alloc_node(boxed);
        chapter.append_child(chapter.root(), boxed_id);

        let text_range = chapter.append_text("囲み");
        let mut text_node = Node::new(Role::Text);
        text_node.text = text_range;
        let text_id = chapter.alloc_node(text_node);
        chapter.append_child(boxed_id, text_id);

        let mut ctx = crate::formats::kfx::context::ExportContext::new();
        let ion = build_storyline_ion(&chapter, &mut ctx);

        fn find_container_layout(ion: &IonValue) -> Option<u64> {
            match ion {
                IonValue::Struct(fields) => {
                    let is_container = fields.iter().any(|(k, v)| {
                        *k == KfxSymbol::Type as u64
                            && matches!(v, IonValue::Symbol(s) if *s == KfxSymbol::Container as u64)
                    });
                    if is_container {
                        for (k, v) in fields {
                            if *k == KfxSymbol::Layout as u64
                                && let IonValue::Symbol(s) = v
                            {
                                return Some(*s);
                            }
                        }
                    }
                    fields.iter().find_map(|(k, v)| {
                        (*k == KfxSymbol::ContentList as u64)
                            .then(|| find_container_layout(v))
                            .flatten()
                    })
                }
                IonValue::List(items) => items.iter().find_map(find_container_layout),
                _ => None,
            }
        }

        find_container_layout(&ion)
    }

    assert_eq!(
        container_layout_for(WritingMode::VerticalRl),
        Some(KfxSymbol::Horizontal as u64),
        "vertical-rl (縦書き) box container must be layout: horizontal"
    );
    assert_eq!(
        container_layout_for(WritingMode::VerticalLr),
        Some(KfxSymbol::Horizontal as u64),
        "vertical-lr box container must be layout: horizontal"
    );
    assert_eq!(
        container_layout_for(WritingMode::HorizontalTb),
        Some(KfxSymbol::Vertical as u64),
        "horizontal-tb box container must be layout: vertical"
    );
}

#[test]
fn test_heading_without_border_exports_as_text() {
    // `build_storyline_ion` keeps an unbordered element `type: text`.
    let mut chapter = Chapter::new();

    // Create a heading without border style
    let h1 = Node::new(Role::Heading(1));
    let h1_id = chapter.alloc_node(h1);
    chapter.append_child(chapter.root(), h1_id);

    // Add text content
    let text_range = chapter.append_text("Title without Border");
    let mut text_node = Node::new(Role::Text);
    text_node.text = text_range;
    let text_id = chapter.alloc_node(text_node);
    chapter.append_child(h1_id, text_id);

    let mut ctx = crate::formats::kfx::context::ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);

    // Helper to find first element type
    fn find_first_element_type(ion: &IonValue) -> Option<u64> {
        match ion {
            IonValue::Struct(fields) => {
                for (key, value) in fields {
                    if *key == KfxSymbol::Type as u64
                        && let IonValue::Symbol(sym) = value
                    {
                        return Some(*sym);
                    }
                }
                None
            }
            IonValue::List(items) => {
                for item in items {
                    if let Some(result) = find_first_element_type(item) {
                        return Some(result);
                    }
                }
                None
            }
            _ => None,
        }
    }

    let elem_type = find_first_element_type(&ion);
    assert!(elem_type.is_some(), "Should find element type");

    assert_eq!(
        elem_type.unwrap(),
        KfxSymbol::Text as u64,
        "Heading without border should have type: text"
    );
}

#[test]
fn test_needs_container_wrapper_no_border() {
    let style = ComputedStyle::default();
    assert!(!needs_container_wrapper(&style));
}

#[test]
fn test_needs_container_wrapper_with_top_border() {
    let mut style = ComputedStyle::default();
    style.border_style_top = BorderStyle::Solid;
    style.border_width_top = Length::Px(1.0);
    assert!(needs_container_wrapper(&style));
}

#[test]
fn test_needs_container_wrapper_with_bottom_border() {
    let mut style = ComputedStyle::default();
    style.border_style_bottom = BorderStyle::Solid;
    style.border_width_bottom = Length::Px(2.0);
    assert!(needs_container_wrapper(&style));
}

#[test]
fn test_needs_container_wrapper_border_style_none() {
    let mut style = ComputedStyle::default();
    // A width with `BorderStyle::None` draws no border.
    style.border_style_top = BorderStyle::None;
    style.border_width_top = Length::Px(1.0);
    assert!(!needs_container_wrapper(&style));
}

#[test]
fn test_needs_container_wrapper_border_width_zero() {
    let mut style = ComputedStyle::default();
    // `BorderStyle::Solid` at zero width draws no border.
    style.border_style_top = BorderStyle::Solid;
    style.border_width_top = Length::Px(0.0);
    assert!(!needs_container_wrapper(&style));
}

/// A block opening with a floated, enlarged letter carries Kindle's
/// native drop cap: one character at 4em over 4 lines, at 3em over 3.
#[test]
fn a_floated_initial_becomes_a_native_drop_cap() {
    let mut chapter = Chapter::new();
    let p = chapter.alloc_node(Node::new(Role::Paragraph));
    chapter.append_child(chapter.root(), p);
    let mut cap = ComputedStyle::default();
    cap.float = crate::style::Float::Left;
    cap.font_size = Length::Px(64.0);
    let mut span = Node::new(Role::Inline);
    span.style = chapter.styles.intern(cap);
    let span = chapter.alloc_node(span);
    chapter.append_child(p, span);
    let mut letter = Node::new(Role::Text);
    letter.text = chapter.append_text("T");
    let letter = chapter.alloc_node(letter);
    chapter.append_child(span, letter);
    let mut rest = Node::new(Role::Text);
    rest.text = chapter.append_text("he rest.");
    let rest = chapter.alloc_node(rest);
    chapter.append_child(p, rest);
    assert_eq!(drop_cap_of(&chapter, p), Some((1, 4)));
    assert!(is_drop_cap_span(&chapter, span));

    let mut small = ComputedStyle::default();
    small.float = crate::style::Float::Left;
    small.font_size = Length::Px(48.0);
    chapter.node_mut(span).unwrap().style = chapter.styles.intern(small);
    assert_eq!(drop_cap_of(&chapter, p), Some((1, 3)));
}

/// An opaque background takes the wrapper Kindle Previewer paints a
/// block's `fill_color` on; a transparent one does not.
#[test]
fn a_block_background_needs_the_container_wrapper() {
    let mut style = ComputedStyle::default();
    style.background_color = Some(crate::style::Color::rgb(238, 238, 238));
    assert!(needs_container_wrapper(&style));
    style.background_color = Some(crate::style::Color::TRANSPARENT);
    assert!(!needs_container_wrapper(&style));
}

#[test]
fn test_nested_spans_link_containing_inline() {
    // `build_ir_from_tokens` nests an Inline "1." inside the Link over
    // "1. Easy Concurrency".
    let mut stream = TokenStream::new();
    let mut link_semantics = HashMap::new();
    link_semantics.insert(SemanticTarget::Href, "#chapter1".to_string());

    // Text: "1. Easy Concurrency"
    // Link: offset 0, length 19 (entire text)
    // Inline: offset 0, length 2 ("1.")
    stream.push(KfxToken::start_element(ElementStart {
        role: Role::Paragraph,
        node_id: None,
        id: None,
        semantics: HashMap::new(),
        content_ref: Some(ContentRef {
            name: "content_1".to_string(),
            index: 0,
        }),
        style_events: vec![
            SpanStart {
                role: Role::Link,
                node_id: None,
                semantics: link_semantics,
                offset: 0,
                length: 19,
                style_symbol: None,
                kfx_attrs: Vec::new(),
                ruby_annotation: None,
                ruby_pairs: Vec::new(),
            },
            SpanStart {
                role: Role::Inline,
                node_id: None,
                semantics: HashMap::new(),
                offset: 0,
                length: 2,
                style_symbol: None,
                kfx_attrs: Vec::new(),
                ruby_annotation: None,
                ruby_pairs: Vec::new(),
            },
        ],
        kfx_attrs: Vec::new(),
        style_symbol: None,
        style_name: None,
        needs_container_wrapper: false,
        has_block_children: false,
        container_layout: None,
        inline_style: Vec::new(),
        render_inline: false,
        is_image: false,
        layout_hints: Vec::new(),
        heading_level: None,
        source_element: None,
        word_boundaries: Vec::new(),
        column_span: None,
        row_span: None,
        column_format: Vec::new(),
        list_start: None,
        table_features: false,
        table_border_collapse: false,
        list_format: Default::default(),
    }));
    stream.end_element();

    let chapter = build_ir_from_tokens(&stream, &no_symbols(), Styles::default(), |_, _| {
        Some("1. Easy Concurrency".to_string())
    });

    // Paragraph → Link [href="#chapter1"] → Inline → Text "1.", then
    // Text " Easy Concurrency" as the Link's second child.
    let para_id = chapter.children(chapter.root()).next().unwrap();
    let para_children: Vec<_> = chapter.children(para_id).collect();

    assert_eq!(
        para_children.len(),
        1,
        "Paragraph should have one Link child"
    );

    let link_id = para_children[0];
    let link_node = chapter.node(link_id).unwrap();
    assert_eq!(link_node.role, Role::Link, "First child should be Link");
    assert_eq!(
        chapter.semantics.href(link_id),
        Some("#chapter1"),
        "Link should have href"
    );

    let link_children: Vec<_> = chapter.children(link_id).collect();
    assert_eq!(
        link_children.len(),
        2,
        "Link should have Inline + Text children"
    );

    // First child: Inline containing "1."
    let inline_id = link_children[0];
    let inline_node = chapter.node(inline_id).unwrap();
    assert_eq!(
        inline_node.role,
        Role::Inline,
        "First Link child should be Inline"
    );

    let inline_children: Vec<_> = chapter.children(inline_id).collect();
    assert_eq!(
        inline_children.len(),
        1,
        "Inline should have one Text child"
    );
    let inline_text = chapter.node(inline_children[0]).unwrap();
    assert_eq!(chapter.text(inline_text.text), "1.");

    // Second child: Text " Easy Concurrency"
    let text_id = link_children[1];
    let text_node = chapter.node(text_id).unwrap();
    assert_eq!(text_node.role, Role::Text);
    assert_eq!(chapter.text(text_node.text), " Easy Concurrency");
}

#[test]
fn test_flatten_inline_content_produces_non_overlapping_segments() {
    // `flatten_inline_content` over Link > Inline > Text("1.") + Text(" Easy"):
    // two non-overlapping segments, each with its accumulated state.

    let mut chapter = Chapter::new();

    // Create distinct styles (use different margin values to distinguish)
    let link_style = chapter.styles.intern(ComputedStyle::default());
    let mut inline_computed = ComputedStyle::default();
    inline_computed.margin_top = Length::Px(10.0);
    let inline_style = chapter.styles.intern(inline_computed);

    // Build tree: Link > Inline > Text("1.") + Text(" Easy")
    let text1_range = chapter.append_text("1.");
    let mut text1 = Node::new(Role::Text);
    text1.text = text1_range;
    let text1_id = chapter.alloc_node(text1);

    let text2_range = chapter.append_text(" Easy Concurrency");
    let mut text2 = Node::new(Role::Text);
    text2.text = text2_range;
    let text2_id = chapter.alloc_node(text2);

    // Create Inline containing text1
    let mut inline_node = Node::new(Role::Inline);
    inline_node.style = inline_style;
    let inline_id = chapter.alloc_node(inline_node);
    chapter.append_child(inline_id, text1_id);

    // Create Link containing Inline and text2
    let mut link_node = Node::new(Role::Link);
    link_node.style = link_style;
    let link_id = chapter.alloc_node(link_node);
    chapter.append_child(link_id, inline_id);
    chapter.append_child(link_id, text2_id);
    chapter.semantics.set_href(link_id, "#chapter1");

    // Flatten the Link subtree
    let mut segments = Vec::new();
    flatten_inline_content(&chapter, link_id, InlineState::default(), &mut segments);

    assert_eq!(segments.len(), 2, "Should have 2 non-overlapping segments");

    // First segment: "1." with Inline's style and Link's href
    let FlatSegment::Text { text, state } = &segments[0] else {
        panic!("First segment should be Text, got Image");
    };
    assert_eq!(text, "1.");
    assert_eq!(
        state.link_to,
        Some("#chapter1".to_string()),
        "First segment should have link_to from Link"
    );
    assert_eq!(
        state.style,
        Some(inline_style),
        "First segment should have Inline's style (innermost wins)"
    );

    // Second segment: " Easy Concurrency" with Link's style and Link's href
    let FlatSegment::Text { text, state } = &segments[1] else {
        panic!("Second segment should be Text, got Image");
    };
    assert_eq!(text, " Easy Concurrency");
    assert_eq!(
        state.link_to,
        Some("#chapter1".to_string()),
        "Second segment should have link_to from Link"
    );
    assert_eq!(
        state.style,
        Some(link_style),
        "Second segment should have Link's style"
    );
}

#[test]
fn test_flatten_linked_image_with_id_emits_anchor_carrier() {
    // `<a id="map1"><img/></a>` as a nav target: `flatten_inline_content`
    // emits a zero-length marker carrying the id just before the image.
    let mut chapter = Chapter::new();

    let img_id = chapter.alloc_node(Node::new(Role::Image));
    chapter.semantics.set_src(img_id, "images/map1.jpg");

    let link_id = chapter.alloc_node(Node::new(Role::Link));
    chapter.append_child(link_id, img_id);
    chapter.semantics.set_id(link_id, "map1");
    chapter.semantics.set_href(link_id, "Contents.xhtml#rmap1");

    let mut segments = Vec::new();
    flatten_inline_content(&chapter, link_id, InlineState::default(), &mut segments);

    assert_eq!(segments.len(), 2, "expected anchor marker + image");
    let FlatSegment::Marker { state } = &segments[0] else {
        panic!("first segment should be the anchor marker, got text or an image");
    };
    assert_eq!(state.element_id, Some("map1".to_string()));
    assert_eq!(
        state.node_id,
        Some(link_id),
        "marker must reference the id-bearing <a> node so its position is recorded"
    );
    assert!(
        matches!(segments[1], FlatSegment::Image { node_id } if node_id == img_id),
        "second segment should be the image itself"
    );
}

/// An empty `<a id=…>` between two runs marks a position inside the text
/// and adds nothing to it — the element's characters and every offset
/// after the anchor stay exactly as the source stated them.
#[test]
fn an_empty_id_element_marks_a_position_without_adding_a_character() {
    let mut chapter = Chapter::new();
    let para = chapter.alloc_node(Node::new(Role::Paragraph));

    let text_node = |chapter: &mut Chapter, text: &str| {
        let range = chapter.append_text(text);
        let mut node = Node::new(Role::Text);
        node.text = range;
        chapter.alloc_node(node)
    };
    let before = text_node(&mut chapter, "before");
    chapter.append_child(para, before);

    let anchor = chapter.alloc_node(Node::new(Role::Inline));
    chapter.semantics.set_id(anchor, "mid");
    chapter.append_child(para, anchor);

    let after = text_node(&mut chapter, "after");
    chapter.append_child(para, after);

    let mut segments = Vec::new();
    for child in chapter.children(para).collect::<Vec<_>>() {
        flatten_inline_content(&chapter, child, InlineState::default(), &mut segments);
    }

    let text: String = segments
        .iter()
        .filter_map(|s| match s {
            FlatSegment::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "beforeafter", "the marker contributes no characters");
    assert!(
        segments.iter().any(|s| matches!(
            s,
            FlatSegment::Marker { state } if state.element_id.as_deref() == Some("mid")
        )),
        "the id survives as a marker"
    );
}

#[test]
fn test_flatten_plain_linked_image_emits_no_anchor_carrier() {
    // Counterpart: an `<a href><img/></a>` with NO id is not an anchor
    // target, and no zero-width carrier is emitted — just the image.
    let mut chapter = Chapter::new();

    let img_id = chapter.alloc_node(Node::new(Role::Image));
    chapter.semantics.set_src(img_id, "images/plain.jpg");

    let link_id = chapter.alloc_node(Node::new(Role::Link));
    chapter.append_child(link_id, img_id);
    chapter.semantics.set_href(link_id, "https://example.com");

    let mut segments = Vec::new();
    flatten_inline_content(&chapter, link_id, InlineState::default(), &mut segments);

    assert_eq!(segments.len(), 1, "no id → no anchor carrier");
    assert!(matches!(segments[0], FlatSegment::Image { node_id } if node_id == img_id));
}

#[test]
fn test_anchor_inside_container_wrapper_uses_outer_id() {
    // `anchor_registry` puts an anchor inside a container-wrapped element (a
    // bordered heading) on the outer container's ID.
    use crate::model::ChapterId;
    use crate::style::{BorderStyle, ComputedStyle, Length};

    let mut chapter = Chapter::new();

    // Create a heading with border style (triggers container wrapper)
    let mut style = ComputedStyle::default();
    style.border_style_bottom = BorderStyle::Solid;
    style.border_width_bottom = Length::Px(1.0);
    let style_id = chapter.styles.intern(style);

    let mut h2 = Node::new(Role::Heading(2));
    h2.style = style_id;
    let h2_id = chapter.alloc_node(h2);
    chapter.append_child(chapter.root(), h2_id);

    // Add text content
    let text_range = chapter.append_text("All the Tools You Need");
    let mut text_node = Node::new(Role::Text);
    text_node.text = text_range;
    let text_id = chapter.alloc_node(text_node);
    chapter.append_child(h2_id, text_id);

    // Add an inline span with an ID (like <span id="p6"/>)
    let span_node = Node::new(Role::Inline);
    let span_id = chapter.alloc_node(span_node);
    chapter.append_child(h2_id, span_id);
    chapter.semantics.set_id(span_id, "p6");

    let mut ctx = crate::formats::kfx::context::ExportContext::new();

    // Set up the context with a chapter ID
    let chapter_id = ChapterId(1);
    ctx.begin_chapter_export(chapter_id);

    // Register the span as a link target.
    let target = GlobalNodeId::new(chapter_id, span_id);
    ctx.anchor_registry
        .register_internal_target(target, "chapter1.xhtml#p6");

    let _ion = build_storyline_ion(&chapter, &mut ctx);

    // Get the node position for p6
    let anchor_pos = ctx.anchor_registry.get_node_position(target);

    assert!(anchor_pos.is_some(), "Anchor for p6 should be created");

    let (fragment_id, _offset) = anchor_pos.unwrap();

    // Get the list of content IDs recorded for this chapter
    let content_ids = ctx.content_ids_by_chapter.get(&chapter_id);
    assert!(
        content_ids.is_some(),
        "Should have recorded content IDs for chapter"
    );
    let content_ids = content_ids.unwrap();
    assert!(
        content_ids.len() >= 2,
        "Container wrapper should create at least 2 content IDs (outer + inner), got {}",
        content_ids.len()
    );

    assert_eq!(
        fragment_id, content_ids[0],
        "Anchor should point to outer container ID ({}) not inner element ({})",
        content_ids[0], content_ids[1]
    );
}

#[test]
fn an_id_on_a_tate_chu_yoko_run_anchors_where_the_run_starts() {
    let mut chapter = Chapter::new();
    let p = chapter.alloc_node(Node::new(Role::Paragraph));
    chapter.append_child(chapter.root(), p);
    let before = chapter.append_text("からね");
    let before = chapter.alloc_node(Node::text(before));
    chapter.append_child(p, before);

    let mut tcy = ComputedStyle::default();
    tcy.text_combine_upright = crate::style::TextCombineUpright::All;
    let mut span = Node::new(Role::Inline);
    span.style = chapter.styles.intern(tcy);
    let span = chapter.alloc_node(span);
    chapter.append_child(p, span);
    chapter.semantics.set_id(span, "page_176");
    let run = chapter.append_text("!?");
    let run = chapter.alloc_node(Node::text(run));
    chapter.append_child(span, run);

    let mut ctx = ExportContext::new();
    ctx.document_writing_mode = KfxSymbol::VerticalRl;
    let chapter_id = ChapterId(1);
    ctx.begin_chapter_export(chapter_id);
    let target = GlobalNodeId::new(chapter_id, span);
    ctx.anchor_registry
        .register_internal_target(target, "c76C.xhtml#page_176");
    let _ion = build_storyline_ion(&chapter, &mut ctx);

    let (_, offset) = ctx
        .anchor_registry
        .get_node_position(target)
        .expect("the tate-chu-yoko run's id is an anchor");
    assert_eq!(offset, "からね".chars().count());
}

/// §7.7 — `list_style` names the marker that decides the tag: the five
/// that number their items make an `<ol>`, the bullets a `<ul>`.
#[test]
fn a_numbering_list_style_makes_an_ordered_list() {
    let symbols = shared_symbols();
    let role_of = |marker: KfxSymbol| {
        let storyline = IonValue::Struct(vec![(
            sym!(ContentList),
            IonValue::List(vec![IonValue::Struct(vec![
                (sym!(Type), IonValue::Symbol(KfxSymbol::List as u64)),
                (sym!(ListStyle), IonValue::Symbol(marker as u64)),
            ])]),
        )]);
        let stream = tokenize_storyline(&storyline, &symbols, None, None, None);
        let Some(KfxToken::StartElement(elem)) = stream.iter().next() else {
            panic!("expected an element");
        };
        elem.role
    };

    for marker in [
        KfxSymbol::Numeric,
        KfxSymbol::AlphaLower,
        KfxSymbol::AlphaUpper,
        KfxSymbol::RomanLower,
        KfxSymbol::RomanUpper,
    ] {
        assert_eq!(role_of(marker), Role::OrderedList, "{marker:?}");
    }
    for marker in [
        KfxSymbol::Disc,
        KfxSymbol::Circle,
        KfxSymbol::Square,
        KfxSymbol::Null,
    ] {
        assert_eq!(role_of(marker), Role::UnorderedList, "{marker:?}");
    }
}

#[test]
fn list_strips_authored_start_indent_and_marks_outside() {
    use crate::style::{ComputedStyle, Length, WritingMode};

    // Horizontal list strips margin-left & padding-left, keeps vertical margins.
    let mut h_chap = Chapter::new();
    let mut h_style = ComputedStyle::default();
    h_style.margin_left = Length::Px(32.0);
    h_style.padding_left = Length::Px(16.0);
    h_style.margin_top = Length::Em(1.0);
    let h_sid = h_chap.styles.intern(h_style);
    let mut ul = Node::new(Role::UnorderedList);
    ul.style = h_sid;
    let ul_id = h_chap.alloc_node(ul);
    h_chap.append_child(h_chap.root(), ul_id);

    let mut h_ctx = ExportContext::new();
    let h_ion = build_storyline_ion(&h_chap, &mut h_ctx);
    let items = h_ion.as_list().expect("root content_list");
    let fields = items[0].as_struct().expect("ul struct");
    assert!(
        fields.iter().any(|(k, v)| {
            *k == KfxSymbol::ListStylePosition as u64
                && v.as_symbol() == Some(KfxSymbol::Outside as u64)
        }),
        "list must emit list_style_position: outside"
    );
    let sym = fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::Style as u64)
        .and_then(|(_, v)| v.as_symbol())
        .expect("style symbol");
    let kfx_style = h_ctx.style_registry.style_by_symbol(sym).expect("style");
    assert!(kfx_style.get(KfxSymbol::MarginLeft).is_none());
    assert!(kfx_style.get(KfxSymbol::PaddingLeft).is_none());
    assert!(kfx_style.get(KfxSymbol::MarginTop).is_some());

    // Vertical-rl list strips margin-top & padding-top, keeps horizontal block margins.
    let mut v_chap = Chapter::new();
    let mut v_style = ComputedStyle::default();
    v_style.writing_mode = WritingMode::VerticalRl;
    v_style.margin_top = Length::Px(32.0);
    v_style.padding_top = Length::Px(16.0);
    v_style.margin_right = Length::Em(1.0);
    let v_sid = v_chap.styles.intern(v_style);
    let mut ol = Node::new(Role::OrderedList);
    ol.style = v_sid;
    let ol_id = v_chap.alloc_node(ol);
    v_chap.append_child(v_chap.root(), ol_id);

    let mut v_ctx = ExportContext::new();
    v_ctx.document_writing_mode = KfxSymbol::VerticalRl;
    let v_ion = build_storyline_ion(&v_chap, &mut v_ctx);
    let v_items = v_ion.as_list().expect("root content_list");
    let v_fields = v_items[0].as_struct().expect("ol struct");
    let v_sym = v_fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::Style as u64)
        .and_then(|(_, v)| v.as_symbol())
        .expect("style symbol");
    let v_kfx_style = v_ctx.style_registry.style_by_symbol(v_sym).expect("style");
    assert!(v_kfx_style.get(KfxSymbol::MarginTop).is_none());
    assert!(v_kfx_style.get(KfxSymbol::PaddingTop).is_none());
    assert!(v_kfx_style.get(KfxSymbol::MarginRight).is_some());
}

#[test]
fn parent_style_diff_emits_explicit_resets_and_omits_redundant_inheritance() {
    use crate::style::{ComputedStyle, FontStyle, TextTransform, WritingMode};

    let mut chapter = Chapter::new();
    let mut parent_style = ComputedStyle::default();
    parent_style.font_style = FontStyle::Italic;
    parent_style.text_transform = TextTransform::Uppercase;
    let parent_sid = chapter.styles.intern(parent_style);

    let mut child_reset = ComputedStyle::default();
    child_reset.font_style = FontStyle::Normal;
    child_reset.text_transform = TextTransform::None;
    let reset_sid = chapter.styles.intern(child_reset);

    let mut child_inherit = ComputedStyle::default();
    child_inherit.font_style = FontStyle::Italic;
    child_inherit.text_transform = TextTransform::Uppercase;
    let inherit_sid = chapter.styles.intern(child_inherit);

    let mut div = Node::new(Role::Container);
    div.style = parent_sid;
    let div_id = chapter.alloc_node(div);
    chapter.append_child(chapter.root(), div_id);

    let mut p_reset = Node::new(Role::Paragraph);
    p_reset.style = reset_sid;
    let p_reset_id = chapter.alloc_node(p_reset);
    chapter.append_child(div_id, p_reset_id);
    let t1 = chapter.append_text("normal");
    let mut tn1 = Node::new(Role::Text);
    tn1.text = t1;
    let tn1_id = chapter.alloc_node(tn1);
    chapter.append_child(p_reset_id, tn1_id);

    let mut p_inherit = Node::new(Role::Paragraph);
    p_inherit.style = inherit_sid;
    let p_inherit_id = chapter.alloc_node(p_inherit);
    chapter.append_child(div_id, p_inherit_id);
    let t2 = chapter.append_text("italic");
    let mut tn2 = Node::new(Role::Text);
    tn2.text = t2;
    let tn2_id = chapter.alloc_node(tn2);
    chapter.append_child(p_inherit_id, tn2_id);

    let mut ctx = ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);
    let container_fields = ion.as_list().unwrap()[0].as_struct().unwrap();
    let children = container_fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::ContentList as u64)
        .and_then(|(_, v)| v.as_list())
        .expect("children");
    let style_of = |item: &IonValue| -> u64 {
        item.as_struct()
            .unwrap()
            .iter()
            .find(|(k, _)| *k == KfxSymbol::Style as u64)
            .and_then(|(_, v)| v.as_symbol())
            .unwrap()
    };

    let reset_kfx = ctx
        .style_registry
        .style_by_symbol(style_of(&children[0]))
        .expect("reset child style");
    assert_eq!(
        reset_kfx.get(KfxSymbol::FontStyle),
        Some(&crate::formats::kfx::style_schema::KfxValue::Symbol(
            KfxSymbol::Normal
        ))
    );
    assert_eq!(
        reset_kfx.get(KfxSymbol::TextTransform),
        Some(&crate::formats::kfx::style_schema::KfxValue::Symbol(
            KfxSymbol::None
        ))
    );

    // Inheriting child produces an empty diff → falls back to default s0.
    assert_eq!(style_of(&children[1]), ctx.default_style_symbol);

    // Vertical baseline keeps working and nested horizontal child omits redundant mode.
    let mut v_ctx = ExportContext::new();
    v_ctx.document_writing_mode = KfxSymbol::VerticalRl;
    v_ctx.style_writing_mode_baseline = KfxSymbol::VerticalRl;
    let mut v_chap = Chapter::new();
    let mut h_parent = ComputedStyle::default();
    h_parent.writing_mode = WritingMode::HorizontalTb;
    h_parent.font_style = FontStyle::Italic;
    let hp_sid = v_chap.styles.intern(h_parent);
    let mut h_child = ComputedStyle::default();
    h_child.writing_mode = WritingMode::HorizontalTb;
    h_child.font_style = FontStyle::Italic;
    let hc_sid = v_chap.styles.intern(h_child);
    let p_sym = v_ctx.register_style_id_with_parent(
        hp_sid,
        crate::style::StyleId::DEFAULT,
        &v_chap.styles,
        None,
    );
    let c_sym = v_ctx.register_style_id_with_parent(hc_sid, hp_sid, &v_chap.styles, None);
    assert_ne!(p_sym, v_ctx.default_style_symbol);
    assert_eq!(c_sym, v_ctx.default_style_symbol);

    // Nested 1.2em inside 1.2em resolves via cascade to 1.44rem and does not compound.
    let mut f_chap = Chapter::new();
    let mut f_parent = ComputedStyle::default();
    f_parent.font_size = crate::style::Length::Px(19.2); // 1.2em * 16px
    let fp_sid = f_chap.styles.intern(f_parent);
    let mut f_child = ComputedStyle::default();
    f_child.font_size = crate::style::Length::Px(23.04); // 1.2em * 19.2px = 1.44rem
    let fc_sid = f_chap.styles.intern(f_child);
    let mut f_ctx = ExportContext::new();
    let fc_sym = f_ctx.register_style_id_with_parent(fc_sid, fp_sid, &f_chap.styles, None);
    let fc_kfx = f_ctx.style_registry.style_by_symbol(fc_sym).expect("font child");
    assert_eq!(
        fc_kfx.get(KfxSymbol::FontSize),
        Some(&crate::formats::kfx::style_schema::KfxValue::Dimensioned {
            value: 1.44,
            unit: KfxSymbol::Rem,
        })
    );
}

#[test]
fn table_emits_viewer_features_heuristic_columns_and_container_cells() {
    use crate::style::{BorderCollapse, ComputedStyle, Length};

    let mut chapter = Chapter::new();
    let mut t_style = ComputedStyle::default();
    t_style.border_collapse = BorderCollapse::Collapse;
    let t_sid = chapter.styles.intern(t_style);
    let mut table = Node::new(Role::Table);
    table.style = t_sid;
    let table_id = chapter.alloc_node(table);
    let root = chapter.root();
    chapter.append_child(root, table_id);

    let thead = chapter.alloc_node(Node::new(Role::TableHead));
    chapter.append_child(table_id, thead);
    let row = chapter.alloc_node(Node::new(Role::TableRow));
    chapter.append_child(thead, row);

    let mut cell_style = ComputedStyle::default();
    cell_style.min_width = Length::Px(100.0);
    let c_sid = chapter.styles.intern(cell_style);
    for text in ["A", "Longer header"] {
        let mut cell = Node::new(Role::TableCell);
        cell.style = c_sid;
        let cell_id = chapter.alloc_node(cell);
        chapter.append_child(row, cell_id);
        let tr = chapter.append_text(text);
        let mut tn = Node::new(Role::Text);
        tn.text = tr;
        let tid = chapter.alloc_node(tn);
        chapter.append_child(cell_id, tid);
    }

    let mut ctx = ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);
    assert!(ctx.has_tables);

    let table_fields = ion.as_list().unwrap()[0].as_struct().unwrap();
    assert!(
        table_fields
            .iter()
            .any(|(k, _)| *k == KfxSymbol::YjTableFeatures as u64)
    );
    assert!(table_fields.iter().any(|(k, v)| {
        *k == KfxSymbol::YjTableSelectionMode as u64
            && v.as_symbol() == Some(KfxSymbol::YjRegional as u64)
    }));
    assert!(table_fields.iter().any(|(k, v)| {
        *k == KfxSymbol::TableBorderCollapse as u64 && *v == IonValue::Bool(true)
    }));
    let col_fmt = table_fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::ColumnFormat as u64)
        .and_then(|(_, v)| v.as_list())
        .expect("column_format fallback generated");
    assert_eq!(col_fmt.len(), 2);

    let thead_fields = table_fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::ContentList as u64)
        .and_then(|(_, v)| v.as_list())
        .unwrap()[0]
        .as_struct()
        .unwrap();
    let row_fields = thead_fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::ContentList as u64)
        .and_then(|(_, v)| v.as_list())
        .unwrap()[0]
        .as_struct()
        .unwrap();
    let cell_fields = row_fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::ContentList as u64)
        .and_then(|(_, v)| v.as_list())
        .unwrap()[0]
        .as_struct()
        .unwrap();
    assert_eq!(
        cell_fields
            .iter()
            .find(|(k, _)| *k == KfxSymbol::Type as u64)
            .and_then(|(_, v)| v.as_symbol()),
        Some(KfxSymbol::Container as u64)
    );
    assert_eq!(
        cell_fields
            .iter()
            .find(|(k, _)| *k == KfxSymbol::Layout as u64)
            .and_then(|(_, v)| v.as_symbol()),
        Some(KfxSymbol::Vertical as u64)
    );
    let cell_inner = cell_fields
        .iter()
        .find(|(k, _)| *k == KfxSymbol::ContentList as u64)
        .and_then(|(_, v)| v.as_list())
        .expect("cell wraps inline text in inner text element");
    assert_eq!(
        cell_inner[0]
            .as_struct()
            .unwrap()
            .iter()
            .find(|(k, _)| *k == KfxSymbol::Type as u64)
            .and_then(|(_, v)| v.as_symbol()),
        Some(KfxSymbol::Text as u64)
    );
}

/// One exported storyline element: its own fields, and its style's properties.
struct Exported {
    kind: u64,
    fields: Vec<(u64, IonValue)>,
    style: crate::formats::kfx::style_registry::ComputedStyle,
}

impl Exported {
    /// `width=30%`: a dimensioned style property as `(value, unit)`.
    fn dim(&self, sym: KfxSymbol) -> Option<(f64, KfxSymbol)> {
        match self.style.get(sym) {
            Some(crate::formats::kfx::style_schema::KfxValue::Dimensioned { value, unit }) => {
                Some(((value * 1e3).round() / 1e3, *unit))
            }
            _ => None,
        }
    }

    /// A style property holding a symbol.
    fn sym(&self, sym: KfxSymbol) -> Option<KfxSymbol> {
        match self.style.get(sym) {
            Some(crate::formats::kfx::style_schema::KfxValue::Symbol(s)) => Some(*s),
            _ => None,
        }
    }

    fn field(&self, sym: KfxSymbol) -> Option<&IonValue> {
        get_field(&self.fields, sym as u64)
    }

    /// The widths of a table's `column_format`, in percent.
    fn column_widths(&self) -> Vec<Option<f64>> {
        self.field(KfxSymbol::ColumnFormat)
            .and_then(|v| v.as_list())
            .unwrap_or_default()
            .iter()
            .map(|col| {
                let width = get_field(col.as_struct()?, KfxSymbol::Width as u64)?;
                let value = get_field(width.as_struct()?, KfxSymbol::Value as u64)?;
                match value {
                    IonValue::Decimal(d) => d.replace('d', "e").parse().ok(),
                    IonValue::Float(f) => Some(*f),
                    IonValue::Int(i) => Some(*i as f64),
                    _ => None,
                }
            })
            .collect()
    }
}

/// Every element `body` exports to, in document order, under author `css`.
/// Its images `l.png` and `h.png` measure 400x300 and 1600x1200.
fn export_html(body: &str, css: &str) -> Vec<Exported> {
    export_html_in(body, css, KfxSymbol::HorizontalTb)
}

/// [`export_html`] in a document of writing mode `wm`.
fn export_html_in(body: &str, css: &str, wm: KfxSymbol) -> Vec<Exported> {
    fn walk(value: &IonValue, ctx: &ExportContext, out: &mut Vec<Exported>) {
        if let Some(items) = value.as_list() {
            for item in items {
                walk(item, ctx, out);
            }
            return;
        }
        let Some(fields) = value.unwrap_annotated().as_struct() else {
            return;
        };
        let symbol = |s: KfxSymbol| get_field(fields, s as u64).and_then(|v| v.as_symbol());
        if let Some(kind) = symbol(KfxSymbol::Type) {
            out.push(Exported {
                kind,
                fields: fields.to_vec(),
                style: symbol(KfxSymbol::Style)
                    .and_then(|s| ctx.style_registry.style_by_symbol(s))
                    .cloned()
                    .unwrap_or_default(),
            });
        }
        if let Some(children) = get_field(fields, KfxSymbol::ContentList as u64) {
            walk(children, ctx, out);
        }
    }
    let sheets = [(
        crate::style::Stylesheet::parse(css),
        crate::style::Origin::Author,
    )];
    let chapter =
        crate::html::compile_html(&format!("<html><body>{body}</body></html>"), &sheets);
    let mut ctx = ExportContext::new();
    ctx.document_writing_mode = wm;
    ctx.html_source = true;
    for (href, size) in [("l.png", (400, 300)), ("h.png", (1600, 1200))] {
        ctx.image_dimensions.insert(href.to_string(), size);
    }
    let ion = build_storyline_ion(&chapter, &mut ctx);
    let mut out = Vec::new();
    walk(&ion, &ctx, &mut out);
    out
}

fn of_kind(elements: &[Exported], kind: KfxSymbol) -> Vec<&Exported> {
    elements.iter().filter(|e| e.kind == kind as u64).collect()
}

const CELLS: &str = "<tr><td>a</td><td>b</td></tr>";

/// `border="1"` draws the table `outset` and each cell `inset`.
#[test]
fn a_table_border_attribute_draws_the_table_and_its_cells() {
    use KfxSymbol as S;
    let out = export_html(&format!("<table border='2'>{CELLS}</table>"), "");
    let table = of_kind(&out, S::Table)[0];
    assert_eq!(table.sym(S::BorderStyle), Some(S::Outset));
    assert_eq!(table.dim(S::BorderWeight), Some((0.9, S::Pt)));
    let cells = of_kind(&out, S::Container);
    assert_eq!(cells.len(), 2, "the bordered table keeps its own type");
    for cell in cells {
        assert_eq!(cell.sym(S::BorderStyle), Some(S::Inset));
        assert_eq!(cell.dim(S::BorderWeight), Some((0.45, S::Pt)));
    }

    let none = export_html(&format!("<table border='0'>{CELLS}</table>"), "");
    assert!(none.iter().all(|e| e.sym(S::BorderStyle).is_none()));
    let author = export_html(
        &format!("<table border='1'>{CELLS}</table>"),
        "td { border: 2px solid }",
    );
    assert_eq!(
        of_kind(&author, S::Container)[0].sym(S::BorderStyle),
        Some(S::Solid),
        "an author rule outranks the attribute"
    );
}

#[test]
fn cells_pad_and_centre_by_default_and_take_cellpadding_and_valign() {
    use KfxSymbol as S;
    let first_cell = |table: &str| of_kind(&export_html(table, ""), S::Container)[0].style.clone();
    let probe = |table: &str| {
        let cell = Exported {
            kind: 0,
            fields: Vec::new(),
            style: first_cell(table),
        };
        (
            cell.dim(S::PaddingTop),
            cell.dim(S::PaddingLeft),
            cell.sym(S::YjVerticalAlign),
        )
    };
    assert_eq!(
        probe(&format!("<table>{CELLS}</table>")),
        (
            Some((0.031, S::Lh)),
            Some((0.117, S::Percent)),
            Some(S::Center)
        )
    );
    // The percentage is of the table inside its border.
    assert_eq!(
        probe(&format!(
            "<table border='1' cellpadding='6' cellspacing='4'>{CELLS}</table>"
        )),
        (
            Some((0.188, S::Lh)),
            Some((0.705, S::Percent)),
            Some(S::Center)
        )
    );
    assert_eq!(
        probe(&format!("<table style='width:50%'>{CELLS}</table>")).1,
        Some((0.234, S::Percent))
    );
    assert_eq!(
        probe("<table><tr valign='top'><td>a</td></tr></table>").2,
        Some(S::Top)
    );

    let spaced = export_html(&format!("<table cellspacing='4'>{CELLS}</table>"), "");
    assert_eq!(
        of_kind(&spaced, S::Table)[0].dim(S::BorderSpacingHorizontal),
        Some((1.8, S::Pt))
    );
}

#[test]
fn column_widths_come_from_the_cells_that_state_them() {
    use KfxSymbol as S;
    let widths = |rows: &str| {
        let out = export_html(&format!("<table>{rows}</table>"), "");
        for cell in of_kind(&out, S::Container) {
            assert_eq!(cell.dim(S::Width), None, "the column carries the width");
        }
        of_kind(&out, S::Table)[0].column_widths()
    };
    assert_eq!(
        widths("<tr><td style='width:30%'>a</td><td>b</td></tr>"),
        [Some(30.0)]
    );
    assert_eq!(
        widths("<tr><td colspan='2'>wide</td></tr><tr><td width='40%'>a</td><td width='60%'>b</td></tr>"),
        [Some(40.0), Some(60.0)]
    );
    // A cell from the row above fills the first column.
    assert_eq!(
        widths("<tr><td rowspan='2'>a</td><td>b</td></tr><tr><td style='width:70%'>c</td></tr>"),
        [None, Some(70.0)]
    );
    assert_eq!(
        widths("<tr><td style='width:100px'>a</td><td style='width:5em'>b</td></tr>"),
        [Some(52.632), Some(42.105)]
    );
    assert_eq!(
        widths("<colgroup><col style='width:20%'/><col style='width:80%'/></colgroup><tr><td style='width:50%'>a</td><td>b</td></tr>"),
        [Some(20.0), Some(80.0)]
    );
}

#[test]
fn a_table_foot_is_a_footer_behind_the_body() {
    use KfxSymbol as S;
    let out = export_html(
        "<table><thead><tr><th>h</th></tr></thead><tfoot><tr><td>f</td></tr></tfoot><tbody><tr><td>b</td></tr></tbody></table>",
        "",
    );
    let sections: Vec<u64> = out
        .iter()
        .map(|e| e.kind)
        .filter(|k| [S::Header as u64, S::Body as u64, S::Footer as u64].contains(k))
        .collect();
    assert_eq!(
        sections,
        [S::Header as u64, S::Body as u64, S::Footer as u64]
    );
}

/// `(in line, width, height)` of the first image `body` exports.
type ImageBox = (bool, Option<(f64, KfxSymbol)>, Option<(f64, KfxSymbol)>);

fn image_box(body: &str, wm: KfxSymbol) -> ImageBox {
    let out = export_html_in(body, "", wm);
    let image = of_kind(&out, KfxSymbol::Image)[0];
    (
        image.field(KfxSymbol::Render).is_some(),
        image.dim(KfxSymbol::Width),
        image.dim(KfxSymbol::Height),
    )
}

/// A block image takes a width in percent of a 512px page.
#[test]
fn a_block_image_is_as_wide_as_its_share_of_the_page() {
    use KfxSymbol as S;
    let sized = |attrs: &str| {
        image_box(
            &format!("<p><img src='l.png' {attrs}/></p>"),
            S::HorizontalTb,
        )
    };
    let block = |width: f64| (false, Some((width, S::Percent)), None);
    for (attrs, width) in [
        ("", 78.125),
        ("width='200' height='150'", 39.063),
        ("style='width:200px'", 39.063),
        ("style='width:5em'", 15.625),
        ("style='width:5em;height:5em'", 15.625),
        ("style='height:3em'", 12.5),
        ("style='width:auto;height:1em'", 4.167),
        ("style='width:50%'", 50.0),
        ("style='width:40em'", 100.0),
        ("style='max-width:100%;max-height:100%'", 78.125),
    ] {
        assert_eq!(sized(attrs), block(width), "{attrs}");
    }
    assert_eq!(
        sized("style='height:50%'"),
        (false, None, Some((50.0, S::Percent)))
    );
    assert_eq!(
        image_box("<p><img src='h.png'/></p>", S::HorizontalTb),
        block(100.0)
    );
    // Of what the container leaves of the page.
    assert_eq!(
        image_box(
            "<div style='padding:0 2em'><img src='l.png'/></div>",
            S::HorizontalTb
        ),
        block(89.286)
    );
}

/// Vertical text sizes a block image down the page.
#[test]
fn a_block_image_in_vertical_text_takes_a_height() {
    use KfxSymbol as S;
    let sized =
        |attrs: &str| image_box(&format!("<p><img src='l.png' {attrs}/></p>"), S::VerticalRl);
    let block = |height: f64| (false, None, Some((height, S::Percent)));
    assert_eq!(sized(""), block(46.875));
    assert_eq!(sized("style='width:5em'"), block(9.375));
    assert_eq!(sized("style='height:3em'"), block(7.5));
    assert_eq!(sized("width='200' height='150'"), block(23.438));
    assert_eq!(
        sized("style='width:50%'"),
        (false, Some((50.0, S::Percent)), None)
    );
}

#[test]
fn an_image_on_a_line_of_text_is_sized_in_em() {
    use KfxSymbol as S;
    let em = |w: f64, h: f64| (true, Some((w, S::Em)), Some((h, S::Em)));
    let sized = |attrs: &str| {
        image_box(
            &format!("<p>text <img src='l.png' {attrs}/> tail</p>"),
            S::HorizontalTb,
        )
    };
    assert_eq!(sized(""), em(25.0, 18.75));
    assert_eq!(sized("style='width:1em;height:1em'"), em(1.0, 1.0));
    assert_eq!(sized("style='width:2em'"), em(2.0, 1.5));
    assert_eq!(sized("width='32' height='24'"), em(1.2, 0.9));
    // A clamp keeps the picture's shape, the page's own included.
    assert_eq!(sized("style='max-width:1em'"), em(1.0, 0.75));
    assert_eq!(
        image_box("<p>text<img src='h.png'/></p>", S::HorizontalTb),
        em(32.0, 24.0)
    );
    // Two images share a line; a break gives each its own.
    assert!(image_box("<p><img src='l.png'/><img src='l.png'/></p>", S::HorizontalTb).0);
    assert_eq!(
        image_box("<p><img src='l.png'/><br/><img src='l.png'/></p>", S::HorizontalTb).1,
        Some((78.125, S::Percent))
    );
}

#[test]
fn an_image_in_a_cell_or_an_svg_fits_its_box() {
    use KfxSymbol as S;
    assert_eq!(
        image_box(
            "<table><tr><td><img src='l.png'/></td></tr></table>",
            S::HorizontalTb
        ),
        (false, None, None)
    );
    let svg = |size: &str| {
        format!(
            "<div><svg xmlns='http://www.w3.org/2000/svg' {size} viewBox='0 0 400 300'>\
             <image width='400' height='300' href='l.png'/></svg></div>"
        )
    };
    let full = svg("width='100%' height='100%'");
    assert_eq!(
        image_box(&full, S::HorizontalTb),
        (false, Some((100.0, S::Percent)), None)
    );
    assert_eq!(
        image_box(&full, S::VerticalRl),
        (false, None, Some((100.0, S::Percent)))
    );
    assert_eq!(
        image_box(&svg("width='200' height='150'"), S::HorizontalTb).1,
        Some((39.063, S::Percent))
    );
}

/// `list_style` of every list and item `body` exports, in order.
fn list_markers(body: &str) -> Vec<(u64, Option<u64>)> {
    export_html(body, "")
        .iter()
        .filter(|e| [KfxSymbol::List as u64, KfxSymbol::Listitem as u64].contains(&e.kind))
        .map(|e| {
            assert_eq!(e.sym(KfxSymbol::ListStyle), None, "the element states it");
            (
                e.kind,
                e.field(KfxSymbol::ListStyle).and_then(|v| v.as_symbol()),
            )
        })
        .collect()
}

#[test]
fn a_list_states_its_marker_and_an_item_only_its_own() {
    use KfxSymbol as S;
    let list = |marker: S| (S::List as u64, Some(marker as u64));
    let item = (S::Listitem as u64, None);
    for (open, close, marker) in [
        ("<ul>", "</ul>", S::Disc),
        ("<ol>", "</ol>", S::Numeric),
        ("<ol type='A'>", "</ol>", S::AlphaUpper),
        ("<ol type='a'>", "</ol>", S::AlphaLower),
        ("<ol style='list-style-type:cjk-ideographic'>", "</ol>", S::CjkIdeographic),
        ("<ol style='list-style-type:decimal-leading-zero'>", "</ol>", S::DecimalLeadingZero),
        ("<ol style='list-style:upper-roman'>", "</ol>", S::RomanUpper),
        ("<ul style='list-style-type:square'>", "</ul>", S::Square),
        ("<ol style='list-style-type:hiragana'>", "</ol>", S::Numeric),
    ] {
        assert_eq!(
            list_markers(&format!("{open}<li>a</li><li>b</li>{close}")),
            [list(marker), item, item],
            "{open}"
        );
    }
    assert_eq!(
        list_markers("<ul><li>a<ul><li>b<ul><li>c</li></ul></li></ul></li></ul>"),
        [list(S::Disc), item, list(S::Circle), item, list(S::Square), item]
    );
    assert_eq!(
        list_markers("<ul><li>a</li><li style='list-style-type:none'>b</li></ul>"),
        [
            list(S::Disc),
            item,
            (S::Listitem as u64, Some(S::None as u64))
        ]
    );
}

#[test]
fn a_list_position_and_indent_follow_its_style() {
    use KfxSymbol as S;
    let out = export_html(
        "<ul style='list-style-position:inside;padding-left:3em'><li>a</li></ul>",
        "",
    );
    let list = of_kind(&out, S::List)[0];
    assert_eq!(
        list.field(S::ListStylePosition).and_then(|v| v.as_symbol()),
        Some(S::Inside as u64)
    );
    assert_eq!(list.dim(S::PaddingLeft), None, "the items carry it");
    let indent = |style: &str| {
        let out = export_html(&format!("<ul style='{style}'><li>a</li></ul>"), "");
        let item = of_kind(&out, S::Listitem)[0];
        let fields = item.field(S::ListIndent)?.as_struct()?;
        match get_field(fields, S::Value as u64)? {
            IonValue::Decimal(d) => d.parse::<f64>().ok(),
            _ => None,
        }
    };
    assert_eq!(indent("padding-left:3em"), Some(2.4));
    assert_eq!(indent("padding-left:40px"), Some(1.2));
    assert_eq!(indent("padding-left:10%"), Some(2.56));
    assert_eq!(indent("padding-left:3em;font-size:2em"), Some(4.8));
    assert_eq!(indent("padding-left:0"), None);
}

#[test]
fn a_list_without_markers_is_plain_blocks() {
    use KfxSymbol as S;
    let bare = |style: &str| {
        export_html(
            &format!("<ul style='list-style:none;{style}'><li>a</li><li>b</li></ul>"),
            "",
        )
    };
    let out = bare("padding:0");
    assert!(out.iter().all(|e| e.kind == S::Text as u64));
    assert_eq!(out[0].dim(S::PaddingLeft), None);
    assert_eq!(bare("")[0].dim(S::PaddingLeft), Some((4.688, S::Percent)));
}
