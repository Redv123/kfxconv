//! CSS keyword parsing.

use cssparser::Parser;

use crate::style::properties::{
    BorderCollapse, BorderStyle, BoxSizing, BreakValue, Clear, DecorationStyle, Direction, Display,
    Float, FontStyle, FontVariant, Hyphens, LineBreak, ListStylePosition, ListStyleType,
    OverflowWrap, TextAlign, TextAlignLast, TextCombineUpright, TextEmphasisOver,
    TextEmphasisPosition, TextEmphasisRight, TextEmphasisStyle, TextOrientation, TextTransform,
    VerticalAlign, Visibility, WhiteSpace, WordBreak, WritingMode,
};

use crate::style::Declaration;
use crate::style::declaration::UniversalKeyword;
use crate::style::parse::box_model::at_declaration_end;
use crate::style::parse::values::parse_color;

/// Macro for generating keyword parser functions.
macro_rules! keyword_parser {
    ($fn_name:ident, $type:ty) => {
        pub(crate) fn $fn_name(input: &mut Parser<'_>) -> Option<$type> {
            let token = input.expect_ident_cloned().ok()?;
            <$type>::from_css(token.as_ref())
        }
    };
}

// Generate keyword parsers for all enum_property! types
keyword_parser!(parse_font_style, FontStyle);
keyword_parser!(parse_font_variant, FontVariant);
keyword_parser!(parse_text_align, TextAlign);
keyword_parser!(parse_text_align_last, TextAlignLast);
keyword_parser!(parse_text_transform, TextTransform);
keyword_parser!(parse_hyphens, Hyphens);
keyword_parser!(parse_white_space, WhiteSpace);
keyword_parser!(parse_decoration_style, DecorationStyle);
keyword_parser!(parse_float, Float);
keyword_parser!(parse_clear, Clear);
keyword_parser!(parse_visibility, Visibility);
keyword_parser!(parse_box_sizing, BoxSizing);
keyword_parser!(parse_word_break, WordBreak);
keyword_parser!(parse_overflow_wrap, OverflowWrap);

/// Parse a `display` keyword. A `table` box is a block among its siblings; what
/// makes an element a table is its role.
pub(crate) fn parse_display(input: &mut Parser<'_>) -> Option<Display> {
    let token = input.expect_ident_cloned().ok()?;
    match token.as_ref() {
        name if name.eq_ignore_ascii_case("table") => Some(Display::Block),
        name => Display::from_css(name),
    }
}

/// Parse a `list-style-type` keyword, with the names CSS gives as synonyms.
pub(crate) fn parse_list_style_type(input: &mut Parser<'_>) -> Option<ListStyleType> {
    list_style_type_keyword(input.expect_ident_cloned().ok()?.as_ref())
}

fn list_style_type_keyword(name: &str) -> Option<ListStyleType> {
    let name = name.to_ascii_lowercase();
    match name.as_str() {
        "lower-latin" => Some(ListStyleType::LowerAlpha),
        "upper-latin" => Some(ListStyleType::UpperAlpha),
        "upper-armenian" => Some(ListStyleType::Armenian),
        other => ListStyleType::from_css(other),
    }
}

keyword_parser!(parse_list_style_position, ListStylePosition);
keyword_parser!(parse_border_collapse, BorderCollapse);
/// Parse `vertical-align`. Per spec the keyword is `middle`, but real EPUBs
/// frequently use `center` (Word-export typo) — treat it as a synonym.
pub(crate) fn parse_vertical_align(input: &mut Parser<'_>) -> Option<VerticalAlign> {
    let token = input.expect_ident_cloned().ok()?;
    if token.as_ref().eq_ignore_ascii_case("center") {
        return Some(VerticalAlign::Middle);
    }
    VerticalAlign::from_css(token.as_ref())
}
keyword_parser!(parse_writing_mode, WritingMode);
keyword_parser!(parse_direction, Direction);
keyword_parser!(parse_text_orientation, TextOrientation);
keyword_parser!(parse_line_break, LineBreak);
/// Parse `text-combine-upright` (and legacy `text-combine`). Accepts the
/// spec values `none` / `all` plus the legacy IE/EPUB value `horizontal`,
/// which is semantically equivalent to `all`.
pub(crate) fn parse_text_combine_upright(input: &mut Parser<'_>) -> Option<TextCombineUpright> {
    let ident = input.expect_ident_cloned().ok()?;
    match ident.as_ref() {
        "none" => Some(TextCombineUpright::None),
        // Legacy `text-combine: horizontal` and the spec `text-combine-upright: all`
        // both collapse a run of characters into one upright cell.
        "all" | "horizontal" => Some(TextCombineUpright::All),
        _ => None,
    }
}

/// Parse text-emphasis-position. CSS spec allows the two idents in either
/// order: `over right`, `right over`, `under left`, `left under`, etc.
/// `over` is the default vertical position, `right` the default horizontal.
pub(crate) fn parse_text_emphasis_position(input: &mut Parser<'_>) -> Option<TextEmphasisPosition> {
    let mut vertical: Option<TextEmphasisOver> = None;
    let mut horizontal: Option<TextEmphasisRight> = None;
    while let Ok(ident) = input.try_parse(|i| i.expect_ident_cloned()) {
        match ident.as_ref() {
            "over" => vertical = Some(TextEmphasisOver::Over),
            "under" => vertical = Some(TextEmphasisOver::Under),
            "right" => horizontal = Some(TextEmphasisRight::Right),
            "left" => horizontal = Some(TextEmphasisRight::Left),
            _ => return None,
        }
    }
    if vertical.is_none() && horizontal.is_none() {
        return None;
    }
    Some(TextEmphasisPosition {
        vertical: vertical.unwrap_or_default(),
        horizontal: horizontal.unwrap_or_default(),
    })
}

/// Parse `text-emphasis-style`: one or two idents (fill and shape) in either
/// order, or `none`. Unknown idents are ignored; a bare shape means `filled`.
/// KFX has no mark of the author's own, so a quoted one reads only where it is
/// the mark a keyword draws.
pub(crate) fn parse_text_emphasis_style(input: &mut Parser<'_>) -> Option<TextEmphasisStyle> {
    use TextEmphasisStyle as T;
    if let Ok(mark) = input.try_parse(|i| i.expect_string_cloned()) {
        return match mark.as_ref() {
            "•" => Some(T::FilledDot),
            "◦" => Some(T::OpenDot),
            "●" => Some(T::FilledCircle),
            "○" => Some(T::OpenCircle),
            "◉" => Some(T::FilledDoubleCircle),
            "◎" => Some(T::OpenDoubleCircle),
            "▲" => Some(T::FilledTriangle),
            "△" => Some(T::OpenTriangle),
            "﹅" => Some(T::FilledSesame),
            "﹆" => Some(T::OpenSesame),
            _ => None,
        };
    }
    let first = input.expect_ident_cloned().ok()?;
    if first.as_ref() == "none" {
        return Some(T::None);
    }

    enum Fill {
        Filled,
        Open,
    }
    enum Shape {
        Dot,
        Circle,
        DoubleCircle,
        Triangle,
        Sesame,
    }

    let mut fill: Option<Fill> = None;
    let mut shape: Option<Shape> = None;
    let mut classify = |tok: &str| {
        match tok {
            "filled" => fill = Some(Fill::Filled),
            "open" => fill = Some(Fill::Open),
            "dot" => shape = Some(Shape::Dot),
            "circle" => shape = Some(Shape::Circle),
            "double-circle" => shape = Some(Shape::DoubleCircle),
            "triangle" => shape = Some(Shape::Triangle),
            "sesame" => shape = Some(Shape::Sesame),
            _ => return false,
        }
        true
    };
    classify(first.as_ref());
    // A second word that is neither is left for the shorthand's color.
    let _ = input.try_parse(|p| match p.expect_ident() {
        Ok(word) if classify(word) => Ok(()),
        _ => Err(()),
    });
    let shape = shape?; // shape is required
    let fill = fill.unwrap_or(Fill::Filled); // CSS spec default
    Some(match (fill, shape) {
        (Fill::Filled, Shape::Dot) => T::FilledDot,
        (Fill::Open, Shape::Dot) => T::OpenDot,
        (Fill::Filled, Shape::Circle) => T::FilledCircle,
        (Fill::Open, Shape::Circle) => T::OpenCircle,
        (Fill::Filled, Shape::DoubleCircle) => T::FilledDoubleCircle,
        (Fill::Open, Shape::DoubleCircle) => T::OpenDoubleCircle,
        (Fill::Filled, Shape::Triangle) => T::FilledTriangle,
        (Fill::Open, Shape::Triangle) => T::OpenTriangle,
        (Fill::Filled, Shape::Sesame) => T::FilledSesame,
        (Fill::Open, Shape::Sesame) => T::OpenSesame,
    })
}

/// Parse the `text-emphasis` shorthand: a style and a color, in either order.
/// It sets both, so the one left out goes back to its initial value.
pub(crate) fn parse_text_emphasis_shorthand(input: &mut Parser<'_>) -> Vec<Declaration> {
    let mut style = None;
    let mut color = None;
    while !at_declaration_end(input) {
        if color.is_none()
            && let Ok(c) = input.try_parse(|i| parse_color(i).ok_or(()))
        {
            color = Some(c);
        } else if style.is_none()
            && let Ok(s) = input.try_parse(|i| parse_text_emphasis_style(i).ok_or(()))
        {
            style = Some(s);
        } else {
            return Vec::new();
        }
    }
    if style.is_none() && color.is_none() {
        return Vec::new();
    }
    vec![
        Declaration::TextEmphasisStyle(style.unwrap_or(TextEmphasisStyle::None)),
        color.map_or_else(
            || Declaration::UniversalKeyword {
                property: "text-emphasis-color".to_string(),
                keyword: UniversalKeyword::Initial,
            },
            Declaration::TextEmphasisColor,
        ),
    ]
}

/// Parse break-before/break-after values with CSS aliases.
pub(crate) fn parse_break_value(input: &mut Parser<'_>) -> Option<BreakValue> {
    let token = input.expect_ident_cloned().ok()?;
    match token.as_ref() {
        "auto" => Some(BreakValue::Auto),
        "always" | "page" | "left" | "right" | "recto" | "verso" => Some(BreakValue::Always),
        "avoid" | "avoid-page" => Some(BreakValue::Avoid),
        "column" | "avoid-column" => Some(BreakValue::Column),
        _ => None,
    }
}

/// Parse break-inside values with CSS aliases.
pub(crate) fn parse_break_inside(input: &mut Parser<'_>) -> Option<BreakValue> {
    let token = input.expect_ident_cloned().ok()?;
    match token.as_ref() {
        "auto" => Some(BreakValue::Auto),
        "avoid" | "avoid-page" | "avoid-column" => Some(BreakValue::Avoid),
        _ => None,
    }
}

/// Parse a single border-style value.
pub(crate) fn parse_border_style_value(input: &mut Parser<'_>) -> Option<BorderStyle> {
    let token = input.try_parse(|i| i.expect_ident_cloned()).ok()?;
    match token.as_ref() {
        "none" | "hidden" => Some(BorderStyle::None),
        "solid" => Some(BorderStyle::Solid),
        "dotted" => Some(BorderStyle::Dotted),
        "dashed" => Some(BorderStyle::Dashed),
        "double" => Some(BorderStyle::Double),
        "groove" => Some(BorderStyle::Groove),
        "ridge" => Some(BorderStyle::Ridge),
        "inset" => Some(BorderStyle::Inset),
        "outset" => Some(BorderStyle::Outset),
        _ => None,
    }
}

/// Parse the list-style shorthand: list-style-type, list-style-position, list-style-image
/// We only care about type and position (image is not supported).
pub(crate) fn parse_list_style_shorthand(input: &mut Parser<'_>) -> Vec<Declaration> {
    let mut list_style_type = None;
    let mut list_style_position = None;

    // Parse up to 3 values in any order
    for _ in 0..3 {
        if input.is_exhausted() {
            break;
        }

        let state = input.state();
        if let Ok(ident) = input.expect_ident_cloned() {
            let ident_lower = ident.to_ascii_lowercase();
            // Check for list-style-type values
            let maybe_type = list_style_type_keyword(&ident_lower);
            if maybe_type.is_some() && list_style_type.is_none() {
                list_style_type = maybe_type;
                continue;
            }

            // Check for list-style-position values
            let maybe_position = match ident_lower.as_ref() {
                "inside" => Some(ListStylePosition::Inside),
                "outside" => Some(ListStylePosition::Outside),
                _ => None,
            };
            if maybe_position.is_some() && list_style_position.is_none() {
                list_style_position = maybe_position;
                continue;
            }

            // Unknown identifier, restore and break
            input.reset(&state);
            break;
        } else {
            // Not an identifier (could be url() for list-style-image), skip it
            input.reset(&state);
            // Try to skip one value
            if input.expect_url().is_ok() || input.expect_function().is_ok() {
                continue;
            }
            break;
        }
    }

    let mut decls = Vec::new();
    if let Some(t) = list_style_type {
        decls.push(Declaration::ListStyleType(t));
    }
    if let Some(p) = list_style_position {
        decls.push(Declaration::ListStylePosition(p));
    }
    decls
}
