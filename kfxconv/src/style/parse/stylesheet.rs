//! CSS stylesheet parsing and rule structures.

use cssparser::{
    AtRuleParser, ParseError, Parser, QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser,
    StyleSheetParser,
};
use selectors::parser::Selector;

use crate::html::element_ref::BokoSelectors;
use crate::model::FontFace;
use crate::style::Declaration;

use super::font::parse_font_face_block;
use super::media::query_list_applies;

/// A parsed CSS stylesheet.
#[derive(Debug, Default, Clone)]
pub struct Stylesheet {
    pub rules: Vec<CssRule>,
    /// @font-face rules defining font family to file mappings.
    pub font_faces: Vec<FontFace>,
}

/// A CSS rule with selectors and declarations.
#[derive(Debug, Clone)]
pub struct CssRule {
    pub selectors: Vec<Selector<BokoSelectors>>,
    /// Normal (non-important) declarations.
    pub declarations: Vec<Declaration>,
    /// Important declarations (those with !important).
    pub important_declarations: Vec<Declaration>,
}

/// CSS specificity for cascade ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Specificity {
    pub ids: u16,
    pub classes: u16,
    pub elements: u16,
}

impl Specificity {
    pub fn from_selector(selector: &Selector<BokoSelectors>) -> Self {
        let spec = selector.specificity();
        // selectors crate packs specificity as (id << 20) | (class << 10) | elements
        Self {
            ids: ((spec >> 20) & 0x3FF) as u16,
            classes: ((spec >> 10) & 0x3FF) as u16,
            elements: (spec & 0x3FF) as u16,
        }
    }
}

impl Ord for Specificity {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.ids
            .cmp(&other.ids)
            .then(self.classes.cmp(&other.classes))
            .then(self.elements.cmp(&other.elements))
    }
}

impl PartialOrd for Specificity {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Origin of a style (for cascade ordering).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    UserAgent = 0,
    Author = 1,
}

impl Stylesheet {
    /// Parse a CSS stylesheet from a string.
    ///
    /// `var()` reads the sheet's custom properties: each `--name` takes the
    /// last value the sheet declares for it, wherever it is declared (in
    /// practice on `:root`); per-element cascading of custom properties is
    /// not modelled.
    pub fn parse(css: &str) -> Self {
        if css.contains("var(") {
            let custom = collect_custom_properties(css);
            let substituted = substitute_vars(css, &custom);
            return Self::parse_plain(&substituted);
        }
        Self::parse_plain(css)
    }

    fn parse_plain(css: &str) -> Self {
        let mut parser = Parser::new(css);
        let mut rules = Vec::new();
        let mut font_faces = Vec::new();

        let mut rule_parser = TopLevelRuleParser {
            rules: &mut rules,
            font_faces: &mut font_faces,
        };
        let stylesheet_parser = StyleSheetParser::new(&mut parser, &mut rule_parser);

        for result in stylesheet_parser {
            // Ignore errors - lenient parsing
            let _ = result;
        }

        Self { rules, font_faces }
    }

    /// Check if the stylesheet is empty.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Rewrite every asset `url()` this stylesheet declares from the form the
    /// author wrote to whatever `resolve` returns.
    pub fn resolve_asset_urls<F>(&mut self, mut resolve: F)
    where
        F: FnMut(&str) -> String,
    {
        for rule in &mut self.rules {
            for decl in rule
                .declarations
                .iter_mut()
                .chain(rule.important_declarations.iter_mut())
            {
                if let Declaration::BackgroundImage(src) = decl {
                    *src = resolve(src);
                }
            }
        }
    }
}

/// Every custom property (`--name: value`) the sheet declares, by name, the
/// last declaration winning.
fn collect_custom_properties(css: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let mut parser = Parser::new(css);
    collect_declarations(&mut parser, &mut out);
    out
}

/// Walk a token stream for `--name: value` declarations, entering every
/// `{ … }` block but those of the at-rules [`TopLevelRuleParser`] skips.
fn collect_declarations(p: &mut Parser<'_>, out: &mut std::collections::HashMap<String, String>) {
    use cssparser::Token;
    loop {
        let Ok(token) = p.next().cloned() else {
            return;
        };
        match token {
            Token::Ident(name) if name.starts_with("--") => {
                if p.try_parse(|i| i.expect_colon()).is_err() {
                    continue;
                }
                let value_start = p.position();
                let _ = p.parse_until_before(cssparser::Delimiter::Semicolon, |i| {
                    while i.next_including_whitespace_and_comments().is_ok() {}
                    Ok::<_, ParseError<()>>(())
                });
                let value = p.slice_from(value_start).trim();
                let value = value
                    .strip_suffix("!important")
                    .map_or(value, str::trim_end);
                out.insert(name.to_string(), value.to_string());
            }
            Token::AtKeyword(name) => {
                // The prelude ends at the rule's block, or its `;`.
                let applies = p.parse_until_before(
                    cssparser::Delimiter::CurlyBracketBlock | cssparser::Delimiter::Semicolon,
                    |i| {
                        let applies = name.eq_ignore_ascii_case("media") && query_list_applies(i);
                        while i.next().is_ok() {}
                        Ok::<_, ParseError<()>>(applies)
                    },
                );
                if !applies.unwrap_or(false) {
                    // The block or `;` itself, whose content `next` skips.
                    let _ = p.next();
                }
            }
            Token::CurlyBracketBlock => {
                let _ = p.parse_nested_block(|q| {
                    collect_declarations(q, out);
                    Ok::<_, ParseError<()>>(())
                });
            }
            _ => {}
        }
    }
}

/// Replace every `var(--name[, fallback])` in `css` by the custom property's
/// value, else its fallback, else nothing (the declaration then fails to
/// parse and drops, as an invalid one does). Values may themselves hold
/// `var()`, resolved to a bounded depth.
fn substitute_vars(css: &str, custom: &std::collections::HashMap<String, String>) -> String {
    fn one_pass(css: &str, custom: &std::collections::HashMap<String, String>) -> String {
        let mut out = String::with_capacity(css.len());
        let mut rest = css;
        while let Some(at) = rest.find("var(") {
            // `var(` inside a longer identifier (`somevar(`) is not ours.
            let prev = rest[..at].chars().next_back();
            if prev.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_') {
                out.push_str(&rest[..at + 4]);
                rest = &rest[at + 4..];
                continue;
            }
            out.push_str(&rest[..at]);
            let body_start = at + 4;
            // Find the matching close paren.
            let mut depth = 1usize;
            let mut end = None;
            for (i, c) in rest[body_start..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(body_start + i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(end) = end else {
                out.push_str(&rest[at..]);
                return out;
            };
            let body = &rest[body_start..end];
            let (name, fallback) = match body.find(',') {
                Some(c) => (body[..c].trim(), Some(body[c + 1..].trim())),
                None => (body.trim(), None),
            };
            if let Some(v) = custom.get(name).map(String::as_str).or(fallback) {
                out.push_str(v);
            }
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        out
    }
    let mut css = one_pass(css, custom);
    for _ in 0..4 {
        if !css.contains("var(") {
            break;
        }
        css = one_pass(&css, custom);
    }
    css
}

/// Parse a bare declaration list — the contents of a `style=""` attribute.
pub fn parse_declaration_list(css: &str) -> (Vec<Declaration>, Vec<Declaration>) {
    let mut parser = Parser::new(css);
    let mut declarations = Vec::new();
    let mut important_declarations = Vec::new();
    let mut decl_parser = DeclarationListParser {
        declarations: &mut declarations,
        important_declarations: &mut important_declarations,
    };

    for result in RuleBodyParser::new(&mut parser, &mut decl_parser) {
        // Ignore errors - lenient parsing
        let _ = result;
    }

    (declarations, important_declarations)
}

/// Parser for top-level stylesheet rules.
struct TopLevelRuleParser<'a> {
    rules: &'a mut Vec<CssRule>,
    font_faces: &'a mut Vec<FontFace>,
}

/// The at-rules a sheet's rules are read from.
enum AtRulePrelude {
    FontFace,
    /// `@media`, and whether its query list applies.
    Media(bool),
}

impl<'i> AtRuleParser<'i> for TopLevelRuleParser<'_> {
    type Prelude = AtRulePrelude;
    type AtRule = ();
    type Error = ();

    fn parse_prelude(
        &mut self,
        name: cssparser::CowRcStr<'i>,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<Self::Error>> {
        if name.eq_ignore_ascii_case("font-face") {
            // @font-face has no prelude, just a block
            Ok(AtRulePrelude::FontFace)
        } else if name.eq_ignore_ascii_case("media") {
            Ok(AtRulePrelude::Media(query_list_applies(input)))
        } else {
            // Skip other at-rules
            Err(ParseError::custom(()))
        }
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &cssparser::ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::AtRule, ParseError<Self::Error>> {
        match prelude {
            AtRulePrelude::FontFace => {
                if let Some(font_face) = parse_font_face_block(input) {
                    self.font_faces.push(font_face);
                }
            }
            // Rules land in source order, among those around the block.
            AtRulePrelude::Media(true) => {
                for result in StyleSheetParser::new(input, self) {
                    // Ignore errors - lenient parsing
                    let _ = result;
                }
            }
            AtRulePrelude::Media(false) => while input.next().is_ok() {},
        }
        Ok(())
    }
}

impl<'i> QualifiedRuleParser<'i> for TopLevelRuleParser<'_> {
    type Prelude = Vec<Selector<BokoSelectors>>;
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude(
        &mut self,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<Self::Error>> {
        parse_selector_list(input)
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &cssparser::ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::QualifiedRule, ParseError<Self::Error>> {
        let mut declarations = Vec::new();
        let mut important_declarations = Vec::new();
        let mut decl_parser = DeclarationListParser {
            declarations: &mut declarations,
            important_declarations: &mut important_declarations,
        };

        for result in RuleBodyParser::new(input, &mut decl_parser) {
            // Ignore errors - lenient parsing
            let _ = result;
        }

        self.rules.push(CssRule {
            selectors: prelude,
            declarations,
            important_declarations,
        });

        Ok(())
    }
}

/// Parse a comma-separated list of selectors.
fn parse_selector_list(
    parser: &mut Parser<'_>,
) -> Result<Vec<Selector<BokoSelectors>>, ParseError<()>> {
    let selectors = selectors::parser::SelectorList::parse(
        &BokoSelectors,
        parser,
        selectors::parser::ParseRelative::No,
    )
    .map_err(|_| ParseError::custom(()))?;

    Ok(selectors.slice().to_vec())
}

struct DeclarationListParser<'a> {
    declarations: &'a mut Vec<Declaration>,
    important_declarations: &'a mut Vec<Declaration>,
}

impl<'i> cssparser::AtRuleParser<'i> for DeclarationListParser<'_> {
    type Prelude = ();
    type AtRule = ();
    type Error = ();

    fn parse_prelude(
        &mut self,
        _name: cssparser::CowRcStr<'i>,
        _input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<Self::Error>> {
        Err(ParseError::custom(()))
    }

    fn parse_block(
        &mut self,
        _prelude: Self::Prelude,
        _start: &cssparser::ParserState,
        _input: &mut Parser<'i>,
    ) -> Result<Self::AtRule, ParseError<Self::Error>> {
        Err(ParseError::custom(()))
    }
}

impl<'i> cssparser::QualifiedRuleParser<'i> for DeclarationListParser<'_> {
    type Prelude = ();
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude(
        &mut self,
        _input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<Self::Error>> {
        Err(ParseError::custom(()))
    }

    fn parse_block(
        &mut self,
        _prelude: Self::Prelude,
        _start: &cssparser::ParserState,
        _input: &mut Parser<'i>,
    ) -> Result<Self::QualifiedRule, ParseError<Self::Error>> {
        Err(ParseError::custom(()))
    }
}

impl<'i> cssparser::DeclarationParser<'i> for DeclarationListParser<'_> {
    type Declaration = ();
    type Error = ();

    fn parse_value(
        &mut self,
        name: cssparser::CowRcStr<'i>,
        input: &mut Parser<'i>,
        _start: &cssparser::ParserState,
    ) -> Result<Self::Declaration, ParseError<Self::Error>> {
        let decls = Declaration::parse(&name, input);
        if !decls.is_empty() {
            let important = input.try_parse(cssparser::parse_important).is_ok();
            let target = if important {
                &mut *self.important_declarations
            } else {
                &mut *self.declarations
            };
            target.extend(decls);
        }
        Ok(())
    }
}

impl<'i> RuleBodyItemParser<'i, (), ()> for DeclarationListParser<'_> {
    fn parse_declarations(&self) -> bool {
        true
    }
    fn parse_qualified(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::WritingMode;

    /// Publishers' templates set line height, margins and borders through
    /// custom properties on `:root`; `var()` reads them, with its fallback
    /// when the property is never defined.
    #[test]
    fn var_reads_custom_properties() {
        use crate::style::properties::Length;
        let sheet = Stylesheet::parse(
            ":root { --lh-custom: 1.6em; }\n:root { --mgb-custom: 1em; }\n\
             p { line-height: var(--lh-custom); margin-bottom: var( --mgb-custom ); \
             margin-top: var(--missing, 2em); color: var(--tec, steelblue); }",
        );
        let p = sheet
            .rules
            .iter()
            .find(|r| {
                !r.declarations.is_empty()
                    && r.selectors.len() == 1
                    && Specificity::from_selector(&r.selectors[0]).elements == 1
            })
            .expect("p rule");
        let d = &p.declarations;
        let has = |f: &dyn Fn(&Declaration) -> bool| d.iter().any(f);
        assert!(
            has(
                &|x| matches!(x, Declaration::LineHeight(Length::Percent(v)) if (*v - 160.0).abs() < 1e-3)
            ),
            "{d:?}"
        );
        assert!(
            has(&|x| matches!(x, Declaration::MarginBottom(Length::Em(v)) if *v == 1.0)),
            "{d:?}"
        );
        assert!(
            has(&|x| matches!(x, Declaration::MarginTop(Length::Em(v)) if *v == 2.0)),
            "{d:?}"
        );
        assert!(
            has(
                &|x| matches!(x, Declaration::Color(c) if *c == crate::style::Color::rgb(70, 130, 180))
            ),
            "{d:?}"
        );
    }

    /// The rules of an `@media` block that applies are read in source order,
    /// nested blocks and `@font-face` included; those of one that does not,
    /// and of `@supports`, are not.
    #[test]
    fn media_blocks_that_apply_give_their_rules_in_source_order() {
        let sheet = Stylesheet::parse(
            ".a { color: red }\n\
             @media amzn-kf8 { .b { color: red } @media (min-width:100px) { .c { color: red } } \
               @font-face { font-family: F; src: url(f.otf) } @media print { .x { color: red } } }\n\
             @media amzn-mobi { .x { color: red } }\n\
             @supports (display:block) { .x { color: red } }\n\
             .d { color: red }",
        );
        let selectors: Vec<String> = sheet
            .rules
            .iter()
            .map(|r| cssparser::ToCss::to_css_string(&r.selectors[0]))
            .collect();
        assert_eq!(selectors, [".a", ".b", ".c", ".d"]);
        assert_eq!(sheet.font_faces.len(), 1);

        // Blocks nested without end are dropped, not followed off the stack.
        let deep = 50_000;
        let css = format!(
            "{}.x {{ color: red }}{} .y {{ color: red }} .z {{ color: red }}",
            "@media all {".repeat(deep),
            "}".repeat(deep),
        );
        let last = Stylesheet::parse(&css).rules.pop().expect("a rule");
        assert_eq!(cssparser::ToCss::to_css_string(&last.selectors[0]), ".z");
    }

    /// A dark-mode palette, like any block that does not apply, gives `var()`
    /// no value.
    #[test]
    fn var_reads_no_custom_property_of_a_block_that_does_not_apply() {
        let color = |css: &str| {
            let sheet = Stylesheet::parse(css);
            sheet
                .rules
                .iter()
                .rev()
                .find_map(|r| match r.declarations[..] {
                    [Declaration::Color(c)] => Some(c),
                    _ => None,
                })
        };
        let red = Some(crate::style::Color::rgb(255, 0, 0));
        assert_eq!(
            color(
                "@charset \"utf-8\"; :root { --ink: red } \
                 @media (prefers-color-scheme: dark) { :root { --ink: white } } \
                 @supports (display:grid) { :root { --ink: blue } } p { color: var(--ink) }"
            ),
            red
        );
        assert_eq!(
            color(
                ":root { --ink: blue } @media amzn-kf8 { :root { --ink: red } } \
                 p { color: var(--ink) }"
            ),
            red
        );
    }

    #[test]
    fn font_shorthand_expands_to_longhands() {
        use crate::style::properties::{FontStyle, FontVariant, FontWeight, Length};

        let find = |css: &str| -> Vec<Declaration> {
            let sheet = Stylesheet::parse(css);
            assert_eq!(sheet.rules.len(), 1, "rule should parse: {css}");
            sheet.rules[0].declarations.clone()
        };

        // Full form with prefix components and line-height
        let decls = find(r#"p { font: italic small-caps bold 24px/1.5 "Gentium", serif; }"#);
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::FontStyle(FontStyle::Italic)))
        );
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::FontVariant(FontVariant::SmallCaps)))
        );
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::FontWeight(w) if *w == FontWeight::BOLD))
        );
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::FontSize(Length::Px(v)) if *v == 24.0))
        );
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::LineHeight(Length::Em(v)) if *v == 1.5))
        );
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::FontFamily(f) if f == "Gentium, serif"))
        );

        // Minimal form: omitted components reset to their initial values
        let decls = find("p { font: 16px serif; }");
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::FontStyle(FontStyle::Normal)))
        );
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::FontWeight(w) if *w == FontWeight::NORMAL))
        );
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::LineHeight(Length::Auto)))
        );
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::FontSize(Length::Px(v)) if *v == 16.0))
        );

        // Numeric weight
        let decls = find("p { font: 700 1em serif; }");
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::FontWeight(w) if *w == FontWeight::BOLD))
        );
        assert!(
            decls
                .iter()
                .any(|d| matches!(d, Declaration::FontSize(Length::Em(v)) if *v == 1.0))
        );

        // System-font keyword is not representable — declaration dropped
        let sheet = Stylesheet::parse("p { font: menu; }");
        assert!(sheet.rules.is_empty() || sheet.rules[0].declarations.is_empty());
    }

    #[test]
    fn writing_mode_parses_with_vendor_prefixes() {
        let css = r#"
            .vrtl {
              -webkit-writing-mode: vertical-rl;
              -epub-writing-mode:   vertical-rl;
              writing-mode:         vertical-rl;
            }
        "#;
        let stylesheet = Stylesheet::parse(css);
        assert_eq!(stylesheet.rules.len(), 1, "should parse the .vrtl rule");
        let modes: Vec<WritingMode> = stylesheet.rules[0]
            .declarations
            .iter()
            .filter_map(|d| match d {
                Declaration::WritingMode(m) => Some(*m),
                _ => None,
            })
            .collect();
        assert_eq!(
            modes.len(),
            3,
            "all three forms (standard + -webkit- + -epub-) should produce \
             a WritingMode declaration, got: {:?}",
            stylesheet.rules[0].declarations
        );
        assert!(modes.iter().all(|m| *m == WritingMode::VerticalRl));
    }

    /// An unquoted `<family-name>` is a run of identifiers, not just the first
    /// one: a `@font-face` and the rule referencing it must spell the same name,
    /// or the face is never matched and its bytes ship unused.
    #[test]
    fn unquoted_multi_word_family_names_survive() {
        let sheet = Stylesheet::parse(
            r#"@font-face { font-family: Garamond Premier Pro Caption; src: url(f.otf); }"#,
        );
        assert_eq!(sheet.font_faces.len(), 1);
        assert_eq!(
            sheet.font_faces[0].font_family,
            "Garamond Premier Pro Caption"
        );

        let sheet = Stylesheet::parse(r#"p { font-family: Garamond Premier Pro Caption; }"#);
        assert!(
            sheet.rules[0].declarations.iter().any(
                |d| matches!(d, Declaration::FontFamily(f) if f == "Garamond Premier Pro Caption")
            ),
            "property side keeps every identifier: {:?}",
            sheet.rules[0].declarations
        );
    }

    /// A quoted name stays verbatim; a comma separates alternatives.
    #[test]
    fn family_list_separates_on_commas_only() {
        let sheet = Stylesheet::parse(
            r#"p { font-family: "Toppan Bunkyu", Hiragino Mincho ProN, serif; }"#,
        );
        let family = sheet.rules[0]
            .declarations
            .iter()
            .find_map(|d| match d {
                Declaration::FontFamily(f) => Some(f.clone()),
                _ => None,
            })
            .expect("font-family parses");
        assert_eq!(family, "Toppan Bunkyu, Hiragino Mincho ProN, serif");
    }
}
