//! CSS cascade implementation.

use std::collections::HashMap;

use selectors::context::{MatchingContext, SelectorCaches};
use selectors::parser::{Component, Selector};

use super::declaration::Declaration;
use super::parse::content::{Content, ContentItem};
use super::parse::{CssRule, Origin, Specificity, Stylesheet, parse_declaration_list};
use super::properties::{Display, Length, ROOT_FONT_SIZE_PX, VerticalAlign, Visibility};
use super::style_pool::StylePool;
use super::ToCss;
use super::types::ComputedStyle;
use crate::html::element_ref::{BokoSelectors, ElementRef, PseudoElement};

/// A `Declaration` with its cascade ordering.
#[derive(Debug)]
struct MatchedRule<'a> {
    declaration: &'a Declaration,
    origin: Origin,
    /// From the element's `style=""` attribute.
    from_style_attr: bool,
    /// Synthesized from a legacy presentational attribute (`align=`, ...).
    presentational: bool,
    specificity: Specificity,
    order: usize,
    important: bool,
}

/// `rule`'s cascade precedence bucket, lowest first.
///
/// Presentational hints sit just above the user-agent sheet: any author rule
/// overrides them, but they beat UA defaults and inherited values.
fn cascade_bucket(rule: &MatchedRule) -> u8 {
    if rule.presentational {
        return 1;
    }
    match (rule.important, rule.origin, rule.from_style_attr) {
        (false, Origin::UserAgent, _) => 0,
        (false, Origin::Author, false) => 2,
        (false, Origin::Author, true) => 3,
        (true, Origin::Author, false) => 4,
        (true, Origin::Author, true) => 5,
        (true, Origin::UserAgent, _) => 6,
    }
}

/// The lowercase tag name of `elem`'s DOM parent.
fn parent_name(elem: ElementRef<'_>) -> Option<String> {
    let parent = elem.dom.get(elem.id)?.parent;
    let name = elem.dom.element_name(parent)?;
    Some(name.as_ref().to_ascii_lowercase())
}

/// An attribute of the `<table>` a cell belongs to.
fn table_attr<'a>(cell: ElementRef<'a>, attr: &str) -> Option<&'a str> {
    let mut id = cell.dom.get(cell.id)?.parent;
    while let Some(name) = cell.dom.element_name(id) {
        if name.as_ref().eq_ignore_ascii_case("table") {
            return cell.dom.get_attr(id, attr);
        }
        id = cell.dom.get(id)?.parent;
    }
    None
}

/// The whole number an HTML attribute value opens with (`6`, `6px`, `10%`).
fn leading_integer(value: &str) -> Option<u32> {
    let value = value.trim_start();
    let end = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    value[..end].parse().ok()
}

/// A table's `border=` in px: a value with no number (`border`, empty) is 1.
fn table_border_px(value: &str) -> u32 {
    leading_integer(value).unwrap_or(1)
}

/// CSS synthesized from `elem`'s legacy presentational attributes: `align=`
/// on blocks and table parts, `valign=` on table cells and rows, `width=` on
/// images, tables, columns and cells, `height=` on an image without one, and a table's `border=`, `cellspacing=` and
/// `cellpadding=`, the first and last of which also style its cells, and a
/// list's `type=`. Older
/// EPUB/MOBI-derived books lay out with these, and Kindle Previewer honours
/// them as CSS presentational hints.
fn presentational_hint_css(elem: ElementRef<'_>) -> Option<String> {
    use std::fmt::Write;
    let name = elem.dom.element_name(elem.id)?.as_ref();
    let aligned = matches!(
        name,
        "p" | "div"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "td"
            | "th"
            | "tr"
            | "table"
            | "caption"
            | "tbody"
            | "thead"
            | "tfoot"
            | "center"
    );
    let cell = matches!(name, "td" | "th");
    let cellish = cell || matches!(name, "tr" | "tbody" | "thead" | "tfoot");
    let sized = cell || matches!(name, "table" | "col" | "img");
    let listed = matches!(name, "ol" | "ul" | "li");
    if !aligned && !cellish && !sized && !listed {
        return None;
    }
    let mut css = String::new();
    if aligned && let Some(v) = elem.dom.get_attr(elem.id, "align") {
        let v = v.trim().to_ascii_lowercase();
        if matches!(v.as_str(), "left" | "right" | "center" | "justify") {
            css.push_str("text-align: ");
            css.push_str(&v);
            css.push(';');
        }
    }
    if cellish && let Some(v) = elem.dom.get_attr(elem.id, "valign") {
        let v = v.trim().to_ascii_lowercase();
        if matches!(v.as_str(), "top" | "middle" | "bottom" | "baseline") {
            css.push_str("vertical-align: ");
            css.push_str(&v);
            css.push(';');
        }
    }
    if sized
        && let Some(v) = elem.dom.get_attr(elem.id, "width")
        && let Some(length) = dimension_attr(v)
    {
        let _ = write!(css, "width: {};", length.to_css_string());
    } else if name == "img"
        // A height beside a width would only restate the picture's aspect.
        && let Some(length) = elem.dom.get_attr(elem.id, "height").and_then(dimension_attr)
    {
        let _ = write!(css, "height: {};", length.to_css_string());
    }
    if listed
        && let Some(marker) = elem
            .dom
            .get_attr(elem.id, "type")
            .and_then(list_type_attr)
    {
        let _ = write!(css, "list-style-type: {marker};");
    }
    if name == "table" {
        let border = elem.dom.get_attr(elem.id, "border").map(table_border_px);
        if let Some(px) = border.filter(|px| *px > 0) {
            let _ = write!(css, "border-style: outset; border-width: {px}px;");
        }
        let spacing = elem.dom.get_attr(elem.id, "cellspacing");
        if let Some(px) = spacing.and_then(leading_integer) {
            let _ = write!(css, "border-spacing: {px}px;");
        }
    }
    if cell {
        if table_attr(elem, "border").is_some_and(|v| table_border_px(v) > 0) {
            css.push_str("border-style: inset; border-width: 1px;");
        }
        if let Some(px) = table_attr(elem, "cellpadding").and_then(leading_integer) {
            let _ = write!(css, "padding: {px}px;");
        }
    }
    (!css.is_empty()).then_some(css)
}

/// An HTML dimension attribute (`200`, `200px`, `40%`, a MOBI's `1em`);
/// `None` for a zero or a value that opens with no number.
pub fn dimension_attr(value: &str) -> Option<Length> {
    let value = value.trim();
    let end = value
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(value.len());
    let number: f32 = value[..end].parse().ok().filter(|n| *n > 0.0)?;
    let unit = value[end..].trim_start();
    Some(if unit.starts_with('%') {
        Length::Percent(number)
    } else if unit.starts_with("em") {
        Length::Em(number)
    } else {
        Length::Px(number)
    })
}

/// The `list-style-type` of a list's or an item's `type=`, whose letters
/// tell capitals from small ones.
fn list_type_attr(value: &str) -> Option<&'static str> {
    match value.trim() {
        "1" => Some("decimal"),
        "a" => Some("lower-alpha"),
        "A" => Some("upper-alpha"),
        "i" => Some("lower-roman"),
        "I" => Some("upper-roman"),
        other => ["disc", "circle", "square", "none"]
            .into_iter()
            .find(|name| other.eq_ignore_ascii_case(name)),
    }
}

/// The `vertical-align` a table part starts from. A cell takes its row's and
/// a row its section's, which is `middle` until a rule says otherwise.
/// `None` for an element that is no table part.
fn table_part_vertical_align(
    elem: ElementRef<'_>,
    parent_style: Option<&ComputedStyle>,
) -> Option<VerticalAlign> {
    let holders: &[&str] = match elem.dom.element_name(elem.id)?.as_ref() {
        "td" | "th" => &["tr"],
        "tr" => &["tbody", "thead", "tfoot"],
        "tbody" | "thead" | "tfoot" => &[],
        _ => return None,
    };
    let inherited = parent_name(elem)
        .filter(|p| holders.contains(&p.as_str()))
        .and(parent_style)
        .map(|s| s.vertical_align);
    Some(inherited.unwrap_or(VerticalAlign::Middle))
}

/// Copy the CSS-inherited properties of `parent` onto `ComputedStyle::default()`:
/// the style of a CSS anonymous box, which inherits and draws no box of its own.
pub fn inherit_from_parent(parent: &ComputedStyle) -> ComputedStyle {
    ComputedStyle {
        font_size: parent.font_size,
        font_weight: parent.font_weight,
        font_style: parent.font_style,
        font_variant: parent.font_variant,
        font_family: parent.font_family.clone(),
        color: parent.color,
        text_align: parent.text_align,
        text_align_last: parent.text_align_last,
        text_indent: parent.text_indent,
        line_height: parent.line_height,
        letter_spacing: parent.letter_spacing,
        word_spacing: parent.word_spacing,
        text_transform: parent.text_transform,
        hyphens: parent.hyphens,
        white_space: parent.white_space,
        text_decoration_underline: parent.text_decoration_underline,
        text_decoration_line_through: parent.text_decoration_line_through,
        underline_style: parent.underline_style,
        underline_color: parent.underline_color,
        overline: parent.overline,
        list_style_type: parent.list_style_type,
        list_style_position: parent.list_style_position,
        visibility: parent.visibility,
        language: parent.language.clone(),
        writing_mode: parent.writing_mode,
        text_orientation: parent.text_orientation,
        line_break: parent.line_break,
        text_combine_upright: parent.text_combine_upright,
        text_emphasis_style: parent.text_emphasis_style,
        text_emphasis_color: parent.text_emphasis_color,
        text_emphasis_position: parent.text_emphasis_position,
        word_break: parent.word_break,
        overflow_wrap: parent.overflow_wrap,
        orphans: parent.orphans,
        widows: parent.widows,
        border_collapse: parent.border_collapse,
        border_spacing: parent.border_spacing,
        ..ComputedStyle::default()
    }
}

/// `(stylesheet index, rule index)`, ordered as CSS source order.
type RuleRef = (u32, u32);

/// `selector_bucket_key`'s pick from a selector's rightmost compound: `Id`,
/// then `Class`, then `Local`, else `Universal`.
enum BucketKey {
    Id(String),
    Class(String),
    Local(String),
    Universal,
}

/// Determine the bucket key for one selector from its rightmost compound,
/// for a pseudo-element the compound of the element it belongs to.
fn selector_bucket_key(selector: &Selector<BokoSelectors>) -> BucketKey {
    let mut compound = selector.iter();
    if selector.pseudo_element().is_some() {
        compound.by_ref().for_each(drop);
        compound.next_sequence();
    }
    let mut id: Option<String> = None;
    let mut class: Option<String> = None;
    let mut local: Option<String> = None;
    for component in compound {
        match component {
            Component::ID(v) if id.is_none() => id = Some(v.0.clone()),
            Component::Class(v) if class.is_none() => class = Some(v.0.clone()),
            Component::LocalName(name) if local.is_none() => {
                local = Some(name.lower_name.as_ref().to_ascii_lowercase());
            }
            _ => {}
        }
    }
    if let Some(id) = id {
        BucketKey::Id(id)
    } else if let Some(class) = class {
        BucketKey::Class(class)
    } else if let Some(local) = local {
        BucketKey::Local(local)
    } else {
        BucketKey::Universal
    }
}

/// [`compute_styles_indexed`]'s reusable per-element scratch state.
#[derive(Default)]
pub struct CascadeScratch {
    caches: SelectorCaches,
    candidates: Vec<RuleRef>,
}

/// `stylesheets` bucketed by selector, which `candidate_rules` narrows to the
/// rules whose rightmost compound can match an element.
pub struct CascadeIndex<'a> {
    stylesheets: &'a [(Stylesheet, Origin)],
    elements: RuleBuckets,
    /// The rules of the elements' pseudo-elements.
    pseudo_elements: RuleBuckets,
}

#[derive(Default)]
struct RuleBuckets {
    by_id: HashMap<String, Vec<RuleRef>>,
    by_class: HashMap<String, Vec<RuleRef>>,
    by_local: HashMap<String, Vec<RuleRef>>,
    universal: Vec<RuleRef>,
}

impl<'a> CascadeIndex<'a> {
    /// Build the index by bucketing every selector of every rule.
    pub fn build(stylesheets: &'a [(Stylesheet, Origin)]) -> Self {
        let mut index = CascadeIndex {
            stylesheets,
            elements: RuleBuckets::default(),
            pseudo_elements: RuleBuckets::default(),
        };
        for (sheet_idx, (sheet, _origin)) in stylesheets.iter().enumerate() {
            for (rule_idx, rule) in sheet.rules.iter().enumerate() {
                let rref = (sheet_idx as u32, rule_idx as u32);
                // `rref` is filed under the bucket of each of `rule`'s selectors.
                for selector in &rule.selectors {
                    let buckets = match selector.pseudo_element() {
                        Some(_) => &mut index.pseudo_elements,
                        None => &mut index.elements,
                    };
                    buckets.insert(selector, rref);
                }
            }
        }
        index
    }
}

impl RuleBuckets {
    fn insert(&mut self, selector: &Selector<BokoSelectors>, rref: RuleRef) {
        match selector_bucket_key(selector) {
            BucketKey::Id(k) => self.by_id.entry(k).or_default().push(rref),
            BucketKey::Class(k) => self.by_class.entry(k).or_default().push(rref),
            BucketKey::Local(k) => self.by_local.entry(k).or_default().push(rref),
            BucketKey::Universal => self.universal.push(rref),
        }
    }

    /// Fill `out` with the rules that can match `elem`, in source order and
    /// de-duplicated.
    fn candidate_rules(&self, elem: ElementRef<'_>, out: &mut Vec<RuleRef>) {
        out.clear();
        out.extend_from_slice(&self.universal);
        // `by_local` keys are lowercase.
        if let Some(name) = elem.dom.element_name(elem.id) {
            let name = name.as_ref();
            let bucket = if name.bytes().any(|b| b.is_ascii_uppercase()) {
                self.by_local.get(name.to_ascii_lowercase().as_str())
            } else {
                self.by_local.get(name)
            };
            if let Some(v) = bucket {
                out.extend_from_slice(v);
            }
        }
        if let Some(id) = elem.dom.element_id(elem.id)
            && let Some(v) = self.by_id.get(id)
        {
            out.extend_from_slice(v);
        }
        for class in elem.dom.element_classes(elem.id) {
            if let Some(v) = self.by_class.get(class.as_str()) {
                out.extend_from_slice(v);
            }
        }
        out.sort_unstable();
        out.dedup();
    }
}

/// Compute styles for an element by applying the cascade.
pub fn compute_styles(
    elem: ElementRef<'_>,
    stylesheets: &[(Stylesheet, Origin)],
    parent_style: Option<&ComputedStyle>,
    initial_display: Display,
    style_pool: &mut StylePool,
) -> ComputedStyle {
    let index = CascadeIndex::build(stylesheets);
    compute_styles_indexed(
        elem,
        &index,
        parent_style,
        initial_display,
        style_pool,
        &mut CascadeScratch::default(),
    )
}

/// Compute styles for an element using a prebuilt [`CascadeIndex`] and reusable
/// [`CascadeScratch`]. `initial_display` is the element's `display` where no
/// declaration sets one.
pub fn compute_styles_indexed(
    elem: ElementRef<'_>,
    index: &CascadeIndex<'_>,
    parent_style: Option<&ComputedStyle>,
    initial_display: Display,
    _style_pool: &mut StylePool,
    scratch: &mut CascadeScratch,
) -> ComputedStyle {
    let mut matched = matched_rules(elem, None, index, scratch);
    let mut order = matched.len();

    // Presentational hints, bucketed between the UA sheet and author rules.
    let hint_decls = presentational_hint_css(elem)
        .map(|css| parse_declaration_list(&css).0)
        .unwrap_or_default();
    for decl in &hint_decls {
        matched.push(MatchedRule {
            declaration: decl,
            origin: Origin::Author,
            from_style_attr: false,
            presentational: true,
            specificity: Specificity::default(),
            order,
            important: false,
        });
        order += 1;
    }

    // `style=""` declarations take author origin and outrank every selector rule.
    let (attr_decls, attr_important_decls) = elem
        .dom
        .get_attr(elem.id, "style")
        .map(parse_declaration_list)
        .unwrap_or_default();
    for (decls, important) in [(&attr_decls, false), (&attr_important_decls, true)] {
        for decl in decls {
            matched.push(MatchedRule {
                declaration: decl,
                origin: Origin::Author,
                from_style_attr: true,
                presentational: false,
                specificity: Specificity::default(),
                order,
                important,
            });
            order += 1;
        }
    }

    sort_by_cascade(&mut matched);

    // Start with inherited values from parent (only CSS-inherited properties)
    let mut style = if let Some(parent) = parent_style {
        inherit_from_parent(parent)
    } else {
        ComputedStyle::default()
    };
    style.display = initial_display;
    if let Some(align) = table_part_vertical_align(elem, parent_style) {
        style.vertical_align = align;
    }

    // `parent_font_px`, read ahead of the declarations, resolves relative font sizes.
    let parent_font_px = parent_style.map_or(ROOT_FONT_SIZE_PX, computed_font_px);

    // Apply matched declarations in cascade order
    for matched_rule in &matched {
        apply_declaration(&mut style, matched_rule.declaration, parent_font_px);
    }

    style
}

/// The style of `elem`'s `pseudo` over `elem_style`, its element's, and the
/// text its `content` generates. `None` where it draws no text: no rule states
/// any, or it is not displayed or hidden.
pub fn compute_generated_text(
    elem: ElementRef<'_>,
    pseudo: PseudoElement,
    index: &CascadeIndex<'_>,
    elem_style: &ComputedStyle,
    scratch: &mut CascadeScratch,
) -> Option<(ComputedStyle, String)> {
    let (style, content) = compute_pseudo_style(elem, pseudo, index, elem_style, scratch)?;
    if style.display == Display::None || style.visibility == Visibility::Hidden {
        return None;
    }
    let mut text = String::new();
    for item in &content?.items {
        match item {
            ContentItem::Text(t) => text.push_str(t),
            ContentItem::Attr(name) => {
                text.push_str(elem.dom.get_attr(elem.id, name).unwrap_or_default());
            }
        }
    }
    (!text.is_empty()).then_some((style, text))
}

/// The style of `elem`'s `::first-letter`, set inside `parent_style`; `None`
/// where no rule states one.
pub fn compute_first_letter_style(
    elem: ElementRef<'_>,
    index: &CascadeIndex<'_>,
    parent_style: &ComputedStyle,
    scratch: &mut CascadeScratch,
) -> Option<ComputedStyle> {
    compute_pseudo_style(elem, PseudoElement::FirstLetter, index, parent_style, scratch)
        .map(|(style, _)| style)
}

/// The style and `content` the rules for `elem`'s `pseudo` compute to; `None`
/// where there are none.
fn compute_pseudo_style<'a>(
    elem: ElementRef<'_>,
    pseudo: PseudoElement,
    index: &CascadeIndex<'a>,
    elem_style: &ComputedStyle,
    scratch: &mut CascadeScratch,
) -> Option<(ComputedStyle, Option<&'a Content>)> {
    let mut matched = matched_rules(elem, Some(pseudo), index, scratch);
    if matched.is_empty() {
        return None;
    }
    sort_by_cascade(&mut matched);
    let mut style = inherit_from_parent(elem_style);
    style.display = Display::Inline;
    let elem_font_px = computed_font_px(elem_style);
    let mut content = None;
    for rule in &matched {
        match rule.declaration {
            Declaration::Content(c) => content = Some(c),
            other => apply_declaration(&mut style, other, elem_font_px),
        }
    }
    Some((style, content))
}

/// The declarations of every stylesheet rule for `elem`, or for its `pseudo`.
fn matched_rules<'a>(
    elem: ElementRef<'_>,
    pseudo: Option<PseudoElement>,
    index: &CascadeIndex<'a>,
    scratch: &mut CascadeScratch,
) -> Vec<MatchedRule<'a>> {
    let CascadeScratch { caches, candidates } = scratch;
    let buckets = match pseudo {
        Some(_) => &index.pseudo_elements,
        None => &index.elements,
    };
    buckets.candidate_rules(elem, candidates);
    if candidates.is_empty() {
        return Vec::new();
    }

    // `16` covers a typical element's 5–20 matched declarations.
    let mut matched = Vec::with_capacity(16);
    // `candidates` is in source order, the order `order` records.
    for &(sheet_idx, rule_idx) in candidates.iter() {
        let (stylesheet, origin) = &index.stylesheets[sheet_idx as usize];
        let rule = &stylesheet.rules[rule_idx as usize];
        let Some(specificity) = matched_specificity(elem, pseudo, rule, caches) else {
            continue;
        };
        for (declarations, important) in [
            (&rule.declarations, false),
            (&rule.important_declarations, true),
        ] {
            for declaration in declarations {
                matched.push(MatchedRule {
                    declaration,
                    origin: *origin,
                    from_style_attr: false,
                    presentational: false,
                    specificity,
                    order: matched.len(),
                    important,
                });
            }
        }
    }
    matched
}

fn sort_by_cascade(matched: &mut [MatchedRule<'_>]) {
    matched.sort_unstable_by(|a, b| {
        cascade_bucket(a)
            .cmp(&cascade_bucket(b))
            .then_with(|| a.specificity.cmp(&b.specificity))
            .then_with(|| a.order.cmp(&b.order))
    });
}

/// `style`'s computed font size, in CSS pixels.
fn computed_font_px(style: &ComputedStyle) -> f32 {
    match style.font_size {
        Length::Px(v) => v,
        Length::Pt(v) => v * 96.0 / 72.0,
        Length::Auto => ROOT_FONT_SIZE_PX,
        Length::Em(v) | Length::Rem(v) => v * ROOT_FONT_SIZE_PX,
        Length::Percent(v) => v / 100.0 * ROOT_FONT_SIZE_PX,
    }
}

/// Resolve a declared font-size to its computed pixel value (CSS "computed
/// value"): em/% scale the parent's computed size, rem scales the root.
fn resolve_font_size(declared: Length, parent_px: f32) -> Length {
    match declared {
        Length::Auto => Length::Auto,
        Length::Px(v) => Length::Px(v),
        Length::Pt(v) => Length::Px(v * 96.0 / 72.0),
        Length::Em(v) => Length::Px(v * parent_px),
        Length::Rem(v) => Length::Px(v * ROOT_FONT_SIZE_PX),
        Length::Percent(v) => Length::Px(v / 100.0 * parent_px),
    }
}

/// The highest specificity among `rule`'s selectors that match an element, or
/// its `pseudo`; `None` where none does.
fn matched_specificity(
    elem: ElementRef<'_>,
    pseudo: Option<PseudoElement>,
    rule: &CssRule,
    caches: &mut SelectorCaches,
) -> Option<Specificity> {
    // `ForStatelessPseudoElement` matches a pseudo-element's selector against
    // its element, and takes no other selector.
    let mode = match pseudo {
        Some(_) => selectors::matching::MatchingMode::ForStatelessPseudoElement,
        None => selectors::matching::MatchingMode::Normal,
    };
    let mut context = MatchingContext::new(
        mode,
        None,
        caches,
        selectors::context::QuirksMode::NoQuirks,
        selectors::matching::NeedsSelectorFlags::No,
        selectors::matching::MatchingForInvalidation::No,
    );

    rule.selectors
        .iter()
        .filter(|selector| {
            selector.pseudo_element() == pseudo.as_ref()
                && selectors::matching::matches_selector(selector, 0, None, &elem, &mut context)
        })
        .map(Specificity::from_selector)
        .max()
}

/// Apply a declaration to a computed style.
fn apply_declaration(style: &mut ComputedStyle, decl: &Declaration, parent_font_px: f32) {
    match decl {
        Declaration::Color(c) => style.color = Some(*c),
        Declaration::BackgroundColor(c) => style.background_color = Some(*c),
        Declaration::BackgroundImage(src) => style.background_image = Some(src.clone()),
        Declaration::BackgroundRepeat(r) => style.background_repeat = *r,
        Declaration::BackgroundSize(s) => style.background_size = *s,
        Declaration::BackgroundPositionX(l) => style.background_position_x = *l,
        Declaration::BackgroundPositionY(l) => style.background_position_y = *l,

        Declaration::FontFamily(s) => style.font_family = Some(s.clone()),
        Declaration::FontSize(l) => style.font_size = resolve_font_size(*l, parent_font_px),
        Declaration::FontWeight(w) => style.font_weight = *w,
        Declaration::FontStyle(s) => style.font_style = *s,
        Declaration::FontVariant(v) => style.font_variant = *v,

        Declaration::TextAlign(a) => style.text_align = *a,
        Declaration::TextAlignLast(a) => style.text_align_last = *a,
        Declaration::TextIndent(l) => style.text_indent = *l,
        Declaration::LineHeight(l) => style.line_height = *l,
        Declaration::LetterSpacing(l) => style.letter_spacing = *l,
        Declaration::WordSpacing(l) => style.word_spacing = *l,
        Declaration::TextTransform(t) => style.text_transform = *t,
        Declaration::Hyphens(h) => style.hyphens = *h,
        Declaration::WhiteSpace(ws) => style.white_space = *ws,
        Declaration::VerticalAlign(v) => style.vertical_align = *v,
        // Read by `compute_pseudo_style`; an element has no generated text.
        Declaration::Content(_) => {}
        // `UniversalKeyword` leaves `style` as inheritance set it.
        Declaration::UniversalKeyword { .. } => {}
        Declaration::WritingMode(w) => style.writing_mode = *w,
        Declaration::TextOrientation(o) => style.text_orientation = *o,
        Declaration::LineBreak(l) => style.line_break = *l,
        Declaration::TextCombineUpright(t) => style.text_combine_upright = *t,
        Declaration::TextEmphasisStyle(e) => style.text_emphasis_style = *e,
        Declaration::TextEmphasisColor(c) => style.text_emphasis_color = Some(*c),
        Declaration::TextEmphasisPosition(p) => style.text_emphasis_position = *p,

        Declaration::TextDecoration(d) => {
            style.text_decoration_underline = d.underline;
            style.text_decoration_line_through = d.line_through;
            style.overline = d.overline;
        }
        Declaration::TextDecorationStyle(s) => style.underline_style = *s,
        Declaration::TextDecorationColor(c) => style.underline_color = Some(*c),

        Declaration::Margin(l) => {
            style.margin_top = *l;
            style.margin_right = *l;
            style.margin_bottom = *l;
            style.margin_left = *l;
        }
        Declaration::MarginTop(l) => style.margin_top = *l,
        Declaration::MarginRight(l) => style.margin_right = *l,
        Declaration::MarginBottom(l) => style.margin_bottom = *l,
        Declaration::MarginLeft(l) => style.margin_left = *l,

        Declaration::Padding(l) => {
            style.padding_top = *l;
            style.padding_right = *l;
            style.padding_bottom = *l;
            style.padding_left = *l;
        }
        Declaration::PaddingTop(l) => style.padding_top = *l,
        Declaration::PaddingRight(l) => style.padding_right = *l,
        Declaration::PaddingBottom(l) => style.padding_bottom = *l,
        Declaration::PaddingLeft(l) => style.padding_left = *l,

        Declaration::Width(l) => style.width = *l,
        Declaration::Height(l) => style.height = *l,
        Declaration::MaxWidth(l) => style.max_width = *l,
        Declaration::MaxHeight(l) => style.max_height = *l,
        Declaration::MinWidth(l) => style.min_width = *l,
        Declaration::MinHeight(l) => style.min_height = *l,

        Declaration::Display(d) => style.display = *d,
        Declaration::Float(f) => style.float = *f,
        Declaration::Clear(c) => style.clear = *c,
        Declaration::Visibility(v) => style.visibility = *v,
        Declaration::BoxSizing(bs) => style.box_sizing = *bs,

        Declaration::Orphans(n) => style.orphans = *n,
        Declaration::Widows(n) => style.widows = *n,

        Declaration::WordBreak(wb) => style.word_break = *wb,
        Declaration::OverflowWrap(ow) => style.overflow_wrap = *ow,

        Declaration::BreakBefore(b) => style.break_before = *b,
        Declaration::BreakAfter(b) => style.break_after = *b,
        Declaration::BreakInside(b) => style.break_inside = *b,

        Declaration::BorderStyle(s) => {
            style.border_style_top = *s;
            style.border_style_right = *s;
            style.border_style_bottom = *s;
            style.border_style_left = *s;
        }
        Declaration::BorderTopStyle(s) => style.border_style_top = *s,
        Declaration::BorderRightStyle(s) => style.border_style_right = *s,
        Declaration::BorderBottomStyle(s) => style.border_style_bottom = *s,
        Declaration::BorderLeftStyle(s) => style.border_style_left = *s,

        Declaration::BorderWidth(l) => {
            style.border_width_top = *l;
            style.border_width_right = *l;
            style.border_width_bottom = *l;
            style.border_width_left = *l;
        }
        Declaration::BorderTopWidth(l) => style.border_width_top = *l,
        Declaration::BorderRightWidth(l) => style.border_width_right = *l,
        Declaration::BorderBottomWidth(l) => style.border_width_bottom = *l,
        Declaration::BorderLeftWidth(l) => style.border_width_left = *l,

        Declaration::BorderColor(c) => {
            style.border_color_top = Some(*c);
            style.border_color_right = Some(*c);
            style.border_color_bottom = Some(*c);
            style.border_color_left = Some(*c);
        }
        Declaration::BorderTopColor(c) => style.border_color_top = Some(*c),
        Declaration::BorderRightColor(c) => style.border_color_right = Some(*c),
        Declaration::BorderBottomColor(c) => style.border_color_bottom = Some(*c),
        Declaration::BorderLeftColor(c) => style.border_color_left = Some(*c),

        Declaration::BorderRadius(l) => {
            style.border_radius_top_left = *l;
            style.border_radius_top_right = *l;
            style.border_radius_bottom_left = *l;
            style.border_radius_bottom_right = *l;
        }
        Declaration::BorderTopLeftRadius(l) => style.border_radius_top_left = *l,
        Declaration::BorderTopRightRadius(l) => style.border_radius_top_right = *l,
        Declaration::BorderBottomLeftRadius(l) => style.border_radius_bottom_left = *l,
        Declaration::BorderBottomRightRadius(l) => style.border_radius_bottom_right = *l,

        Declaration::ListStyleType(lst) => style.list_style_type = *lst,
        Declaration::ListStylePosition(p) => style.list_style_position = *p,

        Declaration::BorderCollapse(bc) => style.border_collapse = *bc,
        Declaration::BorderSpacing(l) => style.border_spacing = *l,
    }
}
