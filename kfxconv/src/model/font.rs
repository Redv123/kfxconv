//! Font face definitions for @font-face rules.

use crate::style::{FontStyle, FontWeight, ToCss};

/// A parsed @font-face rule.
///
/// Maps a font family name to a font resource file with specific weight and style.
#[derive(Debug, Clone, PartialEq)]
pub struct FontFace {
    /// The font family name (e.g., "Ubuntu", "UbuntuMono").
    pub font_family: String,
    /// The font weight (normal, bold, or numeric 100-900).
    pub font_weight: FontWeight,
    /// The font style (normal, italic, oblique).
    pub font_style: FontStyle,
    /// The `font-stretch` keyword, `None` for `normal`.
    pub font_stretch: Option<String>,
    /// The source path to the font file (relative to the EPUB root).
    pub src: String,
}

impl FontFace {
    /// Create a new font face definition.
    pub fn new(
        font_family: impl Into<String>,
        font_weight: FontWeight,
        font_style: FontStyle,
        src: impl Into<String>,
    ) -> Self {
        Self {
            font_family: font_family.into(),
            font_weight,
            font_style,
            font_stretch: None,
            src: src.into(),
        }
    }

    /// The `@font-face` rule, its `src` as it stands.
    pub fn to_css(&self) -> String {
        let quoted = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
        let mut css = format!(
            "@font-face {{ font-family: {}; font-weight: {}; font-style: {}; ",
            quoted(&self.font_family),
            self.font_weight.to_css_string(),
            self.font_style.to_css_string(),
        );
        if let Some(stretch) = &self.font_stretch {
            css.push_str(&format!("font-stretch: {stretch}; "));
        }
        css.push_str(&format!("src: url({}) }}\n", quoted(&self.src)));
        css
    }
}
