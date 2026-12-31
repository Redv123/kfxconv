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
    ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
    let mut stream = TokenStream::new();
    emit_text_with_tatechuyoko(
        "平成30年に、10人が来た。",
        (None, None),
        &mut ctx,
        &mut stream,
    );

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
        ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
        ctx.survey.style_writing_mode_baseline = KfxSymbol::VerticalRl;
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
    ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
    let mut stream = TokenStream::new();
    let url = "https://x.com/a/status/1?s=46&t=EO-Z25mFRRkE1REg";
    emit_text_with_tatechuyoko(url, (None, None), &mut ctx, &mut stream);
    emit_text_with_tatechuyoko("v1.2と1/2", (None, None), &mut ctx, &mut stream);
    assert!(
        !stream
            .iter()
            .any(|t| matches!(t, KfxToken::InlineElement(_))),
        "no digit run touching ASCII text combines"
    );

    let mut stream = TokenStream::new();
    emit_text_with_tatechuyoko("第12話「3」", (None, None), &mut ctx, &mut stream);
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
    ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
    let mut stream = TokenStream::new();
    emit_text_with_tatechuyoko(
        "A1とB1、4K、OK、A10、B1F",
        (None, None),
        &mut ctx,
        &mut stream,
    );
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
    ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
    let mut stream = TokenStream::new();
    emit_text_with_tatechuyoko("平成100年", (None, None), &mut ctx, &mut stream);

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
    ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
    ctx.survey.style_writing_mode_baseline = KfxSymbol::VerticalRl;
    ctx.survey.content_language = "ja".to_string();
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
    ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
    ctx.survey.style_writing_mode_baseline = KfxSymbol::VerticalRl;
    ctx.survey.content_language = "ja".to_string();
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
    ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
    ctx.survey.style_writing_mode_baseline = KfxSymbol::VerticalRl;
    ctx.survey.content_language = "zh-tw".to_string();
    let tokens = ir_to_tokens(&chapter, &mut ctx);

    assert!(
        !tokens
            .iter()
            .any(|t| matches!(t, KfxToken::InlineElement(_))),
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
    ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
    ctx.survey.content_language = "zh-tw".to_string();
    let mut stream = TokenStream::new();
    emit_text_with_tatechuyoko(
        "　　「……所以說，沒事了……」",
        (None, None),
        &mut ctx,
        &mut stream,
    );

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
    ctx.survey.content_language = "ja".to_string();
    let ion = tokens_to_ion(&stream, &mut ctx);
    let list =
        first_word_boundaries(&ion).expect("stale Japanese boundaries should fall back to IPADIC");
    assert_eq!(list.iter().sum::<i64>(), 5);
    assert_ne!(list, vec![0, 99]);
}

/// In a Japanese book, an element stated to be Chinese is not cut into Japanese
/// words. The element's own language decides, not that of a run inside it.
#[cfg(feature = "ja-segment")]
#[test]
fn chinese_text_in_a_japanese_book_takes_no_japanese_segmentation() {
    for (body, expected) in [
        ("<p>学生です</p>", Some(vec![0, 2, 0, 2])),
        ("<p lang='zh-Hans'>学生 <b>学生</b></p>", None),
        ("<div lang='zh-TW'><p>学生</p><p>学生</p></div>", None),
        (
            "<table lang='zh-Hans'><tr><td style='border:1px solid'>学生</td></tr></table>",
            None,
        ),
        (
            "<p>学生<span lang='zh-Hant'>学生</span>学生</p>",
            Some(vec![0, 2, 0, 2, 0, 2]),
        ),
        ("<p>学生<b lang='en'>学生</b></p>", Some(vec![0, 2, 0, 2])),
    ] {
        let mut ctx = ExportContext::new();
        ctx.survey.content_language = "ja".to_string();
        let (out, ctx) = export_html_into(body, "", ctx);
        let lists: Vec<Vec<i64>> = out
            .iter()
            .filter_map(|e| e.field(KfxSymbol::WordBoundaryList)?.as_list())
            .map(|l| l.iter().filter_map(|v| v.as_int()).collect())
            .collect();
        assert_eq!(lists.first().cloned(), expected, "{body}");
        // The text of a wrapped element states its container's language.
        if expected.is_none() {
            for text in of_kind(&out, KfxSymbol::Text) {
                let style = text
                    .field(KfxSymbol::Style)
                    .and_then(|s| s.as_symbol())
                    .unwrap();
                assert!(ctx.style_registry.language(style).is_some(), "{body}");
            }
        }
    }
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
        ctx.survey.content_language = "ja".to_string();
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
fn test_build_ir_with_heading() {
    let mut stream = TokenStream::new();
    stream.push(KfxToken::start_element(ElementStart {
        content_ref: Some(ContentRef {
            name: "content_1".to_string(),
            index: 0,
        }),
        // A `$790` level alone never promotes; the "heading" hint
        // accompanies it.
        layout_hints: vec!["heading".to_string()],
        heading_level: Some("2".to_string()),
        ..ElementStart::new(Role::Heading(2))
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
fn overlapping_spans_nest_and_split_the_text() {
    let mut link = SpanStart::new(Role::Link, 7, 8);
    link.set_semantic(SemanticTarget::Href, "#c1".to_string());
    let mut stream = TokenStream::new();
    stream.push(KfxToken::start_element(ElementStart {
        content_ref: Some(ContentRef {
            name: "content_1".to_string(),
            index: 0,
        }),
        style_events: vec![link, SpanStart::new(Role::Inline, 7, 2)],
        ..ElementStart::new(Role::Paragraph)
    }));
    stream.end_element();
    let chapter = build_ir_from_tokens(&stream, &no_symbols(), Styles::default(), |_, _| {
        Some("Hello, 1. world!".to_string())
    });

    let kids = |id| -> Vec<(NodeId, Role, &str)> {
        chapter
            .children(id)
            .map(|c| (c, chapter.node(c).unwrap()))
            .map(|(c, n)| (c, n.role, chapter.text(n.text)))
            .collect()
    };
    let para = kids(kids(chapter.root())[0].0);
    assert_eq!(para.len(), 3);
    assert_eq!((para[0].1, para[0].2), (Role::Text, "Hello, "));
    assert_eq!((para[2].1, para[2].2), (Role::Text, "!"));
    assert_eq!(para[1].1, Role::Link);
    assert_eq!(chapter.semantics.href(para[1].0), Some("#c1"));
    let link = kids(para[1].0);
    assert_eq!(link.len(), 2);
    assert_eq!(link[0].1, Role::Inline);
    assert_eq!(kids(link[0].0)[0].2, "1.");
    assert_eq!((link[1].1, link[1].2), (Role::Text, " world"));
}

/// A paragraph whose text arrives as interleave runs (no content ref):
/// its style_events offset into the joined run space where the nested
/// child element counts ONE position, and apply to the runs they overlap.
#[test]
fn test_interleave_style_events_apply_to_runs() {
    let mut stream = TokenStream::new();
    stream.push(KfxToken::start_element(ElementStart {
        id: Some(50),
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
            inline_style: None,
            kfx_attrs: Vec::new(),
        }],
        ..ElementStart::new(Role::Paragraph)
    }));
    stream.push(KfxToken::Text("「いや".to_string()));
    // Nested tate-chu-yoko run: 2 characters of its own, one position
    // in the parent's event space.
    stream.push(KfxToken::start_element(ElementStart {
        id: Some(51),
        content_ref: Some(ContentRef {
            name: "content_1".to_string(),
            index: 0,
        }),
        render_inline: true,
        ..ElementStart::new(Role::Paragraph)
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
    marker.set_semantic(SemanticTarget::Alt, "note 1".to_string());
    let mut para = ElementStart::new(Role::Paragraph);
    let mut reading = SpanStart::new(Role::Ruby, 3, 1);
    reading.ruby_annotation = Some("いち".to_string());
    para.style_events = vec![marker, reading];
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
    assert_eq!(chapter.semantics.alt(link), Some("note 1"));
    // The reading goes around the child, inside the link.
    let ruby = chapter.children(link).next().unwrap();
    assert_eq!(chapter.node(ruby).unwrap().role, Role::Ruby);
    let parts: Vec<_> = chapter.children(ruby).collect();
    assert_eq!(chapter.node(parts[0]).unwrap().role, Role::Inline);
    let digit = chapter.children(parts[0]).next().unwrap();
    assert_eq!(chapter.text(chapter.node(digit).unwrap().text), "1");
    assert_eq!(chapter.node(parts[1]).unwrap().role, Role::RubyText);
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
        id: Some(50),
        style_events: vec![SpanStart {
            role: Role::Ruby,
            node_id: None,
            semantics: HashMap::new(),
            offset: 6,
            length: 1,
            style_symbol: None,
            ruby_annotation: Some("たが".to_string()),
            ruby_pairs: Vec::new(),
            inline_style: None,
            kfx_attrs: Vec::new(),
        }],
        ..ElementStart::new(Role::Paragraph)
    }));
    stream.push(KfxToken::Text("「いや".to_string()));
    stream.push(KfxToken::start_element(ElementStart {
        id: Some(51),
        content_ref: Some(ContentRef {
            name: "content_1".to_string(),
            index: 0,
        }),
        render_inline: true,
        ..ElementStart::new(Role::Paragraph)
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

/// A picture on a line of text, or sized in em, is a `render: inline` entry
/// among the runs; one alone in its paragraph is a block.
#[test]
fn a_picture_on_a_line_interleaves_with_its_text() {
    let img = "<img src='l.png'>";
    let em = "<img src='l.png' style='height:1em'>";
    for (body, shape) in [
        (
            format!("<p>（河出{img}文庫）</p>"),
            vec!["（河出", "inline", "文庫）"],
        ),
        (format!("<p>{img}図の説明</p>"), vec!["inline", "図の説明"]),
        (format!("<p>{em}{em}</p>"), vec!["inline", "inline"]),
        (format!("<p>{img}</p>"), vec!["block"]),
    ] {
        let out = export_html(&body, "");
        assert!(out[0].field(KfxSymbol::Content).is_none(), "{body}");
        let entries = out[0]
            .field(KfxSymbol::ContentList)
            .and_then(|l| l.as_list())
            .unwrap();
        let got: Vec<&str> = entries
            .iter()
            .map(|entry| match entry {
                IonValue::String(text) => text.as_str(),
                image => {
                    assert!(has_symbol_field(image, KfxSymbol::Type, KfxSymbol::Image));
                    match has_symbol_field(image, KfxSymbol::Render, KfxSymbol::Inline) {
                        true => "inline",
                        false => "block",
                    }
                }
            })
            .collect();
        assert_eq!(got, shape, "{body}");
    }
}

/// Style events never overlap: nested spans split into runs, and a picture
/// among them takes one position.
#[test]
fn style_events_split_nested_spans_and_count_a_picture_once() {
    for (body, spans) in [
        (
            "<p>pre<a href='http://e.com'>link<img src='l.png'>tail</a>post</p>",
            &[(3, 4), (7, 1), (8, 4)][..],
        ),
        (
            "<p><a href='http://e.com'><b>1.</b> Easy</a></p>",
            &[(0, 2), (2, 5)][..],
        ),
    ] {
        let out = export_html(body, "");
        let events = out[0]
            .field(KfxSymbol::StyleEvents)
            .and_then(|e| e.as_list())
            .unwrap();
        let int = |event, field| struct_field(event, field).and_then(|v| v.as_int()).unwrap();
        let got: Vec<(i64, i64)> = events
            .iter()
            .filter(|e| struct_field(e, KfxSymbol::LinkTo).is_some())
            .map(|e| (int(e, KfxSymbol::Offset), int(e, KfxSymbol::Length)))
            .collect();
        assert_eq!(got, spans, "{body}");
    }
}

/// Text in another language than the book's says so on every style it takes,
/// inherited or not: a style stating none is stamped with the book's.
#[test]
fn text_in_another_language_keeps_it_on_every_style() {
    let languages = |body: &str| {
        let mut ctx = ExportContext::new();
        ctx.survey.content_language = "zh-tw".to_string();
        let (out, ctx) = export_html_into(body, "", ctx);
        let language = |style: &crate::formats::kfx::style_registry::ComputedStyle| match style
            .get(KfxSymbol::Language)
        {
            Some(crate::formats::kfx::style_schema::KfxValue::String(s)) => s.clone(),
            _ => "book".to_string(),
        };
        let text = of_kind(&out, KfxSymbol::Text)
            .into_iter()
            .next_back()
            .unwrap();
        let mut got = vec![language(&text.style)];
        if let Some(events) = text.field(KfxSymbol::StyleEvents).and_then(|e| e.as_list()) {
            got.extend(events.iter().map(|e| {
                let style = struct_field(e, KfxSymbol::Style).and_then(|s| s.as_symbol());
                language(ctx.style_registry.style_by_symbol(style.unwrap()).unwrap())
            }));
        }
        got.join(" ")
    };
    for (body, expected) in [
        (
            "<p lang='zh-Hans'>a <b>b</b> <a href='http://e.com'>c</a></p>",
            "zh-hans zh-hans zh-hans",
        ),
        ("<div lang='zh-Hans'><p>a</p><p>b</p></div>", "zh-hans"),
        ("<p>a <b>b</b></p>", "book book"),
        ("<p>a <span lang='zh_CN'>b</span></p>", "book zh-cn"),
        ("<p>a <span lang=' EN-us '>b</span></p>", "book en-us"),
        ("<p>a <span lang='yue'>b</span></p>", "book yue"),
        (
            "<p>a <span lang='zh-Hans'>b <span lang='zh-Hant'>c</span></span></p>",
            "book zh-hans zh-hant",
        ),
    ] {
        assert_eq!(languages(body), expected, "{body}");
    }
}

/// A strut as long as the page and the content beside it, both in the middle
/// of the line, centre a page: store KFX keep them as inline containers.
#[test]
fn a_centred_page_keeps_its_strut_and_content_in_line() {
    use KfxSymbol as S;
    let layouts = |body: &str, strut: &str, wm: S| {
        let css =
            format!(
            "i, .c {{ display: inline-block; vertical-align: middle }} .c {{ writing-mode: {} }}
             i {{ {strut} }}",
            if wm == S::VerticalRl { "vertical-rl" } else { "horizontal-tb" },
        );
        export_html_over(body, &css, wm, wm)
            .0
            .iter()
            .filter(|e| e.kind == S::Container as u64)
            .map(|e| {
                assert_eq!(
                    e.field(S::Render).and_then(|r| r.as_symbol()),
                    Some(S::Inline as u64)
                );
                e.field(S::Layout).and_then(|l| l.as_symbol()).unwrap()
            })
            .collect::<Vec<_>>()
    };
    let page = "<div><i></i><div class='c'><p>text</p></div></div>";
    let across_vertical = "writing-mode: horizontal-tb; width: 100%";
    assert_eq!(
        layouts(page, across_vertical, S::VerticalRl),
        [S::Vertical as u64, S::Horizontal as u64]
    );
    assert_eq!(
        layouts(
            page,
            "writing-mode: vertical-rl; height: 100%",
            S::HorizontalTb
        ),
        [S::Horizontal as u64, S::Vertical as u64]
    );
    // Any other inline-block is none of it.
    for (body, strut) in [
        (page, "writing-mode: horizontal-tb; width: 50%"),
        (
            "<div><i>x</i><div class='c'><p>text</p></div></div>",
            across_vertical,
        ),
        (
            "<div><i></i><div class='c'><p>a</p></div><p>b</p></div>",
            across_vertical,
        ),
    ] {
        assert!(
            layouts(body, strut, S::VerticalRl).is_empty(),
            "{body} {strut}"
        );
    }
}

/// A reading over a picture or a run set as one glyph covers its place in the
/// line, whatever else is on it.
#[test]
fn a_ruby_event_covers_an_inline_element() {
    let combined = "<span class='t'>!!</span>";
    for (base, body, offset) in [
        (
            "l.png",
            "<p>白く<ruby><img src='l.png'><rt>ラン</rt></ruby>形</p>",
            2,
        ),
        (
            "l.png",
            "<p><img src='l.png'><ruby><img src='l.png'><rt>ラン</rt></ruby>形</p>",
            1,
        ),
        (
            "!!",
            &format!("<p>白く<ruby>{combined}<rt>ラン</rt></ruby>形</p>"),
            2,
        ),
    ] {
        let css = "p { writing-mode: vertical-rl } .t { text-combine-upright: all }";
        let (out, _) = export_html_over(body, css, KfxSymbol::VerticalRl, KfxSymbol::VerticalRl);
        let events = out[0]
            .field(KfxSymbol::StyleEvents)
            .and_then(|e| e.as_list());
        let ruby = events
            .unwrap_or_default()
            .iter()
            .find(|e| struct_field(e, KfxSymbol::RubyName).is_some())
            .unwrap_or_else(|| panic!("no reading over {base} in {body}"));
        let int = |s| struct_field(ruby, s).and_then(|v| v.as_int());
        let place = (int(KfxSymbol::Offset), int(KfxSymbol::Length));
        assert_eq!(place, (Some(offset), Some(1)), "{body}");
    }
}

/// A link over a picture is an event over its place in the line, also where the
/// picture stands alone, which keeps the size of a block image.
#[test]
fn a_link_event_covers_a_picture() {
    use KfxSymbol as S;
    let img = "<img src='l.png'/>";
    let web = format!("<a href='https://example.com/'>{img}</a>");
    let note = format!("<a epub:type='noteref' href='https://example.com/'><sup>{img}</sup></a>");
    let block = Some((78.125, S::Percent));
    let line = Some((25.0, S::Em));
    // The same size, counted in the smaller em of a `<sup>`.
    let raised = Some((30.012, S::Em));
    // (body, the event's offset, whether it opens a note, the picture's width)
    for (body, event, width) in [
        (format!("<p>白く{web}形</p>"), Some((2, false)), line),
        (format!("<p>白く{note}形</p>"), Some((2, true)), raised),
        (format!("<p>{web}形</p>"), Some((0, false)), line),
        (format!("<p>{img}{web}</p>"), Some((1, false)), line),
        (format!("<p>{web}</p>"), Some((0, false)), block),
        (web.clone(), Some((0, false)), block),
        (format!("<p>{img}</p>"), None, block),
        // A link that reaches nothing leaves the picture as it is.
        (format!("<p><a href='#none'>{img}</a></p>"), None, block),
    ] {
        let out = export_html(&body, "");
        let events = out[0].field(S::StyleEvents).and_then(|e| e.as_list());
        let found = events.unwrap_or_default().iter().find_map(|e| {
            struct_field(e, S::LinkTo)?;
            assert_eq!(struct_field(e, S::Length)?.as_int(), Some(1), "{body}");
            let note = has_symbol_field(e, S::YjDisplay, S::YjNote);
            Some((struct_field(e, S::Offset)?.as_int()?, note))
        });
        assert_eq!(found, event, "{body}");
        for picture in of_kind(&out, S::Image) {
            let inline = picture.field(S::Render).is_some();
            assert_eq!(inline, event.is_some(), "{body}");
            assert_eq!(picture.dim(S::Width), width, "{body}");
        }
    }
}

/// `text-emphasis` sets a style and a color in either order, and a value left
/// out goes back to its initial one.
#[test]
fn text_emphasis_sets_the_marks_and_their_color() {
    use crate::formats::kfx::style_schema::KfxValue;
    use KfxSymbol as S;
    let red = KfxValue::Integer(0xffff_0000);
    let dot = Some(S::FilledDot);
    for (css, marks, color) in [
        ("text-emphasis: filled dot red", dot, Some(&red)),
        ("text-emphasis: red dot", dot, Some(&red)),
        ("-webkit-text-emphasis: dot #f00", dot, Some(&red)),
        ("-epub-text-emphasis: dot red !important", dot, Some(&red)),
        ("text-emphasis: dot red; text-emphasis: dot", dot, None),
        (
            "text-emphasis: dot red; text-emphasis: dot bogus",
            dot,
            Some(&red),
        ),
        ("text-emphasis: dot red; text-emphasis: none", None, None),
        (
            "text-emphasis-color: red; text-emphasis-style: dot",
            dot,
            Some(&red),
        ),
        // A quoted mark is the keyword that draws it.
        ("text-emphasis: '●' red", Some(S::FilledCircle), Some(&red)),
        ("text-emphasis: '\\25E6'", Some(S::OpenDot), None),
        ("text-emphasis-style: '﹆'", Some(S::OpenSesame), None),
        ("text-emphasis: dot; text-emphasis: 'x' red", dot, None),
    ] {
        let out = export_html("<p>a</p>", &format!("p {{ {css} }}"));
        let style = &out[0].style;
        let expected = marks.map(KfxValue::Symbol);
        assert_eq!(style.get(S::TextEmphasisStyle), expected.as_ref(), "{css}");
        assert_eq!(style.get(S::TextEmphasisColor), color, "{css}");
    }

    // Within red marks, the reset states the color the text has.
    let css = "p { text-emphasis: dot red; color: blue } b { text-emphasis: dot }";
    let (out, ctx) = export_html_with("<p>a<b>b</b></p>", css, S::HorizontalTb);
    let events = out[0].field(S::StyleEvents).and_then(|e| e.as_list());
    let run = struct_field(&events.unwrap()[0], S::Style)
        .and_then(|s| s.as_symbol())
        .and_then(|s| ctx.style_registry.style_by_symbol(s))
        .unwrap();
    let blue = KfxValue::Integer(0xff00_00ff);
    assert_eq!(run.get(S::TextEmphasisColor), Some(&blue));
}

/// An empty paragraph is no blank line, and none is written; one that is linked
/// to, draws, takes up space or breaks the page stays, as does the only one.
#[test]
fn an_empty_paragraph_is_written_only_for_what_it_does() {
    let count = |body: &str| export_html(body, "").len();
    for empty in [
        "<p></p>",
        "<p> </p>",
        "<p><span></span></p>",
        "<div><p></p></div>",
        "<p></p><p></p>",
    ] {
        assert_eq!(count(&format!("<p>a</p>{empty}<p>b</p>")), 2, "{empty}");
        assert_eq!(count(&format!("{empty}<p>b</p>")), 1, "{empty}");
    }
    for kept in [
        "<p id='x'></p>",
        "<p><span id='x'></span></p>",
        "<p style='height: 2em'></p>",
        "<p style='padding-top: 1em'></p>",
        "<p style='border-top: 1px solid'></p>",
        "<p style='background: red'></p>",
        "<p style='page-break-after: always'></p>",
    ] {
        assert!(count(&format!("<p>a</p>{kept}<p>b</p>")) > 2, "{kept}");
    }
    assert!(count("<p></p>") > 0);
    let table = |cell: &str| format!("<table><tr><td>a</td><td>{cell}</td></tr></table>");
    assert_eq!(count(&table("<p></p>")), count(&table("<p>b</p>")));
}

/// Shadows are written as Kindle Previewer writes them, and read back as the
/// same CSS. A layer without a color takes the text's.
#[test]
fn shadows_reach_kfx_and_come_back() {
    use KfxSymbol as S;
    let read = |css: &str, kind: S, symbol: S| {
        let (out, _) = export_html_with("<p>a</p>", &format!("p {{ {css} }}"), S::HorizontalTb);
        let value = out
            .iter()
            .find(|e| e.kind == kind as u64)
            .and_then(|e| e.style.get(symbol))?;
        let symbols = SymbolTable::from_fragment(None);
        let mut items = convert_yj_properties(&[(symbol as u64, value.to_ion())], &symbols).items;
        items.pop().map(|(_, css)| css)
    };
    for (css, expected) in [
        (
            "0 2px 8px rgba(0,0,0,.2)",
            Some("0px 2px 8px rgba(0, 0, 0, 0.200)"),
        ),
        ("red 2px 3px", Some("2px 3px red")),
        (
            "inset 1em 2px 0 4px blue !important",
            Some("inset 1em 2px 0 4px blue"),
        ),
        ("1px 1px", Some("1px 1px lime")),
        ("1px 1px red, 2px 2px blue", Some("1px 1px red")),
        (
            "1px 1px red; box-shadow: 1px 1px -1px blue",
            Some("1px 1px red"),
        ),
        ("1px 1px red; box-shadow: none", None),
        ("1px 1px transparent", None),
        ("1px red", None),
        ("5% 5% red", None),
        ("1px 1px red bogus", None),
    ] {
        let style = format!("color: #0f0; box-shadow: {css}");
        let boxed = read(&style, S::Container, S::Shadows);
        assert_eq!(boxed.as_deref(), expected, "{css}");
    }
    for (css, expected) in [
        ("1px 2px 3px red", Some("1px 2px 3px red")),
        (
            "1px 1px red, 2px 2px 3px blue",
            Some("1px 1px red, 2px 2px 3px blue"),
        ),
        ("1px 2px 3px 4px red", None),
        ("inset 1px 2px red", None),
    ] {
        let text = read(&format!("text-shadow: {css}"), S::Text, S::TextShadows);
        assert_eq!(text.as_deref(), expected, "{css}");
    }

    // Text inherits its shadow, a box does not; `none` within one undoes it.
    let css = "div { text-shadow: 1px 1px red; box-shadow: 1px 1px red } .n { text-shadow: none }";
    let out = export_html("<div><p>a</p><p class='n'>b</p></div>", css);
    let stated = |s: S| {
        out.iter()
            .map(|e| e.style.get(s).is_some())
            .collect::<Vec<_>>()
    };
    assert_eq!(stated(S::Shadows), [true, false, false]);
    assert_eq!(stated(S::TextShadows), [true, false, true]);
}

/// CSS does not inherit a background or an edge, but text nested in an inline
/// that has one stands on it: a background goes on each run, and an edge
/// around several runs is one event over them, or each would be boxed.
#[test]
fn a_nested_run_keeps_the_background_and_edge_around_it() {
    use KfxSymbol as S;
    let css = ".g { background-color: #ccc } .e { border-bottom: 1px solid }";
    let (bold, ground, edge) = (S::FontWeight, S::TextBackgroundColor, S::BorderStyleBottom);
    let link = S::LinkTo;
    for (body, expected) in [
        (
            "<span class='e'><b>ab</b></span>",
            vec![(0, 2, vec![bold, edge])],
        ),
        (
            "<span class='e'>a<b>b</b>c</span>",
            vec![(0, 3, vec![edge]), (1, 1, vec![bold])],
        ),
        (
            "<span class='g'>a<b>b</b></span>",
            vec![(0, 1, vec![ground]), (1, 1, vec![bold, ground])],
        ),
        (
            "<span class='g'><span class='e'>a<b>b</b></span></span>",
            vec![(0, 2, vec![ground, edge]), (1, 1, vec![bold])],
        ),
        // One link over the box, not one more on each run in it.
        (
            "<a class='e' href='https://example.com/'>a<b>b</b></a>",
            vec![(0, 2, vec![edge, link]), (1, 1, vec![bold])],
        ),
        // A picture has no text to box.
        ("x<span class='e'><img src='l.png'></span>", vec![]),
    ] {
        let (out, ctx) = export_html_with(&format!("<p>{body}</p>"), css, S::HorizontalTb);
        let events = out[0].field(S::StyleEvents).and_then(|e| e.as_list());
        let found: Vec<_> = events
            .unwrap_or_default()
            .iter()
            .map(|e| {
                let int = |s| struct_field(e, s).and_then(|v| v.as_int()).unwrap();
                let style = struct_field(e, S::Style)
                    .and_then(|s| s.as_symbol())
                    .and_then(|s| ctx.style_registry.style_by_symbol(s))
                    .unwrap();
                let mut states: Vec<S> = [bold, ground, edge]
                    .into_iter()
                    .filter(|s| style.get(*s).is_some())
                    .collect();
                states.extend(struct_field(e, link).map(|_| link));
                (int(S::Offset), int(S::Length), states)
            })
            .collect();
        assert_eq!(found, expected, "{body}");
    }
}

/// `em` and `%` line heights are inherited as the height they come to, a
/// number as the multiple.
#[test]
fn smaller_text_inherits_a_line_height_as_css_computes_it() {
    for (css, expected) in [
        (
            "div { line-height: 1.5em } p { font-size: 0.5em }",
            Some(2.5),
        ),
        (
            "div { line-height: 150% } p { font-size: 0.5em }",
            Some(2.5),
        ),
        (
            "p { line-height: inherit; font-size: 0.5em } div { line-height: 1.5em }",
            Some(2.5),
        ),
        // The size may be set after the line height.
        (
            "div { line-height: 3em } p { line-height: 1.5em } div p { font-size: 0.5em }",
            Some(1.25),
        ),
        // Equal to the parent's multiple, so left to it.
        ("div { line-height: 1.5 } p { font-size: 0.5em }", None),
    ] {
        let out = export_html("<div><p>a</p></div>", css);
        let line = out.last().unwrap().dim(KfxSymbol::LineHeight);
        assert_eq!(line, expected.map(|v| (v, KfxSymbol::Lh)), "{css}");
    }
}

/// A ruby's event carries the ruby's own style, or else the one around it.
#[test]
fn a_ruby_event_keeps_its_style() {
    for body in [
        "<p>a<ruby class='g'>遥<rt>はる</rt></ruby>b</p>",
        "<p>a<span class='g'>x<ruby>遥<rt>はる</rt></ruby></span>b</p>",
    ] {
        let (out, ctx) = export_html_with(body, ".g { color: red }", KfxSymbol::HorizontalTb);
        let events = out[0]
            .field(KfxSymbol::StyleEvents)
            .and_then(|e| e.as_list())
            .unwrap();
        let ruby = events
            .iter()
            .find(|e| struct_field(e, KfxSymbol::RubyName).is_some())
            .unwrap();
        let style = struct_field(ruby, KfxSymbol::Style)
            .and_then(|s| s.as_symbol())
            .and_then(|s| ctx.style_registry.style_by_symbol(s))
            .unwrap();
        assert!(style.get(KfxSymbol::TextColor).is_some(), "{body}");
    }
}

/// The nth `<rb>` takes the nth `<rt>`, the last one any left over.
#[test]
fn each_ruby_base_takes_its_own_reading() {
    let int = |e: &IonValue, f| struct_field(e, f).and_then(|v| v.as_int()).unwrap();
    let group = "<rb>東</rb><rb>京</rb>";
    for (ruby, expected) in [
        (
            format!("{group}<rt>とう</rt><rt>きょう</rt>"),
            vec![(0, 1, "とう"), (1, 1, "きょう")],
        ),
        (
            "\n<rb>東</rb>\n<rb>京</rb>\n<rp>(</rp><rt>とう</rt>\n<rt>きょう</rt><rp>)</rp>\n"
                .into(),
            vec![(0, 1, "とう"), (1, 1, "きょう")],
        ),
        (format!("{group}<rt>とう</rt>"), vec![(0, 1, "とう")]),
        (
            format!("{group}<rt>とう</rt><rt>き</rt><rt>ょう</rt>"),
            vec![(0, 1, "とう"), (1, 1, "きょう")],
        ),
        (
            "漢<rt>かん</rt>字<rt>じ</rt>".into(),
            vec![(0, 1, "かん"), (1, 1, "じ")],
        ),
        (
            "漢字<rt>かん</rt><rt>じ</rt>".into(),
            vec![(0, 2, "かんじ")],
        ),
    ] {
        let body = format!("<p><ruby>{ruby}</ruby>駅</p>");
        let (out, ctx) = export_html_with(&body, "", KfxSymbol::HorizontalTb);
        let events = out[0].field(KfxSymbol::StyleEvents);
        let readings: Vec<_> = events
            .and_then(|e| e.as_list())
            .unwrap_or_default()
            .iter()
            .map(|e| {
                let id = int(e, KfxSymbol::RubyId) as usize;
                let reading = ctx.ruby_registry.fragment_entries(0)[id - 1].as_str();
                (
                    int(e, KfxSymbol::Offset),
                    int(e, KfxSymbol::Length),
                    reading,
                )
            })
            .collect();
        assert_eq!(readings, expected, "{ruby}");
    }
}

/// `::first-line` styles the text it is stated for, inside an edge too.
#[test]
fn a_first_line_rule_names_the_style_of_the_line() {
    use KfxSymbol as S;
    let rule = "p::first-line { font-weight: bold }";
    for (css, expected) in [
        (rule.to_string(), 1),
        (format!("{rule} p {{ border: 1px solid red }}"), 1),
        ("p::first-line { }".into(), 0),
        ("p::before { font-weight: bold }".into(), 0),
    ] {
        let (out, ctx) = export_html_with("<p>a</p>", &css, S::HorizontalTb);
        let lines: Vec<_> = out
            .iter()
            .filter_map(|e| Some((e.kind, e.field(S::YjFirstLineStyle)?)))
            .collect();
        assert_eq!(lines.len(), expected, "{css}");
        for (kind, line) in lines {
            assert_eq!(kind, S::Text as u64, "{css}");
            let kind = struct_field(line, S::YjFirstLineStyleType).unwrap();
            let count = struct_field(kind, S::YjNumberOfLines);
            assert_eq!(count, Some(&IonValue::Int(1)));
            let style = struct_field(line, S::StyleName)
                .and_then(|s| s.as_symbol())
                .and_then(|s| ctx.style_registry.style_by_symbol(s))
                .unwrap();
            assert!(style.get(S::FontWeight).is_some(), "{css}");
            assert!(style.get(S::MarginTop).is_none(), "{css}");
        }
    }
}

#[test]
fn test_empty_chapter_emits_empty_content_list() {
    let chapter = Chapter::new();
    let mut ctx = ExportContext::new();
    let ion = build_storyline_ion(&chapter, &mut ctx);
    assert_eq!(ion, IonValue::List(vec![]));
}

#[test]
fn a_heading_and_a_figure_state_what_they_are() {
    use KfxSymbol as S;
    let out = export_html("<h2>Title</h2><figure><img src='l.png'></figure>", "");
    let level = out[0].field(S::YjSemanticsHeadingLevel);
    assert_eq!(level, Some(&IonValue::Int(2)));
    let hints: Vec<_> = out.iter().filter_map(|e| e.field(S::LayoutHints)).collect();
    let hint = |s: S| IonValue::List(vec![IonValue::Symbol(s as u64)]);
    assert_eq!(hints, [&hint(S::TreatAsTitle), &hint(S::Figure)]);

    // A table's caption is classified as one, a figure's only hinted at.
    let row = "<tr><td>x</td></tr>";
    let caption = IonValue::Symbol(S::Caption as u64);
    for (body, classified) in [
        (format!("<table><caption>c</caption>{row}</table>"), 1),
        ("<figure><figcaption>c</figcaption></figure>".into(), 0),
    ] {
        let out = export_html(&body, "");
        let stated = out.iter().filter_map(|e| e.field(S::YjClassification));
        assert_eq!(
            stated.filter(|c| **c == caption).count(),
            classified,
            "{body}"
        );
    }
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
    let first_listed = note_classification("endnote footnote");
    assert_eq!(first_listed, Some(KfxSymbol::YjChapternote as u64));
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

    let style = ctx
        .style_registry
        .styles()
        .find(|s| s.get(KfxSymbol::BackgroundImage).is_some())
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

/// A border wraps a text block in a container laid out along the block axis;
/// a picture and a rule carry their own. Each corner takes its own radius.
#[test]
fn a_border_wraps_text_but_not_a_picture_or_a_rule() {
    use KfxSymbol as S;
    let kinds = |body: &str| -> Vec<u64> {
        let out = export_html(body, "h1, img, hr { border-top: 2px solid }");
        out.iter().map(|e| e.kind).collect()
    };
    assert_eq!(kinds("<h1>a</h1>"), [S::Container as u64, S::Text as u64]);
    assert_eq!(kinds("<h2>a</h2>"), [S::Text as u64]);
    assert_eq!(kinds("<img src='l.png'>"), [S::Image as u64]);
    assert_eq!(kinds("<hr>"), [S::HorizontalRule as u64]);

    for (mode, layout) in [
        ("vertical-rl", S::Horizontal),
        ("vertical-lr", S::Horizontal),
        ("horizontal-tb", S::Vertical),
    ] {
        let css = format!("p {{ border-top: 1px solid; writing-mode: {mode} }}");
        let out = export_html("<p>囲み</p>", &css);
        let stated = out[0].field(S::Layout).and_then(|l| l.as_symbol());
        assert_eq!(stated, Some(layout as u64), "{mode}");
    }

    let corners = [
        S::BorderRadiusTopLeft,
        S::BorderRadiusTopRight,
        S::BorderRadiusBottomRight,
        S::BorderRadiusBottomLeft,
    ];
    for (radius, expected) in [
        ("10px", [4.5; 4]),
        ("10px 20px", [4.5, 9.0, 4.5, 9.0]),
        ("10px 20px 30px", [4.5, 9.0, 13.5, 9.0]),
        ("10px 20px 30px 40px !important", [4.5, 9.0, 13.5, 18.0]),
        ("10px / 20px", [4.5; 4]),
    ] {
        let css = format!("p {{ border: 1px solid; border-radius: {radius} }}");
        let out = export_html("<p>a</p>", &css);
        let expected = expected.map(|pt| Some((pt, S::Pt)));
        assert_eq!(corners.map(|c| out[0].dim(c)), expected, "{radius}");
    }
}

/// A drop cap, from a floated `<span>` or a `::first-letter` rule, keeps its
/// colour and weight in a style_event; its size and float are the block's to
/// state.
#[test]
fn a_drop_cap_keeps_its_colour_and_leaves_its_size_to_the_block() {
    use crate::formats::kfx::style_schema::KfxValue;
    use KfxSymbol as S;
    let look = "float: left; font-size: 3em; color: #00aa00; font-weight: bold";
    let span = format!("<p><span style='{look}'>T</span>he rest</p>");
    let rule = format!("p::first-letter {{ {look} }}");
    for (body, css) in [(span.as_str(), ""), ("<p>The rest</p>", rule.as_str())] {
        let (out, ctx) = export_html_with(body, css, S::HorizontalTb);
        let block = of_kind(&out, S::Text)[0];
        assert_eq!(
            block.style.get(S::DropcapChars),
            Some(&KfxValue::Integer(1))
        );
        assert_eq!(
            block.style.get(S::DropcapLines),
            Some(&KfxValue::Integer(3))
        );
        let events = block
            .field(S::StyleEvents)
            .and_then(|e| e.as_list())
            .unwrap();
        assert_eq!(events.len(), 1);
        let style = get_field(events[0].as_struct().unwrap(), S::Style as u64)
            .and_then(|s| s.as_symbol())
            .and_then(|s| ctx.style_registry.style_by_symbol(s))
            .unwrap();
        let mut set: Vec<S> = style.iter().map(|(s, _)| *s).collect();
        set.sort_by_key(|s| *s as u64);
        assert_eq!(set, [S::FontWeight, S::TextColor]);
    }

    // A paragraph of one letter does not take the letter's size on itself.
    let out = export_html(
        "<p>T</p>",
        "p::first-letter { float: left; font-size: 4em }",
    );
    let block = of_kind(&out, S::Text)[0];
    assert_eq!(
        block.style.get(S::DropcapLines),
        Some(&KfxValue::Integer(4))
    );
    assert_eq!(
        block.style.get(S::DropcapChars),
        Some(&KfxValue::Integer(1))
    );
    assert!(block.style.get(S::FontSize).is_none());
    assert!(block.field(S::StyleEvents).is_none());
}

/// Generated text whose first letter a rule styles opens on that letter, with
/// no U+200B before it for a drop cap to count.
#[test]
fn a_first_letter_of_generated_text_has_no_zero_width_space_beside_it() {
    use KfxSymbol as S;
    let note = "p::before { content: 'NOTE ' }";
    let cap = "p::first-letter { float: left; font-size: 3em }";
    for (body, css, text, chars) in [
        (
            "<p>body</p>",
            format!("{note} p::first-letter {{ color: red }}"),
            "NOTE \u{200B}body",
            None,
        ),
        (
            "<p>body</p>",
            format!("{note} {cap}"),
            "NOTE \u{200B}body",
            Some(1),
        ),
        (
            "<p><a href='#z'>link</a></p>",
            format!("a::before {{ content: 'Q' }} {cap}"),
            "Qlink",
            Some(1),
        ),
        (
            "<p>body</p>",
            note.to_string(),
            "\u{200B}NOTE \u{200B}body",
            None,
        ),
    ] {
        let (out, mut ctx) = export_html_with(body, &css, S::HorizontalTb);
        assert_eq!(ctx.drain_text(), [text], "{css}");
        let block = of_kind(&out, S::Text)[0];
        assert_eq!(
            block.style.get(S::DropcapChars),
            chars
                .map(crate::formats::kfx::style_schema::KfxValue::Integer)
                .as_ref(),
            "{css}"
        );
    }
}

/// A drop cap counts the punctuation beside its letter, however much; a
/// floated sentence is none.
#[test]
fn a_drop_cap_may_hold_more_than_three_characters() {
    use crate::formats::kfx::style_schema::KfxValue;
    let look = "{ float: left; font-size: 3em }";
    for (body, selector, chars) in [
        ("<p>……「漢字</p>", "p::first-letter", Some(4)),
        ("<p>A... word</p>", "p::first-letter", Some(4)),
        ("<p>A...... word</p>", "p::first-letter", Some(7)),
        ("<p><span>ABCDEFGH</span> word</p>", "span", Some(8)),
        ("<p><span>A whole sentence</span> word</p>", "span", None),
    ] {
        let out = export_html(body, &format!("{selector} {look}"));
        let block = of_kind(&out, KfxSymbol::Text)[0];
        assert_eq!(
            block.style.get(KfxSymbol::DropcapChars),
            chars.map(KfxValue::Integer).as_ref(),
            "{body}"
        );
    }
}

#[test]
fn only_a_drawn_border_or_an_opaque_background_needs_the_wrapper() {
    for (css, wrapped) in [
        ("", false),
        ("border-top: 1px solid", true),
        ("border-bottom: 2px solid", true),
        ("border-top: 1px none", false),
        ("border-top: 0 solid", false),
        ("background-color: #eee", true),
        ("background-color: transparent", false),
    ] {
        let out = export_html(&format!("<p style='{css}'>a</p>"), "");
        assert_eq!(out[0].kind == KfxSymbol::Container as u64, wrapped, "{css}");
    }
}

/// `<a id="map1"><img/></a>` as a nav target: a zero-length marker carries
/// the id just before the image. Without an id there is none.
#[test]
fn a_linked_image_with_an_id_follows_its_anchor_marker() {
    for id in [Some("map1"), None] {
        let mut chapter = Chapter::new();
        let img = chapter.alloc_node(Node::new(Role::Image));
        chapter.semantics.set_src(img, "images/map1.jpg");
        let link = chapter.alloc_node(Node::new(Role::Link));
        chapter.append_child(link, img);
        chapter.semantics.set_href(link, "Contents.xhtml#rmap1");
        if let Some(id) = id {
            chapter.semantics.set_id(link, id);
        }

        let mut segments = Vec::new();
        flatten_inline_content(&chapter, link, InlineState::default(), &mut segments);
        assert!(
            matches!(segments.pop(), Some(FlatSegment::Image { node_id, .. }) if node_id == img)
        );
        let marker = segments.pop().map(|segment| match segment {
            FlatSegment::Marker { state } => (state.element_id, state.node_id),
            _ => panic!("only a marker precedes the image"),
        });
        assert_eq!(marker, id.map(|id| (Some(id.to_string()), Some(link))));
        assert!(segments.is_empty());
    }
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
    ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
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

/// The CSS an element's own fields come to. A `render: inline` container is a
/// box in the line, where a tate-chu-yoko run stays part of it. `fit_width`
/// holds a picture to the page in its own shape: of the two sides KFX states,
/// the one along the line stays. A picture without a size is held to it too.
#[test]
fn an_element_states_css_of_its_own() {
    use crate::style::WritingMode::{HorizontalTb, VerticalRl};
    let symbols = shared_symbols();
    let em = |value: f64| {
        IonValue::Struct(vec![
            (sym!(Value), IonValue::Float(value)),
            (sym!(Unit), IonValue::Symbol(sym!(Em))),
        ])
    };
    let in_line = vec![(sym!(Render), IonValue::Symbol(KfxSymbol::Inline as u64))];
    let fitted = vec![
        (sym!(FitWidth), IonValue::Bool(true)),
        (sym!(Width), em(80.0)),
        (sym!(Height), em(120.0)),
    ];
    for (kind, fields, writing_mode, css) in [
        (
            KfxSymbol::Container,
            &in_line,
            VerticalRl,
            Some("display: inline-block"),
        ),
        (KfxSymbol::Text, &in_line, VerticalRl, None),
        (
            KfxSymbol::Image,
            &fitted,
            VerticalRl,
            Some("height: 120em; max-height: 100%; max-width: 95vw; object-fit: contain"),
        ),
        (
            KfxSymbol::Image,
            &fitted,
            HorizontalTb,
            Some("width: 80em; max-width: 100%; max-height: 95vh; object-fit: contain"),
        ),
        (
            KfxSymbol::Image,
            &vec![],
            HorizontalTb,
            Some("max-width: 100%; max-height: 95vh"),
        ),
    ] {
        let mut element = vec![(sym!(Type), IonValue::Symbol(kind as u64))];
        element.extend(fields.iter().cloned());
        let storyline = IonValue::Struct(vec![(
            sym!(ContentList),
            IonValue::List(vec![IonValue::Struct(element)]),
        )]);
        let stream = tokenize_storyline(&storyline, &symbols, None, None, None);
        let styles = Styles {
            by_name: None,
            writing_mode,
            ..Default::default()
        };
        let chapter = build_ir_from_tokens(&stream, &symbols, styles, |_, _| None);
        let stated = chapter
            .iter_dfs()
            .find_map(|id| chapter.semantics.style(id));
        assert_eq!(stated, css, "{kind:?} {writing_mode:?}");

        // `fit_width` is written back where it was stated.
        let mut ctx = ExportContext::new();
        let written = format!("{:?}", build_storyline_ion(&chapter, &mut ctx));
        let field = format!("({}, Bool(true))", sym!(FitWidth));
        assert_eq!(
            written.contains(&field),
            fields.iter().any(|(name, _)| *name == sym!(FitWidth))
        );

        // A fixed page sizes a picture without `fit_width` itself.
        let fixed = Styles {
            fixed_layout: true,
            ..styles
        };
        let chapter = build_ir_from_tokens(&stream, &symbols, fixed, |_, _| None);
        let image = chapter
            .iter_dfs()
            .find(|id| chapter.node(*id).unwrap().role == Role::Image);
        if let Some(image) = image {
            let stated = chapter.semantics.style(image);
            assert_eq!(stated.is_some(), !fields.is_empty());
        }
    }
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
fn a_list_leaves_its_start_indent_to_its_items() {
    use KfxSymbol as S;
    for (wm, css, stripped, kept) in [
        (
            S::HorizontalTb,
            "margin:1em 0 0 32px;padding-left:16px",
            [S::MarginLeft, S::PaddingLeft],
            S::MarginTop,
        ),
        (
            S::VerticalRl,
            "writing-mode:vertical-rl;margin:32px 1em 0 0;padding-top:16px",
            [S::PaddingTop, S::PaddingTop],
            S::MarginTop,
        ),
    ] {
        let out = export_html_in(&format!("<ul style='{css}'><li>a</li></ul>"), "", wm);
        let list = of_kind(&out, S::List)[0];
        let position = list.field(S::ListStylePosition).and_then(|v| v.as_symbol());
        assert_eq!(position, Some(S::Outside as u64));
        assert!(
            stripped.iter().all(|s| list.style.get(*s).is_none()),
            "{css}"
        );
        assert!(list.style.get(kept).is_some(), "{css}");
    }
}

/// An element states what differs from its parent: a reset in full, an
/// inherited value not at all.
#[test]
fn an_element_states_only_what_its_parent_does_not() {
    use KfxSymbol as S;
    let out = export_html(
        "<div><p class='reset'>a</p><p>b</p></div>",
        "div { font-style: italic; text-transform: uppercase; font-size: 1.2em }
         .reset { font-style: normal; text-transform: none; font-size: 1.2em }",
    );
    let [_, reset, inherits] = &out[..] else {
        panic!("a block and its two paragraphs");
    };
    assert_eq!(reset.sym(S::FontStyle), Some(S::Normal));
    assert_eq!(reset.sym(S::TextTransform), Some(S::None));
    assert_eq!(
        reset.dim(S::FontSize),
        Some((1.44, S::Rem)),
        "nested sizes do not compound"
    );
    for inherited in [S::FontStyle, S::TextTransform, S::FontSize] {
        assert!(inherits.style.get(inherited).is_none(), "{inherited:?}");
    }

    // A relative weight is one fixed step, in bold text and in any language.
    for (css, weight) in [
        ("b { display: block }", S::UltraBold),
        ("b { display: block; font-weight: bolder }", S::UltraBold),
        ("b { display: block; font-weight: lighter }", S::UltraLight),
        ("b { display: block; font-weight: 700 }", S::Bold),
    ] {
        let css = format!("div {{ font-weight: 600 }} {css}");
        let out = export_html("<div lang='zh-Hans'><b>a</b></div>", &css);
        assert_eq!(out[1].sym(S::FontWeight), Some(weight), "{css}");
    }
    // Every length takes a share of the screen but a font size, which Kindle
    // would draw at its default.
    let out = export_html(
        "<div>a</div>",
        "div { width: 80%; width: 40vmin; height: 10vh; max-width: 60vmax; padding: 5vh 0 0 6vw;
               margin-left: 30vw; text-indent: 20vw; letter-spacing: 3vw;
               border-left: 5vw solid; font-size: 2em; font-size: 10vw }",
    );
    for (sym, value, unit) in [
        (S::Width, 40.0, S::Vmin),
        (S::Height, 10.0, S::Vh),
        (S::MaxWidth, 60.0, S::Vmax),
        (S::PaddingTop, 5.0, S::Vh),
        (S::PaddingLeft, 6.0, S::Vw),
        (S::MarginLeft, 30.0, S::Vw),
        (S::TextIndent, 20.0, S::Vw),
        (S::Letterspacing, 3.0, S::Vw),
        (S::BorderWeightLeft, 5.0, S::Vw),
        (S::FontSize, 2.0, S::Rem),
    ] {
        assert!(
            out.iter().any(|e| e.dim(sym) == Some((value, unit))),
            "{sym:?}"
        );
    }
    let out = export_html("<table><tr><th>a</th></tr></table>", "");
    assert!(
        out.iter()
            .any(|e| e.sym(S::FontWeight) == Some(S::UltraBold))
    );

    // So does a direction, and `start` and `end` are the sides it puts them on.
    // Only a `dir` attribute sets the element apart.
    let (rtl, ltr) = (Some(S::Rtl), Some(S::Ltr));
    let (left, right) = (Some(S::Left), Some(S::Right));
    for (page, p, css, direction, isolate, align) in [
        ("", "dir='rtl'", "", rtl, true, None),
        ("", "dir='RTL'", "text-align: end", rtl, true, left),
        ("", "", "direction: rtl; text-align: end", rtl, false, left),
        ("", "dir='rtl'", "direction: ltr", None, false, None),
        ("", "dir='ltr'", "text-align: end", None, false, right),
        ("dir='rtl'", "", "text-align: end", rtl, false, left),
        ("dir='rtl'", "dir='ltr'", "", ltr, true, None),
        (
            "dir='rtl'",
            "dir='ltr'",
            "text-align: end",
            ltr,
            true,
            right,
        ),
    ] {
        let html = format!("<html><body {page}><p {p}>a</p></body></html>");
        let (out, _) = export_document(&html, &format!("p {{ {css} }}"), ExportContext::new());
        let [out] = &out[..] else {
            panic!("one paragraph");
        };
        let case = format!("{page} {p} {css}");
        assert_eq!(out.sym(S::BidiDirection), direction, "{case}");
        assert_eq!(out.sym(S::BidiUnicode).is_some(), isolate, "{case}");
        assert_eq!(out.sym(S::TextAlignment), align, "{case}");
    }
    let out = export_html("<div dir='rtl'><p>a</p><p dir='ltr'>b</p></div>", "");
    let directions: Vec<_> = out.iter().map(|e| e.sym(S::BidiDirection)).collect();
    assert_eq!(directions, [rtl, None, ltr]);

    // A block states its axis where its page, which may differ from the book,
    // does not have it.
    let [across, down] = ["horizontal-tb", "vertical-rl"];
    for (book, page, css, own) in [
        (S::HorizontalTb, across, down, Some(S::VerticalRl)),
        (S::VerticalRl, down, across, Some(S::HorizontalTb)),
        (S::VerticalRl, across, down, Some(S::VerticalRl)),
        (S::HorizontalTb, down, across, Some(S::HorizontalTb)),
        (S::VerticalRl, across, across, None),
    ] {
        let css = format!(
            "body {{ writing-mode: {page}; text-align: justify }}
             div, p {{ writing-mode: {css}; font-style: italic }}"
        );
        let (out, _) = export_html_over("<div><p>a</p><p>b</p></div>", &css, book, book);
        assert_eq!(out[0].sym(S::WritingMode), own, "{book:?} {css}");
        assert_eq!(out[1].sym(S::WritingMode), None, "{book:?} {css}");
    }
    // Every property of this block is at its default, its axis included.
    let css = "div { writing-mode: horizontal-tb }";
    let (out, _) = export_html_over("<div>a</div>", css, S::VerticalRl, S::VerticalRl);
    assert_eq!(out[0].sym(S::WritingMode), Some(S::HorizontalTb));
}

/// `<body>` is not exported: its first and last blocks take its margin, the
/// larger of the two, and its padding, which adds up; its side box and what it
/// draws go where `page_box` puts them. Kindle Previewer's
/// values, 1lh being 1.2em.
#[test]
fn the_edges_of_a_page_take_the_margin_and_padding_of_the_body() {
    use KfxSymbol as S;
    for (css, start, end) in [
        ("", 0.833, 0.833),
        ("body { margin: 3em }", 2.5, 2.5),
        ("body { margin: 0.5em }", 0.833, 0.833),
        ("body { margin-top: 3em }", 2.5, 0.833),
        ("body { margin: 10% }", 2.667, 2.667),
        ("body { margin: 48px }", 1.5, 1.5),
        ("body { margin: 36pt }", 2.5, 2.5),
        ("body { margin: -2em }", -0.833, -0.833),
        ("body { padding: 48px }", 2.333, 2.333),
        ("body { margin: 3em; padding: 2em }", 5.0, 5.0),
        ("div { margin: 3em }", 2.5, 2.5),
    ] {
        let css = format!("p {{ margin: 1em 0 }} {css}");
        let out = export_html("<div><p>a</p></div><p>b</p><div><p>c</p></div>", &css);
        let total = |pair: &[Exported], side| -> f64 {
            pair.iter().filter_map(|e| Some(e.dim(side)?.0)).sum()
        };
        assert_eq!(total(&out[..2], S::MarginTop), start, "{css}");
        assert_eq!(total(&out[3..], S::MarginBottom), end, "{css}");
    }
    // A share of the screen replaces a smaller margin beside it, or gives way.
    for (margin, start) in [("20vh", (20.0, S::Vh)), ("1vw", (0.833, S::Lh))] {
        let out = export_html(
            &format!("<p>a</p><p style='margin-top: {margin}'>b</p>"),
            "p { margin: 1em 0 }",
        );
        assert_eq!(out[0].dim(S::MarginBottom), None, "{margin}");
        assert_eq!(out[1].dim(S::MarginTop), Some(start), "{margin}");
    }
    let css = "* { writing-mode: vertical-rl } p { margin: 0 1em } body { margin: 0 3em 0 2em }";
    let (out, _) = export_html_over("<p>a</p><p>b</p>", css, S::VerticalRl, S::VerticalRl);
    assert_eq!(out[0].dim(S::MarginRight), Some((2.5, S::Lh)));
    assert_eq!(out[1].dim(S::MarginLeft), Some((1.667, S::Lh)));

    // Across the lines: `(left, right)` of the page's outermost elements, in
    // percent. A margin all blocks share goes, a percentage padding stays.
    let ends = |out: &[Exported], sides: [S; 2]| -> Vec<(f64, f64)> {
        let end = |e: &Exported, props: [S; 2]| -> f64 {
            props.iter().filter_map(|p| Some(e.dim(*p)?.0)).sum()
        };
        let [left, right] = sides;
        let padding = |side| match side {
            S::MarginLeft => S::PaddingLeft,
            S::MarginRight => S::PaddingRight,
            S::MarginTop => S::PaddingTop,
            _ => S::PaddingBottom,
        };
        out.iter()
            .map(|e| {
                (
                    end(e, [left, padding(left)]),
                    end(e, [right, padding(right)]),
                )
            })
            .collect()
    };
    let two = "<p>a</p><p class='w'>b</p>";
    let across = [S::MarginLeft, S::MarginRight];
    for (body, css, expected) in [
        (two, "body { margin: 0 25% }", vec![(0.0, 0.0); 2]),
        (two, "body { padding: 0 3em }", vec![(0.0, 0.0); 2]),
        (two, "body { margin: 0 -5% }", vec![(-5.0, -5.0); 2]),
        (
            two,
            "body { padding: 0 10%; margin: 0 5% }",
            vec![(10.0, 10.0), (0.0, 0.0), (0.0, 0.0)],
        ),
        (
            two,
            "p { margin: 0 10% } .w { margin: 0 20% 0 2em }",
            vec![(3.75, 0.0), (0.0, 10.0)],
        ),
        (
            two,
            "p { margin-left: 3em } .w { text-indent: -2em }",
            vec![(6.25, 0.0); 2],
        ),
        (
            "<div><p>a</p></div><p class='w'>b</p>",
            "div { margin: 0 10% } .w { margin: 0 10% }",
            vec![(0.0, 0.0); 3],
        ),
        (
            "<p class='w'>a</p><p>&#160;</p><p class='w'>b</p>",
            ".w { margin: 0 10% }",
            vec![(0.0, 0.0); 2],
        ),
        (
            "<div><p>a</p></div><hr/>",
            "div { margin: 0 10% }",
            vec![(10.0, 10.0), (0.0, 0.0), (0.0, 0.0)],
        ),
    ] {
        let css = format!("p, hr {{ margin: 0 }} {css}");
        assert_eq!(ends(&export_html(body, &css), across), expected, "{css}");
    }
    let vertical = |css: &str| {
        let css = format!("* {{ writing-mode: vertical-rl }} p {{ margin: 0 }} {css}");
        let (out, _) = export_html_over("<p>a</p>", &css, S::VerticalRl, S::VerticalRl);
        ends(&out, [S::MarginTop, S::MarginBottom])
    };
    assert_eq!(vertical("body { margin: 10% 0 }"), [(10.0, 10.0)]);
    assert_eq!(
        vertical("body { margin: 3em 0 } p { margin-top: 2em }"),
        [(5.0, 3.0)]
    );
    assert_eq!(
        vertical("body { padding: 3em 0 }"),
        [(3.0, 3.0), (0.0, 0.0)]
    );

    // What the body draws goes on a container around the page.
    let css = "body { background: #000; color: #fff; border: 1px solid; margin: 0 5pt }";
    let out = export_html(two, css);
    assert_eq!(out[0].kind, S::Container as u64);
    assert_eq!(out[0].sym(S::BorderStyle), Some(S::Solid));
    assert!(out[0].style.get(S::FillColor).is_some());
    assert_eq!(out[0].dim(S::MarginLeft), None);
    let out = export_html(two, "body { background: #fff }");
    assert!(out.iter().all(|e| e.kind == S::Text as u64));
}

/// In vertical text a default margin turns with the lines, where the author's
/// stays on the side it names, and a percentage is of the 40em high page.
#[test]
fn a_vertical_book_turns_default_margins_and_measures_percent_by_height() {
    use KfxSymbol as S;
    let export = |body: &str, css: &str| {
        let css = format!("body {{ writing-mode: vertical-rl }} {css}");
        export_html_over(body, &css, S::VerticalRl, S::VerticalRl).0
    };
    let sides = [S::MarginRight, S::MarginLeft, S::MarginTop, S::MarginBottom];
    let lh = |v| Some((v, S::Lh));
    for (body, css, expected) in [
        ("<p>a</p>", "", [lh(0.833), lh(0.833), None, None]),
        ("<h2>a</h2>", "", [lh(0.692), lh(0.692), None, None]),
        (
            "<p>a</p>",
            "p { margin-top: 2em }",
            [lh(0.833), lh(0.833), Some((2.0, S::Em)), None],
        ),
        ("<p>a</p>", "p { margin: 0 }", [None; 4]),
        (
            "<p>a</p>",
            "p { margin: 0 } body { margin-right: 10% }",
            [lh(3.333), None, None, None],
        ),
        (
            "<p>a</p>",
            "p { margin: 0 5% 0 0 }",
            [lh(1.667), None, None, None],
        ),
        // A margin stated by flow turns with them, and replaces, or gives way
        // to, the side it falls on.
        (
            "<p>a</p>",
            "p { margin-block: 1.2em 2.4em; margin-inline-start: 2em }",
            [lh(1.0), lh(2.0), Some((2.0, S::Em)), None],
        ),
        (
            "<p>a</p>",
            "p { margin-inline: 1em 2em; margin-block: 0; direction: rtl }",
            [None, None, Some((2.0, S::Em)), Some((1.0, S::Em))],
        ),
        (
            "<p>a</p>",
            "p { margin-right: 0; margin-block-start: 1.2em; margin-block-end: 1.2em;
                 margin-left: 0 }",
            [lh(1.0), None, None, None],
        ),
    ] {
        let out = export(body, css);
        assert_eq!(sides.map(|side| out[0].dim(side)), expected, "{body} {css}");
    }

    // In horizontal text the inline sides are left and right, as it reads.
    for (dir, (start, end)) in [
        ("ltr", (S::PaddingLeft, S::PaddingRight)),
        ("rtl", (S::PaddingRight, S::PaddingLeft)),
    ] {
        let css = "p { padding-inline-start: 5%; padding-block: 1.2em }";
        let out = export_html(&format!("<p dir='{dir}'>a</p>"), css);
        assert_eq!(out[0].dim(start), Some((5.0, S::Percent)), "{dir}");
        assert_eq!(out[0].dim(end), None, "{dir}");
        assert_eq!(out[0].dim(S::PaddingTop), lh(1.0), "{dir}");
        assert_eq!(out[0].dim(S::PaddingBottom), lh(1.0), "{dir}");
    }

    // A horizontal page of the same book measures by that height too.
    let page = |body: &str| {
        let css = "body { writing-mode: horizontal-tb } p { margin: 0 }";
        export_html_over(body, css, S::VerticalRl, S::VerticalRl).0
    };
    let percent = |v| Some((v, S::Percent));
    let out = page("<p style='margin: 10% 0 0 2em'>a</p>");
    assert_eq!(out[0].dim(S::MarginTop), lh(3.333));
    assert_eq!(out[0].dim(S::MarginLeft), percent(5.0));
    let out =
        page("<div style='padding: 0 1em'><p><img src='l.png' style='height: 3em'/></p></div>");
    assert_eq!(of_kind(&out, S::Image)[0].dim(S::Width), percent(10.526));
}

#[test]
fn a_table_states_its_viewer_features_columns_and_container_cells() {
    use KfxSymbol as S;
    let (out, ctx) = export_html_with(
        "<table><thead><tr><td>A</td><td>Longer header</td></tr></thead></table>",
        "table { border-collapse: collapse } td { min-width: 100px }",
        S::HorizontalTb,
    );
    assert!(ctx.has_tables);
    let table = of_kind(&out, S::Table)[0];
    assert!(table.field(S::YjTableFeatures).is_some());
    let mode = table
        .field(S::YjTableSelectionMode)
        .and_then(|v| v.as_symbol());
    assert_eq!(mode, Some(S::YjRegional as u64));
    assert_eq!(
        table.field(S::TableBorderCollapse),
        Some(&IonValue::Bool(true))
    );
    assert_eq!(table.column_widths().len(), 2);

    let cells = of_kind(&out, S::Container);
    assert_eq!(cells.len(), 2);
    let layout = cells[0].field(S::Layout).and_then(|v| v.as_symbol());
    assert_eq!(layout, Some(S::Vertical as u64));
    let inner = cells[0]
        .field(S::ContentList)
        .and_then(|v| v.as_list())
        .unwrap();
    assert!(has_symbol_field(&inner[0], S::Type, S::Text));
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
    export_html_with(body, css, wm).0
}

/// [`export_html_in`], and the context that holds the styles it registered.
fn export_html_with(body: &str, css: &str, wm: KfxSymbol) -> (Vec<Exported>, ExportContext) {
    export_html_over(body, css, wm, KfxSymbol::HorizontalTb)
}

/// [`export_html_with`] from a source whose own writing mode is `baseline`.
fn export_html_over(
    body: &str,
    css: &str,
    wm: KfxSymbol,
    baseline: KfxSymbol,
) -> (Vec<Exported>, ExportContext) {
    let mut ctx = ExportContext::new();
    ctx.survey.document_writing_mode = wm;
    ctx.survey.style_writing_mode_baseline = baseline;
    export_html_into(body, css, ctx)
}

/// [`export_html`] into `ctx`, whose survey the caller filled in.
fn export_html_into(body: &str, css: &str, ctx: ExportContext) -> (Vec<Exported>, ExportContext) {
    export_document(&format!("<html><body>{body}</body></html>"), css, ctx)
}

/// [`export_html_into`] of a whole document.
fn export_document(
    html: &str,
    css: &str,
    mut ctx: ExportContext,
) -> (Vec<Exported>, ExportContext) {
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
    let chapter = crate::html::compile_html(html, &sheets);
    ctx.survey.html_source = true;
    for (href, size) in [("l.png", (400, 300)), ("h.png", (1600, 1200))] {
        ctx.survey.image_dimensions.insert(href.to_string(), size);
    }
    let ion = build_storyline_ion(&chapter, &mut ctx);
    let mut out = Vec::new();
    walk(&ion, &ctx, &mut out);
    (out, ctx)
}

fn of_kind(elements: &[Exported], kind: KfxSymbol) -> Vec<&Exported> {
    elements.iter().filter(|e| e.kind == kind as u64).collect()
}

const CELLS: &str = "<tr><td>a</td><td>b</td></tr>";

/// `border="1"` draws the table `outset` and each cell `inset`; the other old
/// attributes style the one element they stand on, under any author rule.
#[test]
fn presentational_attributes_draw_as_they_say() {
    use crate::formats::kfx::style_schema::KfxValue;
    use KfxSymbol as S;
    let integer = |e: &Exported, symbol| match e.style.get(symbol) {
        Some(KfxValue::Integer(v)) => Some(*v),
        _ => None,
    };
    let html =
        "<table bgcolor='#ffff00'><tr bgcolor='red'><td bgcolor='0000ff'>a</td></tr></table>";
    let fills = |css: &str| {
        let out = export_html(html, css);
        [S::Table, S::TableRow, S::Container].map(|k| integer(of_kind(&out, k)[0], S::FillColor))
    };
    let [yellow, red, blue] = [0xffff_ff00, 0xffff_0000, 0xff00_00ff].map(Some);
    assert_eq!(fills(""), [yellow, red, blue]);
    assert_eq!(fills("td { background: red }"), [yellow, red, red]);

    let font = |attrs: &str, css: &str| {
        let html = format!("<p>a<font {attrs}>b</font></p>");
        let (out, ctx) = export_html_with(&html, css, S::HorizontalTb);
        let events = out[0].field(S::StyleEvents).and_then(|e| e.as_list());
        let run = Exported {
            kind: 0,
            fields: Vec::new(),
            style: events
                .and_then(|events| struct_field(&events[0], S::Style)?.as_symbol())
                .and_then(|s| ctx.style_registry.style_by_symbol(s))
                .cloned()
                .unwrap_or_default(),
        };
        let face = run.style.get(S::FontFamily).cloned();
        (integer(&run, S::TextColor), run.dim(S::FontSize), face)
    };
    let rem = |v| Some((v, S::Rem));
    let face = Some(KfxValue::String("Courier New,monospace".into()));
    let all = "color='#ff0000' size='5' face='Courier New, monospace'";
    assert_eq!(font(all, ""), (red, rem(1.5), face));
    let css = "font { color: blue; font-size: 2em }";
    assert_eq!(font("color='red' size='+1'", css), (blue, rem(2.0), None));
    assert_eq!(
        font("color='red;' size='big' face='a;b'", ""),
        (None, None, None)
    );

    let rule = |attrs: &str, css: &str| {
        let out = export_html(&format!("<p>a</p><hr {attrs}/>"), css);
        let rule = of_kind(&out, S::HorizontalRule)[0];
        (rule.dim(S::Width), rule.sym(S::BoxAlign))
    };
    let half = Some((50.0, S::Percent));
    for (attrs, css, expected) in [
        ("width='50%' align='left'", "", (half, Some(S::Left))),
        ("width='50%' align='right'", "", (half, Some(S::Right))),
        ("width='50%'", "", (half, Some(S::Center))),
        ("align='left'", "", (None, None)),
        ("align='left'", "hr { width: 50% }", (half, Some(S::Left))),
        (
            "width='9%' align='left'",
            "hr { width: 50%; margin: auto }",
            (half, Some(S::Center)),
        ),
        ("", "hr { width: 50% }", (half, None)),
    ] {
        assert_eq!(rule(attrs, css), expected, "{attrs} {css}");
        // Down a vertical page its width would be its thickness.
        if css.is_empty() {
            let vertical = rule(attrs, "body { writing-mode: vertical-rl }");
            assert_eq!(vertical, (None, None), "{attrs}");
        }
    }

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
    let first_cell = |table: &str| {
        of_kind(&export_html(table, ""), S::Container)[0]
            .style
            .clone()
    };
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
    let vertical = of_kind(&spaced, S::Table)[0].dim(S::BorderSpacingVertical);
    assert_eq!(vertical, Some((1.8, S::Pt)));
    let stated = spaced
        .iter()
        .filter(|e| e.dim(S::BorderSpacingHorizontal).is_some());
    assert_eq!(
        stated.count(),
        1,
        "no row or cell repeats the table's spacing"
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
        widths(
            "<tr><td colspan='2'>wide</td></tr><tr><td width='40%'>a</td><td width='60%'>b</td></tr>"
        ),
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
        widths(
            "<colgroup><col style='width:20%'/><col style='width:80%'/></colgroup><tr><td style='width:50%'>a</td><td>b</td></tr>"
        ),
        [Some(20.0), Some(80.0)]
    );
    // An equation counts as the characters it reads as.
    let out = export_html(
        "<table><tr><td>ab</td><td><math><mi>x</mi><mi>y</mi></math></td></tr></table>",
        "",
    );
    assert_eq!(
        of_kind(&out, S::Table)[0].column_widths(),
        [Some(45.0), Some(45.0)]
    );
}

#[test]
fn an_equation_is_one_drawing_that_carries_its_mathml() {
    use KfxSymbol as S;
    let equation = "<math><mo>-</mo><mi>x</mi></math>";
    let (out, ctx) = export_html_with(&format!("<p>a {equation} b</p>"), "", S::HorizontalTb);
    let math = of_kind(&out, S::Container)
        .into_iter()
        .find(|e| {
            has_symbol_field(
                &IonValue::Struct(e.fields.clone()),
                S::YjClassification,
                S::Math,
            )
        })
        .expect("an equation");
    let annotations = math.field(S::Annotations).and_then(|v| v.as_list());
    assert_eq!(annotations.map(<[_]>::len), Some(2), "its words and MathML");

    let canvas = of_kind(&out, S::Kvg)[0];
    let shapes = canvas.field(S::ShapeList).and_then(|v| v.as_list());
    assert_eq!(shapes.map(<[_]>::len), Some(2), "a shape to each glyph");
    let (shift, unit) = canvas.dim(S::BaselineShift).expect("a baseline");
    assert!(shift < 0.0 && unit == S::Em);
    assert_eq!(ctx.math_paths.bundles().len(), 1);

    // The font has no Chinese, so the line sets the words itself.
    let (out, ctx) = export_html_with(
        "<p><math><mtext>速度</mtext></math></p>",
        "",
        S::HorizontalTb,
    );
    assert!(of_kind(&out, S::Kvg).is_empty() && ctx.math_paths.is_empty());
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
    // A share of the screen stays one, and the picture its shape.
    let (width, height) = (Some((50.0, S::Vw)), Some((100.0, S::Vh)));
    assert_eq!(sized("style='width:50vw'"), (false, width, None));
    assert_eq!(
        sized("style='width:50vw;height:100vh'"),
        (false, width, None)
    );
    assert_eq!(sized("style='height:100vh'"), (false, None, height));
    // Of what the container leaves of the page.
    assert_eq!(
        image_box(
            "<div style='padding:0 2em'><img src='l.png'/></div><p>a</p>",
            S::HorizontalTb
        ),
        block(89.286)
    );
    // A box with a width of its own is what the share is of.
    for (css, width) in [
        ("width:20em", 20.0),
        ("max-width:20em;padding:0 2em", 20.0),
        ("width:50%", 25.0),
        ("width:50vw", 25.0),
        ("width:60em", 12.5),
    ] {
        let body = format!("<div style='{css}'><p><img src='l.png' style='height:3em'/></p></div>");
        assert_eq!(image_box(&body, S::HorizontalTb), block(width), "{css}");
    }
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
    // Ideographic spaces indent the image, so they are text on its line.
    assert_eq!(
        image_box("<p>\u{3000}\u{3000}<img src='l.png'/></p>", S::HorizontalTb),
        em(25.0, 18.75)
    );
    // Two images share a line; a break gives each its own.
    assert!(
        image_box(
            "<p><img src='l.png'/><img src='l.png'/></p>",
            S::HorizontalTb
        )
        .0
    );
    assert_eq!(
        image_box(
            "<p><img src='l.png'/><br/><img src='l.png'/></p>",
            S::HorizontalTb
        )
        .1,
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
        (
            "<ol style='list-style-type:cjk-ideographic'>",
            "</ol>",
            S::CjkIdeographic,
        ),
        (
            "<ol style='list-style-type:decimal-leading-zero'>",
            "</ol>",
            S::DecimalLeadingZero,
        ),
        (
            "<ol style='list-style:upper-roman'>",
            "</ol>",
            S::RomanUpper,
        ),
        ("<ul style='list-style-type:square'>", "</ul>", S::Square),
        ("<ol style='list-style-type:hiragana'>", "</ol>", S::Numeric),
    ] {
        assert_eq!(
            list_markers(&format!("{open}<li>a</li><li>b</li>{close}")),
            [list(marker), item, item],
            "{open}"
        );
    }
    // Neighbours stay two lists: the second numbers from 1 again.
    assert_eq!(
        list_markers("<ol><li>a</li></ol><ol><li>b</li></ol>"),
        [list(S::Numeric), item, list(S::Numeric), item]
    );
    assert_eq!(
        list_markers("<ul><li>a<ul><li>b<ul><li>c</li></ul></li></ul></li></ul>"),
        [
            list(S::Disc),
            item,
            list(S::Circle),
            item,
            list(S::Square),
            item
        ]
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

/// A property a KFX style leaves out is its container's, and a box in `lh`
/// counts the element's own line height.
#[test]
fn an_element_takes_what_its_style_leaves_out_from_its_container() {
    use crate::style::{ComputedStyle, Length, TextAlign, WritingMode};
    let dim = |value: f64, unit: u64| {
        IonValue::Struct(vec![
            (sym!(Value), IonValue::Float(value)),
            (sym!(Unit), IonValue::Symbol(unit)),
        ])
    };
    let by_name = HashMap::from([
        (
            "outer".to_string(),
            vec![
                (sym!(TextAlignment), IonValue::Symbol(sym!(Justify))),
                (sym!(FontSize), dim(0.8, sym!(Rem))),
                (sym!(LineHeight), dim(1.25, sym!(Lh))),
                (sym!(MarginRight), dim(2.0, sym!(Lh))),
                (sym!(Width), dim(50.0, sym!(Vw))),
            ],
        ),
        (
            "inner".to_string(),
            vec![(sym!(FontSize), dim(0.5, sym!(Em)))],
        ),
    ]);
    let mut stream = TokenStream::new();
    for name in [None, Some("outer"), Some("inner")] {
        stream.push(KfxToken::start_element(ElementStart {
            style_name: name.map(str::to_string),
            ..ElementStart::new(Role::Container)
        }));
    }
    // An element states properties outside its style too.
    let own = [("writing-mode", "horizontal-tb"), ("width", "50%")];
    stream.push(KfxToken::start_element(ElementStart {
        inline_style: own.map(|(k, v)| (k.into(), v.into())).to_vec(),
        ..ElementStart::new(Role::Container)
    }));
    for _ in 0..4 {
        stream.end_element();
    }
    let styles = Styles {
        by_name: Some(&by_name),
        writing_mode: WritingMode::VerticalRl,
        ..Default::default()
    };
    let chapter = build_ir_from_tokens(&stream, &shared_symbols(), styles, |_, _| None);

    let nodes: Vec<_> = chapter.iter_dfs().skip(1).collect();
    let style = |i: usize| {
        let id = chapter.node(nodes[i]).unwrap().style;
        chapter.styles.get(id).unwrap().clone()
    };
    // A container without a style, on the page, is no box.
    assert_eq!(style(0), ComputedStyle::default());
    assert_eq!(style(1).margin_right, Length::Em(3.0));
    assert_eq!(
        style(1).width,
        Length::Viewport(50.0, crate::style::ViewportUnit::Vw)
    );
    let inner = style(2);
    assert_eq!(
        (inner.text_align, inner.font_size, inner.line_height),
        (TextAlign::Justify, Length::Em(0.4), Length::Em(1.5)),
    );
    assert_eq!(inner.margin_right, ComputedStyle::default().margin_right);
    assert_eq!(inner.writing_mode, WritingMode::VerticalRl);
    let own = style(3);
    assert_eq!(
        (own.text_align, own.writing_mode, own.width),
        (
            TextAlign::Justify,
            WritingMode::HorizontalTb,
            Length::Percent(50.0)
        ),
    );
}

/// A digit touching Latin text in the next element is part of that text, as
/// inside one: only the last subscript here stands by itself.
#[test]
fn a_digit_run_reads_across_the_elements_it_touches() {
    let vertical = KfxSymbol::VerticalRl;
    let body = "<p>式T<sub>1</sub>cosα<sub>1</sub>=T<b><sub>2</sub></b>cosα<sub>3</sub>……</p>";
    let (out, _) = export_html_over(body, "p { writing-mode: vertical-rl }", vertical, vertical);
    let runs = out
        .iter()
        .filter(|e| e.field(KfxSymbol::Render).is_some())
        .count();
    assert_eq!(runs, 1);
}

/// One KFX event may state both a link and a reading: the link holds the ruby.
#[test]
fn an_event_that_links_and_reads_makes_both() {
    let symbols = shared_symbols();
    let event = IonValue::Struct(vec![
        (sym!(Offset), IonValue::Int(1)),
        (sym!(Length), IonValue::Int(1)),
        (sym!(LinkTo), IonValue::String("a1".to_string())),
        (sym!(RubyName), IonValue::String("r".to_string())),
        (sym!(RubyId), IonValue::Int(1)),
    ]);
    let paragraph = IonValue::Struct(vec![
        (sym!(Type), IonValue::Symbol(KfxSymbol::Text as u64)),
        (sym!(StyleEvents), IonValue::List(vec![event])),
        (
            sym!(ContentList),
            IonValue::List(vec![IonValue::String("話宦官".to_string())]),
        ),
    ]);
    let storyline = IonValue::Struct(vec![(sym!(ContentList), IonValue::List(vec![paragraph]))]);
    let stream = tokenize_storyline(&storyline, &symbols, None, None, None);
    let chapter = build_ir_from_tokens(&stream, &symbols, Styles::default(), |_, _| None);
    let child = |id, role| {
        chapter
            .children(id)
            .find(|&c| chapter.node(c).is_some_and(|n| n.role == role))
            .unwrap_or_else(|| panic!("no {role:?}"))
    };
    let paragraph = chapter.children(chapter.root()).next().unwrap();
    child(
        child(child(paragraph, Role::Link), Role::Ruby),
        Role::RubyText,
    );
}
