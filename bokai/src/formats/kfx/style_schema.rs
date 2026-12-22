//! Declarative style schema for KFX export: one rule per IR style property,
//! mapping it to a KFX Ion field.

use std::collections::BTreeMap;

use crate::formats::kfx::ion::IonValue;
use crate::formats::kfx::symbols::KfxSymbol;
use crate::style::{self as ir_style, ToCss};

/// Default base font size in pixels, converting CSS `em`, `rem` and `%` to
/// absolute values.
pub const DEFAULT_BASE_FONT_SIZE: f64 = ir_style::ROOT_FONT_SIZE_PX as f64;

/// KFX points per CSS pixel: `72 / 160`, both directions.
pub const KFX_PT_PER_CSS_PX: f64 = 72.0 / 160.0;

/// Defines how a raw value from IR is converted into a KFX-native Ion Value.
#[derive(Debug, Clone)]
pub enum ValueTransform {
    /// Pass-through: value is identical in both formats.
    Identity,

    /// Dictionary lookup: maps specific strings to KFX values.
    /// Example: "bold" -> Symbol(fontWeight_bold)
    Map(Vec<(String, KfxValue)>),

    /// Color parsing: CSS color -> KFX integer or struct.
    ParseColor { output_format: ColorFormat },

    /// Absolute CSS lengths normalized to `rem` against the 16px root
    /// default; `em`, `rem` and `%` pass through. `24px` → `{1.5, rem}`.
    FontSize,

    /// Wrap integer in a struct with a single field.
    WrapInStruct {
        /// Field name symbol (e.g., First or Last)
        field: KfxSymbol,
        /// Smallest value emitted
        min_value: Option<i64>,
    },

    /// Preserve the original CSS unit as a KFX dimensioned value.
    PreserveUnit,
}

/// KFX value representation for transforms.
#[derive(Debug, Clone, PartialEq)]
pub enum KfxValue {
    Symbol(KfxSymbol),
    SymbolId(u64),
    Integer(i64),
    Float(f64),
    String(String),
    Bool(bool),
    Null,
    /// Dimensioned value: { value: N, unit: Symbol }
    Dimensioned {
        value: f64,
        unit: KfxSymbol,
    },
    /// Single-field struct: { field: value }
    StructField {
        field: KfxSymbol,
        value: i64,
    },
}

impl KfxValue {
    /// Convert to IonValue for serialization.
    pub fn to_ion(&self) -> IonValue {
        match self {
            KfxValue::Symbol(sym) => IonValue::Symbol(*sym as u64),
            KfxValue::SymbolId(id) => IonValue::Symbol(*id),
            KfxValue::Integer(n) => IonValue::Int(*n),
            KfxValue::Float(f) => IonValue::Float(*f),
            KfxValue::String(s) => IonValue::String(s.clone()),
            KfxValue::Bool(b) => IonValue::Bool(*b),
            KfxValue::Null => IonValue::Null,
            KfxValue::Dimensioned { value, unit } => IonValue::Struct(vec![
                (
                    KfxSymbol::Value as u64,
                    IonValue::Decimal(value.to_string()),
                ),
                (KfxSymbol::Unit as u64, IonValue::Symbol(*unit as u64)),
            ]),
            KfxValue::StructField { field, value } => {
                IonValue::Struct(vec![(*field as u64, IonValue::Int(*value))])
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColorFormat {
    /// Pack as 0xRRGGBB integer
    PackedInt,
    /// Struct with r, g, b fields
    RgbStruct,
}

/// Defines where a style property can be applied in KFX.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StyleContext {
    /// Can apply to text spans (color, bold, italic)
    InlineSafe,
    /// Requires a structural container (margins, alignment)
    BlockOnly,
    /// Can apply anywhere
    Any,
}

/// Identifies which IR struct field a property comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IrField {
    FontWeight,
    FontStyle,
    FontSize,
    FontVariant,
    TextAlign,
    TextIndent,
    LineHeight,
    MarginTop,
    MarginBottom,
    MarginLeft,
    MarginRight,
    PaddingTop,
    PaddingBottom,
    PaddingLeft,
    PaddingRight,
    Color,
    BackgroundColor,
    /// How a background image tiles.
    BackgroundRepeat,
    BackgroundPositionX,
    BackgroundPositionY,
    BackgroundSizeX,
    BackgroundSizeY,
    VerticalAlign,
    CellVerticalAlign,
    TextDecorationUnderline,
    TextDecorationStrikethrough,
    LetterSpacing,
    WordSpacing,
    TextTransform,
    Hyphens,
    WhiteSpace,
    UnderlineStyle,
    Overline,
    UnderlineColor,
    Width,
    Height,
    MaxWidth,
    MinHeight,
    Float,
    /// Derived from margin-left: auto + margin-right: auto
    BoxAlign,
    BreakBefore,
    BreakAfter,
    BreakInside,
    BorderStyleTop,
    BorderStyleRight,
    BorderStyleBottom,
    BorderStyleLeft,
    BorderWidthTop,
    BorderWidthRight,
    BorderWidthBottom,
    BorderWidthLeft,
    BorderColorTop,
    BorderColorRight,
    BorderColorBottom,
    BorderColorLeft,
    BorderRadiusTopLeft,
    BorderRadiusTopRight,
    BorderRadiusBottomLeft,
    BorderRadiusBottomRight,
    ListStylePosition,
    ListStyleType,
    FontFamily,
    Language,
    Visibility,
    /// Maps CSS box-sizing to KFX sizing_bounds
    SizingBounds,
    Clear,
    MinWidth,
    MaxHeight,
    Orphans,
    Widows,
    WordBreak,
    BorderCollapse,
    BorderSpacing,
    WritingMode,
    LineBreak,
    TextEmphasisStyle,
    TextEmphasisColor,
    TextCombineUpright,
    TextOrientation,
    TextAlignLast,
}

/// Declarative definition for how a style property maps from IR to KFX.
#[derive(Debug, Clone)]
pub struct StylePropertyRule {
    /// The key in IR (e.g., "font-weight", "margin-top")
    pub ir_key: &'static str,

    /// Which IR struct field this maps from (for bidirectional schema)
    pub ir_field: Option<IrField>,

    /// The KFX symbol for this property
    pub kfx_symbol: KfxSymbol,

    /// How to convert the raw value
    pub transform: ValueTransform,

    /// Where this property can be applied
    pub context: StyleContext,
}

/// The master schema for style property mappings.
pub struct StyleSchema {
    /// IR key → rules, several per key. The order feeds last-write-wins
    /// property application and the emitted field order of every style struct.
    rules: BTreeMap<&'static str, Vec<StylePropertyRule>>,
}

impl Default for StyleSchema {
    fn default() -> Self {
        Self::new()
    }
}

impl StyleSchema {
    /// Create an empty schema.
    pub fn new() -> Self {
        Self {
            rules: BTreeMap::new(),
        }
    }

    /// Register a property rule.
    pub fn register(&mut self, rule: StylePropertyRule) {
        self.rules.entry(rule.ir_key).or_default().push(rule);
    }

    /// Look up rules by IR key.
    pub fn get(&self, ir_key: &str) -> Option<&[StylePropertyRule]> {
        self.rules.get(ir_key).map(|v| v.as_slice())
    }

    /// Look up the first rule by IR key (convenience for single-rule properties).
    #[cfg(test)]
    pub fn get_first(&self, ir_key: &str) -> Option<&StylePropertyRule> {
        self.rules.get(ir_key).and_then(|v| v.first())
    }

    /// Every rule flattened, in `ir_key` order.
    pub fn rules(&self) -> impl Iterator<Item = &StylePropertyRule> {
        self.rules.values().flatten()
    }

    /// The rules carrying an IR field mapping, in `ir_key` order.
    pub fn ir_mapped_rules(&self) -> impl Iterator<Item = &StylePropertyRule> {
        self.rules
            .values()
            .flatten()
            .filter(|r| r.ir_field.is_some())
    }

    /// Get the standard KFX style schema (cached).
    pub fn standard() -> &'static Self {
        use std::sync::LazyLock;
        static STANDARD: LazyLock<StyleSchema> = LazyLock::new(StyleSchema::build_standard);
        &STANDARD
    }

    /// Build the standard KFX style schema.
    fn build_standard() -> Self {
        let mut schema = Self::new();

        schema.register(StylePropertyRule {
            ir_key: "font-weight",
            ir_field: Some(IrField::FontWeight),
            kfx_symbol: KfxSymbol::FontWeight,
            transform: ValueTransform::Map(vec![
                ("bold".into(), KfxValue::Symbol(KfxSymbol::Bold)),
                ("normal".into(), KfxValue::Symbol(KfxSymbol::Normal)),
                ("100".into(), KfxValue::Symbol(KfxSymbol::Thin)),
                ("200".into(), KfxValue::Symbol(KfxSymbol::UltraLight)),
                ("300".into(), KfxValue::Symbol(KfxSymbol::Light)),
                ("400".into(), KfxValue::Symbol(KfxSymbol::Normal)),
                ("500".into(), KfxValue::Symbol(KfxSymbol::Medium)),
                ("600".into(), KfxValue::Symbol(KfxSymbol::SemiBold)),
                ("700".into(), KfxValue::Symbol(KfxSymbol::Bold)),
                ("800".into(), KfxValue::Symbol(KfxSymbol::UltraBold)),
                ("900".into(), KfxValue::Symbol(KfxSymbol::Heavy)),
                // Behind the weights: a symbol reads back as its first entry.
                ("lighter".into(), KfxValue::Symbol(KfxSymbol::Light)),
                ("bolder".into(), KfxValue::Symbol(KfxSymbol::Bold)),
            ]),
            context: StyleContext::InlineSafe,
        });

        schema.register(StylePropertyRule {
            ir_key: "font-style",
            ir_field: Some(IrField::FontStyle),
            kfx_symbol: KfxSymbol::FontStyle,
            transform: ValueTransform::Map(vec![
                ("italic".into(), KfxValue::Symbol(KfxSymbol::Italic)),
                ("oblique".into(), KfxValue::Symbol(KfxSymbol::Oblique)),
                ("normal".into(), KfxValue::Symbol(KfxSymbol::Normal)),
            ]),
            context: StyleContext::InlineSafe,
        });

        schema.register(StylePropertyRule {
            ir_key: "font-size",
            ir_field: Some(IrField::FontSize),
            kfx_symbol: KfxSymbol::FontSize,
            transform: ValueTransform::FontSize,
            context: StyleContext::Any,
        });

        // font-variant: small-caps -> glyph_transform: small_caps
        schema.register(StylePropertyRule {
            ir_key: "font-variant",
            ir_field: Some(IrField::FontVariant),
            kfx_symbol: KfxSymbol::GlyphTransform,
            transform: ValueTransform::Map(vec![
                ("small-caps".into(), KfxValue::Symbol(KfxSymbol::SmallCaps)),
                ("normal".into(), KfxValue::Symbol(KfxSymbol::Normal)),
            ]),
            context: StyleContext::InlineSafe,
        });

        schema.register(StylePropertyRule {
            ir_key: "text-align",
            ir_field: Some(IrField::TextAlign),
            kfx_symbol: KfxSymbol::TextAlignment,
            transform: ValueTransform::Map(vec![
                ("left".into(), KfxValue::Symbol(KfxSymbol::Left)),
                ("center".into(), KfxValue::Symbol(KfxSymbol::Center)),
                ("right".into(), KfxValue::Symbol(KfxSymbol::Right)),
                ("justify".into(), KfxValue::Symbol(KfxSymbol::Justify)),
                ("start".into(), KfxValue::Symbol(KfxSymbol::Start)),
                ("end".into(), KfxValue::Symbol(KfxSymbol::End)),
            ]),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "text-indent",
            ir_field: Some(IrField::TextIndent),
            kfx_symbol: KfxSymbol::TextIndent,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "line-height",
            ir_field: Some(IrField::LineHeight),
            kfx_symbol: KfxSymbol::LineHeight,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        // text-decoration: underline -> underline: solid
        schema.register(StylePropertyRule {
            ir_key: "text-decoration",
            ir_field: Some(IrField::TextDecorationUnderline),
            kfx_symbol: KfxSymbol::Underline,
            transform: ValueTransform::Map(vec![
                ("underline".into(), KfxValue::Symbol(KfxSymbol::Solid)),
                ("true".into(), KfxValue::Symbol(KfxSymbol::Solid)),
                ("false".into(), KfxValue::Symbol(KfxSymbol::None)),
                ("none".into(), KfxValue::Symbol(KfxSymbol::None)),
            ]),
            context: StyleContext::InlineSafe,
        });

        // text-decoration: line-through -> strikethrough: solid
        schema.register(StylePropertyRule {
            ir_key: "text-decoration-strikethrough",
            ir_field: Some(IrField::TextDecorationStrikethrough),
            kfx_symbol: KfxSymbol::Strikethrough,
            transform: ValueTransform::Map(vec![
                ("line-through".into(), KfxValue::Symbol(KfxSymbol::Solid)),
                ("true".into(), KfxValue::Symbol(KfxSymbol::Solid)),
                ("false".into(), KfxValue::Symbol(KfxSymbol::None)),
                ("none".into(), KfxValue::Symbol(KfxSymbol::None)),
            ]),
            context: StyleContext::InlineSafe,
        });

        // `PreserveUnit` keeps each margin's CSS unit.

        schema.register(StylePropertyRule {
            ir_key: "margin-top",
            ir_field: Some(IrField::MarginTop),
            kfx_symbol: KfxSymbol::MarginTop,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "margin-bottom",
            ir_field: Some(IrField::MarginBottom),
            kfx_symbol: KfxSymbol::MarginBottom,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "margin-left",
            ir_field: Some(IrField::MarginLeft),
            kfx_symbol: KfxSymbol::MarginLeft,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "margin-right",
            ir_field: Some(IrField::MarginRight),
            kfx_symbol: KfxSymbol::MarginRight,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "padding-top",
            ir_field: Some(IrField::PaddingTop),
            kfx_symbol: KfxSymbol::PaddingTop,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "padding-bottom",
            ir_field: Some(IrField::PaddingBottom),
            kfx_symbol: KfxSymbol::PaddingBottom,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "padding-left",
            ir_field: Some(IrField::PaddingLeft),
            kfx_symbol: KfxSymbol::PaddingLeft,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "padding-right",
            ir_field: Some(IrField::PaddingRight),
            kfx_symbol: KfxSymbol::PaddingRight,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "color",
            ir_field: Some(IrField::Color),
            kfx_symbol: KfxSymbol::TextColor,
            transform: ValueTransform::ParseColor {
                output_format: ColorFormat::PackedInt,
            },
            context: StyleContext::InlineSafe,
        });

        // text_background_color: for inline text spans
        schema.register(StylePropertyRule {
            ir_key: "background-color",
            ir_field: Some(IrField::BackgroundColor),
            kfx_symbol: KfxSymbol::TextBackgroundColor,
            transform: ValueTransform::ParseColor {
                output_format: ColorFormat::PackedInt,
            },
            context: StyleContext::InlineSafe,
        });

        // fill_color: for block container backgrounds
        schema.register(StylePropertyRule {
            ir_key: "background-color",
            ir_field: None,
            kfx_symbol: KfxSymbol::FillColor,
            transform: ValueTransform::ParseColor {
                output_format: ColorFormat::PackedInt,
            },
            context: StyleContext::BlockOnly,
        });

        // The three rules below place the `background_image` resource.

        // An absent `background_repeat` tiles both axes, CSS's initial value;
        // `space` and `round` map to that default.
        schema.register(StylePropertyRule {
            ir_key: "background-repeat",
            ir_field: Some(IrField::BackgroundRepeat),
            kfx_symbol: KfxSymbol::BackgroundRepeat,
            transform: ValueTransform::Map(vec![
                ("no-repeat".into(), KfxValue::Symbol(KfxSymbol::NoRepeat)),
                ("repeat-x".into(), KfxValue::Symbol(KfxSymbol::RepeatX)),
                ("repeat-y".into(), KfxValue::Symbol(KfxSymbol::RepeatY)),
            ]),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "background-position-x",
            ir_field: Some(IrField::BackgroundPositionX),
            kfx_symbol: KfxSymbol::BackgroundPositionx,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "background-position-y",
            ir_field: Some(IrField::BackgroundPositionY),
            kfx_symbol: KfxSymbol::BackgroundPositiony,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "background-size-x",
            ir_field: Some(IrField::BackgroundSizeX),
            kfx_symbol: KfxSymbol::BackgroundSizex,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "background-size-y",
            ir_field: Some(IrField::BackgroundSizeY),
            kfx_symbol: KfxSymbol::BackgroundSizey,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        // vertical-align → baseline_style, an inline box's place on its line.
        schema.register(StylePropertyRule {
            ir_key: "vertical-align",
            ir_field: Some(IrField::VerticalAlign),
            kfx_symbol: KfxSymbol::BaselineStyle,
            transform: ValueTransform::Map(vec![
                ("super".into(), KfxValue::Symbol(KfxSymbol::Superscript)),
                ("sub".into(), KfxValue::Symbol(KfxSymbol::Subscript)),
                ("middle".into(), KfxValue::Symbol(KfxSymbol::Center)),
                ("top".into(), KfxValue::Symbol(KfxSymbol::Top)),
                ("bottom".into(), KfxValue::Symbol(KfxSymbol::Bottom)),
                ("text-top".into(), KfxValue::Symbol(KfxSymbol::TextTop)),
                (
                    "text-bottom".into(),
                    KfxValue::Symbol(KfxSymbol::TextBottom),
                ),
                ("baseline".into(), KfxValue::Symbol(KfxSymbol::TextBaseline)),
            ]),
            context: StyleContext::InlineSafe,
        });

        // A table cell's vertical-align → yj.vertical_align, the cell
        // content's place in the row.
        schema.register(StylePropertyRule {
            ir_key: "yj-vertical-align",
            ir_field: Some(IrField::CellVerticalAlign),
            kfx_symbol: KfxSymbol::YjVerticalAlign,
            transform: ValueTransform::Map(vec![
                ("top".into(), KfxValue::Symbol(KfxSymbol::Top)),
                ("middle".into(), KfxValue::Symbol(KfxSymbol::Center)),
                ("bottom".into(), KfxValue::Symbol(KfxSymbol::Bottom)),
            ]),
            context: StyleContext::BlockOnly,
        });

        // CSS writing-mode → KFX writing_mode symbol, a block-level property
        // on the document or container.
        schema.register(StylePropertyRule {
            ir_key: "writing-mode",
            ir_field: Some(IrField::WritingMode),
            kfx_symbol: KfxSymbol::WritingMode,
            transform: ValueTransform::Map(vec![
                (
                    "horizontal-tb".into(),
                    KfxValue::Symbol(KfxSymbol::HorizontalTb),
                ),
                (
                    "vertical-rl".into(),
                    KfxValue::Symbol(KfxSymbol::VerticalRl),
                ),
                (
                    "vertical-lr".into(),
                    KfxValue::Symbol(KfxSymbol::VerticalLr),
                ),
            ]),
            context: StyleContext::BlockOnly,
        });

        // CSS line-break → KFX line_break ($780) kinsoku strictness.
        schema.register(StylePropertyRule {
            ir_key: "line-break",
            ir_field: Some(IrField::LineBreak),
            kfx_symbol: KfxSymbol::LineBreak,
            transform: ValueTransform::Map(vec![
                ("auto".into(), KfxValue::Symbol(KfxSymbol::Auto)),
                ("normal".into(), KfxValue::Symbol(KfxSymbol::Normal)),
                ("strict".into(), KfxValue::Symbol(KfxSymbol::Strict)),
                ("loose".into(), KfxValue::Symbol(KfxSymbol::Loose)),
            ]),
            context: StyleContext::InlineSafe,
        });

        // CSS text-emphasis-style → KFX text_emphasis_style symbol. The CSS
        // value is a `<fill> <shape>` pair matched as one space-separated
        // string against its KFX glyph symbol; the rule is inline-safe.
        schema.register(StylePropertyRule {
            ir_key: "text-emphasis-style",
            ir_field: Some(IrField::TextEmphasisStyle),
            kfx_symbol: KfxSymbol::TextEmphasisStyle,
            transform: ValueTransform::Map(vec![
                ("none".into(), KfxValue::Symbol(KfxSymbol::None)),
                ("filled dot".into(), KfxValue::Symbol(KfxSymbol::FilledDot)),
                ("open dot".into(), KfxValue::Symbol(KfxSymbol::OpenDot)),
                (
                    "filled circle".into(),
                    KfxValue::Symbol(KfxSymbol::FilledCircle),
                ),
                (
                    "open circle".into(),
                    KfxValue::Symbol(KfxSymbol::OpenCircle),
                ),
                (
                    "filled double-circle".into(),
                    KfxValue::Symbol(KfxSymbol::FilledDoubleCircle),
                ),
                (
                    "open double-circle".into(),
                    KfxValue::Symbol(KfxSymbol::OpenDoubleCircle),
                ),
                (
                    "filled triangle".into(),
                    KfxValue::Symbol(KfxSymbol::FilledTriangle),
                ),
                (
                    "open triangle".into(),
                    KfxValue::Symbol(KfxSymbol::OpenTriangle),
                ),
                (
                    "filled sesame".into(),
                    KfxValue::Symbol(KfxSymbol::FilledSesame),
                ),
                (
                    "open sesame".into(),
                    KfxValue::Symbol(KfxSymbol::OpenSesame),
                ),
            ]),
            context: StyleContext::InlineSafe,
        });

        // text-emphasis-color → KFX text_emphasis_color (packed-int colour).
        schema.register(StylePropertyRule {
            ir_key: "text-emphasis-color",
            ir_field: Some(IrField::TextEmphasisColor),
            kfx_symbol: KfxSymbol::TextEmphasisColor,
            transform: ValueTransform::ParseColor {
                output_format: ColorFormat::PackedInt,
            },
            context: StyleContext::InlineSafe,
        });

        // text-combine-upright → KFX text_combine (縦中横), inline-safe.
        schema.register(StylePropertyRule {
            ir_key: "text-combine-upright",
            ir_field: Some(IrField::TextCombineUpright),
            kfx_symbol: KfxSymbol::TextCombine,
            transform: ValueTransform::Map(vec![
                ("none".into(), KfxValue::Symbol(KfxSymbol::None)),
                ("all".into(), KfxValue::Symbol(KfxSymbol::All)),
            ]),
            context: StyleContext::InlineSafe,
        });

        // text-orientation → KFX text_orientation, the glyph orientation of a
        // vertical line. `mixed` is KFX `auto`; the CSS3 draft's
        // `sideways-right` is today's `sideways`.
        schema.register(StylePropertyRule {
            ir_key: "text-orientation",
            ir_field: Some(IrField::TextOrientation),
            kfx_symbol: KfxSymbol::TextOrientation,
            transform: ValueTransform::Map(vec![
                ("mixed".into(), KfxValue::Symbol(KfxSymbol::Auto)),
                ("upright".into(), KfxValue::Symbol(KfxSymbol::Upright)),
                ("sideways".into(), KfxValue::Symbol(KfxSymbol::Sideways)),
                (
                    "sideways-right".into(),
                    KfxValue::Symbol(KfxSymbol::Sideways),
                ),
            ]),
            context: StyleContext::InlineSafe,
        });

        // text-align-last → KFX text_alignment_last. Kindle's own conversions
        // keep its logical `start`/`end`, unlike `text_alignment`.
        schema.register(StylePropertyRule {
            ir_key: "text-align-last",
            ir_field: Some(IrField::TextAlignLast),
            kfx_symbol: KfxSymbol::TextAlignmentLast,
            transform: ValueTransform::Map(vec![
                ("start".into(), KfxValue::Symbol(KfxSymbol::Start)),
                ("end".into(), KfxValue::Symbol(KfxSymbol::End)),
                ("left".into(), KfxValue::Symbol(KfxSymbol::Left)),
                ("right".into(), KfxValue::Symbol(KfxSymbol::Right)),
                ("center".into(), KfxValue::Symbol(KfxSymbol::Center)),
                ("justify".into(), KfxValue::Symbol(KfxSymbol::Justify)),
            ]),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "letter-spacing",
            ir_field: Some(IrField::LetterSpacing),
            kfx_symbol: KfxSymbol::Letterspacing,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::InlineSafe,
        });

        schema.register(StylePropertyRule {
            ir_key: "word-spacing",
            ir_field: Some(IrField::WordSpacing),
            kfx_symbol: KfxSymbol::Wordspacing,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::InlineSafe,
        });

        schema.register(StylePropertyRule {
            ir_key: "text-transform",
            ir_field: Some(IrField::TextTransform),
            kfx_symbol: KfxSymbol::TextTransform,
            transform: ValueTransform::Map(vec![
                ("none".into(), KfxValue::Symbol(KfxSymbol::None)),
                ("uppercase".into(), KfxValue::Symbol(KfxSymbol::Uppercase)),
                ("lowercase".into(), KfxValue::Symbol(KfxSymbol::Lowercase)),
                ("capitalize".into(), KfxValue::Symbol(KfxSymbol::Titlecase)),
            ]),
            context: StyleContext::InlineSafe,
        });

        schema.register(StylePropertyRule {
            ir_key: "hyphens",
            ir_field: Some(IrField::Hyphens),
            kfx_symbol: KfxSymbol::Hyphens,
            transform: ValueTransform::Map(vec![
                ("auto".into(), KfxValue::Symbol(KfxSymbol::Auto)),
                ("manual".into(), KfxValue::Symbol(KfxSymbol::Manual)),
                ("none".into(), KfxValue::Symbol(KfxSymbol::None)),
            ]),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "white-space",
            ir_field: Some(IrField::WhiteSpace),
            kfx_symbol: KfxSymbol::Nobreak,
            transform: ValueTransform::Map(vec![
                ("nowrap".into(), KfxValue::Bool(true)),
                ("normal".into(), KfxValue::Bool(false)),
            ]),
            context: StyleContext::BlockOnly,
        });

        // text-decoration-style → underline
        schema.register(StylePropertyRule {
            ir_key: "text-decoration-style",
            ir_field: Some(IrField::UnderlineStyle),
            kfx_symbol: KfxSymbol::Underline,
            transform: ValueTransform::Map(vec![
                ("solid".into(), KfxValue::Symbol(KfxSymbol::Solid)),
                ("dotted".into(), KfxValue::Symbol(KfxSymbol::Dotted)),
                ("dashed".into(), KfxValue::Symbol(KfxSymbol::Dashed)),
                ("double".into(), KfxValue::Symbol(KfxSymbol::Double)),
                ("none".into(), KfxValue::Symbol(KfxSymbol::None)),
            ]),
            context: StyleContext::InlineSafe,
        });

        schema.register(StylePropertyRule {
            ir_key: "overline",
            ir_field: Some(IrField::Overline),
            kfx_symbol: KfxSymbol::Overline,
            transform: ValueTransform::Map(vec![
                ("true".into(), KfxValue::Symbol(KfxSymbol::Solid)),
                ("solid".into(), KfxValue::Symbol(KfxSymbol::Solid)),
                ("false".into(), KfxValue::Symbol(KfxSymbol::None)),
                ("none".into(), KfxValue::Symbol(KfxSymbol::None)),
            ]),
            context: StyleContext::InlineSafe,
        });

        schema.register(StylePropertyRule {
            ir_key: "text-decoration-color",
            ir_field: Some(IrField::UnderlineColor),
            kfx_symbol: KfxSymbol::UnderlineColor,
            transform: ValueTransform::ParseColor {
                output_format: ColorFormat::PackedInt,
            },
            context: StyleContext::InlineSafe,
        });

        schema.register(StylePropertyRule {
            ir_key: "width",
            ir_field: Some(IrField::Width),
            kfx_symbol: KfxSymbol::Width,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "height",
            ir_field: Some(IrField::Height),
            kfx_symbol: KfxSymbol::Height,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "max-width",
            ir_field: Some(IrField::MaxWidth),
            kfx_symbol: KfxSymbol::MaxWidth,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "min-height",
            ir_field: Some(IrField::MinHeight),
            kfx_symbol: KfxSymbol::MinHeight,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "min-width",
            ir_field: Some(IrField::MinWidth),
            kfx_symbol: KfxSymbol::MinWidth,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "max-height",
            ir_field: Some(IrField::MaxHeight),
            kfx_symbol: KfxSymbol::MaxHeight,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "float",
            ir_field: Some(IrField::Float),
            kfx_symbol: KfxSymbol::Float,
            transform: ValueTransform::Map(vec![
                ("none".into(), KfxValue::Symbol(KfxSymbol::None)),
                ("left".into(), KfxValue::Symbol(KfxSymbol::Left)),
                ("right".into(), KfxValue::Symbol(KfxSymbol::Right)),
            ]),
            context: StyleContext::BlockOnly,
        });

        // box_align: derived from margin-left: auto + margin-right: auto
        schema.register(StylePropertyRule {
            ir_key: "box-align",
            ir_field: Some(IrField::BoxAlign),
            kfx_symbol: KfxSymbol::BoxAlign,
            transform: ValueTransform::Map(vec![(
                "center".into(),
                KfxValue::Symbol(KfxSymbol::Center),
            )]),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "break-before",
            ir_field: Some(IrField::BreakBefore),
            kfx_symbol: KfxSymbol::BreakBefore,
            transform: ValueTransform::Map(vec![
                ("auto".into(), KfxValue::Symbol(KfxSymbol::Auto)),
                ("always".into(), KfxValue::Symbol(KfxSymbol::Always)),
                ("avoid".into(), KfxValue::Symbol(KfxSymbol::Avoid)),
                ("column".into(), KfxValue::Symbol(KfxSymbol::Column)),
                // Legacy CSS2 page-break-* values
                ("page".into(), KfxValue::Symbol(KfxSymbol::Always)),
            ]),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "break-after",
            ir_field: Some(IrField::BreakAfter),
            kfx_symbol: KfxSymbol::BreakAfter,
            transform: ValueTransform::Map(vec![
                ("auto".into(), KfxValue::Symbol(KfxSymbol::Auto)),
                ("always".into(), KfxValue::Symbol(KfxSymbol::Always)),
                ("avoid".into(), KfxValue::Symbol(KfxSymbol::Avoid)),
                ("column".into(), KfxValue::Symbol(KfxSymbol::Column)),
                ("page".into(), KfxValue::Symbol(KfxSymbol::Always)),
            ]),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "break-inside",
            ir_field: Some(IrField::BreakInside),
            kfx_symbol: KfxSymbol::BreakInside,
            transform: ValueTransform::Map(vec![
                ("auto".into(), KfxValue::Symbol(KfxSymbol::Auto)),
                ("avoid".into(), KfxValue::Symbol(KfxSymbol::Avoid)),
            ]),
            context: StyleContext::BlockOnly,
        });

        // yj_break_before / yj_break_after
        schema.register(StylePropertyRule {
            ir_key: "yj-break-before",
            ir_field: Some(IrField::BreakBefore),
            kfx_symbol: KfxSymbol::YjBreakBefore,
            transform: ValueTransform::Map(vec![
                ("auto".into(), KfxValue::Symbol(KfxSymbol::Auto)),
                ("always".into(), KfxValue::Symbol(KfxSymbol::Always)),
                ("avoid".into(), KfxValue::Symbol(KfxSymbol::Avoid)),
            ]),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "yj-break-after",
            ir_field: Some(IrField::BreakAfter),
            kfx_symbol: KfxSymbol::YjBreakAfter,
            transform: ValueTransform::Map(vec![
                ("auto".into(), KfxValue::Symbol(KfxSymbol::Auto)),
                ("always".into(), KfxValue::Symbol(KfxSymbol::Always)),
                ("avoid".into(), KfxValue::Symbol(KfxSymbol::Avoid)),
            ]),
            context: StyleContext::BlockOnly,
        });

        // Border style transform (shared by all sides)
        let border_style_transform = ValueTransform::Map(vec![
            ("none".into(), KfxValue::Symbol(KfxSymbol::None)),
            ("solid".into(), KfxValue::Symbol(KfxSymbol::Solid)),
            ("dotted".into(), KfxValue::Symbol(KfxSymbol::Dotted)),
            ("dashed".into(), KfxValue::Symbol(KfxSymbol::Dashed)),
            ("double".into(), KfxValue::Symbol(KfxSymbol::Double)),
            ("groove".into(), KfxValue::Symbol(KfxSymbol::Groove)),
            ("ridge".into(), KfxValue::Symbol(KfxSymbol::Ridge)),
            ("inset".into(), KfxValue::Symbol(KfxSymbol::Inset)),
            ("outset".into(), KfxValue::Symbol(KfxSymbol::Outset)),
        ]);

        schema.register(StylePropertyRule {
            ir_key: "border-top-style",
            ir_field: Some(IrField::BorderStyleTop),
            kfx_symbol: KfxSymbol::BorderStyleTop,
            transform: border_style_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-right-style",
            ir_field: Some(IrField::BorderStyleRight),
            kfx_symbol: KfxSymbol::BorderStyleRight,
            transform: border_style_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-bottom-style",
            ir_field: Some(IrField::BorderStyleBottom),
            kfx_symbol: KfxSymbol::BorderStyleBottom,
            transform: border_style_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-left-style",
            ir_field: Some(IrField::BorderStyleLeft),
            kfx_symbol: KfxSymbol::BorderStyleLeft,
            transform: border_style_transform,
            context: StyleContext::BlockOnly,
        });

        // Border widths keep their CSS units.
        let border_width_transform = ValueTransform::PreserveUnit;

        schema.register(StylePropertyRule {
            ir_key: "border-top-width",
            ir_field: Some(IrField::BorderWidthTop),
            kfx_symbol: KfxSymbol::BorderWeightTop,
            transform: border_width_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-right-width",
            ir_field: Some(IrField::BorderWidthRight),
            kfx_symbol: KfxSymbol::BorderWeightRight,
            transform: border_width_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-bottom-width",
            ir_field: Some(IrField::BorderWidthBottom),
            kfx_symbol: KfxSymbol::BorderWeightBottom,
            transform: border_width_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-left-width",
            ir_field: Some(IrField::BorderWidthLeft),
            kfx_symbol: KfxSymbol::BorderWeightLeft,
            transform: border_width_transform,
            context: StyleContext::BlockOnly,
        });

        // Border colors
        let border_color_transform = ValueTransform::ParseColor {
            output_format: ColorFormat::PackedInt,
        };

        schema.register(StylePropertyRule {
            ir_key: "border-top-color",
            ir_field: Some(IrField::BorderColorTop),
            kfx_symbol: KfxSymbol::BorderColorTop,
            transform: border_color_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-right-color",
            ir_field: Some(IrField::BorderColorRight),
            kfx_symbol: KfxSymbol::BorderColorRight,
            transform: border_color_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-bottom-color",
            ir_field: Some(IrField::BorderColorBottom),
            kfx_symbol: KfxSymbol::BorderColorBottom,
            transform: border_color_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-left-color",
            ir_field: Some(IrField::BorderColorLeft),
            kfx_symbol: KfxSymbol::BorderColorLeft,
            transform: border_color_transform,
            context: StyleContext::BlockOnly,
        });

        // Border radii keep their CSS units.
        let border_radius_transform = ValueTransform::PreserveUnit;

        schema.register(StylePropertyRule {
            ir_key: "border-top-left-radius",
            ir_field: Some(IrField::BorderRadiusTopLeft),
            kfx_symbol: KfxSymbol::BorderRadiusTopLeft,
            transform: border_radius_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-top-right-radius",
            ir_field: Some(IrField::BorderRadiusTopRight),
            kfx_symbol: KfxSymbol::BorderRadiusTopRight,
            transform: border_radius_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-bottom-left-radius",
            ir_field: Some(IrField::BorderRadiusBottomLeft),
            kfx_symbol: KfxSymbol::BorderRadiusBottomLeft,
            transform: border_radius_transform.clone(),
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "border-bottom-right-radius",
            ir_field: Some(IrField::BorderRadiusBottomRight),
            kfx_symbol: KfxSymbol::BorderRadiusBottomRight,
            transform: border_radius_transform,
            context: StyleContext::BlockOnly,
        });

        schema.register(StylePropertyRule {
            ir_key: "list-style-position",
            ir_field: Some(IrField::ListStylePosition),
            kfx_symbol: KfxSymbol::ListStylePosition,
            transform: ValueTransform::Map(vec![
                ("outside".into(), KfxValue::Symbol(KfxSymbol::Outside)),
                ("inside".into(), KfxValue::Symbol(KfxSymbol::Inside)),
            ]),
            context: StyleContext::BlockOnly,
        });

        // list-style-type → list_style (symbol values)
        schema.register(StylePropertyRule {
            ir_key: "list-style-type",
            ir_field: Some(IrField::ListStyleType),
            kfx_symbol: KfxSymbol::ListStyle,
            transform: ValueTransform::Map(
                ir_style::ListStyleType::ALL
                    .iter()
                    .map(|m| (m.as_str().into(), KfxValue::Symbol(list_marker_symbol(*m))))
                    .chain([
                        // CSS aliases
                        (
                            "lower-latin".into(),
                            KfxValue::Symbol(KfxSymbol::AlphaLower),
                        ),
                        (
                            "upper-latin".into(),
                            KfxValue::Symbol(KfxSymbol::AlphaUpper),
                        ),
                    ])
                    .collect(),
            ),
            context: StyleContext::BlockOnly,
        });

        // font-family → font_family, a string

        schema.register(StylePropertyRule {
            ir_key: "font-family",
            ir_field: Some(IrField::FontFamily),
            kfx_symbol: KfxSymbol::FontFamily,
            transform: ValueTransform::Identity,
            context: StyleContext::InlineSafe,
        });

        // lang → language, a string
        schema.register(StylePropertyRule {
            ir_key: "language",
            ir_field: Some(IrField::Language),
            kfx_symbol: KfxSymbol::Language,
            transform: ValueTransform::Identity,
            context: StyleContext::Any,
        });

        // Visibility
        schema.register(StylePropertyRule {
            ir_key: "visibility",
            ir_field: Some(IrField::Visibility),
            kfx_symbol: KfxSymbol::Visibility,
            transform: ValueTransform::Map(vec![
                ("visible".into(), KfxValue::Symbol(KfxSymbol::Show)),
                ("hidden".into(), KfxValue::Symbol(KfxSymbol::Hide)),
                ("collapse".into(), KfxValue::Symbol(KfxSymbol::Hide)),
            ]),
            context: StyleContext::Any,
        });

        // Box-sizing → sizing_bounds
        schema.register(StylePropertyRule {
            ir_key: "box-sizing",
            ir_field: Some(IrField::SizingBounds),
            kfx_symbol: KfxSymbol::SizingBounds,
            transform: ValueTransform::Map(vec![
                (
                    "content-box".into(),
                    KfxValue::Symbol(KfxSymbol::ContentBounds),
                ),
                (
                    "border-box".into(),
                    KfxValue::Symbol(KfxSymbol::BorderBounds),
                ),
            ]),
            context: StyleContext::BlockOnly,
        });

        // clear → yj.float_clear
        schema.register(StylePropertyRule {
            ir_key: "clear",
            ir_field: Some(IrField::Clear),
            kfx_symbol: KfxSymbol::YjFloatClear,
            transform: ValueTransform::Map(vec![
                ("none".into(), KfxValue::Symbol(KfxSymbol::None)),
                ("left".into(), KfxValue::Symbol(KfxSymbol::Left)),
                ("right".into(), KfxValue::Symbol(KfxSymbol::Right)),
                ("both".into(), KfxValue::Symbol(KfxSymbol::Both)),
            ]),
            context: StyleContext::BlockOnly,
        });

        // orphans → keep_lines_together: { first: N }
        schema.register(StylePropertyRule {
            ir_key: "orphans",
            ir_field: Some(IrField::Orphans),
            kfx_symbol: KfxSymbol::KeepLinesTogether,
            transform: ValueTransform::WrapInStruct {
                field: KfxSymbol::First,
                min_value: Some(1),
            },
            context: StyleContext::BlockOnly,
        });

        // widows → keep_lines_together: { last: N }
        schema.register(StylePropertyRule {
            ir_key: "widows",
            ir_field: Some(IrField::Widows),
            kfx_symbol: KfxSymbol::KeepLinesTogether,
            transform: ValueTransform::WrapInStruct {
                field: KfxSymbol::Last,
                min_value: Some(1),
            },
            context: StyleContext::BlockOnly,
        });

        // word-break → word_break
        // KFX names `normal` and `break-all` only.
        schema.register(StylePropertyRule {
            ir_key: "word-break",
            ir_field: Some(IrField::WordBreak),
            kfx_symbol: KfxSymbol::WordBreak,
            transform: ValueTransform::Map(vec![
                ("normal".into(), KfxValue::Symbol(KfxSymbol::Normal)),
                ("break-all".into(), KfxValue::Symbol(KfxSymbol::BreakAll)),
            ]),
            context: StyleContext::BlockOnly,
        });

        // border-collapse → table_border_collapse (boolean: true=collapse, false=separate)
        schema.register(StylePropertyRule {
            ir_key: "border-collapse",
            ir_field: Some(IrField::BorderCollapse),
            kfx_symbol: KfxSymbol::TableBorderCollapse,
            transform: ValueTransform::Map(vec![
                ("separate".into(), KfxValue::Bool(false)),
                ("collapse".into(), KfxValue::Bool(true)),
            ]),
            context: StyleContext::BlockOnly,
        });

        // border-spacing → border_spacing_vertical
        schema.register(StylePropertyRule {
            ir_key: "border-spacing",
            ir_field: Some(IrField::BorderSpacing),
            kfx_symbol: KfxSymbol::BorderSpacingVertical,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        // border-spacing → border_spacing_horizontal (same value to both)
        schema.register(StylePropertyRule {
            ir_key: "border-spacing",
            ir_field: None,
            kfx_symbol: KfxSymbol::BorderSpacingHorizontal,
            transform: ValueTransform::PreserveUnit,
            context: StyleContext::BlockOnly,
        });

        schema
    }
}

/// The `$100 list_style` symbol of a marker. `yj_properties` reads the same
/// symbols back by name.
pub(crate) fn list_marker_symbol(marker: ir_style::ListStyleType) -> KfxSymbol {
    use ir_style::ListStyleType as M;
    match marker {
        M::None => KfxSymbol::None,
        M::Disc => KfxSymbol::Disc,
        M::Circle => KfxSymbol::Circle,
        M::Square => KfxSymbol::Square,
        M::Decimal => KfxSymbol::Numeric,
        M::LowerAlpha => KfxSymbol::AlphaLower,
        M::UpperAlpha => KfxSymbol::AlphaUpper,
        M::LowerRoman => KfxSymbol::RomanLower,
        M::UpperRoman => KfxSymbol::RomanUpper,
        M::DecimalLeadingZero => KfxSymbol::DecimalLeadingZero,
        M::CjkIdeographic => KfxSymbol::CjkIdeographic,
        M::LowerGreek => KfxSymbol::LowerGreek,
        M::Katakana => KfxSymbol::Katakana,
        M::Armenian => KfxSymbol::UpperArmenian,
        M::Georgian => KfxSymbol::Georgian,
    }
}

impl ValueTransform {
    /// Apply this transform to a raw string value.
    pub fn apply(&self, raw: &str) -> Option<KfxValue> {
        match self {
            ValueTransform::Identity => Some(KfxValue::String(raw.to_string())),

            ValueTransform::Map(mappings) => {
                let normalized = raw.trim().to_lowercase();
                mappings
                    .iter()
                    .find(|(k, _)| k == &normalized)
                    .map(|(_, v)| v.clone())
            }

            ValueTransform::ParseColor { output_format } => {
                let color = parse_css_color(raw)?;
                match output_format {
                    ColorFormat::PackedInt | ColorFormat::RgbStruct => {
                        Some(KfxValue::Integer(pack_argb(color)))
                    }
                }
            }

            ValueTransform::FontSize => {
                let (num, css_unit) = parse_css_length(raw)?;
                let (value, unit) = match css_unit.as_str() {
                    "em" => (num, KfxSymbol::Em),
                    "rem" => (num, KfxSymbol::Rem),
                    "%" => (num, KfxSymbol::Percent),
                    _ => {
                        let pixels = convert_to_pixels(num, &css_unit, DEFAULT_BASE_FONT_SIZE);
                        // Rounds to 1e-5 rem.
                        let rem = pixels / DEFAULT_BASE_FONT_SIZE;
                        ((rem * 1e5).round() / 1e5, KfxSymbol::Rem)
                    }
                };
                Some(KfxValue::Dimensioned { value, unit })
            }

            ValueTransform::WrapInStruct { field, min_value } => {
                let num = parse_number(raw)? as i64;
                // `min_value` floors the result.
                let clamped = if let Some(min) = min_value {
                    num.max(*min)
                } else {
                    num
                };
                Some(KfxValue::StructField {
                    field: *field,
                    value: clamped,
                })
            }

            ValueTransform::PreserveUnit => {
                let (num, css_unit) = parse_css_length(raw)?;
                let (value, kfx_unit) = match css_unit.as_str() {
                    "em" => (num, KfxSymbol::Em),
                    "rem" => (num, KfxSymbol::Rem),
                    "%" => (num, KfxSymbol::Percent),
                    "lh" => (num, KfxSymbol::Lh),
                    // Points stay as authored, as Kindle Previewer keeps them.
                    "pt" => (num, KfxSymbol::Pt),
                    // px, in, cm and mm convert through KFX_PT_PER_CSS_PX.
                    _ => {
                        let pixels = convert_to_pixels(num, &css_unit, DEFAULT_BASE_FONT_SIZE);
                        let pt = pixels * KFX_PT_PER_CSS_PX;
                        ((pt * 1e5).round() / 1e5, KfxSymbol::Pt)
                    }
                };
                Some(KfxValue::Dimensioned {
                    value,
                    unit: kfx_unit,
                })
            }
        }
    }
}

/// Parse a number from a string.
fn parse_number(s: &str) -> Option<f64> {
    let s = s.trim();
    // Remove any unit suffix
    let numeric: String = s
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    numeric.parse().ok()
}

/// Parse a CSS length value into (number, unit).
fn parse_css_length(s: &str) -> Option<(f64, String)> {
    let s = s.trim();

    // Find where the unit starts
    let unit_start = s
        .chars()
        .position(|c| c.is_alphabetic() || c == '%')
        .unwrap_or(s.len());

    let num_str = &s[..unit_start];
    let unit_str = &s[unit_start..];

    let num: f64 = num_str.parse().ok()?;
    let unit = if unit_str.is_empty() {
        "px".to_string()
    } else {
        unit_str.to_lowercase()
    };

    Some((num, unit))
}

/// Convert a value with CSS unit to pixels.
fn convert_to_pixels(value: f64, unit: &str, base_font_size: f64) -> f64 {
    match unit {
        "px" => value,
        "em" => value * base_font_size,
        "rem" => value * base_font_size,
        "pt" => value * (96.0 / 72.0), // 72 pt per inch, 96 px per inch
        "%" => value * base_font_size / 100.0,
        "in" => value * 96.0,
        "cm" => value * (96.0 / 2.54),
        "mm" => value * (96.0 / 25.4),
        _ => value, // Unknown unit, assume pixels
    }
}

/// Pack `(r, g, b, a)` into one 0xAARRGGBB integer.
fn pack_argb((r, g, b, a): (u8, u8, u8, u8)) -> i64 {
    ((a as i64) << 24) | ((r as i64) << 16) | ((g as i64) << 8) | (b as i64)
}

/// Format a 0xAARRGGBB integer as a CSS color, keeping the alpha byte.
fn unpack_argb_to_css(packed: u32) -> String {
    let a = (packed >> 24) & 0xFF;
    let r = (packed >> 16) & 0xFF;
    let g = (packed >> 8) & 0xFF;
    let b = packed & 0xFF;
    match a {
        0 => "transparent".to_string(),
        0xFF => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => format!("rgba({r},{g},{b},{:.3})", a as f32 / 255.0),
    }
}

/// Parse a CSS color into (r, g, b, a).
fn parse_css_color(s: &str) -> Option<(u8, u8, u8, u8)> {
    let s = s.trim().to_lowercase();

    if s == "transparent" {
        return Some((0, 0, 0, 0));
    }

    // Named colors
    let named = match s.as_str() {
        "black" => Some((0, 0, 0)),
        "white" => Some((255, 255, 255)),
        "red" => Some((255, 0, 0)),
        "green" => Some((0, 128, 0)),
        "blue" => Some((0, 0, 255)),
        "yellow" => Some((255, 255, 0)),
        "cyan" => Some((0, 255, 255)),
        "magenta" => Some((255, 0, 255)),
        "gray" | "grey" => Some((128, 128, 128)),
        "darkgray" | "darkgrey" => Some((169, 169, 169)),
        "lightgray" | "lightgrey" => Some((211, 211, 211)),
        "orange" => Some((255, 165, 0)),
        "purple" => Some((128, 0, 128)),
        "brown" => Some((165, 42, 42)),
        "pink" => Some((255, 192, 203)),
        "navy" => Some((0, 0, 128)),
        "teal" => Some((0, 128, 128)),
        "olive" => Some((128, 128, 0)),
        "maroon" => Some((128, 0, 0)),
        "silver" => Some((192, 192, 192)),
        "lime" => Some((0, 255, 0)),
        "aqua" => Some((0, 255, 255)),
        "fuchsia" => Some((255, 0, 255)),
        _ => None,
    };

    if let Some((r, g, b)) = named {
        return Some((r, g, b, 255));
    }

    // Hex colors
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex_color(hex);
    }

    // rgb() / rgba()
    if s.starts_with("rgb") {
        return parse_rgb_function(&s);
    }

    None
}

fn parse_hex_color(hex: &str) -> Option<(u8, u8, u8, u8)> {
    // `widen` repeats a digit: #abc -> #aabbcc.
    let widen = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok().map(|v| v * 17);
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    match hex.len() {
        3 => Some((widen(0)?, widen(1)?, widen(2)?, 255)),
        4 => Some((widen(0)?, widen(1)?, widen(2)?, widen(3)?)),
        6 => Some((byte(0)?, byte(2)?, byte(4)?, 255)),
        8 => Some((byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
        _ => None,
    }
}

fn parse_rgb_function(s: &str) -> Option<(u8, u8, u8, u8)> {
    // Extract content between parentheses
    let start = s.find('(')?;
    let end = s.find(')')?;
    let content = &s[start + 1..end];

    // Split on ',', ' ' and '/'.
    let parts: Vec<&str> = content
        .split([',', ' ', '/'])
        .filter(|s| !s.is_empty())
        .collect();

    if parts.len() < 3 {
        return None;
    }

    let r = parse_color_component(parts[0])?;
    let g = parse_color_component(parts[1])?;
    let b = parse_color_component(parts[2])?;
    let a = match parts.get(3) {
        Some(v) => parse_alpha_component(v)?,
        None => 255,
    };

    Some((r, g, b, a))
}

/// Parse an alpha component: 0..1 or a percentage, scaled to 0..255.
fn parse_alpha_component(s: &str) -> Option<u8> {
    let s = s.trim();
    let unit = match s.strip_suffix('%') {
        Some(pct) => pct.parse::<f32>().ok()? / 100.0,
        None => s.parse::<f32>().ok()?,
    };
    Some((unit.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn parse_color_component(s: &str) -> Option<u8> {
    let s = s.trim();
    if let Some(pct) = s.strip_suffix('%') {
        let pct: f64 = pct.parse().ok()?;
        Some((pct * 255.0 / 100.0).round() as u8)
    } else {
        s.parse().ok()
    }
}

/// The em-multiple `document_data` states as its `line_height`, and the
/// baseline a per-paragraph `lh` value multiplies.
pub const DOCUMENT_LINE_HEIGHT_EM: f32 = 1.2;

/// True for a box-model length equal to `default` or `Px(0.0)`.
fn is_default_length(value: ir_style::Length, default: ir_style::Length) -> bool {
    value == default || matches!(value, ir_style::Length::Px(v) if v == 0.0)
}

/// True for a margin the KFX style leaves out: the initial value, or an
/// authored `auto`, whose only KFX form is `box_align` beside a width.
fn is_unemitted_margin(value: ir_style::Length, default: ir_style::Length) -> bool {
    value == ir_style::Length::Auto || is_default_length(value, default)
}

/// Half of what a `Percent` `width` leaves over, when `margin_left` and
/// `margin_right` are both `Auto`.
fn auto_centering_side_margin(ir_style: &ir_style::ComputedStyle) -> Option<String> {
    if ir_style.margin_left != ir_style::Length::Auto
        || ir_style.margin_right != ir_style::Length::Auto
        || ir_style.display == ir_style::Display::Inline
    {
        return None;
    }
    let ir_style::Length::Percent(width) = ir_style.width else {
        return None;
    };
    (width > 0.0 && width < 100.0).then(|| format!("{}%", (100.0 - width) / 2.0))
}

/// One axis of `background-size`, as KFX's `background_sizex` / `sizey`
/// states it; `vertical` picks the y axis. `cover` becomes `100%` on both
/// axes and `contain` is left off.
fn background_size_axis(ir_style: &ir_style::ComputedStyle, vertical: bool) -> Option<String> {
    ir_style.background_image.as_ref()?;
    match ir_style.background_size {
        ir_style::BackgroundSize::Auto | ir_style::BackgroundSize::Contain => None,
        ir_style::BackgroundSize::Cover => Some("100%".to_string()),
        ir_style::BackgroundSize::Explicit(x, y) => {
            let len = if vertical { y } else { x };
            (len != ir_style::Length::Auto).then(|| len.to_css_string())
        }
    }
}

/// Extract a CSS string from an IR `ComputedStyle` field, `None` at the
/// field's default. `IrField::WritingMode` compares against
/// `doc_writing_mode` in place of the CSS-spec default.
fn is_opaque_black(c: ir_style::Color) -> bool {
    (c.r, c.g, c.b, c.a) == (0, 0, 0, 255)
}

fn border_colour_css(c: Option<ir_style::Color>) -> Option<String> {
    c.filter(|c| !is_opaque_black(*c))
        .map(|c| c.to_css_string())
}

pub fn extract_ir_field(
    ir_style: &ir_style::ComputedStyle,
    field: IrField,
    doc_writing_mode: ir_style::WritingMode,
) -> Option<String> {
    let default = ir_style::ComputedStyle::default();
    extract_ir_field_with_parent(ir_style, &default, field, doc_writing_mode)
}

/// Extract a CSS string from an IR `ComputedStyle` field, diffing
/// CSS-inherited properties against `parent` so both redundant re-statements
/// are omitted and explicit resets (e.g. `font-style: normal` inside italic)
/// are emitted.
pub fn extract_ir_field_with_parent(
    ir_style: &ir_style::ComputedStyle,
    parent: &ir_style::ComputedStyle,
    field: IrField,
    doc_writing_mode: ir_style::WritingMode,
) -> Option<String> {
    let default = ir_style::ComputedStyle::default();

    match field {
        IrField::FontWeight => {
            if ir_style.font_weight != parent.font_weight {
                if ir_style.font_weight.0 == 0 {
                    Some("normal".to_string())
                } else {
                    Some(ir_style.font_weight.to_css_string())
                }
            } else {
                None
            }
        }
        IrField::FontStyle => {
            if ir_style.font_style != parent.font_style {
                Some(ir_style.font_style.to_css_string())
            } else {
                None
            }
        }
        IrField::FontSize => {
            if ir_style.font_size != parent.font_size {
                if ir_style.font_size == ir_style::Length::Auto {
                    Some("1rem".to_string())
                } else {
                    Some(ir_style.font_size.to_css_string())
                }
            } else {
                None
            }
        }
        IrField::FontVariant => {
            if ir_style.font_variant != parent.font_variant {
                Some(ir_style.font_variant.to_css_string())
            } else {
                None
            }
        }
        IrField::TextAlign => {
            if ir_style.text_align != parent.text_align {
                Some(ir_style.text_align.to_css_string())
            } else {
                None
            }
        }
        IrField::TextIndent => {
            if !is_default_length(ir_style.text_indent, parent.text_indent) {
                if ir_style.text_indent == ir_style::Length::Auto {
                    Some("0".to_string())
                } else {
                    Some(ir_style.text_indent.to_css_string())
                }
            } else {
                None
            }
        }
        IrField::LineHeight => {
            if ir_style.line_height != parent.line_height {
                if ir_style.line_height == ir_style::Length::Auto {
                    Some("1lh".to_string())
                } else {
                    Some(ir_style.line_height.to_css_string())
                }
            } else {
                None
            }
        }
        IrField::MarginTop => {
            if !is_unemitted_margin(ir_style.margin_top, default.margin_top) {
                Some(ir_style.margin_top.to_css_string())
            } else {
                None
            }
        }
        IrField::MarginBottom => {
            if !is_unemitted_margin(ir_style.margin_bottom, default.margin_bottom) {
                Some(ir_style.margin_bottom.to_css_string())
            } else {
                None
            }
        }
        IrField::MarginLeft => {
            if let Some(side) = auto_centering_side_margin(ir_style) {
                Some(side)
            } else if !is_unemitted_margin(ir_style.margin_left, default.margin_left) {
                Some(ir_style.margin_left.to_css_string())
            } else {
                None
            }
        }
        IrField::MarginRight => {
            if let Some(side) = auto_centering_side_margin(ir_style) {
                Some(side)
            } else if !is_unemitted_margin(ir_style.margin_right, default.margin_right) {
                Some(ir_style.margin_right.to_css_string())
            } else {
                None
            }
        }
        IrField::PaddingTop => {
            if !is_default_length(ir_style.padding_top, default.padding_top) {
                Some(ir_style.padding_top.to_css_string())
            } else {
                None
            }
        }
        IrField::PaddingBottom => {
            if !is_default_length(ir_style.padding_bottom, default.padding_bottom) {
                Some(ir_style.padding_bottom.to_css_string())
            } else {
                None
            }
        }
        IrField::PaddingLeft => {
            if !is_default_length(ir_style.padding_left, default.padding_left) {
                Some(ir_style.padding_left.to_css_string())
            } else {
                None
            }
        }
        IrField::PaddingRight => {
            if !is_default_length(ir_style.padding_right, default.padding_right) {
                Some(ir_style.padding_right.to_css_string())
            } else {
                None
            }
        }
        // Opaque black over an unset or black inherited colour is the reader's
        // own text colour: Kindle Previewer writes none, leaving night mode free
        // to invert it. Black inside a coloured parent still resets it.
        IrField::Color => {
            if ir_style.color == parent.color
                || (ir_style.color.is_some_and(is_opaque_black)
                    && parent.color.is_none_or(is_opaque_black))
            {
                None
            } else {
                ir_style.color.map(|c| c.to_css_string())
            }
        }
        IrField::BackgroundColor => ir_style
            .background_color
            .filter(|c| c.a != 0)
            .map(|c| c.to_css_string()),
        // The three below emit only beside a `background_image`.
        IrField::BackgroundRepeat => (ir_style.background_image.is_some()
            && ir_style.background_repeat != default.background_repeat)
            .then(|| ir_style.background_repeat.to_css_string()),
        IrField::BackgroundPositionX => (ir_style.background_image.is_some()
            && !is_default_length(
                ir_style.background_position_x,
                default.background_position_x,
            ))
        .then(|| ir_style.background_position_x.to_css_string()),
        IrField::BackgroundPositionY => (ir_style.background_image.is_some()
            && !is_default_length(
                ir_style.background_position_y,
                default.background_position_y,
            ))
        .then(|| ir_style.background_position_y.to_css_string()),
        IrField::BackgroundSizeX => background_size_axis(ir_style, false),
        IrField::BackgroundSizeY => background_size_axis(ir_style, true),
        IrField::VerticalAlign => (ir_style.display != ir_style::Display::TableCell
            && ir_style.vertical_align != ir_style::VerticalAlign::Baseline)
            .then(|| ir_style.vertical_align.to_css_string()),
        IrField::CellVerticalAlign => (ir_style.display == ir_style::Display::TableCell
            && ir_style.vertical_align != ir_style::VerticalAlign::Baseline)
            .then(|| ir_style.vertical_align.to_css_string()),
        IrField::TextDecorationUnderline => {
            if ir_style.text_decoration_underline != parent.text_decoration_underline {
                Some(
                    if ir_style.text_decoration_underline {
                        "underline"
                    } else {
                        "none"
                    }
                    .to_string(),
                )
            } else {
                None
            }
        }
        IrField::TextDecorationStrikethrough => {
            if ir_style.text_decoration_line_through != parent.text_decoration_line_through {
                Some(
                    if ir_style.text_decoration_line_through {
                        "line-through"
                    } else {
                        "none"
                    }
                    .to_string(),
                )
            } else {
                None
            }
        }
        IrField::LetterSpacing => {
            if !is_default_length(ir_style.letter_spacing, parent.letter_spacing) {
                if ir_style.letter_spacing == ir_style::Length::Auto {
                    Some("0".to_string())
                } else {
                    Some(ir_style.letter_spacing.to_css_string())
                }
            } else {
                None
            }
        }
        IrField::WordSpacing => {
            if !is_default_length(ir_style.word_spacing, parent.word_spacing) {
                if ir_style.word_spacing == ir_style::Length::Auto {
                    Some("0".to_string())
                } else {
                    Some(ir_style.word_spacing.to_css_string())
                }
            } else {
                None
            }
        }
        IrField::TextTransform => {
            if ir_style.text_transform != parent.text_transform {
                Some(ir_style.text_transform.to_css_string())
            } else {
                None
            }
        }
        IrField::Hyphens => {
            if ir_style.hyphens != parent.hyphens {
                Some(ir_style.hyphens.to_css_string())
            } else {
                None
            }
        }
        IrField::WhiteSpace => {
            if ir_style.white_space != parent.white_space {
                Some(ir_style.white_space.to_css_string())
            } else {
                None
            }
        }
        IrField::UnderlineStyle => {
            if ir_style.underline_style != parent.underline_style {
                Some(ir_style.underline_style.to_css_string())
            } else {
                None
            }
        }
        IrField::Overline => {
            if ir_style.overline != parent.overline {
                Some(if ir_style.overline { "solid" } else { "none" }.to_string())
            } else {
                None
            }
        }
        IrField::UnderlineColor => {
            if ir_style.underline_color != parent.underline_color {
                ir_style.underline_color.map(|c| c.to_css_string())
            } else {
                None
            }
        }
        IrField::Width => {
            if ir_style.width != default.width {
                Some(ir_style.width.to_css_string())
            } else {
                None
            }
        }
        IrField::Height => {
            if ir_style.height != default.height {
                Some(ir_style.height.to_css_string())
            } else {
                None
            }
        }
        IrField::MaxWidth => {
            if ir_style.max_width != default.max_width {
                Some(ir_style.max_width.to_css_string())
            } else {
                None
            }
        }
        IrField::MinHeight => {
            if ir_style.min_height != default.min_height {
                Some(ir_style.min_height.to_css_string())
            } else {
                None
            }
        }
        IrField::MinWidth => {
            if ir_style.min_width != default.min_width {
                Some(ir_style.min_width.to_css_string())
            } else {
                None
            }
        }
        IrField::MaxHeight => {
            if ir_style.max_height != default.max_height {
                Some(ir_style.max_height.to_css_string())
            } else {
                None
            }
        }
        IrField::Float => {
            if ir_style.float != default.float {
                Some(ir_style.float.to_css_string())
            } else {
                None
            }
        }
        IrField::BreakBefore => {
            if ir_style.break_before != default.break_before {
                Some(ir_style.break_before.to_css_string())
            } else {
                None
            }
        }
        IrField::BreakAfter => {
            if ir_style.break_after != default.break_after {
                Some(ir_style.break_after.to_css_string())
            } else {
                None
            }
        }
        IrField::BreakInside => {
            if ir_style.break_inside != default.break_inside {
                Some(ir_style.break_inside.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderStyleTop => {
            if ir_style.border_style_top != default.border_style_top {
                Some(ir_style.border_style_top.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderStyleRight => {
            if ir_style.border_style_right != default.border_style_right {
                Some(ir_style.border_style_right.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderStyleBottom => {
            if ir_style.border_style_bottom != default.border_style_bottom {
                Some(ir_style.border_style_bottom.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderStyleLeft => {
            if ir_style.border_style_left != default.border_style_left {
                Some(ir_style.border_style_left.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderWidthTop => {
            if ir_style.border_width_top != default.border_width_top {
                Some(ir_style.border_width_top.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderWidthRight => {
            if ir_style.border_width_right != default.border_width_right {
                Some(ir_style.border_width_right.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderWidthBottom => {
            if ir_style.border_width_bottom != default.border_width_bottom {
                Some(ir_style.border_width_bottom.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderWidthLeft => {
            if ir_style.border_width_left != default.border_width_left {
                Some(ir_style.border_width_left.to_css_string())
            } else {
                None
            }
        }
        // A black border is KFX's default stroke: Kindle Previewer writes no
        // colour for it, whatever the text colour.
        IrField::BorderColorTop => border_colour_css(ir_style.border_color_top),
        IrField::BorderColorRight => border_colour_css(ir_style.border_color_right),
        IrField::BorderColorBottom => border_colour_css(ir_style.border_color_bottom),
        IrField::BorderColorLeft => border_colour_css(ir_style.border_color_left),
        IrField::BorderRadiusTopLeft => {
            if ir_style.border_radius_top_left != default.border_radius_top_left {
                Some(ir_style.border_radius_top_left.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderRadiusTopRight => {
            if ir_style.border_radius_top_right != default.border_radius_top_right {
                Some(ir_style.border_radius_top_right.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderRadiusBottomLeft => {
            if ir_style.border_radius_bottom_left != default.border_radius_bottom_left {
                Some(ir_style.border_radius_bottom_left.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderRadiusBottomRight => {
            if ir_style.border_radius_bottom_right != default.border_radius_bottom_right {
                Some(ir_style.border_radius_bottom_right.to_css_string())
            } else {
                None
            }
        }
        IrField::ListStylePosition => {
            if ir_style.display == ir_style::Display::ListItem
                && ir_style.list_style_position != default.list_style_position
            {
                Some(ir_style.list_style_position.to_css_string())
            } else {
                None
            }
        }
        IrField::ListStyleType => {
            if ir_style.display == ir_style::Display::ListItem
                && ir_style.list_style_type != default.list_style_type
            {
                Some(ir_style.list_style_type.to_css_string())
            } else {
                None
            }
        }
        IrField::FontFamily => {
            if ir_style.font_family != parent.font_family {
                ir_style
                    .font_family
                    .as_deref()
                    .map(crate::style::compact_font_stack)
            } else {
                None
            }
        }
        IrField::Language => {
            if ir_style.language != parent.language {
                ir_style.language.clone()
            } else {
                None
            }
        }
        IrField::Visibility => {
            if ir_style.visibility != parent.visibility {
                Some(ir_style.visibility.to_css_string())
            } else {
                None
            }
        }
        // `center` needs both margins `Auto` and a `width` or `max_width`.
        IrField::BoxAlign => {
            let both_margins_auto = ir_style.margin_left == ir_style::Length::Auto
                && ir_style.margin_right == ir_style::Length::Auto;
            let has_definite_width = ir_style.width != ir_style::Length::Auto
                || ir_style.max_width != ir_style::Length::Auto;
            if both_margins_auto && has_definite_width {
                Some("center".to_string())
            } else {
                None
            }
        }
        // SizingBounds: `border-box` as stated, else `content-box` beside a width or height.
        IrField::SizingBounds => {
            if ir_style.box_sizing == ir_style::BoxSizing::BorderBox {
                Some("border-box".to_string())
            } else if ir_style.width != default.width || ir_style.height != default.height {
                Some("content-box".to_string())
            } else {
                None
            }
        }
        IrField::Clear => {
            if ir_style.clear != default.clear {
                Some(ir_style.clear.to_css_string())
            } else {
                None
            }
        }
        IrField::Orphans => {
            if ir_style.orphans != default.orphans {
                Some(ir_style.orphans.to_string())
            } else {
                None
            }
        }
        IrField::Widows => {
            if ir_style.widows != default.widows {
                Some(ir_style.widows.to_string())
            } else {
                None
            }
        }
        IrField::WordBreak => {
            if ir_style.word_break != parent.word_break {
                Some(ir_style.word_break.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderCollapse => {
            if ir_style.border_collapse != default.border_collapse {
                Some(ir_style.border_collapse.to_css_string())
            } else {
                None
            }
        }
        IrField::BorderSpacing => {
            if ir_style.border_spacing != default.border_spacing {
                Some(ir_style.border_spacing.to_css_string())
            } else {
                None
            }
        }
        // Emitted where it differs from `doc_writing_mode`.
        IrField::WritingMode => {
            if ir_style.writing_mode != doc_writing_mode {
                Some(ir_style.writing_mode.to_css_string())
            } else {
                None
            }
        }
        IrField::LineBreak => {
            if ir_style.line_break != parent.line_break {
                Some(ir_style.line_break.to_css_string())
            } else {
                None
            }
        }
        IrField::TextEmphasisStyle => {
            if ir_style.text_emphasis_style != parent.text_emphasis_style {
                Some(ir_style.text_emphasis_style.to_css_string())
            } else {
                None
            }
        }
        IrField::TextEmphasisColor => {
            if ir_style.text_emphasis_color != parent.text_emphasis_color {
                ir_style.text_emphasis_color.map(|c| c.to_css_string())
            } else {
                None
            }
        }
        IrField::TextCombineUpright => {
            if ir_style.text_combine_upright != parent.text_combine_upright {
                Some(ir_style.text_combine_upright.to_css_string())
            } else {
                None
            }
        }
        IrField::TextOrientation => {
            if ir_style.text_orientation != parent.text_orientation {
                Some(ir_style.text_orientation.to_css_string())
            } else {
                None
            }
        }
        // `auto` has no KFX value: the line's last row follows `text_alignment`.
        IrField::TextAlignLast => {
            if ir_style.text_align_last != parent.text_align_last
                && ir_style.text_align_last != ir_style::TextAlignLast::Auto
            {
                Some(ir_style.text_align_last.to_css_string())
            } else {
                None
            }
        }
    }
}

impl StyleSchema {
    /// Every schema rule carrying this KFX symbol, in `ir_key` order. One KFX
    /// property backs several CSS properties: `$underline` feeds both
    /// `text-decoration` and `text-decoration-style`.
    pub fn get_all_by_kfx_symbol(&self, kfx_symbol: u64) -> Vec<&StylePropertyRule> {
        self.rules
            .values()
            .flatten()
            .filter(|r| r.kfx_symbol as u64 == kfx_symbol)
            .collect()
    }

    /// Look up the first schema rule for a KFX symbol (`ir_key` order).
    pub fn get_by_kfx_symbol(&self, kfx_symbol: u64) -> Option<&StylePropertyRule> {
        self.get_all_by_kfx_symbol(kfx_symbol).into_iter().next()
    }
}

impl ValueTransform {
    /// Apply inverse transform: convert KFX value back to CSS string.
    pub fn inverse(&self, value: &IonValue) -> Option<String> {
        match self {
            ValueTransform::Identity => {
                // Identity: extract string or symbol text
                value.as_string().map(|s| s.to_string())
            }

            ValueTransform::Map(mappings) => {
                // Reverse map lookup: find CSS value for KFX value
                if let Some(sym_id) = value.as_symbol() {
                    for (css_val, kfx_val) in mappings {
                        if let KfxValue::Symbol(kfx_sym) = kfx_val
                            && *kfx_sym as u64 == sym_id
                        {
                            return Some(css_val.clone());
                        }
                    }
                }
                if let Some(i) = value.as_int() {
                    for (css_val, kfx_val) in mappings {
                        if let KfxValue::Integer(kfx_int) = kfx_val
                            && *kfx_int == i
                        {
                            return Some(css_val.clone());
                        }
                    }
                }
                if let Some(b) = value.as_bool() {
                    for (css_val, kfx_val) in mappings {
                        if let KfxValue::Bool(kfx_bool) = kfx_val
                            && *kfx_bool == b
                        {
                            return Some(css_val.clone());
                        }
                    }
                }
                None
            }

            ValueTransform::FontSize | ValueTransform::PreserveUnit => {
                // Parse {value: N, unit: sym} struct
                // `value` is an Int, a Float or a Decimal.
                let fields = value.as_struct()?;
                let value_field = get_field_by_symbol(fields, KfxSymbol::Value)?;
                let num = value_field
                    .as_float()
                    .or_else(|| value_field.as_int().map(|i| i as f64))
                    .or_else(|| {
                        if let IonValue::Decimal(s) = value_field {
                            s.parse::<f64>().ok()
                        } else {
                            None
                        }
                    })?;
                let unit_sym = get_field_by_symbol(fields, KfxSymbol::Unit)?.as_symbol()? as u32;

                // Unit symbol back to a CSS unit; Pt divides by
                // KFX_PT_PER_CSS_PX into px.
                let (num, unit_str) = match unit_sym {
                    id if id == KfxSymbol::Em as u32 => (num, "em"),
                    id if id == KfxSymbol::Rem as u32 => (num, "rem"),
                    id if id == KfxSymbol::Percent as u32 => (num, "%"),
                    id if id == KfxSymbol::Px as u32 => (num, "px"),
                    id if id == KfxSymbol::Pt as u32 => {
                        (((num / KFX_PT_PER_CSS_PX) * 1e5).round() / 1e5, "px")
                    }
                    // `lh` counts line heights of `DOCUMENT_LINE_HEIGHT_EM` em each.
                    id if id == KfxSymbol::Lh as u32 => {
                        let em = num * DOCUMENT_LINE_HEIGHT_EM as f64;
                        ((em * 1e5).round() / 1e5, "em")
                    }
                    _ => (num, "em"),
                };

                Some(format!("{}{}", num, unit_str))
            }

            ValueTransform::ParseColor { .. } => {
                let packed = value.as_int()? as u32;
                Some(unpack_argb_to_css(packed))
            }

            ValueTransform::WrapInStruct { field, .. } => {
                // Parse struct { field: N } and extract integer value
                let fields = value.as_struct()?;
                let int_value = get_field_by_symbol(fields, *field)?.as_int()?;
                Some(int_value.to_string())
            }
        }
    }
}

/// A field of an Ion struct, by KfxSymbol.
fn get_field_by_symbol(fields: &[(u64, IonValue)], sym: KfxSymbol) -> Option<&IonValue> {
    fields
        .iter()
        .find(|(k, _)| *k == sym as u64)
        .map(|(_, v)| v)
}

/// Apply a CSS value to an IR `ComputedStyle` field, the inverse of
/// `extract_ir_field`.
pub fn apply_ir_field(ir_style: &mut ir_style::ComputedStyle, field: IrField, css_value: &str) {
    match field {
        IrField::FontWeight => {
            // Parse CSS font-weight (number or keyword)
            ir_style.font_weight = match css_value {
                "bold" => ir_style::FontWeight::BOLD,
                "normal" => ir_style::FontWeight::NORMAL,
                s => s
                    .parse::<u16>()
                    .map(ir_style::FontWeight)
                    .unwrap_or(ir_style::FontWeight::NORMAL),
            };
        }
        IrField::FontStyle => {
            ir_style.font_style = match css_value {
                "italic" => ir_style::FontStyle::Italic,
                "oblique" => ir_style::FontStyle::Oblique,
                _ => ir_style::FontStyle::Normal,
            };
        }
        IrField::FontSize => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.font_size = len;
            }
        }
        IrField::FontVariant => {
            ir_style.font_variant = match css_value {
                "small-caps" => ir_style::FontVariant::SmallCaps,
                _ => ir_style::FontVariant::Normal,
            };
        }
        IrField::TextAlign => {
            ir_style.text_align = match css_value {
                "left" => ir_style::TextAlign::Left,
                "right" => ir_style::TextAlign::Right,
                "center" => ir_style::TextAlign::Center,
                "justify" => ir_style::TextAlign::Justify,
                "start" => ir_style::TextAlign::Start,
                "end" => ir_style::TextAlign::End,
                _ => ir_style::TextAlign::Start,
            };
        }
        IrField::TextIndent => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.text_indent = len;
            }
        }
        IrField::LineHeight => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.line_height = len;
            }
        }
        IrField::MarginTop => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.margin_top = len;
            }
        }
        IrField::MarginBottom => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.margin_bottom = len;
            }
        }
        IrField::MarginLeft => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.margin_left = len;
            }
        }
        IrField::MarginRight => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.margin_right = len;
            }
        }
        IrField::PaddingTop => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.padding_top = len;
            }
        }
        IrField::PaddingBottom => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.padding_bottom = len;
            }
        }
        IrField::PaddingLeft => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.padding_left = len;
            }
        }
        IrField::PaddingRight => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.padding_right = len;
            }
        }
        IrField::Color => {
            if let Some((r, g, b, a)) = parse_css_color(css_value) {
                ir_style.color = Some(ir_style::Color::rgba(r, g, b, a));
            }
        }
        IrField::BackgroundColor => {
            if let Some((r, g, b, a)) = parse_css_color(css_value) {
                ir_style.background_color = Some(ir_style::Color::rgba(r, g, b, a));
            }
        }
        IrField::BackgroundRepeat => {
            if let Some(r) = ir_style::BackgroundRepeat::from_css(css_value) {
                ir_style.background_repeat = r;
            }
        }
        IrField::BackgroundPositionX => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.background_position_x = len;
            }
        }
        // KFX states size per axis; each arm fills its own half of the pair.
        IrField::BackgroundSizeX => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                let y = match ir_style.background_size {
                    ir_style::BackgroundSize::Explicit(_, y) => y,
                    _ => ir_style::Length::Auto,
                };
                ir_style.background_size = ir_style::BackgroundSize::Explicit(len, y);
            }
        }
        IrField::BackgroundSizeY => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                let x = match ir_style.background_size {
                    ir_style::BackgroundSize::Explicit(x, _) => x,
                    _ => ir_style::Length::Auto,
                };
                ir_style.background_size = ir_style::BackgroundSize::Explicit(x, len);
            }
        }
        IrField::BackgroundPositionY => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.background_position_y = len;
            }
        }
        IrField::VerticalAlign | IrField::CellVerticalAlign => {
            if let Some(va) = ir_style::VerticalAlign::from_css(css_value) {
                ir_style.vertical_align = va;
            }
        }
        IrField::TextDecorationUnderline => {
            ir_style.text_decoration_underline = css_value == "underline";
        }
        IrField::TextDecorationStrikethrough => {
            ir_style.text_decoration_line_through = css_value == "line-through";
        }
        IrField::LetterSpacing => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.letter_spacing = len;
            }
        }
        IrField::WordSpacing => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.word_spacing = len;
            }
        }
        IrField::TextTransform => {
            ir_style.text_transform = match css_value {
                "uppercase" => ir_style::TextTransform::Uppercase,
                "lowercase" => ir_style::TextTransform::Lowercase,
                "capitalize" => ir_style::TextTransform::Capitalize,
                _ => ir_style::TextTransform::None,
            };
        }
        IrField::Hyphens => {
            ir_style.hyphens = match css_value {
                "auto" => ir_style::Hyphens::Auto,
                "manual" => ir_style::Hyphens::Manual,
                _ => ir_style::Hyphens::None,
            };
        }
        IrField::WhiteSpace => {
            ir_style.white_space = match css_value {
                "normal" => ir_style::WhiteSpace::Normal,
                "nowrap" => ir_style::WhiteSpace::Nowrap,
                "pre" => ir_style::WhiteSpace::Pre,
                "pre-wrap" => ir_style::WhiteSpace::PreWrap,
                "pre-line" => ir_style::WhiteSpace::PreLine,
                _ => ir_style::WhiteSpace::Normal,
            };
        }
        IrField::UnderlineStyle => {
            ir_style.underline_style = match css_value {
                "solid" => ir_style::DecorationStyle::Solid,
                "dotted" => ir_style::DecorationStyle::Dotted,
                "dashed" => ir_style::DecorationStyle::Dashed,
                "double" => ir_style::DecorationStyle::Double,
                _ => ir_style::DecorationStyle::None,
            };
        }
        IrField::Overline => {
            ir_style.overline = css_value == "solid" || css_value == "true";
        }
        IrField::UnderlineColor => {
            if let Some((r, g, b, a)) = parse_css_color(css_value) {
                ir_style.underline_color = Some(ir_style::Color::rgba(r, g, b, a));
            }
        }
        IrField::Width => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.width = len;
            }
        }
        IrField::Height => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.height = len;
            }
        }
        IrField::MaxWidth => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.max_width = len;
            }
        }
        IrField::MinHeight => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.min_height = len;
            }
        }
        IrField::MinWidth => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.min_width = len;
            }
        }
        IrField::MaxHeight => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.max_height = len;
            }
        }
        IrField::Float => {
            ir_style.float = match css_value {
                "left" => ir_style::Float::Left,
                "right" => ir_style::Float::Right,
                _ => ir_style::Float::None,
            };
        }
        IrField::BreakBefore => {
            ir_style.break_before = match css_value {
                "always" | "page" => ir_style::BreakValue::Always,
                "avoid" => ir_style::BreakValue::Avoid,
                "column" => ir_style::BreakValue::Column,
                _ => ir_style::BreakValue::Auto,
            };
        }
        IrField::BreakAfter => {
            ir_style.break_after = match css_value {
                "always" | "page" => ir_style::BreakValue::Always,
                "avoid" => ir_style::BreakValue::Avoid,
                "column" => ir_style::BreakValue::Column,
                _ => ir_style::BreakValue::Auto,
            };
        }
        IrField::BreakInside => {
            ir_style.break_inside = match css_value {
                "avoid" => ir_style::BreakValue::Avoid,
                _ => ir_style::BreakValue::Auto,
            };
        }
        IrField::BorderStyleTop => {
            ir_style.border_style_top = parse_border_style(css_value);
        }
        IrField::BorderStyleRight => {
            ir_style.border_style_right = parse_border_style(css_value);
        }
        IrField::BorderStyleBottom => {
            ir_style.border_style_bottom = parse_border_style(css_value);
        }
        IrField::BorderStyleLeft => {
            ir_style.border_style_left = parse_border_style(css_value);
        }
        IrField::BorderWidthTop => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.border_width_top = len;
            }
        }
        IrField::BorderWidthRight => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.border_width_right = len;
            }
        }
        IrField::BorderWidthBottom => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.border_width_bottom = len;
            }
        }
        IrField::BorderWidthLeft => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.border_width_left = len;
            }
        }
        IrField::BorderColorTop => {
            if let Some((r, g, b, a)) = parse_css_color(css_value) {
                ir_style.border_color_top = Some(ir_style::Color::rgba(r, g, b, a));
            }
        }
        IrField::BorderColorRight => {
            if let Some((r, g, b, a)) = parse_css_color(css_value) {
                ir_style.border_color_right = Some(ir_style::Color::rgba(r, g, b, a));
            }
        }
        IrField::BorderColorBottom => {
            if let Some((r, g, b, a)) = parse_css_color(css_value) {
                ir_style.border_color_bottom = Some(ir_style::Color::rgba(r, g, b, a));
            }
        }
        IrField::BorderColorLeft => {
            if let Some((r, g, b, a)) = parse_css_color(css_value) {
                ir_style.border_color_left = Some(ir_style::Color::rgba(r, g, b, a));
            }
        }
        IrField::BorderRadiusTopLeft => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.border_radius_top_left = len;
            }
        }
        IrField::BorderRadiusTopRight => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.border_radius_top_right = len;
            }
        }
        IrField::BorderRadiusBottomLeft => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.border_radius_bottom_left = len;
            }
        }
        IrField::BorderRadiusBottomRight => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.border_radius_bottom_right = len;
            }
        }
        IrField::ListStylePosition => {
            ir_style.list_style_position = match css_value {
                "inside" => ir_style::ListStylePosition::Inside,
                _ => ir_style::ListStylePosition::Outside,
            };
        }
        IrField::ListStyleType => {
            ir_style.list_style_type = match css_value {
                "lower-latin" => ir_style::ListStyleType::LowerAlpha,
                "upper-latin" => ir_style::ListStyleType::UpperAlpha,
                other => ir_style::ListStyleType::from_css(other).unwrap_or_default(),
            };
        }
        IrField::FontFamily => {
            ir_style.font_family = Some(css_value.to_string());
        }
        IrField::Language => {
            ir_style.language = Some(css_value.to_string());
        }
        IrField::Visibility => {
            ir_style.visibility = match css_value {
                "hidden" | "collapse" => ir_style::Visibility::Hidden,
                _ => ir_style::Visibility::Visible,
            };
        }
        // BoxAlign: both margins auto, and the property itself. `Length::Auto`
        // is the margin default.
        IrField::BoxAlign => {
            if css_value == "center" {
                ir_style.box_align = ir_style::BoxAlign::Center;
                ir_style.margin_left = ir_style::Length::Auto;
                ir_style.margin_right = ir_style::Length::Auto;
            }
        }
        // SizingBounds: CSS box-sizing
        IrField::SizingBounds => {
            ir_style.box_sizing = match css_value {
                "border-box" => ir_style::BoxSizing::BorderBox,
                _ => ir_style::BoxSizing::ContentBox,
            };
        }
        IrField::Clear => {
            ir_style.clear = match css_value {
                "left" => ir_style::Clear::Left,
                "right" => ir_style::Clear::Right,
                "both" => ir_style::Clear::Both,
                _ => ir_style::Clear::None,
            };
        }
        IrField::Orphans => {
            if let Ok(n) = css_value.parse::<u32>() {
                ir_style.orphans = n;
            }
        }
        IrField::Widows => {
            if let Ok(n) = css_value.parse::<u32>() {
                ir_style.widows = n;
            }
        }
        IrField::WordBreak => {
            ir_style.word_break = match css_value {
                "break-all" => ir_style::WordBreak::BreakAll,
                "keep-all" => ir_style::WordBreak::KeepAll,
                "break-word" => ir_style::WordBreak::BreakWord,
                _ => ir_style::WordBreak::Normal,
            };
        }
        IrField::BorderCollapse => {
            ir_style.border_collapse = match css_value {
                "collapse" => ir_style::BorderCollapse::Collapse,
                _ => ir_style::BorderCollapse::Separate,
            };
        }
        IrField::BorderSpacing => {
            if let Some(len) = parse_css_length_to_ir(css_value) {
                ir_style.border_spacing = len;
            }
        }
        IrField::WritingMode => {
            ir_style.writing_mode = match css_value {
                "vertical-rl" => ir_style::WritingMode::VerticalRl,
                "vertical-lr" => ir_style::WritingMode::VerticalLr,
                _ => ir_style::WritingMode::HorizontalTb,
            };
        }
        IrField::LineBreak => {
            ir_style.line_break = match css_value {
                "normal" => ir_style::LineBreak::Normal,
                "strict" => ir_style::LineBreak::Strict,
                "loose" => ir_style::LineBreak::Loose,
                _ => ir_style::LineBreak::Auto,
            };
        }
        IrField::TextEmphasisStyle => {
            ir_style.text_emphasis_style = match css_value {
                "filled dot" => ir_style::TextEmphasisStyle::FilledDot,
                "open dot" => ir_style::TextEmphasisStyle::OpenDot,
                "filled circle" => ir_style::TextEmphasisStyle::FilledCircle,
                "open circle" => ir_style::TextEmphasisStyle::OpenCircle,
                "filled double-circle" => ir_style::TextEmphasisStyle::FilledDoubleCircle,
                "open double-circle" => ir_style::TextEmphasisStyle::OpenDoubleCircle,
                "filled triangle" => ir_style::TextEmphasisStyle::FilledTriangle,
                "open triangle" => ir_style::TextEmphasisStyle::OpenTriangle,
                "filled sesame" => ir_style::TextEmphasisStyle::FilledSesame,
                "open sesame" => ir_style::TextEmphasisStyle::OpenSesame,
                _ => ir_style::TextEmphasisStyle::None,
            };
        }
        IrField::TextEmphasisColor => {
            if let Some((r, g, b, a)) = parse_css_color(css_value) {
                ir_style.text_emphasis_color = Some(ir_style::Color::rgba(r, g, b, a));
            }
        }
        IrField::TextCombineUpright => {
            ir_style.text_combine_upright = match css_value {
                "all" => ir_style::TextCombineUpright::All,
                _ => ir_style::TextCombineUpright::None,
            };
        }
        IrField::TextOrientation => {
            ir_style.text_orientation = match css_value {
                "upright" => ir_style::TextOrientation::Upright,
                "sideways" | "sideways-right" => ir_style::TextOrientation::Sideways,
                _ => ir_style::TextOrientation::Mixed,
            };
        }
        IrField::TextAlignLast => {
            ir_style.text_align_last = match css_value {
                "start" => ir_style::TextAlignLast::Start,
                "end" => ir_style::TextAlignLast::End,
                "left" => ir_style::TextAlignLast::Left,
                "right" => ir_style::TextAlignLast::Right,
                "center" => ir_style::TextAlignLast::Center,
                "justify" => ir_style::TextAlignLast::Justify,
                _ => ir_style::TextAlignLast::Auto,
            };
        }
    }
}

/// Parse a CSS border-style value to IR BorderStyle.
fn parse_border_style(css_value: &str) -> ir_style::BorderStyle {
    match css_value {
        "solid" => ir_style::BorderStyle::Solid,
        "dotted" => ir_style::BorderStyle::Dotted,
        "dashed" => ir_style::BorderStyle::Dashed,
        "double" => ir_style::BorderStyle::Double,
        "groove" => ir_style::BorderStyle::Groove,
        "ridge" => ir_style::BorderStyle::Ridge,
        "inset" => ir_style::BorderStyle::Inset,
        "outset" => ir_style::BorderStyle::Outset,
        _ => ir_style::BorderStyle::None,
    }
}

/// Parse a CSS length string to IR Length.
fn parse_css_length_to_ir(s: &str) -> Option<ir_style::Length> {
    let (value, unit) = parse_css_length(s)?;
    let value = value as f32;
    Some(match unit.as_str() {
        "px" => ir_style::Length::Px(value),
        "em" => ir_style::Length::Em(value),
        "rem" => ir_style::Length::Rem(value),
        "%" => ir_style::Length::Percent(value),
        // Convert pt to px: 1pt = 96/72 px ≈ 1.333px
        "pt" => ir_style::Length::Px(value * 96.0 / 72.0),
        _ => ir_style::Length::Px(value),
    })
}

/// Import KFX style properties into an IR `ComputedStyle` starting at
/// `doc_writing_mode`; a style's own `writing_mode` overrides it.
pub fn import_kfx_style(
    schema: &StyleSchema,
    props: &[(u64, IonValue)],
    doc_writing_mode: ir_style::WritingMode,
) -> ir_style::ComputedStyle {
    let mut style = ir_style::ComputedStyle {
        writing_mode: doc_writing_mode,
        ..ir_style::ComputedStyle::default()
    };

    // `border_style` / `border_weight` / `border_color` state all four sides.
    let expanded: Vec<(u64, IonValue)> = props
        .iter()
        .flat_map(|(sym, value)| {
            use KfxSymbol as S;
            let sides = match *sym {
                s if s == S::BorderStyle as u64 => Some([
                    S::BorderStyleTop,
                    S::BorderStyleRight,
                    S::BorderStyleBottom,
                    S::BorderStyleLeft,
                ]),
                s if s == S::BorderWeight as u64 => Some([
                    S::BorderWeightTop,
                    S::BorderWeightRight,
                    S::BorderWeightBottom,
                    S::BorderWeightLeft,
                ]),
                s if s == S::BorderColor as u64 => Some([
                    S::BorderColorTop,
                    S::BorderColorRight,
                    S::BorderColorBottom,
                    S::BorderColorLeft,
                ]),
                _ => None,
            };
            match sides {
                Some(sides) => sides
                    .iter()
                    .map(|s| (*s as u64, value.clone()))
                    .collect::<Vec<_>>(),
                None => vec![(*sym, value.clone())],
            }
        })
        .collect();

    for (kfx_symbol, kfx_value) in &expanded {
        // Every rule backed by the KFX symbol applies, in schema order.
        for rule in schema.get_all_by_kfx_symbol(*kfx_symbol) {
            if let Some(css_value) = rule.transform.inverse(kfx_value)
                && let Some(ir_field) = rule.ir_field
            {
                apply_ir_field(&mut style, ir_field, &css_value);
            }
        }
    }

    style
}

/// True for a style KFX export emits as a block container.
pub fn is_block_display(style: &ir_style::ComputedStyle) -> bool {
    matches!(
        style.display,
        ir_style::Display::Block | ir_style::Display::InlineBlock
    )
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::style::{ComputedStyle, Length};

    const WM: ir_style::WritingMode = ir_style::WritingMode::HorizontalTb;

    /// `{ value, unit }`.
    fn dim(value: IonValue, unit: KfxSymbol) -> IonValue {
        IonValue::Struct(vec![
            (KfxSymbol::Value as u64, value),
            (KfxSymbol::Unit as u64, IonValue::Symbol(unit as u64)),
        ])
    }

    /// Each CSS value survives the style it sets, the KFX that exports to and
    /// the style that imports as; a property never stated exports nothing.
    #[test]
    fn css_values_survive_the_trip_through_kfx() {
        for (key, values) in [
            ("font-weight", "bold 100 200 300 500 600 800 900"),
            ("font-style", "italic oblique"),
            ("text-align", "end left right center justify"),
            ("text-transform", "uppercase lowercase capitalize"),
            ("hyphens", "auto none"),
            ("white-space", "nowrap"),
            ("visibility", "hidden"),
            ("float", "left right"),
            ("break-before", "always avoid"),
            ("break-inside", "avoid"),
            ("border-top-style", "solid dashed dotted double groove"),
            ("border-collapse", "collapse"),
            ("letter-spacing", "0.1em -0.05em"),
            ("margin-top", "1.5em 4px"),
            ("border-spacing", "5px"),
            ("color", "#ff0000"),
            ("writing-mode", "vertical-rl vertical-lr"),
        ] {
            let rule = StyleSchema::standard().get_first(key).expect(key);
            let field = rule.ir_field.expect(key);
            assert_eq!(
                extract_ir_field(&ComputedStyle::default(), field, WM),
                None,
                "{key}"
            );
            for css in values.split(' ') {
                let mut style = ComputedStyle::default();
                apply_ir_field(&mut style, field, css);
                let raw = extract_ir_field(&style, field, WM);
                let raw = raw.unwrap_or_else(|| panic!("{key}: {css} is lost"));
                let kfx = rule.transform.apply(&raw).expect(css).to_ion();
                assert_eq!(rule.transform.inverse(&kfx).as_deref(), Some(css), "{key}");
                let props = [(rule.kfx_symbol as u64, kfx)];
                let back = import_kfx_style(StyleSchema::standard(), &props, WM);
                assert_eq!(
                    extract_ir_field(&back, field, WM).as_deref(),
                    Some(css),
                    "{key}"
                );
            }
        }
    }

    #[test]
    fn lengths_parse_with_their_unit() {
        for (css, value, unit) in [
            ("10px", 10.0, "px"),
            ("100%", 100.0, "%"),
            ("  12pt\n", 12.0, "pt"),
            ("-1.5em", -1.5, "em"),
        ] {
            assert_eq!(parse_css_length(css), Some((value, unit.into())), "{css}");
        }
        assert_eq!(parse_css_length("wide"), None);
        assert_eq!(convert_to_pixels(72.0, "pt", 16.0), 96.0);
        assert_eq!(convert_to_pixels(1.0, "in", 16.0), 96.0);
        assert_eq!(convert_to_pixels(100.0, "%", 16.0), 16.0);
    }

    #[test]
    fn colours_parse_from_every_notation() {
        for (css, rgba) in [
            ("#fff", (255, 255, 255, 255)),
            ("#0f08", (0, 255, 0, 136)),
            ("  #ff0000  ", (255, 0, 0, 255)),
            ("#00ff0080", (0, 255, 0, 128)),
            ("BLACK", (0, 0, 0, 255)),
            ("transparent", (0, 0, 0, 0)),
            ("rgb(0, 128, 255)", (0, 128, 255, 255)),
            ("rgba(255, 255, 255, 0.5)", (255, 255, 255, 128)),
            ("rgb(255 255 255 / 0%)", (255, 255, 255, 0)),
            ("rgb(50%, 50%, 50%)", (128, 128, 128, 255)),
        ] {
            assert_eq!(parse_css_color(css), Some(rgba), "{css}");
        }
        assert_eq!(parse_css_color("#ggg"), None);
    }

    /// A colour packs as 0xAARRGGBB.
    #[test]
    fn colours_pack_with_their_alpha() {
        let rule = StyleSchema::standard()
            .get_first("border-top-color")
            .unwrap();
        for (css, packed) in [
            ("#ff0000", 0xFFFF_0000u32),
            ("transparent", 0),
            ("rgba(255,0,0,0.502)", 0x80FF_0000),
        ] {
            assert_eq!(
                rule.transform.apply(css),
                Some(KfxValue::Integer(packed.into()))
            );
            let back = rule.transform.inverse(&IonValue::Int(packed.into()));
            assert_eq!(back.as_deref(), Some(css));
        }
    }

    #[test]
    fn lengths_keep_their_unit_but_for_pixels() {
        use KfxSymbol::{Em, Percent, Pt, Rem};
        let size = ValueTransform::FontSize;
        let kept = ValueTransform::PreserveUnit;
        for (transform, css, value, unit) in [
            (&size, "24px", 1.5, Rem),
            (&size, "12pt", 1.0, Rem),
            (&size, "1.66667em", 1.66667, Em),
            (&size, "150%", 150.0, Percent),
            (&kept, "1px", 0.45, Pt),
            (&kept, "12pt", 12.0, Pt),
            (&kept, "1.5em", 1.5, Em),
            (&kept, "50%", 50.0, Percent),
        ] {
            assert_eq!(
                transform.apply(css),
                Some(KfxValue::Dimensioned { value, unit }),
                "{css}"
            );
        }
        for (value, unit, css) in [
            (IonValue::Float(1.5), Em, "1.5em"),
            (IonValue::Int(2), Em, "2em"),
            (IonValue::Decimal("1.8".into()), Pt, "4px"),
        ] {
            assert_eq!(kept.inverse(&dim(value, unit)).as_deref(), Some(css));
        }
    }

    /// Black text over the reader's default colour, and any black border,
    /// write no colour; black inside a red parent still resets it.
    #[test]
    fn black_is_the_default_text_and_border_colour() {
        use crate::style::{Color, ComputedStyle};
        let wm = ir_style::WritingMode::default();
        let mut black = ComputedStyle::default();
        black.color = Some(Color::rgb(0, 0, 0));
        black.border_color_top = Some(Color::rgb(0, 0, 0));
        assert_eq!(extract_ir_field(&black, IrField::Color, wm), None);
        assert_eq!(extract_ir_field(&black, IrField::BorderColorTop, wm), None);

        let mut red = ComputedStyle::default();
        red.color = Some(Color::rgb(255, 0, 0));
        assert_eq!(
            extract_ir_field_with_parent(&black, &red, IrField::Color, wm),
            Some("#000000".to_string())
        );
    }

    /// A `Color::TRANSPARENT` background extracts as `None`; an opaque one as hex.
    #[test]
    fn a_transparent_background_writes_no_colour() {
        use crate::style::{Color, ComputedStyle};

        let mut styled = ComputedStyle::default();
        styled.background_color = Some(Color::TRANSPARENT);
        assert_eq!(
            extract_ir_field(
                &styled,
                IrField::BackgroundColor,
                ir_style::WritingMode::default()
            ),
            None
        );
        styled.background_color = Some(Color::rgb(255, 255, 204));
        assert_eq!(
            extract_ir_field(
                &styled,
                IrField::BackgroundColor,
                ir_style::WritingMode::default()
            ),
            Some("#ffffcc".to_string())
        );
    }

    /// `border_style` / `border_weight` import onto all four sides.
    #[test]
    fn a_one_field_border_imports_onto_every_side() {
        let props = vec![
            (
                KfxSymbol::BorderStyle as u64,
                IonValue::Symbol(KfxSymbol::Solid as u64),
            ),
            (
                KfxSymbol::BorderWeight as u64,
                dim(IonValue::Float(0.45), KfxSymbol::Pt),
            ),
        ];
        let s = import_kfx_style(StyleSchema::standard(), &props, WM);
        assert_eq!(s.border_style_top, ir_style::BorderStyle::Solid);
        assert_eq!(s.border_style_left, ir_style::BorderStyle::Solid);
        assert_eq!(s.border_width_bottom, Length::Px(1.0));
        assert_eq!(s.border_width_right, Length::Px(1.0));
    }

    /// A style that declares no axis reads the document's; one that does
    /// keeps its own.
    #[test]
    fn an_imported_style_takes_the_document_axis_unless_it_states_one() {
        use ir_style::WritingMode::{HorizontalTb, VerticalRl};
        for (field, value, axis) in [
            (KfxSymbol::FontWeight, KfxSymbol::Bold, VerticalRl),
            (
                KfxSymbol::WritingMode,
                KfxSymbol::HorizontalTb,
                HorizontalTb,
            ),
        ] {
            let props = vec![(field as u64, IonValue::Symbol(value as u64))];
            let style = import_kfx_style(StyleSchema::standard(), &props, VerticalRl);
            assert_eq!(style.writing_mode, axis);
        }
    }

    /// `sizing_bounds` goes with a stated width: `content-box`, CSS's initial
    /// value, or the one authored.
    #[test]
    fn a_stated_width_states_its_sizing_bounds() {
        let mut style = ComputedStyle::default();
        let bounds = |s: &ComputedStyle| extract_ir_field(s, IrField::SizingBounds, WM);
        assert_eq!(bounds(&style), None);
        style.width = Length::Percent(75.0);
        assert_eq!(bounds(&style).as_deref(), Some("content-box"));
        style.box_sizing = ir_style::BoxSizing::BorderBox;
        assert_eq!(bounds(&style).as_deref(), Some("border-box"));
    }

    /// Two authored auto margins centre a box of definite width or max-width.
    /// Unset margins are CSS's initial 0, so such a box sits at the start
    /// edge, as Kindle Previewer leaves it.
    #[test]
    fn auto_margins_centre_a_box_of_definite_width() {
        let auto = Length::Auto;
        let half = Length::Percent(50.0);
        let unset = ComputedStyle::default().margin_left;
        for (left, right, width, max_width, align) in [
            (auto, auto, half, auto, Some("center")),
            (auto, auto, auto, half, Some("center")),
            (auto, auto, auto, auto, None),
            (auto, Length::Px(0.0), half, auto, None),
            (unset, unset, half, auto, None),
        ] {
            let mut style = ComputedStyle::default();
            (style.margin_left, style.margin_right) = (left, right);
            (style.width, style.max_width) = (width, max_width);
            assert_eq!(
                extract_ir_field(&style, IrField::BoxAlign, WM).as_deref(),
                align,
                "{left:?} {right:?} {width:?} {max_width:?}"
            );
        }
    }

    #[test]
    fn auto_margins_on_a_percentage_width_resolve_to_the_split() {
        use crate::style::{ComputedStyle, Length};

        // width: 75% with both margins Auto splits 12.5% to each side.
        let mut style = ComputedStyle::default();
        style.margin_left = Length::Auto;
        style.margin_right = Length::Auto;
        style.width = Length::Percent(75.0);

        let wm = ir_style::WritingMode::default();
        assert_eq!(
            extract_ir_field(&style, IrField::MarginLeft, wm),
            Some("12.5%".to_string())
        );
        assert_eq!(
            extract_ir_field(&style, IrField::MarginRight, wm),
            Some("12.5%".to_string())
        );
    }

    #[test]
    fn auto_margins_resolve_only_against_a_percentage_width() {
        use crate::style::{ComputedStyle, Display, Length};

        let wm = ir_style::WritingMode::default();

        // A Px width yields no split.
        let mut absolute = ComputedStyle::default();
        absolute.margin_left = Length::Auto;
        absolute.margin_right = Length::Auto;
        absolute.width = Length::Px(220.0);
        assert_eq!(extract_ir_field(&absolute, IrField::MarginLeft, wm), None);

        // Percent(100.0) yields no split.
        let mut full = ComputedStyle::default();
        full.margin_left = Length::Auto;
        full.margin_right = Length::Auto;
        full.width = Length::Percent(100.0);
        assert_eq!(extract_ir_field(&full, IrField::MarginLeft, wm), None);

        // Display::Inline yields no split.
        let mut inline = ComputedStyle::default();
        inline.margin_left = Length::Auto;
        inline.margin_right = Length::Auto;
        inline.width = Length::Percent(75.0);
        inline.display = Display::Inline;
        assert_eq!(extract_ir_field(&inline, IrField::MarginLeft, wm), None);

        // A stated margin_left passes through.
        let mut stated = ComputedStyle::default();
        stated.margin_left = Length::Percent(5.0);
        stated.margin_right = Length::Auto;
        stated.width = Length::Percent(75.0);
        assert_eq!(
            extract_ir_field(&stated, IrField::MarginLeft, wm),
            Some("5%".to_string())
        );
        assert_eq!(extract_ir_field(&stated, IrField::MarginRight, wm), None);
    }

    #[test]
    fn inline_boxes_and_table_cells_take_different_vertical_alignments() {
        use crate::style::{ComputedStyle, Display, VerticalAlign};

        let schema = StyleSchema::standard();
        let inline = schema.get("vertical-align").unwrap();
        assert_eq!(inline.len(), 1);
        assert_eq!(inline[0].kfx_symbol, KfxSymbol::BaselineStyle);
        for (css, symbol) in [
            ("super", KfxSymbol::Superscript),
            ("sub", KfxSymbol::Subscript),
            ("middle", KfxSymbol::Center),
            ("top", KfxSymbol::Top),
            ("bottom", KfxSymbol::Bottom),
            ("text-top", KfxSymbol::TextTop),
            ("text-bottom", KfxSymbol::TextBottom),
        ] {
            assert_eq!(
                inline[0].transform.apply(css),
                Some(KfxValue::Symbol(symbol)),
                "{css}"
            );
        }
        let cell = schema.get("yj-vertical-align").unwrap();
        assert_eq!(cell[0].kfx_symbol, KfxSymbol::YjVerticalAlign);
        assert_eq!(cell[0].transform.apply("text-bottom"), None);

        let mode = ir_style::WritingMode::default();
        let image = ComputedStyle {
            display: Display::Inline,
            vertical_align: VerticalAlign::TextBottom,
            ..ComputedStyle::default()
        };
        assert_eq!(
            extract_ir_field(&image, IrField::VerticalAlign, mode).as_deref(),
            Some("text-bottom")
        );
        assert_eq!(
            extract_ir_field(&image, IrField::CellVerticalAlign, mode),
            None
        );
        let td = ComputedStyle {
            display: Display::TableCell,
            vertical_align: VerticalAlign::Middle,
            ..ComputedStyle::default()
        };
        assert_eq!(extract_ir_field(&td, IrField::VerticalAlign, mode), None);
        assert_eq!(
            extract_ir_field(&td, IrField::CellVerticalAlign, mode).as_deref(),
            Some("middle")
        );
    }
}
