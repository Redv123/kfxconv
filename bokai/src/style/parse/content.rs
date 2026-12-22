//! The `content` property, the text `::before` and `::after` generate.

use cssparser::{ParseError, Parser, Token};

/// What a `content` declaration generates.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Content {
    /// Empty for `none`, `normal`, and a value holding a `counter()` or an
    /// image: half of it would read as a mistake.
    pub items: Vec<ContentItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentItem {
    Text(String),
    /// `attr(name)`: the originating element's attribute.
    Attr(String),
}

/// The mark Kindle Previewer writes for `open-quote` and `close-quote`.
const QUOTE: &str = "\"";

pub(crate) fn parse_content(input: &mut Parser<'_, '_>) -> Option<Content> {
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
                    Ok::<_, ParseError<'_, ()>>(name)
                });
                items.push(ContentItem::Attr(attr.ok()?));
            }
            Token::Function(_) => {
                let _ = input.parse_nested_block(|i| {
                    while i.next().is_ok() {}
                    Ok::<_, ParseError<'_, ()>>(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use cssparser::ParserInput;

    fn parse(css: &str) -> Option<Content> {
        let mut input = ParserInput::new(css);
        parse_content(&mut Parser::new(&mut input))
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
        assert_eq!(items(r#""a" / "spoken""#), Some(vec![text("a")]));
        assert_eq!(items(r#""a" !important"#), Some(vec![text("a")]));
        for nothing in [
            "none",
            "normal",
            r#""a" counter(c) ". ""#,
            "url(a.png)",
            r#"url("a.png") "x""#,
        ] {
            assert_eq!(items(nothing), Some(vec![]), "{nothing}");
        }
        assert_eq!(items("nonsense"), None);
        assert_eq!(items(""), None);
    }
}
