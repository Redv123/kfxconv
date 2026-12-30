//! Box model shorthand parsing (margin, padding).

use cssparser::{Parser, Token};

use crate::style::properties::Length;

use super::values::parse_length;

/// Parse margin/padding shorthand with 1-4 values.
/// Returns (top, right, bottom, left) following CSS box model rules.
pub(crate) fn parse_box_shorthand_values(
    input: &mut Parser<'_, '_>,
) -> Option<(Length, Length, Length, Length)> {
    parse_box_shorthand_with(input, parse_length)
}

/// Like `parse_box_shorthand_values` but lets the caller pick the per-value
/// parser. Used by `border-width` shorthand, where the values can be the
/// `thin`/`medium`/`thick` keywords as well as ordinary lengths.
pub(crate) fn parse_box_shorthand_with<F>(
    input: &mut Parser<'_, '_>,
    parse_one: F,
) -> Option<(Length, Length, Length, Length)>
where
    F: FnMut(&mut Parser<'_, '_>) -> Option<Length>,
{
    parse_four_sides(input, parse_one)
}

/// Parse the 1-4 values of a four-sided shorthand, up to the end of the
/// declaration or its `!important`. A value `parse_one` cannot read voids the
/// whole declaration, as CSS has it: `0 0 9vh 0` is not `0 0`.
pub(crate) fn parse_four_sides<T: Copy>(
    input: &mut Parser<'_, '_>,
    mut parse_one: impl FnMut(&mut Parser<'_, '_>) -> Option<T>,
) -> Option<(T, T, T, T)> {
    let mut values = Vec::with_capacity(4);
    while !at_declaration_end(input) {
        values.push(parse_one(input)?);
    }
    // 1 value: all sides
    // 2 values: top/bottom, left/right
    // 3 values: top, left/right, bottom
    // 4 values: top, right, bottom, left
    expand_shorthand_4(values)
}

/// Whether nothing but `!important` is left of the declaration.
pub(crate) fn at_declaration_end(input: &mut Parser<'_, '_>) -> bool {
    let start = input.state();
    let end = matches!(input.next(), Err(_) | Ok(Token::Delim('!')));
    input.reset(&start);
    end
}

/// Expand 1-4 values to (top, right, bottom, left) following CSS shorthand rules.
fn expand_shorthand_4<T: Copy>(values: Vec<T>) -> Option<(T, T, T, T)> {
    match values.len() {
        1 => {
            let v = values[0];
            Some((v, v, v, v))
        }
        2 => {
            let (tb, lr) = (values[0], values[1]);
            Some((tb, lr, tb, lr))
        }
        3 => {
            let (t, lr, b) = (values[0], values[1], values[2]);
            Some((t, lr, b, lr))
        }
        4 => Some((values[0], values[1], values[2], values[3])),
        _ => None,
    }
}
