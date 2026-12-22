//! Which media queries a Kindle book is drawn under, as Kindle Previewer
//! answers them.

use cssparser::{CowRcStr, ParseError, Parser, ParserInput, Token};

/// The page a query measures, in CSS pixels. Previewer applies
/// `(min-width:100px)` and `(max-width:600px)` but not `(min-width:480px)`,
/// and `(min-height:480px)` but not `(max-height:600px)`.
const PAGE_WIDTH: f32 = 479.0;
const PAGE_HEIGHT: f32 = 638.0;

/// Whether the media query list `text` applies; an empty one does.
pub(crate) fn media_applies(text: &str) -> bool {
    let mut input = ParserInput::new(text);
    query_list_applies(&mut Parser::new(&mut input))
}

/// [`media_applies`] over the rest of `input`, all of which is consumed.
pub(super) fn query_list_applies(input: &mut Parser<'_, '_>) -> bool {
    if input.is_exhausted() {
        return true;
    }
    let mut applies = false;
    let _ = input.parse_comma_separated(|query| {
        applies |= query
            .try_parse(|q| q.parse_entirely(query_applies))
            .unwrap_or(false);
        // A query that fails to parse is skipped; the list goes on.
        while query.next().is_ok() {}
        Ok::<_, ParseError<'_, ()>>(())
    });
    applies
}

/// One query. An error is a query of no known form, which applies nowhere.
///
/// Previewer applies no query that joins two conditions, unless one of them is
/// `all`.
fn query_applies<'i>(input: &mut Parser<'i, '_>) -> Result<bool, ParseError<'i, ()>> {
    if let Ok(feature) = input.try_parse(feature_applies) {
        return Ok(feature && input.is_exhausted() || joined(input)?);
    }
    let negated = input.try_parse(|i| i.expect_ident_matching("not")).is_ok();
    if !negated {
        let _ = input.try_parse(|i| i.expect_ident_matching("only"));
    }
    let medium = input.expect_ident()?.clone();
    let all = medium.eq_ignore_ascii_case("all");
    if input.is_exhausted() {
        let applies = all
            || ["screen", "amzn-kf8", "amzn-et"]
                .iter()
                .any(|known| medium.eq_ignore_ascii_case(known));
        return Ok(applies != negated);
    }
    input.expect_ident_matching("and")?;
    let feature = feature_applies(input)?;
    if !input.is_exhausted() {
        return joined(input);
    }
    Ok(all && feature != negated)
}

/// Consume the rest of a query that joins conditions: it does not apply.
fn joined<'i>(input: &mut Parser<'i, '_>) -> Result<bool, ParseError<'i, ()>> {
    while input.next().is_ok() {}
    Ok(false)
}

/// A parenthesised feature: `(color)`, `(max-width: 600px)`.
fn feature_applies<'i>(input: &mut Parser<'i, '_>) -> Result<bool, ParseError<'i, ()>> {
    input.expect_parenthesis_block()?;
    input.parse_nested_block(|f| {
        let name = f.expect_ident()?.clone();
        if f.is_exhausted() {
            return Ok(name.eq_ignore_ascii_case("color"));
        }
        f.expect_colon()?;
        let applies = feature_value_applies(&name, f);
        while f.next().is_ok() {}
        Ok(applies)
    })
}

fn feature_value_applies(name: &CowRcStr<'_>, value: &mut Parser<'_, '_>) -> bool {
    let name = name.to_ascii_lowercase();
    match name.as_str() {
        "orientation" => return value.expect_ident_matching("portrait").is_ok(),
        "-webkit-min-device-pixel-ratio" => {
            return value.expect_number().is_ok_and(|ratio| ratio <= 1.0);
        }
        _ => {}
    }
    let (bound, feature) = match name.split_once('-') {
        Some(("min", rest)) => (Some(true), rest),
        Some(("max", rest)) => (Some(false), rest),
        _ => (None, name.as_str()),
    };
    let (page, wanted) = match feature.strip_prefix("device-").unwrap_or(feature) {
        "width" => (PAGE_WIDTH, length_px(value)),
        "height" => (PAGE_HEIGHT, length_px(value)),
        "aspect-ratio" => (PAGE_WIDTH / PAGE_HEIGHT, ratio(value)),
        _ => return false,
    };
    wanted.is_some_and(|wanted| match bound {
        Some(true) => page >= wanted,
        Some(false) => page <= wanted,
        None => page == wanted,
    })
}

fn length_px(value: &mut Parser<'_, '_>) -> Option<f32> {
    let Ok(Token::Dimension { value, unit, .. }) = value.next() else {
        return None;
    };
    let px = match unit.to_ascii_lowercase().as_str() {
        "px" => 1.0,
        "em" | "rem" => 16.0,
        "pt" => 96.0 / 72.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 9.6 / 2.54,
        _ => return None,
    };
    Some(value * px)
}

fn ratio(value: &mut Parser<'_, '_>) -> Option<f32> {
    let width = value.expect_number().ok()?;
    value.expect_delim('/').ok()?;
    let height = value.expect_number().ok()?;
    Some(width / height)
}

#[cfg(test)]
mod tests {
    use super::media_applies;

    /// Previewer's answers, but for `(min-width:2000px)` and
    /// `(min-aspect-ratio:1/1)`, which it applies against its own page.
    #[test]
    fn media_queries_answer_as_kindle_previewer_does() {
        for query in [
            "",
            "all",
            "screen",
            "SCREEN",
            "screen/**/",
            "only screen",
            "amzn-kf8",
            "amzn-et",
            "not amzn-mobi",
            "not print",
            "amzn-mobi, amzn-kf8",
            "all and (color)",
            "not all and (monochrome)",
            "(color)",
            "(orientation:portrait)",
            "(min-width:100px)",
            "(max-width:600px)",
            "(max-width:5000px)",
            "(min-device-width:100px)",
            "(min-height:480px)",
            "(-webkit-min-device-pixel-ratio:0)",
            "(nonsense, amzn-kf8), screen",
        ] {
            assert!(media_applies(query), "{query} applies");
        }
        for query in [
            "amzn-mobi",
            "print",
            "speech",
            "handheld",
            "not screen",
            "(max-width:100px)",
            "(min-width:480px)",
            "(min-width:600px)",
            "(min-width:2000px)",
            "(min-width:30em)",
            "(max-height:600px)",
            "(orientation:landscape)",
            "(min-aspect-ratio:1/1)",
            "(monochrome)",
            "(hover:hover)",
            "(min-color:1)",
            "(min-resolution:200dpi)",
            "(-webkit-min-device-pixel-ratio:2)",
            "(prefers-color-scheme:dark)",
            "(prefers-color-scheme:light)",
            "screen and (max-width:600px)",
            "not screen and (color)",
            "(min-width:100px) and (max-width:600px)",
            "(color) or (monochrome)",
            "not (monochrome)",
        ] {
            assert!(!media_applies(query), "{query} does not apply");
        }
    }
}
