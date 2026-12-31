//! IR style → KFX style, for export: what each element's `ComputedStyle`
//! becomes as a `$157 style` fragment.
//!
//! `StyleSchema` maps property by property; the passes here do what depends on
//! more than one property or on the book: the axis a box renders in, the units
//! Kindle Previewer writes (`lh`, percent, the book's `rem`), links, borders
//! and tate-chu-yoko. Their order matters: `inline_axis_box_to_percent` reads
//! the margins the role strips then drop.

use super::collapse::MarginAdjust;
use super::context::ExportContext;
use super::style_schema::{KfxValue, ValueTransform, pack_argb};
use super::symbols::KfxSymbol;
use crate::kfx_metrics::{LH_EM, PT_PER_EM};
use crate::style::{Color, Direction, Length, Shadow, StyleId, ToCss};

/// The `font_family` value naming no typeface of its own; any other value pins one.
const READER_DEFAULT_FONT: &str = "default";

/// `stack` with `READER_DEFAULT_FONT` for its first family, which
/// `document_data` names, and each family once: `booksming, booksming, serif`
/// becomes `default,serif`, as in store books.
fn with_reader_font_first(stack: &str) -> String {
    let face = crate::style::preferred_font_face(stack);
    let compact = crate::style::compact_font_stack(stack);
    let mut families = vec![READER_DEFAULT_FONT];
    for family in compact.split(',') {
        let name = family.trim_matches('"');
        if !name.eq_ignore_ascii_case(face)
            && !families
                .iter()
                .any(|f| f.trim_matches('"').eq_ignore_ascii_case(name))
        {
            families.push(family);
        }
    }
    families.join(",")
}

/// Role-driven property strip applied when converting an IR style for a
/// specific element role (see [`ExportContext::register_block_style`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RoleStrip {
    /// No role-specific stripping.
    #[default]
    None,
    /// Lists shed their start-edge margin, which the renderer's native gutter
    /// replaces, and their start-edge padding, which their items take as
    /// `list_indent`.
    ListIndent,
    /// Items shed the marker their list states for them.
    ListMarker,
    /// Table cells shed authored widths (column_format carries them).
    CellWidth,
    /// Table rows and sections shed `vertical-align`, which their cells carry.
    RowAlign,
}

/// A property set on top of a converted style.
pub type KfxProperty = (KfxSymbol, KfxValue);

/// How a table draws the borders between its cells. CSS inherits them, so
/// every element in a table has them; KFX states them on the table alone.
const TABLE_BORDERS: [KfxSymbol; 3] = [
    KfxSymbol::TableBorderCollapse,
    KfxSymbol::BorderSpacingVertical,
    KfxSymbol::BorderSpacingHorizontal,
];

/// State the shadows of `style`, as Kindle Previewer writes them: one layer as a
/// struct, several under text as a list.
///
/// Previewer drops a box's shadow of several layers, and KFX is only known to
/// take one there, so the topmost stands for them.
fn apply_shadows(
    kfx_style: &mut super::style_registry::ComputedStyle,
    style: &crate::style::ComputedStyle,
    parent: &crate::style::ComputedStyle,
) {
    let draw = |layers: &[Shadow], style: &crate::style::ComputedStyle| -> Vec<KfxValue> {
        layers
            .iter()
            .filter_map(|s| shadow_value(s, s.color.or(style.color).unwrap_or(Color::BLACK)))
            .collect()
    };
    if let Some(top) = draw(&style.box_shadow, style).into_iter().next() {
        kfx_style.set(KfxSymbol::Shadows, top);
    }
    let mut text = draw(&style.text_shadow, style);
    let inherited = draw(&parent.text_shadow, parent);
    if text != inherited {
        let value = match text.len() {
            // KFX has no known `none`: a shadow that cannot be seen undoes the
            // inherited one.
            0 => shadow_struct(&NO_SHADOW, Color::TRANSPARENT),
            1 => text.remove(0),
            _ => KfxValue::List(text),
        };
        kfx_style.set(KfxSymbol::TextShadows, value);
    }
}

const NO_SHADOW: Shadow = Shadow {
    x: Length::Px(0.0),
    y: Length::Px(0.0),
    blur: Length::Px(0.0),
    spread: Length::Px(0.0),
    color: None,
    inset: false,
};

/// `shadow` in `color`, or `None` where that is transparent.
fn shadow_value(shadow: &Shadow, color: Color) -> Option<KfxValue> {
    (color.a != 0).then(|| shadow_struct(shadow, color))
}

fn shadow_struct(shadow: &Shadow, color: Color) -> KfxValue {
    let length = |l: Length| {
        ValueTransform::PreserveUnit
            .apply(&l.to_css_string())
            .unwrap_or(KfxValue::Integer(0))
    };
    let mut fields = vec![
        (KfxSymbol::HorizontalOffset, length(shadow.x)),
        (KfxSymbol::VerticalOffset, length(shadow.y)),
    ];
    for (field, value) in [
        (KfxSymbol::Blur, shadow.blur),
        (KfxSymbol::Spread, shadow.spread),
    ] {
        if value != Length::Px(0.0) {
            fields.push((field, length(value)));
        }
    }
    let argb = pack_argb((color.r, color.g, color.b, color.a));
    fields.push((KfxSymbol::Color, KfxValue::Integer(argb)));
    if shadow.inset {
        fields.push((KfxSymbol::Inset, KfxValue::Bool(true)));
    }
    KfxValue::Struct(fields)
}

/// What a block's `$157 style` is made from.
#[derive(Debug, Clone, Default)]
pub struct BlockStyle<'a> {
    pub style: StyleId,
    /// The style it inherits from: only what differs is stated.
    pub parent: StyleId,
    /// The source's `class`, taken as the style's name where it can be.
    pub class_hint: Option<&'a str>,
    pub strip: RoleStrip,
    /// Properties unset ahead of `extras`.
    pub drop: Vec<KfxSymbol>,
    pub extras: Vec<KfxProperty>,
    pub adjust: MarginAdjust,
}

impl BlockStyle<'_> {
    /// Nothing to change over the converted style.
    fn is_plain(&self) -> bool {
        self.strip == RoleStrip::None
            && self.drop.is_empty()
            && self.extras.is_empty()
            && self.adjust.is_identity()
    }
}

/// What an inline run's style is made from.
#[derive(Debug, Clone, Default)]
pub struct RunStyle<'a> {
    pub style: StyleId,
    /// The style of the block it sits in.
    pub parent: StyleId,
    pub class_hint: Option<&'a str>,
    /// A link's colour goes into its link states.
    pub is_link: bool,
    /// Properties an outer inline applies to the run without the run's own
    /// style inheriting them.
    pub extras: Vec<KfxProperty>,
    /// Styles of the inlines around it whose background and edge it draws,
    /// innermost first.
    pub around: &'a [StyleId],
}

impl ExportContext {
    /// `self.survey.style_writing_mode_baseline` as the IR `WritingMode` enum — the
    /// baseline a style's `writing_mode` override is compared against.
    pub fn ir_style_baseline_writing_mode(&self) -> crate::style::WritingMode {
        kfx_symbol_to_ir_writing_mode(self.survey.style_writing_mode_baseline)
    }

    /// The axis a top-level block inherits: its page's, else the baseline.
    fn inherited_writing_mode(&self) -> crate::style::WritingMode {
        self.page_writing_mode
            .unwrap_or_else(|| self.ir_style_baseline_writing_mode())
    }

    /// The document's writing mode as an IR enum, user-forced or the source's.
    pub fn ir_document_writing_mode(&self) -> crate::style::WritingMode {
        kfx_symbol_to_ir_writing_mode(self.survey.document_writing_mode)
    }

    /// The length in root-em a percentage of the page is of in this document.
    pub(crate) fn page_em(&self) -> f32 {
        crate::kfx_metrics::page_line_em(self.ir_document_writing_mode())
    }

    /// Whether the document writing mode is `vertical-rl` or `vertical-lr`.
    pub fn is_vertical_document(&self) -> bool {
        matches!(
            self.survey.document_writing_mode,
            KfxSymbol::VerticalRl | KfxSymbol::VerticalLr
        )
    }

    /// Whether the document is vertical, or any style of the source.
    pub fn has_vertical_content(&self) -> bool {
        self.is_vertical_document() || self.survey.has_vertical_styles
    }

    /// The axis a style authored in `authored` renders in: the document's for the
    /// source's baseline axis, which a KFX style leaves unstated, else its own.
    pub fn rendered_writing_mode(
        &self,
        authored: crate::style::WritingMode,
    ) -> crate::style::WritingMode {
        if authored == self.ir_style_baseline_writing_mode() {
            self.ir_document_writing_mode()
        } else {
            authored
        }
    }

    /// Rotate a style's physical margins/padding into the axis it renders in: the
    /// document's for a style on the source's baseline axis (a horizontal source
    /// forced to vertical-rl moves `margin-top`/`-bottom` onto `-right`/`-left`).
    fn box_transposed_ir_style<'a>(
        &self,
        ir_style: &'a crate::style::ComputedStyle,
    ) -> std::borrow::Cow<'a, crate::style::ComputedStyle> {
        use crate::style::WritingMode;
        let is_vertical =
            |m: WritingMode| matches!(m, WritingMode::VerticalRl | WritingMode::VerticalLr);
        let source = ir_style.writing_mode;
        let target = self.rendered_writing_mode(source);
        if is_vertical(source) == is_vertical(target) {
            return std::borrow::Cow::Borrowed(ir_style);
        }
        let mut s = ir_style.clone();
        rotate_box_model(&mut s, source, target);
        std::borrow::Cow::Owned(s)
    }

    /// `ir_style` with the box model transposed for the document axis and the
    /// body font from [`Self::reader_font_family`] deferred to the reader's: any
    /// stack headed by the body's face, as Send to Kindle does, not only the
    /// body's own stack (`"F", "F", serif` on a heading over a `"F", serif` body).
    fn prepared_ir_style<'a>(
        &self,
        ir_style: &'a crate::style::ComputedStyle,
    ) -> std::borrow::Cow<'a, crate::style::ComputedStyle> {
        use crate::style::preferred_font_face;
        let mut out = self.box_transposed_ir_style(ir_style);
        if let Some(stack) = out.font_family.as_deref()
            && let Some(body) = self.survey.reader_font_family.as_deref()
            && preferred_font_face(stack).eq_ignore_ascii_case(preferred_font_face(body))
        {
            let deferred = with_reader_font_first(stack);
            out.to_mut().font_family = Some(deferred);
        }
        out
    }

    /// The `layout` symbol for a `type: container` — its children's
    /// block-progression axis, which the document's writing mode governs:
    /// `horizontal` for vertical writing (縦書き), `vertical` for horizontal-tb.
    pub fn container_layout_symbol(&self) -> KfxSymbol {
        match self.survey.document_writing_mode {
            KfxSymbol::VerticalRl | KfxSymbol::VerticalLr => KfxSymbol::Horizontal,
            _ => KfxSymbol::Vertical,
        }
    }

    /// Register a style the export makes up, with an optional source-class hint — the
    /// originating element's `class`, taken as the KFX style symbol when it is a
    /// single valid unclaimed identifier. See `StyleRegistry::register_with_hint`.
    pub fn register_ir_style(
        &mut self,
        ir_style: &crate::style::ComputedStyle,
        class_hint: Option<&str>,
    ) -> u64 {
        let kfx_style = self.build_ir_style(ir_style);
        self.style_registry
            .register_with_hint(kfx_style, class_hint, &mut self.symbols)
    }

    /// The KFX properties an IR style states, for a caller outside a
    /// `$157 style` fragment — a table's `column_format` states its geometry
    /// inline.
    pub fn kfx_properties(&self, ir_style: &crate::style::ComputedStyle) -> Vec<KfxProperty> {
        self.build_ir_style(ir_style).iter().cloned().collect()
    }

    fn build_ir_style(
        &self,
        ir_style: &crate::style::ComputedStyle,
    ) -> crate::formats::kfx::style_registry::ComputedStyle {
        self.build_ir_style_inner(ir_style, None, false, Default::default())
    }

    fn build_ir_style_inner(
        &self,
        ir_style: &crate::style::ComputedStyle,
        parent: Option<&crate::style::ComputedStyle>,
        is_link: bool,
        inline: crate::formats::kfx::collapse::InlineBox,
    ) -> crate::formats::kfx::style_registry::ComputedStyle {
        let schema = crate::formats::kfx::style_schema::StyleSchema::standard();
        let mut builder = crate::formats::kfx::style_registry::StyleBuilder::new(schema);
        let ir_style = self.prepared_ir_style(ir_style);
        let parent_prepared = parent.map(|p| self.prepared_ir_style(p));
        let baseline_wm = parent_prepared
            .as_deref()
            .map_or(self.inherited_writing_mode(), |p| p.writing_mode);
        let default = crate::style::ComputedStyle::default();
        let parent_ref = parent_prepared.as_deref().unwrap_or(&default);
        builder.ingest_ir_style_with_parent(&ir_style, parent_ref, baseline_wm);
        let mut kfx_style = builder.build();
        if parent.is_none()
            && !is_link
            && ir_style.text_align == crate::style::TextAlign::Start
            && self.chapter_root_text_align != crate::style::TextAlign::Start
        {
            kfx_style.set(KfxSymbol::TextAlignment, KfxValue::Symbol(KfxSymbol::Start));
        }
        if parent.is_none()
            && !is_link
            && ir_style.direction == Direction::Ltr
            && self.chapter_root_direction == Direction::Rtl
        {
            kfx_style.set(KfxSymbol::BidiDirection, KfxValue::Symbol(KfxSymbol::Ltr));
        }
        if is_link {
            move_link_colour_into_states(&mut kfx_style, &ir_style, parent_ref);
        }
        // A block paints its background as `fill_color`, a span as
        // `text_background_color`; Kindle Previewer writes only the one.
        if ir_style.display == crate::style::Display::Inline {
            kfx_style.unset(KfxSymbol::FillColor);
            // Orphans and widows count a block's lines; a run inherits them
            // from its paragraph but has no lines of its own to keep.
            kfx_style.unset(KfxSymbol::KeepLinesTogether);
        } else {
            kfx_style.unset(KfxSymbol::TextBackgroundColor);
        }
        for symbol in TABLE_BORDERS {
            kfx_style.unset(symbol);
        }
        merge_uniform_borders(&mut kfx_style);
        self.scale_font_size(&mut kfx_style, &ir_style, parent_prepared.as_deref());
        line_height_to_lh(&mut kfx_style, &ir_style, self.survey.normal_line_em);
        if ir_style.display != crate::style::Display::Inline {
            let wm = self.rendered_writing_mode(ir_style.writing_mode);
            block_axis_box_to_lh(
                &mut kfx_style,
                &ir_style,
                wm,
                self.page_em(),
                self.survey.normal_line_em,
            );
            inline_axis_box_to_percent(&mut kfx_style, &ir_style, wm, self.page_em(), inline);
        }
        // Text combines only in a vertical line: the line the run sits in
        // is its parent's, since a tate-chu-yoko run often declares
        // `horizontal-tb` itself. Kindle Previewer drops it in horizontal text.
        if self.rendered_writing_mode(baseline_wm) == crate::style::WritingMode::HorizontalTb {
            kfx_style.unset(KfxSymbol::TextCombine);
        }
        finalize_tatechuyoko(&mut kfx_style);
        // The book's direction stands in where the page states none of its own.
        let rtl = ir_style.direction == Direction::Rtl
            || (self.chapter_root_direction == Direction::Ltr
                && self.survey.document_direction == KfxSymbol::Rtl);
        resolve_logical_alignment(&mut kfx_style, rtl);
        self.apply_background_image(&ir_style, &mut kfx_style);
        apply_shadows(&mut kfx_style, &ir_style, parent_ref);
        kfx_style
    }

    /// The [`TABLE_BORDERS`] of a table styled `ir_style`, which its converted
    /// style leaves out.
    pub fn table_borders(&self, ir_style: &crate::style::ComputedStyle) -> Vec<KfxProperty> {
        let schema = crate::formats::kfx::style_schema::StyleSchema::standard();
        let mut builder = crate::formats::kfx::style_registry::StyleBuilder::new(schema);
        builder.ingest_ir_style_with_parent(
            ir_style,
            &crate::style::ComputedStyle::default(),
            ir_style.writing_mode,
        );
        let style = builder.build();
        TABLE_BORDERS
            .into_iter()
            .filter_map(|symbol| Some((symbol, style.get(symbol)?.clone())))
            .collect()
    }

    /// Scale an absolute `rem` font size by [`Self::font_scale`]. A block
    /// whose size the parent diff left unstated still states it when the
    /// scaled size differs from what it inherits (the reader's own 1rem at the
    /// top level), so text at the old 16px default does not shrink with the
    /// dominant size.
    fn scale_font_size(
        &self,
        kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
        ir_style: &crate::style::ComputedStyle,
        parent: Option<&crate::style::ComputedStyle>,
    ) {
        use crate::formats::kfx::collapse::font_size_abs_em;
        let scale = self.survey.font_scale;
        let rem = |v: f64| KfxValue::Dimensioned {
            value: (v * 1e5).round() / 1e5,
            unit: KfxSymbol::Rem,
        };
        // An `auto` size means no ancestor set one: the reader's 1rem.
        let inherited = parent
            .filter(|p| p.font_size != crate::style::Length::Auto)
            .map_or(1.0, |p| font_size_abs_em(p) as f64 * scale);
        let own = match kfx_style.get(KfxSymbol::FontSize).cloned() {
            Some(KfxValue::Dimensioned {
                value,
                unit: KfxSymbol::Rem,
            }) => value * scale,
            Some(_) => return,
            None if ir_style.display != crate::style::Display::Inline
                && (scale - 1.0).abs() > 1e-6 =>
            {
                font_size_abs_em(ir_style) as f64 * scale
            }
            None => return,
        };
        // The size it inherits anyway goes unstated, as Previewer leaves it.
        // A span keeps its own: it may sit in a block of another size.
        if (own - inherited).abs() > 1e-4 || ir_style.display == crate::style::Display::Inline {
            kfx_style.set(KfxSymbol::FontSize, rem(own));
        } else {
            kfx_style.unset(KfxSymbol::FontSize);
        }
    }

    /// Attach the style's background picture. KFX names it with a symbol
    /// pointing at an `external_resource`, minted in Pass 1; a name the book
    /// does not ship resolves to nothing and drops.
    fn apply_background_image(
        &self,
        ir_style: &crate::style::ComputedStyle,
        kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
    ) {
        if let Some(src) = ir_style.background_image.as_deref()
            && let Some(name) = self.resource_registry.get_name(src)
            && let Some(symbol) = self.symbols.get(name)
        {
            kfx_style.set(KfxSymbol::BackgroundImage, KfxValue::SymbolId(symbol));
        }
    }

    /// Look up or build the memoized base KFX style for `(style_id, parent_id)`,
    /// a block's placed at `inline` across the page.
    fn build_memoized_ir_style(
        &mut self,
        style_id: StyleId,
        parent_id: StyleId,
        style_pool: &crate::style::StylePool,
        class_hint: Option<&str>,
        is_link: bool,
        inline: crate::formats::kfx::collapse::InlineBox,
    ) -> Option<crate::formats::kfx::style_registry::ComputedStyle> {
        // An unstyled block still states its size when the book's dominant
        // size is not the reader's 1rem (see `scale_font_size`), and its line
        // height when `normal` is not the 1lh of the body text. HTML gives
        // each element its computed style, so on a vertical page of one the
        // default style is one that states `horizontal-tb`.
        let states_axis = self.survey.html_source
            && self.inherited_writing_mode() != crate::style::WritingMode::HorizontalTb;
        if style_id == StyleId::DEFAULT
            && parent_id == StyleId::DEFAULT
            && !is_link
            && !states_axis
            && !self.normal_line_differs()
            && (self.survey.font_scale - 1.0).abs() < 1e-6
        {
            return None;
        }
        let key = (
            style_id,
            parent_id,
            class_hint.map(str::to_string),
            is_link,
            (inline.inset.to_bits(), inline.left_inset),
        );
        if let Some(cached) = self.ir_style_memo.get(&key) {
            return Some(cached.clone());
        }
        let default_style = crate::style::ComputedStyle::default();
        let ir_style = if style_id == StyleId::DEFAULT {
            &default_style
        } else {
            style_pool.get(style_id)?
        };
        let parent = (parent_id != StyleId::DEFAULT)
            .then(|| style_pool.get(parent_id))
            .flatten();
        let mut built = self.build_ir_style_inner(ir_style, parent, is_link, inline);
        // A block with no parent to differ from inherits the 1lh of the
        // document, the body text's line height.
        if parent.is_none()
            && !is_link
            && ir_style.display != crate::style::Display::Inline
            && ir_style.line_height == crate::style::Length::Auto
            && self.normal_line_differs()
        {
            self.state_line_height(&mut built, ir_style);
        }
        self.ir_style_memo.insert(key, built.clone());
        Some(built)
    }

    /// Whether `line-height: normal` is another height than the body text's,
    /// which the export makes 1lh. A KFX source leaves 1lh unstated itself.
    fn normal_line_differs(&self) -> bool {
        let normal = line_height_lh(
            &crate::style::ComputedStyle::default(),
            self.survey.normal_line_em,
        );
        self.survey.html_source && normal != self.survey.body_line_height_lh
    }

    fn state_line_height(
        &self,
        kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
        ir_style: &crate::style::ComputedStyle,
    ) {
        kfx_style.set(
            KfxSymbol::LineHeight,
            KfxValue::Dimensioned {
                value: line_height_lh(ir_style, self.survey.normal_line_em),
                unit: KfxSymbol::Lh,
            },
        );
    }

    /// The default style's symbol, recorded as cited. Every element resolving
    /// to `s0` takes it from here, and `drain_to_ion` emits the fragment for a
    /// book that has one.
    pub fn cite_default_style(&mut self) -> u64 {
        self.style_registry.cite_default();
        self.default_style_symbol
    }

    /// State the language `style_id` inherits where it is not the book's: a
    /// style stating none is stamped with the book's by `drain_to_ion`. A
    /// `text_combine` style takes its language from the text around it.
    fn state_foreign_language(
        &self,
        kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
        style_id: StyleId,
        style_pool: &crate::style::StylePool,
    ) {
        use crate::formats::kfx::metadata::{classify_cjk_language, normalize_language_tag};
        let book = &self.survey.content_language;
        if !book.is_empty()
            && kfx_style.get(KfxSymbol::Language).is_none()
            && kfx_style.get(KfxSymbol::TextCombine).is_none()
            && let Some(lang) = style_pool.get(style_id).and_then(|s| s.language.as_deref())
            && classify_cjk_language(lang) != classify_cjk_language(book)
        {
            kfx_style.set(
                KfxSymbol::Language,
                KfxValue::String(normalize_language_tag(lang)),
            );
        }
    }

    /// The default style for loose text under a node styled `parent`, stating
    /// the node's language where it is not the book's.
    pub fn default_text_style(
        &mut self,
        parent: StyleId,
        style_pool: &crate::style::StylePool,
    ) -> u64 {
        let mut style = crate::formats::kfx::style_registry::ComputedStyle::new();
        self.state_foreign_language(&mut style, parent, style_pool);
        // An empty style resolves to the default one.
        self.style_registry
            .register_with_hint(style, None, &mut self.symbols)
    }

    /// The default style for loose text of a `<body>` styled `body`: with no
    /// container to inherit from, it states the body's line height where that
    /// is not the 1lh of the book's text.
    pub fn default_body_text_style(
        &mut self,
        body: StyleId,
        style_pool: &crate::style::StylePool,
    ) -> u64 {
        let mut style = crate::formats::kfx::style_registry::ComputedStyle::new();
        self.state_foreign_language(&mut style, body, style_pool);
        let default = crate::style::ComputedStyle::default();
        let ir_style = style_pool.get(body).unwrap_or(&default);
        if ir_style.direction == Direction::Rtl {
            style.set(KfxSymbol::BidiDirection, KfxValue::Symbol(KfxSymbol::Rtl));
        }
        if self.survey.html_source
            && line_height_lh(ir_style, self.survey.normal_line_em)
                != self.survey.body_line_height_lh
        {
            self.state_line_height(&mut style, ir_style);
        }
        self.style_registry
            .register_with_hint(style, None, &mut self.symbols)
    }

    /// The default style for the text of a container styled `container`, stating
    /// the container's language where it is not the book's.
    pub fn default_style_within(&mut self, container: Option<u64>) -> u64 {
        use crate::formats::kfx::metadata::classify_cjk_language;
        let book = &self.survey.content_language;
        let foreign = container
            .and_then(|symbol| self.style_registry.language(symbol))
            .filter(|lang| {
                !book.is_empty() && classify_cjk_language(lang) != classify_cjk_language(book)
            })
            .map(str::to_string);
        let Some(lang) = foreign else {
            return self.cite_default_style();
        };
        let mut style = crate::formats::kfx::style_registry::ComputedStyle::new();
        style.set(KfxSymbol::Language, KfxValue::String(lang));
        self.style_registry
            .register_with_hint(style, None, &mut self.symbols)
    }

    /// Register an inline run's style, the properties it states over `parent`,
    /// and return its symbol.
    pub fn register_run_style(
        &mut self,
        run: RunStyle<'_>,
        style_pool: &crate::style::StylePool,
    ) -> u64 {
        let mut enclosed = None;
        // A run its block took over draws its background on the block.
        for outer in run.around.iter().filter(|id| **id != run.parent) {
            if let Some(outer) = style_pool.get(*outer) {
                enclosed
                    .get_or_insert_with(|| style_pool.get(run.style).cloned().unwrap_or_default())
                    .take_inline_box(outer);
            }
        }
        let built = match enclosed {
            Some(style) => {
                let parent = (run.parent != StyleId::DEFAULT)
                    .then(|| style_pool.get(run.parent))
                    .flatten();
                Some(self.build_ir_style_inner(&style, parent, run.is_link, Default::default()))
            }
            None => self.build_memoized_ir_style(
                run.style,
                run.parent,
                style_pool,
                run.class_hint,
                run.is_link,
                Default::default(),
            ),
        };
        if built.is_none() && run.extras.is_empty() {
            return self.cite_default_style();
        }
        let mut kfx_style = built.unwrap_or_default();
        self.state_foreign_language(&mut kfx_style, run.style, style_pool);
        for (symbol, value) in run.extras {
            kfx_style.set(symbol, value);
        }
        self.style_registry
            .register_with_hint(kfx_style, run.class_hint, &mut self.symbols)
    }

    /// The style of a drop cap's letter: its face and colour. The block's
    /// `dropcap_*` states its size and place. `None` where it looks as the
    /// block does.
    pub fn register_drop_cap_style(
        &mut self,
        style_id: StyleId,
        parent_id: StyleId,
        style_pool: &crate::style::StylePool,
    ) -> Option<u64> {
        let look = [
            KfxSymbol::FontFamily,
            KfxSymbol::FontWeight,
            KfxSymbol::FontStyle,
            KfxSymbol::TextColor,
        ];
        let built = self.build_memoized_ir_style(
            style_id,
            parent_id,
            style_pool,
            None,
            false,
            Default::default(),
        )?;
        let mut kfx_style = crate::formats::kfx::style_registry::ComputedStyle::default();
        for (symbol, value) in built.iter().filter(|(symbol, _)| look.contains(symbol)) {
            kfx_style.set(*symbol, value.clone());
        }
        if !kfx_style.is_empty() {
            self.state_foreign_language(&mut kfx_style, style_id, style_pool);
        }
        (!kfx_style.is_empty()).then(|| {
            self.style_registry
                .register_with_hint(kfx_style, None, &mut self.symbols)
        })
    }

    /// Whether a run styled `style_id` inside a block styled `parent_id`
    /// states nothing its block does not, so a style_event for it would change
    /// nothing.
    pub fn inline_style_adds_nothing(
        &mut self,
        style_id: StyleId,
        parent_id: StyleId,
        style_pool: &crate::style::StylePool,
    ) -> bool {
        style_id == parent_id
            || self
                .build_memoized_ir_style(
                    style_id,
                    parent_id,
                    style_pool,
                    None,
                    false,
                    Default::default(),
                )
                .is_none_or(|s| s.is_empty())
    }

    /// The properties a run styled `style_id` states over its block styled
    /// `parent_id`, to be set on the block itself, as Send to Kindle folds a
    /// run spanning a whole paragraph. `None` where a length is among them:
    /// a run's `em` is its block's, and would change meaning on the block.
    pub fn inline_style_delta(
        &mut self,
        style_id: StyleId,
        parent_id: StyleId,
        style_pool: &crate::style::StylePool,
    ) -> Option<Vec<KfxProperty>> {
        let delta = self.build_memoized_ir_style(
            style_id,
            parent_id,
            style_pool,
            None,
            false,
            Default::default(),
        )?;
        if delta.is_empty()
            || delta.iter().any(|(symbol, v)| {
                // The block's direction is where its lines start too.
                *symbol == KfxSymbol::BidiDirection || matches!(v, KfxValue::Dimensioned { .. })
            })
        {
            return None;
        }
        Some(delta.iter().cloned().collect())
    }

    /// Register a block's style and return its symbol. The order is fixed: the
    /// base conversion, collapsed margins, the role's strip, `lh` units, then
    /// `drop` and `extras`, which have the last word.
    pub fn register_block_style(
        &mut self,
        block: BlockStyle<'_>,
        style_pool: &crate::style::StylePool,
    ) -> u64 {
        if block.is_plain() {
            let run = RunStyle {
                style: block.style,
                parent: block.parent,
                class_hint: block.class_hint,
                ..Default::default()
            };
            return self.register_run_style(run, style_pool);
        }
        let mut kfx_style = self
            .build_memoized_ir_style(
                block.style,
                block.parent,
                style_pool,
                block.class_hint,
                false,
                block.adjust.inline,
            )
            .unwrap_or_default();
        let ir_style = style_pool.get(block.style);
        let wm = ir_style
            .map(|s| self.rendered_writing_mode(s.writing_mode))
            .unwrap_or_else(|| self.ir_style_baseline_writing_mode());
        if !block.adjust.is_identity() {
            set_collapsed_margins(
                &mut kfx_style,
                ir_style,
                wm,
                block.adjust,
                self.survey.normal_line_em,
            );
        }
        strip_for_role(&mut kfx_style, block.strip, wm);
        // The collapsed margins are in em; restate the block axis in lh.
        if let Some(ir_style) = ir_style {
            block_axis_box_to_lh(
                &mut kfx_style,
                ir_style,
                wm,
                self.page_em(),
                self.survey.normal_line_em,
            );
        }
        self.state_foreign_language(&mut kfx_style, block.style, style_pool);
        for symbol in block.drop {
            kfx_style.unset(symbol);
        }
        for (symbol, value) in block.extras {
            kfx_style.set(symbol, value);
        }
        self.style_registry
            .register_with_hint(kfx_style, block.class_hint, &mut self.symbols)
    }

    /// Register the bare tate-chu-yoko (縦中横) style and return its symbol. It
    /// carries `text_combine_upright: all`; `finalize_tatechuyoko` completes it.
    /// The style applies to a nested `render: inline` element.
    pub fn register_tatechuyoko_style(&mut self) -> u64 {
        let s = crate::style::ComputedStyle {
            text_combine_upright: crate::style::TextCombineUpright::All,
            ..Default::default()
        };
        self.register_ir_style(&s, None)
    }

    /// Register the bare `nobreak: true` (`white-space: nowrap`) style and
    /// return its symbol, for inline `style_events` gluing a character to a
    /// following vertical ellipsis (`……`).
    pub fn register_nobreak_style(&mut self) -> u64 {
        let mut kfx_style = crate::formats::kfx::style_registry::ComputedStyle::new();
        kfx_style.set(KfxSymbol::Nobreak, KfxValue::Bool(true));
        self.style_registry
            .register_with_hint(kfx_style, None, &mut self.symbols)
    }
}

/// Set the block-axis margins margin collapsing settled on.
fn set_collapsed_margins(
    kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
    ir_style: Option<&crate::style::ComputedStyle>,
    wm: crate::style::WritingMode,
    adjust: MarginAdjust,
    normal_line_em: f32,
) {
    let (start_sym, end_sym) = match wm {
        crate::style::WritingMode::HorizontalTb => (KfxSymbol::MarginTop, KfxSymbol::MarginBottom),
        crate::style::WritingMode::VerticalRl => (KfxSymbol::MarginRight, KfxSymbol::MarginLeft),
        crate::style::WritingMode::VerticalLr => (KfxSymbol::MarginLeft, KfxSymbol::MarginRight),
    };
    let abs_font = ir_style
        .map(crate::formats::kfx::collapse::font_size_abs_em)
        .unwrap_or(1.0);
    for (sym, opt) in [
        (start_sym, adjust.start_abs_em),
        (end_sym, adjust.end_abs_em),
    ] {
        if let Some(v) = opt {
            if v == 0.0 {
                kfx_style.unset(sym);
            } else {
                let em = ((v / abs_font) as f64 * 1e5).round() / 1e5;
                kfx_style.set(
                    sym,
                    KfxValue::Dimensioned {
                        value: em,
                        unit: KfxSymbol::Em,
                    },
                );
            }
        }
    }
    if adjust.start_extra_lh > 0.0 {
        let own_lh_em = ir_style.map_or(normal_line_em, |s| {
            crate::formats::kfx::collapse::own_line_height_em(s, normal_line_em)
        });
        add_lh_to_margin(kfx_style, start_sym, adjust.start_extra_lh, own_lh_em);
    }
}

/// Drop what an element's role has stated elsewhere.
fn strip_for_role(
    kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
    strip: RoleStrip,
    wm: crate::style::WritingMode,
) {
    match strip {
        RoleStrip::None => {}
        RoleStrip::ListIndent => match wm {
            crate::style::WritingMode::VerticalRl | crate::style::WritingMode::VerticalLr => {
                kfx_style.unset(KfxSymbol::PaddingTop);
            }
            crate::style::WritingMode::HorizontalTb => {
                kfx_style.unset(KfxSymbol::MarginLeft);
                kfx_style.unset(KfxSymbol::PaddingLeft);
            }
        },
        RoleStrip::ListMarker => {
            kfx_style.unset(KfxSymbol::ListStyle);
            kfx_style.unset(KfxSymbol::ListStylePosition);
        }
        RoleStrip::RowAlign => {
            kfx_style.unset(KfxSymbol::BaselineStyle);
        }
        RoleStrip::CellWidth => {
            kfx_style.unset(KfxSymbol::Width);
            kfx_style.unset(KfxSymbol::MinWidth);
            kfx_style.unset(KfxSymbol::MaxWidth);
        }
    }
}

/// [`own_line_height_em`](crate::formats::kfx::collapse::own_line_height_em)
/// in `lh` of 1.2em, to the precision KFX states it in.
pub(crate) fn line_height_lh(style: &crate::style::ComputedStyle, normal_em: f32) -> f64 {
    let own = crate::formats::kfx::collapse::own_line_height_em(style, normal_em);
    (own as f64 / LH_EM * 1e5).round() / 1e5
}

/// Write a stated `line_height` as Kindle Previewer does: in `lh`, where 1lh
/// is CSS `normal` (1.2em), so `line-height: 1.5` is 1.25lh and the reader's
/// line-spacing setting scales it.
fn line_height_to_lh(
    kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
    ir_style: &crate::style::ComputedStyle,
    normal_line_em: f32,
) {
    if kfx_style.get(KfxSymbol::LineHeight).is_none() {
        return;
    }
    kfx_style.set(
        KfxSymbol::LineHeight,
        KfxValue::Dimensioned {
            value: line_height_lh(ir_style, normal_line_em),
            unit: KfxSymbol::Lh,
        },
    );
}

/// Write the margins and padding on a style's block axis in `lh`, as Kindle
/// Previewer does, so they follow the reader's line-spacing setting: the
/// length in the element's own em over its own line height (1.5em at the
/// default 1.2 is 1.25lh, at `line-height: 1.5` 1lh). Points count against
/// the CSS font size (12pt is 1em at 16px), a percentage against the page's
/// `page_em`. The inline axis keeps its units.
fn block_axis_box_to_lh(
    kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
    ir_style: &crate::style::ComputedStyle,
    wm: crate::style::WritingMode,
    page_em: f32,
    normal_line_em: f32,
) {
    use crate::style::WritingMode;
    let syms = match wm {
        WritingMode::HorizontalTb => [
            KfxSymbol::MarginTop,
            KfxSymbol::MarginBottom,
            KfxSymbol::PaddingTop,
            KfxSymbol::PaddingBottom,
        ],
        WritingMode::VerticalRl | WritingMode::VerticalLr => [
            KfxSymbol::MarginRight,
            KfxSymbol::MarginLeft,
            KfxSymbol::PaddingRight,
            KfxSymbol::PaddingLeft,
        ],
    };
    let abs = crate::formats::kfx::collapse::font_size_abs_em(ir_style) as f64;
    let lh_em = crate::formats::kfx::collapse::own_line_height_em(ir_style, normal_line_em) as f64;
    for sym in syms {
        let Some(KfxValue::Dimensioned { value, unit }) = kfx_style.get(sym).cloned() else {
            continue;
        };
        let em = match unit {
            KfxSymbol::Em => value,
            KfxSymbol::Rem => value / abs,
            KfxSymbol::Pt => value / PT_PER_EM / abs,
            KfxSymbol::Px => value / 16.0 / abs,
            KfxSymbol::Percent => value / 100.0 * page_em as f64 / abs,
            _ => continue,
        };
        kfx_style.set(
            sym,
            KfxValue::Dimensioned {
                value: (em / lh_em * 1e5).round() / 1e5,
                unit: KfxSymbol::Lh,
            },
        );
    }
}

/// Write horizontal text's inline-axis margins, padding and indent as Kindle
/// Previewer does: as a percentage of a page of `page_em`, so a
/// quotation block keeps its width when the reader enlarges the font. A
/// length counts in points first: own em against the CSS font size, rem as
/// 12pt, px as 0.45pt. The percentage is of the containing block, what
/// `inline.inset` leaves of the page, and keeps three decimals, a half
/// rounded up.
///
/// `text_indent` takes the same percentage beside a left margin or padding,
/// its own or an ancestor's (the body's too), where the two must cancel on
/// the first line, and always when negative: a hanging indent hangs against
/// some margin. A positive indent with no margin stays in own em, as
/// Previewer writes it.
fn inline_axis_box_to_percent(
    kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
    ir_style: &crate::style::ComputedStyle,
    wm: crate::style::WritingMode,
    page_em: f32,
    inline: crate::formats::kfx::collapse::InlineBox,
) {
    if wm != crate::style::WritingMode::HorizontalTb {
        return;
    }
    let abs = crate::formats::kfx::collapse::font_size_abs_em(ir_style) as f64;
    let page_em = page_em as f64;
    // The containing block's share of the page.
    let width = 1.0 - inline.inset as f64;
    // A length in root-em (12pt), or `None` for a unit it does not take.
    let root_em = |value: f64, unit: KfxSymbol, percent_of_container: bool| match unit {
        KfxSymbol::Em => Some(value * abs),
        KfxSymbol::Rem => Some(value),
        KfxSymbol::Pt => Some(value / PT_PER_EM),
        KfxSymbol::Px => Some(value / 16.0),
        KfxSymbol::Percent if percent_of_container => Some(value / 100.0 * page_em * width),
        _ => None,
    };
    let percent = |root_em: f64| KfxValue::Dimensioned {
        value: (root_em * 1e5 / page_em / width + 0.5 + 1e-7).floor() / 1000.0,
        unit: KfxSymbol::Percent,
    };
    for sym in [
        KfxSymbol::MarginLeft,
        KfxSymbol::MarginRight,
        KfxSymbol::PaddingLeft,
        KfxSymbol::PaddingRight,
    ] {
        if let Some(KfxValue::Dimensioned { value, unit }) = kfx_style.get(sym).cloned()
            && let Some(r) = root_em(value, unit, false)
        {
            kfx_style.set(sym, percent(r));
        }
    }
    let Some(KfxValue::Dimensioned { value, unit }) = kfx_style.get(KfxSymbol::TextIndent).cloned()
    else {
        return;
    };
    let Some(indent) = root_em(value, unit, true) else {
        return;
    };
    let has_margin = inline.left_inset
        || [KfxSymbol::MarginLeft, KfxSymbol::PaddingLeft]
        .into_iter()
        .any(|sym| {
            matches!(kfx_style.get(sym), Some(KfxValue::Dimensioned { value, .. }) if *value != 0.0)
        });
    let indent = if has_margin || indent < 0.0 {
        percent(indent)
    } else {
        KfxValue::Dimensioned {
            value: (indent / abs * 1e5).round() / 1e5,
            unit: KfxSymbol::Em,
        }
    };
    kfx_style.set(KfxSymbol::TextIndent, indent);
}

/// Add `extra_lh` of block-start space to the margin at `sym`: in `lh` alone
/// where the style has no margin there, as Kindle Previewer writes it, and
/// otherwise with an `em` margin turned into `lh` through the element's own
/// line height (`own_lh_em`).
fn add_lh_to_margin(
    kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
    sym: KfxSymbol,
    extra_lh: f32,
    own_lh_em: f32,
) {
    let existing_lh = match kfx_style.get(sym) {
        None => 0.0,
        Some(KfxValue::Dimensioned { value, unit }) => match unit {
            KfxSymbol::Lh => *value as f32,
            KfxSymbol::Em | KfxSymbol::Rem => *value as f32 / own_lh_em,
            KfxSymbol::Px => *value as f32 / 16.0 / own_lh_em,
            // A margin in a unit with no line-height equivalent stays as is.
            _ => return,
        },
        Some(_) => return,
    };
    let total = ((existing_lh + extra_lh) as f64 * 1e5).round() / 1e5;
    kfx_style.set(
        sym,
        KfxValue::Dimensioned {
            value: total,
            unit: KfxSymbol::Lh,
        },
    );
}

/// Write a link's colour as Kindle's own conversions do: inside
/// `link_unvisited_style` and `link_visited_style`, never as the link's
/// `text_color`. A link coloured as the text it would inherit (the parent's
/// colour, black where none is set) carries no colour at all.
fn move_link_colour_into_states(
    kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
    ir_style: &crate::style::ComputedStyle,
    parent: &crate::style::ComputedStyle,
) {
    let inherited = parent.color.unwrap_or(crate::style::Color::BLACK);
    let colour = kfx_style.get(KfxSymbol::TextColor).cloned();
    kfx_style.unset(KfxSymbol::TextColor);
    if ir_style.color.is_none_or(|c| c == inherited) {
        return;
    }
    if let Some(KfxValue::Integer(argb)) = colour {
        for state in [KfxSymbol::LinkUnvisitedStyle, KfxSymbol::LinkVisitedStyle] {
            kfx_style.set(
                state,
                KfxValue::StructField {
                    field: KfxSymbol::TextColor,
                    value: argb,
                },
            );
        }
    }
}

/// Resolve a logical `text_alignment` (`start`, `end`) to the physical side
/// the inline direction puts it on, as Kindle's own conversions write it:
/// `end` is `right` in ltr text, `left` in rtl (`rtl`). In a
/// vertical line `left`/`right` name the inline start/end. `text_alignment_last`
/// keeps its logical value, as theirs does, and drops at the start side.
fn resolve_logical_alignment(
    kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle,
    rtl: bool,
) {
    // A last line set to the start side is how a justified line ends anyway;
    // Kindle's own conversions drop it, keeping only a last line that moves.
    let start_side = if rtl {
        KfxSymbol::Right
    } else {
        KfxSymbol::Left
    };
    if let Some(KfxValue::Symbol(last)) = kfx_style.get(KfxSymbol::TextAlignmentLast)
        && (*last == KfxSymbol::Start || *last == start_side)
    {
        kfx_style.unset(KfxSymbol::TextAlignmentLast);
    }
    let physical = match kfx_style.get(KfxSymbol::TextAlignment) {
        Some(KfxValue::Symbol(KfxSymbol::Start)) => {
            if rtl {
                KfxSymbol::Right
            } else {
                KfxSymbol::Left
            }
        }
        Some(KfxValue::Symbol(KfxSymbol::End)) => {
            if rtl {
                KfxSymbol::Left
            } else {
                KfxSymbol::Right
            }
        }
        _ => return,
    };
    kfx_style.set(KfxSymbol::TextAlignment, KfxValue::Symbol(physical));
}

/// Collapse each border field the four sides state alike into its one-field
/// form (`border_style`, `border_weight`, `border_color`), as Kindle
/// Previewer writes them; fields the sides state differently stay per side.
fn merge_uniform_borders(kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle) {
    use KfxSymbol as S;
    for (all, sides) in [
        (
            S::BorderStyle,
            [
                S::BorderStyleTop,
                S::BorderStyleRight,
                S::BorderStyleBottom,
                S::BorderStyleLeft,
            ],
        ),
        (
            S::BorderWeight,
            [
                S::BorderWeightTop,
                S::BorderWeightRight,
                S::BorderWeightBottom,
                S::BorderWeightLeft,
            ],
        ),
        (
            S::BorderColor,
            [
                S::BorderColorTop,
                S::BorderColorRight,
                S::BorderColorBottom,
                S::BorderColorLeft,
            ],
        ),
    ] {
        let Some(first) = kfx_style.get(sides[0]).cloned() else {
            continue;
        };
        if sides[1..].iter().all(|s| kfx_style.get(*s) == Some(&first)) {
            for s in sides {
                kfx_style.unset(s);
            }
            kfx_style.set(all, first);
        }
    }
}

/// Complete a tate-chu-yoko (縦中横) style: `text_combine: all` takes
/// `writing_mode: horizontal_tb`, `character_width: auto` and no `language`.
fn finalize_tatechuyoko(kfx_style: &mut crate::formats::kfx::style_registry::ComputedStyle) {
    if matches!(
        kfx_style.get(KfxSymbol::TextCombine),
        Some(KfxValue::Symbol(KfxSymbol::All))
    ) {
        kfx_style.set(
            KfxSymbol::WritingMode,
            KfxValue::Symbol(KfxSymbol::HorizontalTb),
        );
        kfx_style.set(KfxSymbol::CharacterWidth, KfxValue::Symbol(KfxSymbol::Auto));
        kfx_style.unset(KfxSymbol::Language);
    }
}

/// Map a KFX writing-mode symbol to the IR `WritingMode` enum. Non-writing-mode
/// symbols (and the horizontal default) collapse to `HorizontalTb`.
fn kfx_symbol_to_ir_writing_mode(sym: KfxSymbol) -> crate::style::WritingMode {
    use crate::style::WritingMode;
    match sym {
        KfxSymbol::VerticalRl => WritingMode::VerticalRl,
        KfxSymbol::VerticalLr => WritingMode::VerticalLr,
        _ => WritingMode::HorizontalTb,
    }
}

/// Rotate a style's physical margins and padding from the `from` writing mode's
/// axes into the `to` mode's, preserving logical sides. See
/// [`ExportContext::box_transposed_ir_style`].
fn rotate_box_model(
    s: &mut crate::style::ComputedStyle,
    from: crate::style::WritingMode,
    to: crate::style::WritingMode,
) {
    let (t, r, b, l) = rotate_sides(
        s.margin_top,
        s.margin_right,
        s.margin_bottom,
        s.margin_left,
        from,
        to,
    );
    s.margin_top = t;
    s.margin_right = r;
    s.margin_bottom = b;
    s.margin_left = l;

    let (t, r, b, l) = rotate_sides(
        s.padding_top,
        s.padding_right,
        s.padding_bottom,
        s.padding_left,
        from,
        to,
    );
    s.padding_top = t;
    s.padding_right = r;
    s.padding_bottom = b;
    s.padding_left = l;
}

/// `(top, right, bottom, left)` given in `from`'s axes, re-expressed in `to`'s
/// with the same logical sides. `horizontal-tb` takes ltr inline direction.
fn rotate_sides<T: Copy>(
    top: T,
    right: T,
    bottom: T,
    left: T,
    from: crate::style::WritingMode,
    to: crate::style::WritingMode,
) -> (T, T, T, T) {
    use crate::style::WritingMode::{HorizontalTb, VerticalLr, VerticalRl};
    // physical -> logical: (block_start, block_end, inline_start, inline_end)
    let (bs, be, is_, ie) = match from {
        HorizontalTb => (top, bottom, left, right),
        VerticalRl => (right, left, top, bottom),
        VerticalLr => (left, right, top, bottom),
    };
    // logical -> physical: (top, right, bottom, left)
    match to {
        HorizontalTb => (bs, ie, be, is_),
        VerticalRl => (is_, bs, ie, be),
        VerticalLr => (is_, be, ie, bs),
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    /// With most text at 13px, 13px is written as the reader's 1rem and an
    /// unstyled 16px block states 16/13rem.
    #[test]
    fn the_dominant_font_size_becomes_1rem() {
        use crate::style::{ComputedStyle as Ir, Length};
        let mut ctx = ExportContext::new();
        ctx.survey.font_scale = 16.0 / 13.0;
        let mut small = Ir::default();
        small.font_size = Length::Px(13.0);
        let k = ctx.build_ir_style(&small);
        assert_eq!(k.get(KfxSymbol::FontSize), None);
        let k = ctx.build_ir_style(&Ir::default());
        assert_eq!(
            k.get(KfxSymbol::FontSize),
            Some(&KfxValue::Dimensioned {
                value: 1.23077,
                unit: KfxSymbol::Rem,
            })
        );
    }

    /// Block-axis margins go to `lh` over the element's own line height, as
    /// Kindle Previewer writes them; the inline axis keeps its unit.
    #[test]
    fn block_axis_margins_are_written_in_lh() {
        use crate::style::{ComputedStyle as Ir, Length, WritingMode};
        let em = |v| KfxValue::Dimensioned {
            value: v,
            unit: KfxSymbol::Em,
        };
        let lh = |v| KfxValue::Dimensioned {
            value: v,
            unit: KfxSymbol::Lh,
        };
        let mut k = crate::formats::kfx::style_registry::ComputedStyle::new();
        k.set(KfxSymbol::MarginTop, em(1.5));
        k.set(KfxSymbol::MarginLeft, em(2.0));
        k.set(
            KfxSymbol::MarginBottom,
            KfxValue::Dimensioned {
                value: 12.0,
                unit: KfxSymbol::Pt,
            },
        );
        let mut ir = Ir::default();
        block_axis_box_to_lh(&mut k, &ir, WritingMode::HorizontalTb, 32.0, 1.2);
        assert_eq!(k.get(KfxSymbol::MarginTop), Some(&lh(1.25)));
        assert_eq!(k.get(KfxSymbol::MarginBottom), Some(&lh(0.83333)));
        assert_eq!(k.get(KfxSymbol::MarginLeft), Some(&em(2.0)));

        k.set(KfxSymbol::MarginTop, em(1.5));
        ir.line_height = Length::Em(1.5);
        block_axis_box_to_lh(&mut k, &ir, WritingMode::HorizontalTb, 32.0, 1.2);
        assert_eq!(k.get(KfxSymbol::MarginTop), Some(&lh(1.0)));
    }

    /// Sides stating a border field alike merge into its one-field form;
    /// sides that differ stay per side.
    #[test]
    fn uniform_border_sides_merge_into_one_field() {
        let mut style = crate::formats::kfx::style_registry::ComputedStyle::new();
        let solid = KfxValue::Symbol(KfxSymbol::Solid);
        let thin = KfxValue::Dimensioned {
            value: 0.45,
            unit: KfxSymbol::Pt,
        };
        let thick = KfxValue::Dimensioned {
            value: 0.9,
            unit: KfxSymbol::Pt,
        };
        for s in [
            KfxSymbol::BorderStyleTop,
            KfxSymbol::BorderStyleRight,
            KfxSymbol::BorderStyleBottom,
            KfxSymbol::BorderStyleLeft,
        ] {
            style.set(s, solid.clone());
        }
        style.set(KfxSymbol::BorderWeightTop, thin.clone());
        style.set(KfxSymbol::BorderWeightRight, thin.clone());
        style.set(KfxSymbol::BorderWeightBottom, thin.clone());
        style.set(KfxSymbol::BorderWeightLeft, thick.clone());
        merge_uniform_borders(&mut style);
        assert_eq!(style.get(KfxSymbol::BorderStyle), Some(&solid));
        assert_eq!(style.get(KfxSymbol::BorderStyleTop), None);
        assert_eq!(style.get(KfxSymbol::BorderWeight), None);
        assert_eq!(style.get(KfxSymbol::BorderWeightLeft), Some(&thick));
    }

    #[test]
    fn test_rotate_sides_horizontal_to_vertical_rl() {
        use crate::style::WritingMode::{HorizontalTb, VerticalRl};
        // Physical (top, right, bottom, left) = (T, R, B, L). vertical-rl puts
        // the block axis on right/left and the inline axis on top/bottom.
        let (t, r, b, l) = rotate_sides("T", "R", "B", "L", HorizontalTb, VerticalRl);
        assert_eq!((t, r, b, l), ("L", "T", "R", "B"));
        // margin-top (block-start) → margin-right; margin-bottom → margin-left.
        assert_eq!(r, "T");
        assert_eq!(l, "B");
    }

    #[test]
    fn test_rotate_sides_roundtrips_and_no_op_same_mode() {
        use crate::style::WritingMode::{HorizontalTb, VerticalRl};
        // Same mode in and out is the identity.
        assert_eq!(
            rotate_sides(1, 2, 3, 4, HorizontalTb, HorizontalTb),
            (1, 2, 3, 4)
        );
        // Rotating there and back preserves every side.
        let fwd = rotate_sides(1, 2, 3, 4, HorizontalTb, VerticalRl);
        let back = rotate_sides(fwd.0, fwd.1, fwd.2, fwd.3, VerticalRl, HorizontalTb);
        assert_eq!(back, (1, 2, 3, 4));
    }

    #[test]
    fn a_style_keeps_its_box_where_it_states_its_own_axis() {
        use crate::style::{ComputedStyle, Length, WritingMode};
        let colophon = ComputedStyle {
            writing_mode: WritingMode::HorizontalTb,
            margin_top: Length::Em(1.0),
            ..Default::default()
        };

        let mut ctx = ExportContext::new();
        ctx.survey.document_writing_mode = KfxSymbol::VerticalRl;
        ctx.survey.style_writing_mode_baseline = KfxSymbol::VerticalRl;
        let unset = ComputedStyle::default().margin_left;
        let kept = ctx.box_transposed_ir_style(&colophon);
        assert_eq!(
            (kept.margin_top, kept.margin_right),
            (Length::Em(1.0), unset)
        );

        ctx.survey.style_writing_mode_baseline = KfxSymbol::HorizontalTb;
        let forced = ctx.box_transposed_ir_style(&colophon);
        assert_eq!(
            (forced.margin_top, forced.margin_right),
            (unset, Length::Em(1.0))
        );
    }
}
