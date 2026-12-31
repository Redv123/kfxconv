//! Core style types: ComputedStyle and StyleId.

use super::properties::*;

/// Unique identifier for a style in the StylePool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct StyleId(pub u32);

impl StyleId {
    /// The default style (always 0).
    pub const DEFAULT: StyleId = StyleId(0);
}

/// Computed style for a node (all properties resolved).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ComputedStyle {
    // Font properties
    pub font_family: Option<String>,
    /// Computed font size: absolute `Px` from the cascade, `Auto` where no
    /// declaration applied. A style built outside the cascade may hold a
    /// relative unit.
    pub font_size: Length,
    pub font_weight: FontWeight,
    pub font_style: FontStyle,

    // Colors
    pub color: Option<Color>,
    pub background_color: Option<Color>,

    // `background_image` holds an archive-relative asset path in the same
    // string space as `Semantics::src`.
    pub background_image: Option<String>,
    pub background_repeat: BackgroundRepeat,
    pub background_size: BackgroundSize,
    /// Background origin offsets. `Auto` means the source declared none;
    /// CSS's initial `0% 0%` applies.
    pub background_position_x: Length,
    pub background_position_y: Length,

    // Text
    pub text_align: TextAlign,
    pub text_align_last: TextAlignLast,
    pub text_indent: Length,
    pub line_height: Length,
    pub text_decoration_underline: bool,
    pub text_decoration_line_through: bool,

    // Box model
    pub display: Display,
    /// Margins start at CSS's initial `Px(0)`; `Length::Auto` is an authored
    /// `auto` (see the `Default` impl).
    pub margin_top: Length,
    pub margin_bottom: Length,
    pub margin_left: Length,
    pub margin_right: Length,
    pub padding_top: Length,
    pub padding_bottom: Length,
    pub padding_left: Length,
    pub padding_right: Length,

    // Vertical alignment for inline and table-cell elements
    pub vertical_align: VerticalAlign,

    // Writing mode (block-flow direction). Inherited per CSS spec.
    pub writing_mode: WritingMode,
    // Base direction of the text. Inherited.
    pub direction: Direction,
    /// Whether a `dir` attribute sets the element apart from the text around it.
    pub bidi_isolate: bool,
    // Glyph orientation within a vertical line. Inherited.
    pub text_orientation: TextOrientation,
    // Japanese kinsoku line-breaking strictness. Inherited.
    pub line_break: LineBreak,
    // Tate-chu-yoko: combine a run of characters into one upright cell. Inherited.
    pub text_combine_upright: TextCombineUpright,

    // Text emphasis marks (圏点). Inherited per CSS spec.
    pub text_emphasis_style: TextEmphasisStyle,
    pub text_emphasis_color: Option<Color>,
    pub text_emphasis_position: TextEmphasisPosition,

    /// Empty for `none`. Inherited.
    pub text_shadow: Vec<Shadow>,

    // List properties
    pub list_style_type: ListStyleType,

    // Font variant
    pub font_variant: FontVariant,

    // Text spacing
    pub letter_spacing: Length,
    pub word_spacing: Length,

    // Text transform
    pub text_transform: TextTransform,

    // Hyphenation
    pub hyphens: Hyphens,

    // White-space handling
    pub white_space: WhiteSpace,

    // Text decoration extensions
    pub underline_style: DecorationStyle,
    pub overline: bool,
    pub underline_color: Option<Color>,

    // Layout properties
    pub width: Length,
    pub height: Length,
    pub max_width: Length,
    pub min_height: Length,
    pub float: Float,
    /// Where the box, or a picture it holds, is placed.
    pub box_align: BoxAlign,

    // Page break properties
    pub break_before: BreakValue,
    pub break_after: BreakValue,
    pub break_inside: BreakValue,

    // Border properties (4 sides)
    pub border_style_top: BorderStyle,
    pub border_style_right: BorderStyle,
    pub border_style_bottom: BorderStyle,
    pub border_style_left: BorderStyle,
    pub border_width_top: Length,
    pub border_width_right: Length,
    pub border_width_bottom: Length,
    pub border_width_left: Length,
    pub border_color_top: Option<Color>,
    pub border_color_right: Option<Color>,
    pub border_color_bottom: Option<Color>,
    pub border_color_left: Option<Color>,
    // Border radius (corners)
    pub border_radius_top_left: Length,
    pub border_radius_top_right: Length,
    pub border_radius_bottom_left: Length,
    pub border_radius_bottom_right: Length,
    /// Empty for `none`.
    pub box_shadow: Vec<Shadow>,

    // List properties
    pub list_style_position: ListStylePosition,

    // Amazon properties
    pub language: Option<String>,
    pub visibility: Visibility,
    pub box_sizing: BoxSizing,

    // Additional layout properties
    pub max_height: Length,
    pub min_width: Length,
    pub clear: Clear,

    // Pagination control
    pub orphans: u32,
    pub widows: u32,

    // Text wrapping
    pub word_break: WordBreak,
    pub overflow_wrap: OverflowWrap,

    // Table properties
    pub border_collapse: BorderCollapse,
    pub border_spacing: Length,
}

impl Default for ComputedStyle {
    /// Every field at its type's `Default` except the margins, which take CSS's
    /// initial `0`: `Length::Auto` on a margin means the author wrote
    /// `margin: auto`, never "unset". Conflating the two centred every
    /// width-constrained block whose side margins were simply never stated.
    fn default() -> Self {
        Self {
            font_family: Default::default(),
            font_size: Default::default(),
            font_weight: Default::default(),
            font_style: Default::default(),
            color: Default::default(),
            background_color: Default::default(),
            background_image: Default::default(),
            background_repeat: Default::default(),
            background_size: Default::default(),
            background_position_x: Default::default(),
            background_position_y: Default::default(),
            text_align: Default::default(),
            text_align_last: Default::default(),
            text_indent: Default::default(),
            line_height: Default::default(),
            text_decoration_underline: Default::default(),
            text_decoration_line_through: Default::default(),
            display: Default::default(),
            margin_top: Length::Px(0.0),
            margin_bottom: Length::Px(0.0),
            margin_left: Length::Px(0.0),
            margin_right: Length::Px(0.0),
            padding_top: Default::default(),
            padding_bottom: Default::default(),
            padding_left: Default::default(),
            padding_right: Default::default(),
            vertical_align: Default::default(),
            writing_mode: Default::default(),
            direction: Default::default(),
            bidi_isolate: Default::default(),
            text_orientation: Default::default(),
            line_break: Default::default(),
            text_combine_upright: Default::default(),
            text_emphasis_style: Default::default(),
            text_emphasis_color: Default::default(),
            text_emphasis_position: Default::default(),
            text_shadow: Default::default(),
            list_style_type: Default::default(),
            font_variant: Default::default(),
            letter_spacing: Default::default(),
            word_spacing: Default::default(),
            text_transform: Default::default(),
            hyphens: Default::default(),
            white_space: Default::default(),
            underline_style: Default::default(),
            overline: Default::default(),
            underline_color: Default::default(),
            width: Default::default(),
            height: Default::default(),
            max_width: Default::default(),
            min_height: Default::default(),
            float: Default::default(),
            box_align: Default::default(),
            break_before: Default::default(),
            break_after: Default::default(),
            break_inside: Default::default(),
            border_style_top: Default::default(),
            border_style_right: Default::default(),
            border_style_bottom: Default::default(),
            border_style_left: Default::default(),
            border_width_top: Default::default(),
            border_width_right: Default::default(),
            border_width_bottom: Default::default(),
            border_width_left: Default::default(),
            border_color_top: Default::default(),
            border_color_right: Default::default(),
            border_color_bottom: Default::default(),
            border_color_left: Default::default(),
            border_radius_top_left: Default::default(),
            border_radius_top_right: Default::default(),
            border_radius_bottom_left: Default::default(),
            border_radius_bottom_right: Default::default(),
            box_shadow: Default::default(),
            list_style_position: Default::default(),
            language: Default::default(),
            visibility: Default::default(),
            box_sizing: Default::default(),
            max_height: Default::default(),
            min_width: Default::default(),
            clear: Default::default(),
            orphans: Default::default(),
            widows: Default::default(),
            word_break: Default::default(),
            overflow_wrap: Default::default(),
            border_collapse: Default::default(),
            border_spacing: Default::default(),
        }
    }
}

impl ComputedStyle {
    /// Check if this style differs from the default (has any non-default properties).
    pub fn is_default(&self) -> bool {
        *self == ComputedStyle::default()
    }

    /// Whether an inline box of this style has an edge to draw or space: a
    /// border, a shadow, padding or a side margin.
    pub(crate) fn has_inline_edge(&self) -> bool {
        let spaced = |length: Length| match length {
            Length::Auto => false,
            Length::Px(v)
            | Length::Pt(v)
            | Length::Em(v)
            | Length::Rem(v)
            | Length::Percent(v)
            | Length::Viewport(v, _) => v != 0.0,
        };
        [
            (self.border_style_top, self.border_width_top),
            (self.border_style_right, self.border_width_right),
            (self.border_style_bottom, self.border_width_bottom),
            (self.border_style_left, self.border_width_left),
        ]
        .iter()
        .any(|(style, width)| style.draws() && (*width == Length::Auto || spaced(*width)))
            || !self.box_shadow.is_empty()
            || [
                self.padding_top,
                self.padding_right,
                self.padding_bottom,
                self.padding_left,
                self.margin_left,
                self.margin_right,
            ]
            .into_iter()
            .any(spaced)
    }

    /// Take the background, and each side of the edge, this style leaves
    /// unstated from `outer`, the style of an inline box around it.
    pub(crate) fn take_inline_box(&mut self, outer: &ComputedStyle) {
        self.background_color = self.background_color.or(outer.background_color);
        if self.box_shadow.is_empty() {
            self.box_shadow.clone_from(&outer.box_shadow);
        }
        macro_rules! side {
            ($($style:ident, $width:ident, $color:ident;)+) => {$(
                if !self.$style.draws() {
                    self.$style = outer.$style;
                    self.$width = outer.$width;
                    self.$color = outer.$color;
                }
            )+};
        }
        side! {
            border_style_top, border_width_top, border_color_top;
            border_style_right, border_width_right, border_color_right;
            border_style_bottom, border_width_bottom, border_color_bottom;
            border_style_left, border_width_left, border_color_left;
        }
        macro_rules! length {
            ($($field:ident)+) => {$(
                if self.$field == Length::Auto {
                    self.$field = outer.$field;
                }
            )+};
        }
        length! {
            padding_top padding_right padding_bottom padding_left
            margin_left margin_right
            border_radius_top_left border_radius_top_right
            border_radius_bottom_left border_radius_bottom_right
        }
    }

    // --- Modifier checks for exporters ---

    /// Check if the style is bold (font-weight >= 700).
    #[inline]
    pub fn is_bold(&self) -> bool {
        self.font_weight.0 >= 700
    }

    /// Check if the style is italic.
    #[inline]
    pub fn is_italic(&self) -> bool {
        matches!(self.font_style, FontStyle::Italic | FontStyle::Oblique)
    }

    /// Check if the style has underline decoration.
    #[inline]
    pub fn is_underline(&self) -> bool {
        self.text_decoration_underline
    }

    /// Check if the style has strikethrough decoration.
    #[inline]
    pub fn is_strikethrough(&self) -> bool {
        self.text_decoration_line_through
    }

    /// Check if the style is superscript.
    #[inline]
    pub fn is_superscript(&self) -> bool {
        self.vertical_align == VerticalAlign::Super
    }

    /// Check if the style is subscript.
    #[inline]
    pub fn is_subscript(&self) -> bool {
        self.vertical_align == VerticalAlign::Sub
    }

    /// Check if the style uses a monospace font.
    pub fn is_monospace(&self) -> bool {
        self.font_family
            .as_ref()
            .map(|f| {
                let lower = f.to_lowercase();
                lower.contains("mono")
                    || lower.contains("courier")
                    || lower.contains("consolas")
                    || lower.contains("menlo")
            })
            .unwrap_or(false)
    }

    /// Check if the list style is ordered (numbered).
    pub fn is_ordered_list(&self) -> bool {
        self.list_style_type.is_ordered()
    }

    /// Check if the style uses small-caps font variant.
    #[inline]
    pub fn is_small_caps(&self) -> bool {
        matches!(self.font_variant, FontVariant::SmallCaps)
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::style::ToCss;

    #[test]
    fn test_color_to_css_opaque() {
        assert_eq!(Color::BLACK.to_css_string(), "#000000");
        assert_eq!(Color::WHITE.to_css_string(), "#ffffff");
        assert_eq!(Color::rgb(255, 0, 0).to_css_string(), "#ff0000");
        assert_eq!(Color::rgb(0, 128, 255).to_css_string(), "#0080ff");
    }

    #[test]
    fn test_color_to_css_transparent() {
        assert_eq!(Color::TRANSPARENT.to_css_string(), "transparent");
    }

    #[test]
    fn test_color_to_css_alpha() {
        let color = Color::rgba(255, 0, 0, 128);
        let css = color.to_css_string();
        assert!(css.starts_with("rgba(255,0,0,"));
        assert!(css.contains("0.50")); // ~128/255
    }

    #[test]
    fn test_length_to_css() {
        assert_eq!(Length::Auto.to_css_string(), "auto");
        assert_eq!(Length::Px(0.0).to_css_string(), "0");
        assert_eq!(Length::Px(16.0).to_css_string(), "16px");
        assert_eq!(Length::Em(1.5).to_css_string(), "1.5em");
        assert_eq!(Length::Rem(2.0).to_css_string(), "2rem");
        assert_eq!(Length::Percent(50.0).to_css_string(), "50%");
    }

    #[test]
    fn test_font_weight_to_css() {
        assert_eq!(FontWeight::NORMAL.to_css_string(), "normal");
        assert_eq!(FontWeight::BOLD.to_css_string(), "bold");
        assert_eq!(FontWeight(300).to_css_string(), "300");
        assert_eq!(FontWeight(600).to_css_string(), "600");
    }

    #[test]
    fn test_font_style_to_css() {
        assert_eq!(FontStyle::Normal.to_css_string(), "normal");
        assert_eq!(FontStyle::Italic.to_css_string(), "italic");
        assert_eq!(FontStyle::Oblique.to_css_string(), "oblique");
    }

    #[test]
    fn test_text_align_to_css() {
        assert_eq!(TextAlign::Left.to_css_string(), "left");
        assert_eq!(TextAlign::Center.to_css_string(), "center");
        assert_eq!(TextAlign::Justify.to_css_string(), "justify");
    }

    #[test]
    fn test_display_to_css() {
        assert_eq!(Display::Block.to_css_string(), "block");
        assert_eq!(Display::Inline.to_css_string(), "inline");
        assert_eq!(Display::None.to_css_string(), "none");
    }

    #[test]
    fn test_computed_style_to_css_default() {
        let style = ComputedStyle::default();
        // Default style should produce empty CSS (no non-default properties)
        assert_eq!(style.to_css_string(), "");
    }

    #[test]
    fn test_computed_style_to_css_bold() {
        let mut style = ComputedStyle::default();
        style.font_weight = FontWeight::BOLD;
        let css = style.to_css_string();
        assert!(css.contains("font-weight: bold;"));
    }

    #[test]
    fn test_computed_style_to_css_multiple() {
        let mut style = ComputedStyle::default();
        style.font_weight = FontWeight::BOLD;
        style.font_style = FontStyle::Italic;
        style.color = Some(Color::rgb(255, 0, 0));
        style.text_align = TextAlign::Center;

        let css = style.to_css_string();
        assert!(css.contains("font-weight: bold;"));
        assert!(css.contains("font-style: italic;"));
        assert!(css.contains("color: #ff0000;"));
        assert!(css.contains("text-align: center;"));
    }

    #[test]
    fn test_computed_style_to_css_decorations() {
        let mut style = ComputedStyle::default();
        style.text_decoration_underline = true;
        style.text_decoration_line_through = true;

        let css = style.to_css_string();
        assert!(css.contains("text-decoration: underline line-through;"));
    }
}
