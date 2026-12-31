//! The `content` property, the text `::before` and `::after` generate.

use cssparser::{ParseError, Parser, Token};

/// What a `content` declaration generates.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Content {
    /// Empty for `none`, `normal`, and a value holding an image or a `counter()`
    /// that is not in decimal: half of it would read as a mistake.
    pub items: Vec<ContentItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentItem {
    Text(String),
    /// `attr(name)`: the originating element's attribute.
    Attr(String),
    /// `counter(name)`, in decimal.
    Counter(String),
}

/// The mark Kindle Previewer writes for `open-quote` and `close-quote`.
const QUOTE: &str = "\"";

pub(crate) fn parse_content(input: &mut Parser<'_>) -> Option<Content> {
    let mut items = Vec::new();
    let mut supported = true;
    let mut seen = false;
    loop {
        let start = input.state();
        let Ok(token) = input.next().cloned() else {
            break;
        };
        match token {
            Token::QuotedString(text) => items.push(ContentItem::Text(text.to_string())),
            Token::Ident(word) => match word.to_ascii_lowercase().as_str() {
                "open-quote" | "close-quote" => items.push(ContentItem::Text(QUOTE.to_string())),
                "none" | "normal" | "no-open-quote" | "no-close-quote" => {}
                _ => return None,
            },
            Token::Function(name) if name.eq_ignore_ascii_case("attr") => {
                let attr = input.parse_nested_block(|i| {
                    let name = i.expect_ident()?.to_string();
                    i.expect_exhausted()?;
                    Ok::<_, ParseError<()>>(name)
                });
                items.push(ContentItem::Attr(attr.ok()?));
            }
            Token::Function(name) if name.eq_ignore_ascii_case("counter") => {
                let counter = input.parse_nested_block(|i| {
                    let name = i.expect_ident()?.to_string();
                    if i.try_parse(|i| i.expect_comma()).is_ok() {
                        i.expect_ident_matching("decimal")?;
                    }
                    i.expect_exhausted()?;
                    Ok::<_, ParseError<()>>(name)
                });
                match counter {
                    // `list-item` counts list items without a rule saying so.
                    Ok(name) if name != "list-item" => items.push(ContentItem::Counter(name)),
                    _ => supported = false,
                }
            }
            Token::Function(_) => {
                let _ = input.parse_nested_block(|i| {
                    while i.next().is_ok() {}
                    Ok::<_, ParseError<()>>(())
                });
                supported = false;
            }
            Token::UnquotedUrl(_) => supported = false,
            // What follows is the text's spoken alternative.
            Token::Delim('/') if seen => {
                while input.expect_string().is_ok() {}
                break;
            }
            _ => {
                // `!important`, the caller's to read.
                input.reset(&start);
                break;
            }
        }
        seen = true;
    }
    if !supported {
        items.clear();
    }
    seen.then_some(Content { items })
}

/// The value of `counter-reset` or `counter-increment`: each counter it names
/// and its number, `unstated` where it gives none. `none` names no counter.
pub(crate) fn parse_counters(input: &mut Parser<'_>, unstated: i32) -> Option<Vec<(String, i32)>> {
    let mut counters = Vec::new();
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Some(counters);
    }
    while let Ok(name) = input.try_parse(|i| i.expect_ident_cloned()) {
        let number = input.try_parse(|i| i.expect_integer()).unwrap_or(unstated);
        counters.push((name.to_string(), number));
    }
    (!counters.is_empty()).then_some(counters)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(css: &str) -> Option<Content> {
        parse_content(&mut Parser::new(css))
    }

    #[test]
    fn content_reads_strings_attributes_and_quotes() {
        let text = |s: &str| ContentItem::Text(s.to_string());
        let items = |css: &str| parse(css).map(|c| c.items);
        assert_eq!(items(r#""\201C""#), Some(vec![text("\u{201C}")]));
        assert_eq!(
            items(r#""A" attr(data-n) open-quote"#),
            Some(vec![
                text("A"),
                ContentItem::Attr("data-n".into()),
                text("\"")
            ])
        );
        let counter = ContentItem::Counter("c".into());
        assert_eq!(
            items(r#""a" counter(c) counter(c, decimal)"#),
            Some(vec![text("a"), counter.clone(), counter])
        );
        assert_eq!(items(r#""a" / "spoken""#), Some(vec![text("a")]));
        assert_eq!(items(r#""a" !important"#), Some(vec![text("a")]));
        for nothing in [
            "none",
            "normal",
            r#""a" counter(c, upper-roman) ". ""#,
            r#"counters(c, ".")"#,
            "counter(list-item)",
            "url(a.png)",
            r#"url("a.png") "x""#,
        ] {
            assert_eq!(items(nothing), Some(vec![]), "{nothing}");
        }
        assert_eq!(items("nonsense"), None);
        assert_eq!(items(""), None);
    }
}
