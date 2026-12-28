//! Equations in a storyline: a `render: inline` container classed `math`, its
//! MathML and the words for it as annotations, around one KVG drawing. The
//! glyph paths stand apart, in `path_bundle` fragments the book shares.

use super::*;
use crate::formats::kfx::fragment::KfxFragment;
use crate::formats::kfx::style_registry::ComputedStyle as KfxStyle;
use crate::formats::kfx::style_schema::KfxValue;
use crate::formats::kfx::tokens::Annotation;
use crate::math::kvg::{self, Drawing, PathRef};

/// Write an equation and the span over it. Returns its text where there is no
/// drawing of it, for the line to set.
pub(super) fn emit(
    chapter: &Chapter,
    node_id: NodeId,
    state: &InlineState,
    block_style: crate::style::StyleId,
    ctx: &mut ExportContext,
    stream: &mut TokenStream,
) -> Option<String> {
    let math = chapter.math(node_id)?;
    let Some(drawing) = kvg::draw(math, &mut ctx.math_paths) else {
        return Some(math.text()).filter(|text| !text.is_empty());
    };
    let style = chapter.node(node_id)?.style;
    let is_link = state.link_to.is_some();
    let role = if is_link { Role::Link } else { Role::Inline };
    let mut span = SpanStart::new(role, 0, 0);
    span.style_symbol = Some(ctx.register_run_style(
        RunStyle {
            style: state.style.unwrap_or(style),
            parent: block_style,
            is_link,
            extras: upright(),
            ..Default::default()
        },
        &chapter.styles,
    ));
    state.describe(&mut span, ctx);
    let color = chapter
        .styles
        .get(style)
        .and_then(|s| s.color)
        .filter(|&c| c != crate::style::Color::BLACK)
        .map(|c| i64::from(u32::from_be_bytes([c.a, c.r, c.g, c.b])));
    stream.push(KfxToken::StartSpan(span));
    stream.push(KfxToken::Math(Box::new(MathElement {
        id: None,
        mathml: Some(Annotation::Text(math.mathml.clone())),
        alt_text: Some(Annotation::Text(math.spoken())),
        drawing: Some(drawing),
        color,
    })));
    stream.push(KfxToken::EndSpan);
    None
}

/// What keeps the text around an equation out of it, as Kindle Previewer
/// states it.
fn upright() -> Vec<(KfxSymbol, KfxValue)> {
    let zero = || KfxValue::Dimensioned {
        value: 0.0,
        unit: KfxSymbol::Em,
    };
    vec![
        (KfxSymbol::FontStyle, KfxValue::Symbol(KfxSymbol::Normal)),
        (KfxSymbol::FontWeight, KfxValue::Symbol(KfxSymbol::Normal)),
        (KfxSymbol::Letterspacing, zero()),
        (KfxSymbol::Wordspacing, zero()),
        (KfxSymbol::TextTransform, KfxValue::Symbol(KfxSymbol::None)),
        (
            KfxSymbol::LineHeight,
            KfxValue::Dimensioned {
                value: 1.0,
                unit: KfxSymbol::Lh,
            },
        ),
        (KfxSymbol::Nobreak, KfxValue::Bool(true)),
    ]
}

/// The Ion of an equation. Its three elements take a position each.
pub(super) fn to_ion(math: &MathElement, ctx: &mut ExportContext) -> Option<IonValue> {
    let drawing = math.drawing.as_ref()?;
    let [outer, segment, canvas] = [(); 3].map(|_| {
        let id = ctx.claim_id(None);
        ctx.record_content_id(id);
        ctx.record_content_slot(id);
        id
    });
    let em = |units: f32| f64::from(units / drawing.upem);
    let (width, height) = (drawing.width.ceil(), drawing.height.ceil());

    let mut style = KfxStyle::new();
    style.set(KfxSymbol::Width, dimension(em(width), KfxSymbol::Em));
    style.set(KfxSymbol::MaxWidth, dimension(100.0, KfxSymbol::Percent));
    let outer_style = ctx
        .style_registry
        .register_with_hint(style, None, &mut ctx.symbols);
    let mut style = KfxStyle::new();
    style.set(
        KfxSymbol::BaselineShift,
        dimension(-em(drawing.depth), KfxSymbol::Em),
    );
    style.set(
        KfxSymbol::SizingBounds,
        KfxValue::Symbol(KfxSymbol::ContentBounds),
    );
    let canvas_style = ctx
        .style_registry
        .register_with_hint(style, None, &mut ctx.symbols);

    let annotations = [
        (KfxSymbol::AltText, &math.alt_text),
        (KfxSymbol::Mathml, &math.mathml),
    ]
    .into_iter()
    .filter_map(|(kind, text)| {
        let Some(Annotation::Text(text)) = text else {
            return None;
        };
        let (index, _) = ctx.append_text(text);
        Some(IonValue::Struct(vec![
            (sym!(AnnotationType), IonValue::Symbol(kind as u64)),
            (
                sym!(Content),
                IonValue::Struct(vec![
                    (sym!(Name), IonValue::Symbol(ctx.current_content_name)),
                    (sym!(Index), IonValue::Int(index as i64)),
                ]),
            ),
        ]))
    })
    .collect();

    let symbol = |s: KfxSymbol| IonValue::Symbol(s as u64);
    let canvas = IonValue::Struct(vec![
        (sym!(Id), IonValue::Int(canvas as i64)),
        (sym!(Style), IonValue::Symbol(canvas_style)),
        (sym!(Type), symbol(KfxSymbol::Kvg)),
        (sym!(KvgContentType), symbol(KfxSymbol::Text)),
        (sym!(FixedWidth), IonValue::Int(width as i64)),
        (sym!(FixedHeight), IonValue::Int(height as i64)),
        (sym!(Width), dimension(em(width), KfxSymbol::Em).to_ion()),
        (sym!(Height), dimension(em(height), KfxSymbol::Em).to_ion()),
        (
            sym!(MaxWidth),
            dimension(100.0, KfxSymbol::Percent).to_ion(),
        ),
        (sym!(ShapeList), shapes(drawing, math.color, ctx)),
    ]);
    let segment = IonValue::Struct(vec![
        (sym!(Id), IonValue::Int(segment as i64)),
        (sym!(Type), symbol(KfxSymbol::Container)),
        (sym!(Layout), symbol(KfxSymbol::Vertical)),
        (sym!(YjClassification), symbol(KfxSymbol::Mathsegment)),
        (sym!(ContentList), IonValue::List(vec![canvas])),
    ]);
    Some(IonValue::Struct(vec![
        (sym!(Id), IonValue::Int(outer as i64)),
        (sym!(Style), IonValue::Symbol(outer_style)),
        (sym!(Type), symbol(KfxSymbol::Container)),
        (sym!(Layout), symbol(KfxSymbol::Vertical)),
        (sym!(Render), symbol(KfxSymbol::Inline)),
        (sym!(YjClassification), symbol(KfxSymbol::Math)),
        (sym!(PanZoomViewer), symbol(KfxSymbol::Enabled)),
        (sym!(Annotations), IonValue::List(annotations)),
        (sym!(ContentList), IonValue::List(vec![segment])),
    ]))
}

fn dimension(value: f64, unit: KfxSymbol) -> KfxValue {
    KfxValue::Dimensioned {
        value: (value * 1e4).round() / 1e4,
        unit,
    }
}

fn shapes(drawing: &Drawing, color: Option<i64>, ctx: &mut ExportContext) -> IonValue {
    let shapes = drawing.shapes.iter().map(|shape| {
        let path = match &shape.path {
            PathRef::Bundled { bundle, index } => IonValue::Struct(vec![
                (
                    sym!(Name),
                    IonValue::Symbol(ctx.symbols.get_or_intern(&bundle_name(*bundle))),
                ),
                (sym!(Index), IonValue::Int(*index as i64)),
            ]),
            PathRef::Inline(path) => numbers(path, 1),
        };
        let [a, c, b, d, x, y] = shape.transform;
        let transform = [
            number(a, 3),
            number(c, 3),
            number(b, 3),
            number(d, 3),
            number(x, 1),
            number(y, 1),
        ];
        let mut fields = vec![
            (sym!(Type), IonValue::Symbol(sym!(Shape))),
            (sym!(Path), path),
            (sym!(Transform), IonValue::List(transform.into())),
            (sym!(StrokeWidth), number(0.0, 0)),
        ];
        if let Some(color) = color {
            fields.push((sym!(FillColor), IonValue::Int(color)));
            fields.push((sym!(StrokeColor), IonValue::Int(color)));
        }
        IonValue::Struct(fields)
    });
    IonValue::List(shapes.collect())
}

/// A decimal of at most `places`. The renderer reads the digits of one as a
/// 32-bit integer, and draws nothing past it.
fn number(value: f32, places: usize) -> IonValue {
    let text = format!("{value:.places$}");
    let text = match text.split_once('.') {
        Some(_) => text.trim_end_matches('0').trim_end_matches('.'),
        None => &text,
    };
    IonValue::Decimal(if text == "-0" { "0" } else { text }.to_string())
}

fn numbers(values: &[f32], places: usize) -> IonValue {
    IonValue::List(values.iter().map(|&v| number(v, places)).collect())
}

fn bundle_name(index: usize) -> String {
    format!("p{index}")
}

/// The `path_bundle` fragments the exported equations draw with.
pub fn build_path_bundle_fragments(ctx: &mut ExportContext) -> Vec<KfxFragment> {
    let bundles = ctx.math_paths.bundles().iter().enumerate();
    bundles
        .map(|(i, paths)| {
            let name = bundle_name(i);
            let symbol = ctx.symbols.get_or_intern(&name);
            KfxFragment::new(
                KfxSymbol::PathBundle,
                &name,
                IonValue::Struct(vec![
                    (sym!(Name), IonValue::Symbol(symbol)),
                    (
                        sym!(PathList),
                        IonValue::List(paths.iter().map(|path| numbers(path, 1)).collect()),
                    ),
                ]),
            )
        })
        .collect()
}

/// What a stored equation states of itself.
pub(super) fn annotations(fields: &[(u64, IonValue)], symbols: &SymbolTable) -> MathElement {
    let mut math = MathElement {
        id: get_field(fields, sym!(Id)).and_then(|v| v.as_int()),
        ..MathElement::default()
    };
    let list = get_field(fields, sym!(Annotations)).and_then(|v| v.as_list());
    for annotation in list.unwrap_or_default() {
        let Some(fields) = annotation.unwrap_annotated().as_struct() else {
            continue;
        };
        let Some(content) = get_field(fields, sym!(Content)) else {
            continue;
        };
        let text = match content {
            IonValue::String(text) => Some(Annotation::Text(text.clone())),
            other => content_ref_of(other, symbols).map(Annotation::Content),
        };
        let kind = get_field(fields, sym!(AnnotationType)).and_then(|v| v.as_symbol());
        if kind == Some(sym!(Mathml)) {
            math.mathml = text;
        } else if kind == Some(sym!(AltText)) {
            math.alt_text = text;
        }
    }
    math
}

/// Append the equation `element` states to `parent`: its MathML, or the words
/// for it where none reads.
pub(super) fn read(
    element: &MathElement,
    chapter: &mut Chapter,
    parent: NodeId,
    lookup: &mut impl FnMut(&str, usize) -> Option<String>,
) -> Option<NodeId> {
    let mut text = |annotation: &Option<Annotation>| match annotation.as_ref()? {
        Annotation::Text(text) => Some(text.clone()),
        Annotation::Content(at) => lookup(&at.name, at.index),
    };
    let mathml = text(&element.mathml);
    // Kindle Previewer writes a placeholder for an equation without `alttext`.
    let words = text(&element.alt_text)
        .filter(|alt| !alt.eq_ignore_ascii_case("no accessible name found."));
    if let Some(math) = mathml.as_deref().and_then(crate::math::mathml::parse) {
        return Some(chapter.append_math(parent, Node::new(Role::Math), math));
    }
    let range = chapter.append_text(&words?);
    // One position of the line, as the equation is.
    let run = chapter.alloc_node(Node::new(Role::Inline));
    chapter.semantics.set_render_inline(run);
    chapter.append_child(parent, run);
    let leaf = chapter.alloc_node(Node::text(range));
    chapter.append_child(run, leaf);
    Some(run)
}

/// Whether a span over an equation only keeps the text's looks out of it.
pub(super) fn is_upright(span: &SpanStart, symbols: &SymbolTable, styles: Styles<'_>) -> bool {
    let own = [
        KfxSymbol::StyleName,
        KfxSymbol::MinHeight,
        KfxSymbol::MinWidth,
    ];
    span.role == Role::Inline
        && span.semantics.is_empty()
        && span
            .style_symbol
            .and_then(|symbol| symbols.resolve_opt(symbol))
            .and_then(|name| styles.get(name))
            .is_some_and(|props| {
                props.iter().all(|(id, _)| {
                    own.iter().any(|s| *s as u64 == *id)
                        || upright().iter().any(|(s, _)| *s as u64 == *id)
                })
            })
}
