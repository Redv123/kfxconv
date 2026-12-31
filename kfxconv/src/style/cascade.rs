//! CSS cascade implementation.

use std::borrow::Cow;
use std::collections::HashMap;

use selectors::context::{MatchingContext, SelectorCaches};
use selectors::parser::{Component, Selector};

use super::ToCss;
use super::declaration::{Declaration, UniversalKeyword};
use super::parse::content::ContentItem;
use super::parse::{CssRule, Origin, Specificity, Stylesheet, parse_declaration_list};
use super::properties::{
    BoxAlign, Direction, Display, FontWeight, Length, ROOT_FONT_SIZE_PX, VerticalAlign, Visibility,
    WritingMode,
};
use super::style_pool::StylePool;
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
    Some(str::to_ascii_lowercase(name))
}

/// An attribute of the `<table>` a cell belongs to.
fn table_attr<'a>(cell: ElementRef<'a>, attr: &str) -> Option<&'a str> {
    let mut id = cell.dom.get(cell.id)?.parent;
    while let Some(name) = cell.dom.element_name(id) {
        if str::eq_ignore_ascii_case(name, "table") {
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
/// `cellpadding=`, the first and last of which also style its cells, a list's
/// `type=`, `bgcolor=` on a table, its rows and its cells, `color=`, `size=`
/// and `face=` on a `<font>`, and an `<hr>`'s `width=` and `align=`. Older
/// EPUB/MOBI-derived books lay out with these, and Kindle Previewer honours
/// them as CSS presentational hints. In `vertical` text an `<hr>` runs down the
/// page, where its width is its thickness, and takes none.
fn presentational_hint_css(elem: ElementRef<'_>, vertical: bool) -> Option<String> {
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
    let rule = name == "hr" && !vertical;
    let sized = cell || rule || matches!(name, "table" | "col" | "img");
    let listed = matches!(name, "ol" | "ul" | "li");
    if !aligned && !cellish && !sized && !listed && name != "font" {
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
    if listed && let Some(marker) = elem.dom.get_attr(elem.id, "type").and_then(list_type_attr) {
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
    if (cell || matches!(name, "table" | "tr"))
        && let Some(color) = elem.dom.get_attr(elem.id, "bgcolor").and_then(color_attr)
    {
        let _ = write!(css, "background-color: {color};");
    }
    if name == "font" {
        if let Some(color) = elem.dom.get_attr(elem.id, "color").and_then(color_attr) {
            let _ = write!(css, "color: {color};");
        }
        if let Some(size) = elem.dom.get_attr(elem.id, "size").and_then(font_size_attr) {
            let _ = write!(css, "font-size: {size};");
        }
        if let Some(face) = elem.dom.get_attr(elem.id, "face")
            && !face.contains([';', '{', '}', '\\'])
        {
            let _ = write!(css, "font-family: {face};");
        }
    }
    if rule && (!css.is_empty() || elem.dom.get_attr(elem.id, "align").is_some()) {
        // A rule narrower than its line stands in the middle of it.
        css.push_str(match rule_align(elem) {
            BoxAlign::Left => "margin-left: 0; margin-right: auto;",
            BoxAlign::Right => "margin-left: auto; margin-right: 0;",
            _ => "margin-left: auto; margin-right: auto;",
        });
    }
    (!css.is_empty()).then_some(css)
}

/// The side an `<hr>`'s `align=` puts it on.
fn rule_align(rule: ElementRef<'_>) -> BoxAlign {
    match rule.dom.get_attr(rule.id, "align").map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("left") => BoxAlign::Left,
        Some(v) if v.eq_ignore_ascii_case("right") => BoxAlign::Right,
        _ => BoxAlign::Center,
    }
}

/// An HTML color attribute as CSS: a name, or `#rrggbb` with or without its `#`.
fn color_attr(value: &str) -> Option<String> {
    let value = value.trim();
    let hex = value.strip_prefix('#').unwrap_or(value);
    if matches!(hex.len(), 3 | 6) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(format!("#{hex}"));
    }
    (!value.is_empty() && value.bytes().all(|b| b.is_ascii_alphabetic())).then(|| value.to_string())
}

/// The CSS `font-size` an HTML4 `<font size>` names.
pub fn font_size_attr(raw: &str) -> Option<&'static str> {
    const SIZES: [&str; 7] = [
        "x-small",
        "small",
        "medium",
        "large",
        "x-large",
        "xx-large",
        "xxx-large",
    ];
    let s = raw.trim();
    let size = if let Some(rest) = s.strip_prefix('+') {
        rest.trim().parse::<i32>().ok()?.saturating_add(3)
    } else if let Some(rest) = s.strip_prefix('-') {
        3 - rest.trim().parse::<u16>().ok()? as i32
    } else {
        s.parse::<i32>().ok()?
    };
    Some(SIZES[size.clamp(1, 7) as usize - 1])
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
        direction: parent.direction,
        text_orientation: parent.text_orientation,
        line_break: parent.line_break,
        text_combine_upright: parent.text_combine_upright,
        text_emphasis_style: parent.text_emphasis_style,
        text_emphasis_color: parent.text_emphasis_color,
        text_emphasis_position: parent.text_emphasis_position,
        text_shadow: parent.text_shadow.clone(),
        word_break: parent.word_break,
        overflow_wrap: parent.overflow_wrap,
        orphans: parent.orphans,
        widows: parent.widows,
        border_collapse: parent.border_collapse,
        border_spacing: parent.border_spacing,
        ..ComputedStyle::default()
    }
}

/// Set the declarations of `css`, a `style=""` value, on `style`, the style of
/// a child of `parent`.
pub fn apply_inline_style(style: &mut ComputedStyle, css: &str, parent: &ComputedStyle) {
    let parent_font_px = computed_font_px(parent);
    for declaration in &parse_declaration_list(css).0 {
        apply_declaration(style, declaration, parent_font_px);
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

/// [`compute_styles_indexed`]'s reusable per-element scratch state, and the CSS
/// counters of one document, whose elements are computed in document order.
#[derive(Default)]
pub struct CascadeScratch {
    caches: SelectorCaches,
    candidates: Vec<RuleRef>,
    /// One value a name: a reset sets it for the rest of the document.
    counters: HashMap<String, i32>,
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
            let name = &**name;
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
    let vertical = parent_style.is_some_and(|p| p.writing_mode != WritingMode::HorizontalTb);
    let hint_decls = presentational_hint_css(elem, vertical)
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

    apply_matched(&mut style, &matched, parent_style);
    if style.display != Display::None {
        count(&matched, &mut scratch.counters);
    }

    // Text runs the other way inside the element, or around it.
    let parent_direction = parent_style.map_or(Direction::Ltr, |p| p.direction);
    style.bidi_isolate = (style.direction, parent_direction) != (Direction::Ltr, Direction::Ltr)
        && elem
            .dom
            .get_attr(elem.id, "dir")
            .is_some_and(|dir| Direction::from_css(&dir.trim().to_ascii_lowercase()).is_some());
    // The side `align=` names, unless the author placed the rule elsewhere.
    if elem.dom.element_name(elem.id).is_some_and(|n| &**n == "hr")
        && style.writing_mode == WritingMode::HorizontalTb
        && elem.dom.get_attr(elem.id, "align").is_some()
    {
        style.box_align = match (rule_align(elem), style.margin_left, style.margin_right) {
            (BoxAlign::Left, left, Length::Auto) if left != Length::Auto => BoxAlign::Left,
            (BoxAlign::Right, Length::Auto, right) if right != Length::Auto => BoxAlign::Right,
            _ => BoxAlign::Start,
        };
    }
    style
}

/// Set and add to `counters` as `matched`, in cascade order, says.
fn count(matched: &[MatchedRule<'_>], counters: &mut HashMap<String, i32>) {
    let mut reset: &[(String, i32)] = &[];
    let mut increment: &[(String, i32)] = &[];
    for rule in matched {
        match rule.declaration {
            Declaration::CounterReset(c) => reset = c,
            Declaration::CounterIncrement(c) => increment = c,
            _ => {}
        }
    }
    for (name, value) in reset {
        counters.insert(name.clone(), *value);
    }
    for (name, by) in increment {
        let value = counters.entry(name.clone()).or_default();
        *value = value.saturating_add(*by);
    }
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
    let (style, matched) = compute_pseudo_style(elem, pseudo, index, elem_style, scratch)?;
    let content = matched
        .iter()
        .rev()
        .find_map(|rule| match rule.declaration {
            Declaration::Content(c) => Some(c),
            _ => None,
        })?;
    if style.display == Display::None {
        return None;
    }
    count(&matched, &mut scratch.counters);
    if style.visibility == Visibility::Hidden {
        return None;
    }
    let mut text = String::new();
    for item in &content.items {
        match item {
            ContentItem::Text(t) => text.push_str(t),
            ContentItem::Attr(name) => {
                text.push_str(elem.dom.get_attr(elem.id, name).unwrap_or_default());
            }
            ContentItem::Counter(name) => {
                let value = scratch.counters.get(name).copied().unwrap_or_default();
                text.push_str(&value.to_string());
            }
        }
    }
    (!text.is_empty()).then_some((style, text))
}

/// The style of `elem`'s `::first-letter` or `::first-line`, set inside
/// `parent_style`; `None` where no rule states one.
pub fn compute_first_style(
    elem: ElementRef<'_>,
    pseudo: PseudoElement,
    index: &CascadeIndex<'_>,
    parent_style: &ComputedStyle,
    scratch: &mut CascadeScratch,
) -> Option<ComputedStyle> {
    compute_pseudo_style(elem, pseudo, index, parent_style, scratch).map(|(style, _)| style)
}

/// The style the rules for `elem`'s `pseudo` compute to, and their
/// declarations in cascade order; `None` where there are none.
fn compute_pseudo_style<'a>(
    elem: ElementRef<'_>,
    pseudo: PseudoElement,
    index: &CascadeIndex<'a>,
    elem_style: &ComputedStyle,
    scratch: &mut CascadeScratch,
) -> Option<(ComputedStyle, Vec<MatchedRule<'a>>)> {
    let mut matched = matched_rules(elem, Some(pseudo), index, scratch);
    if matched.is_empty() {
        return None;
    }
    sort_by_cascade(&mut matched);
    let mut style = inherit_from_parent(elem_style);
    style.display = Display::Inline;
    apply_matched(&mut style, &matched, Some(elem_style));
    Some((style, matched))
}

/// The declarations of every stylesheet rule for `elem`, or for its `pseudo`.
fn matched_rules<'a>(
    elem: ElementRef<'_>,
    pseudo: Option<PseudoElement>,
    index: &CascadeIndex<'a>,
    scratch: &mut CascadeScratch,
) -> Vec<MatchedRule<'a>> {
    let CascadeScratch {
        caches, candidates, ..
    } = scratch;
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

/// Apply `matched`, in cascade order, over `style`, which holds what the box
/// takes from `parent` and its tag.
fn apply_matched(
    style: &mut ComputedStyle,
    matched: &[MatchedRule<'_>],
    parent: Option<&ComputedStyle>,
) {
    let parent_font_px = parent.map_or(ROOT_FONT_SIZE_PX, computed_font_px);
    // A percentage line height is inherited as the height it comes to: in px
    // while the rules apply, then as a share of the box's own font size.
    let inherited_line = parent.and_then(|p| match p.line_height {
        Length::Percent(percent) => Some((percent, Length::Px(percent / 100.0 * parent_font_px))),
        _ => None,
    });
    if let Some((_, line)) = inherited_line {
        style.line_height = line;
    }
    // What `revert` goes back to: `style` under the user-agent sheet alone.
    let reverts = matched.iter().any(|rule| {
        matches!(
            rule.declaration,
            Declaration::UniversalKeyword {
                keyword: UniversalKeyword::Revert,
                ..
            }
        )
    });
    let axis = matched
        .iter()
        .rev()
        .find_map(|rule| match rule.declaration {
            Declaration::WritingMode(wm) => Some(*wm),
            _ => None,
        })
        .unwrap_or(style.writing_mode);
    let direction = matched
        .iter()
        .rev()
        .find_map(|rule| match rule.declaration {
            Declaration::Direction(d) => Some(*d),
            _ => None,
        })
        .unwrap_or(style.direction);
    let user_agent = reverts.then(|| {
        let mut ua = style.clone();
        for rule in matched.iter().take_while(|rule| cascade_bucket(rule) == 0) {
            let turned = along(rule.declaration, axis, direction);
            apply_declaration(&mut ua, &turned, parent_font_px);
        }
        ua
    });
    for rule in matched {
        let Declaration::UniversalKeyword { property, keyword } = rule.declaration else {
            let turned = match rule.declaration {
                Declaration::Flow(side) => along(side, axis, direction),
                stated if cascade_bucket(rule) == 0 => along(stated, axis, direction),
                stated => Cow::Borrowed(stated),
            };
            apply_declaration(style, &turned, parent_font_px);
            continue;
        };
        let inherited = |parent: &ComputedStyle| ComputedStyle {
            line_height: inherited_line.map_or(parent.line_height, |(_, line)| line),
            ..parent.clone()
        };
        // What a box with nothing to inherit starts from.
        let unstated = || ComputedStyle {
            display: Display::Inline,
            ..ComputedStyle::default()
        };
        let source = match (keyword, parent) {
            (UniversalKeyword::Inherit, Some(parent)) => inherited(parent),
            (UniversalKeyword::Unset, Some(parent)) => ComputedStyle {
                display: Display::Inline,
                ..inherit_from_parent(&inherited(parent))
            },
            (UniversalKeyword::Revert, _) => user_agent.clone().unwrap_or_else(unstated),
            // The defaults of these two mean "unstated", not the initial value.
            (UniversalKeyword::Initial, _) => ComputedStyle {
                font_weight: FontWeight::NORMAL,
                font_size: Length::Px(ROOT_FONT_SIZE_PX),
                ..unstated()
            },
            (UniversalKeyword::Inherit | UniversalKeyword::Unset, None) => unstated(),
        };
        copy_property(style, source, property);
    }
    if let Some((percent, line)) = inherited_line
        && style.line_height == line
    {
        style.line_height = Length::Percent(percent * parent_font_px / computed_font_px(style));
    }
}

/// `decl`, a margin or padding meant by flow and stated as the side it is in
/// horizontal left-to-right text, in a box written along `axis` and
/// `direction`. The user-agent sheet states its margins so: the space between
/// paragraphs is beside a vertical one.
fn along(decl: &Declaration, axis: WritingMode, direction: Direction) -> Cow<'_, Declaration> {
    use Declaration as D;
    if (axis, direction) == (WritingMode::HorizontalTb, Direction::Ltr) {
        return Cow::Borrowed(decl);
    }
    type Sides = [fn(Length) -> Declaration; 4];
    const MARGIN: Sides = [D::MarginTop, D::MarginRight, D::MarginBottom, D::MarginLeft];
    const PADDING: Sides = [
        D::PaddingTop,
        D::PaddingRight,
        D::PaddingBottom,
        D::PaddingLeft,
    ];
    const TOP: usize = 0;
    const RIGHT: usize = 1;
    const BOTTOM: usize = 2;
    const LEFT: usize = 3;
    let (sides, side, length) = match decl {
        D::MarginTop(l) => (MARGIN, TOP, l),
        D::MarginRight(l) => (MARGIN, RIGHT, l),
        D::MarginBottom(l) => (MARGIN, BOTTOM, l),
        D::MarginLeft(l) => (MARGIN, LEFT, l),
        D::PaddingTop(l) => (PADDING, TOP, l),
        D::PaddingRight(l) => (PADDING, RIGHT, l),
        D::PaddingBottom(l) => (PADDING, BOTTOM, l),
        D::PaddingLeft(l) => (PADDING, LEFT, l),
        _ => return Cow::Borrowed(decl),
    };
    let side = match (direction, side) {
        (Direction::Rtl, LEFT) => RIGHT,
        (Direction::Rtl, RIGHT) => LEFT,
        _ => side,
    };
    let side = match (axis, side) {
        (WritingMode::HorizontalTb, side) => side,
        (_, LEFT) => TOP,
        (_, RIGHT) => BOTTOM,
        (WritingMode::VerticalRl, TOP) => RIGHT,
        (WritingMode::VerticalRl, _) => LEFT,
        (WritingMode::VerticalLr, TOP) => LEFT,
        (WritingMode::VerticalLr, _) => RIGHT,
    };
    Cow::Owned(sides[side](*length))
}

/// Set the fields CSS `property` covers, a shorthand's all of them, to `from`'s.
fn copy_property(style: &mut ComputedStyle, from: ComputedStyle, property: &str) {
    macro_rules! copy {
        ($($field:ident),+ $(,)?) => {{ $(style.$field = from.$field;)+ }};
    }
    let name = ["-webkit-", "-epub-"]
        .iter()
        .find_map(|prefix| property.strip_prefix(prefix))
        .unwrap_or(property);
    match name {
        "color" => copy!(color),
        "background" => copy!(
            background_color,
            background_image,
            background_repeat,
            background_size,
            background_position_x,
            background_position_y,
        ),
        "background-color" => copy!(background_color),
        "background-image" => copy!(background_image),
        "background-repeat" => copy!(background_repeat),
        "background-size" => copy!(background_size),
        "background-position" => copy!(background_position_x, background_position_y),
        "background-position-x" => copy!(background_position_x),
        "background-position-y" => copy!(background_position_y),

        "font" => copy!(
            font_family,
            font_size,
            font_weight,
            font_style,
            font_variant,
            line_height,
        ),
        "font-family" => copy!(font_family),
        "font-size" => copy!(font_size),
        "font-weight" => copy!(font_weight),
        "font-style" => copy!(font_style),
        "font-variant" | "font-variant-caps" => copy!(font_variant),

        "text-align" => copy!(text_align),
        "text-align-last" => copy!(text_align_last),
        "text-indent" => copy!(text_indent),
        "line-height" => copy!(line_height),
        "letter-spacing" => copy!(letter_spacing),
        "word-spacing" => copy!(word_spacing),
        "text-transform" => copy!(text_transform),
        "hyphens" => copy!(hyphens),
        "white-space" => copy!(white_space),
        "vertical-align" => copy!(vertical_align),
        "writing-mode" => copy!(writing_mode),
        "direction" => copy!(direction),
        "text-orientation" => copy!(text_orientation),
        "text-combine-upright" | "text-combine" => copy!(text_combine_upright),
        "line-break" => copy!(line_break),
        "text-emphasis" => copy!(text_emphasis_style, text_emphasis_color),
        "text-emphasis-style" => copy!(text_emphasis_style),
        "text-emphasis-color" => copy!(text_emphasis_color),
        "text-emphasis-position" => copy!(text_emphasis_position),
        "text-shadow" => copy!(text_shadow),
        "box-shadow" => copy!(box_shadow),
        "word-break" => copy!(word_break),
        "overflow-wrap" | "word-wrap" => copy!(overflow_wrap),

        "text-decoration" => copy!(
            text_decoration_underline,
            text_decoration_line_through,
            overline,
            underline_style,
            underline_color,
        ),
        "text-decoration-line" => copy!(
            text_decoration_underline,
            text_decoration_line_through,
            overline,
        ),
        "text-decoration-style" => copy!(underline_style),
        "text-decoration-color" => copy!(underline_color),

        "margin" => copy!(margin_top, margin_right, margin_bottom, margin_left),
        "margin-top" => copy!(margin_top),
        "margin-right" => copy!(margin_right),
        "margin-bottom" => copy!(margin_bottom),
        "margin-left" => copy!(margin_left),
        "padding" => copy!(padding_top, padding_right, padding_bottom, padding_left),
        "padding-top" => copy!(padding_top),
        "padding-right" => copy!(padding_right),
        "padding-bottom" => copy!(padding_bottom),
        "padding-left" => copy!(padding_left),

        "width" => copy!(width),
        "height" => copy!(height),
        "max-width" => copy!(max_width),
        "max-height" => copy!(max_height),
        "min-width" => copy!(min_width),
        "min-height" => copy!(min_height),

        "display" => copy!(display),
        "float" => copy!(float),
        "clear" => copy!(clear),
        "visibility" => copy!(visibility),
        "box-sizing" => copy!(box_sizing),
        "orphans" => copy!(orphans),
        "widows" => copy!(widows),
        "break-before" | "page-break-before" => copy!(break_before),
        "break-after" | "page-break-after" => copy!(break_after),
        "break-inside" | "page-break-inside" => copy!(break_inside),

        "border" => copy!(
            border_style_top,
            border_style_right,
            border_style_bottom,
            border_style_left,
            border_width_top,
            border_width_right,
            border_width_bottom,
            border_width_left,
            border_color_top,
            border_color_right,
            border_color_bottom,
            border_color_left,
        ),
        "border-top" => copy!(border_style_top, border_width_top, border_color_top),
        "border-right" => copy!(border_style_right, border_width_right, border_color_right),
        "border-bottom" => copy!(
            border_style_bottom,
            border_width_bottom,
            border_color_bottom
        ),
        "border-left" => copy!(border_style_left, border_width_left, border_color_left),
        "border-style" => copy!(
            border_style_top,
            border_style_right,
            border_style_bottom,
            border_style_left,
        ),
        "border-width" => copy!(
            border_width_top,
            border_width_right,
            border_width_bottom,
            border_width_left,
        ),
        "border-color" => copy!(
            border_color_top,
            border_color_right,
            border_color_bottom,
            border_color_left,
        ),
        "border-top-style" => copy!(border_style_top),
        "border-right-style" => copy!(border_style_right),
        "border-bottom-style" => copy!(border_style_bottom),
        "border-left-style" => copy!(border_style_left),
        "border-top-width" => copy!(border_width_top),
        "border-right-width" => copy!(border_width_right),
        "border-bottom-width" => copy!(border_width_bottom),
        "border-left-width" => copy!(border_width_left),
        "border-top-color" => copy!(border_color_top),
        "border-right-color" => copy!(border_color_right),
        "border-bottom-color" => copy!(border_color_bottom),
        "border-left-color" => copy!(border_color_left),
        "border-radius" => copy!(
            border_radius_top_left,
            border_radius_top_right,
            border_radius_bottom_left,
            border_radius_bottom_right,
        ),
        "border-top-left-radius" => copy!(border_radius_top_left),
        "border-top-right-radius" => copy!(border_radius_top_right),
        "border-bottom-left-radius" => copy!(border_radius_bottom_left),
        "border-bottom-right-radius" => copy!(border_radius_bottom_right),

        "list-style" => copy!(list_style_type, list_style_position),
        "list-style-type" => copy!(list_style_type),
        "list-style-position" => copy!(list_style_position),
        "border-collapse" => copy!(border_collapse),
        "border-spacing" => copy!(border_spacing),
        _ => {}
    }
}

/// `style`'s computed font size, in CSS pixels.
fn computed_font_px(style: &ComputedStyle) -> f32 {
    match style.font_size {
        Length::Px(v) => v,
        Length::Pt(v) => v * 96.0 / 72.0,
        // No font size parses to a viewport length.
        Length::Auto | Length::Viewport(..) => ROOT_FONT_SIZE_PX,
        Length::Em(v) | Length::Rem(v) => v * ROOT_FONT_SIZE_PX,
        Length::Percent(v) => v / 100.0 * ROOT_FONT_SIZE_PX,
    }
}

/// Resolve a declared font-size to its computed pixel value (CSS "computed
/// value"): em/% scale the parent's computed size, rem scales the root.
fn resolve_font_size(declared: Length, parent_px: f32) -> Length {
    match declared {
        Length::Auto | Length::Viewport(..) => Length::Auto,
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
                && selectors::matching::matches_selector(selector, 0, None, elem, &mut context)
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
        // Read by `compute_generated_text`; an element has no generated text.
        Declaration::Content(_) => {}
        // Read by `count`.
        Declaration::CounterReset(_) | Declaration::CounterIncrement(_) => {}
        // Resolved by `apply_matched`, which knows where each keyword reads from.
        Declaration::UniversalKeyword { .. } => {}
        Declaration::WritingMode(w) => style.writing_mode = *w,
        Declaration::Direction(d) => style.direction = *d,
        Declaration::TextOrientation(o) => style.text_orientation = *o,
        Declaration::LineBreak(l) => style.line_break = *l,
        Declaration::TextCombineUpright(t) => style.text_combine_upright = *t,
        Declaration::TextShadow(layers) => style.text_shadow.clone_from(layers),
        Declaration::BoxShadow(layers) => style.box_shadow.clone_from(layers),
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

        Declaration::Flow(side) => {
            let side = along(side, style.writing_mode, style.direction);
            apply_declaration(style, &side, parent_font_px);
        }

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
