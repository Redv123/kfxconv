//! Style registry for KFX export.
//!
//! Handles style deduplication and ID assignment during the two-pass export.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use crate::formats::kfx::ion::IonValue;
use crate::formats::kfx::style_schema::{KfxValue, StyleSchema, extract_ir_field_with_parent};
use crate::formats::kfx::symbols::KfxSymbol;
use crate::style as ir_style;

// ============================================================================

/// A set of resolved KFX property values, hashed for deduplication: identical
/// property sets share one style ID.
#[derive(Debug, Clone, Default)]
pub struct ComputedStyle {
    /// Resolved properties: (KfxSymbol, KfxValue)
    properties: Vec<(KfxSymbol, KfxValue)>,
}

impl ComputedStyle {
    /// Create an empty computed style.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a property to this style.
    pub fn set(&mut self, symbol: KfxSymbol, value: KfxValue) {
        // Remove any existing value for this symbol
        self.properties.retain(|(s, _)| *s != symbol);
        self.properties.push((symbol, value));
    }

    /// Get a property value.
    pub fn get(&self, symbol: KfxSymbol) -> Option<&KfxValue> {
        self.properties
            .iter()
            .find(|(s, _)| *s == symbol)
            .map(|(_, v)| v)
    }

    /// Drop a property from this style.
    pub fn unset(&mut self, symbol: KfxSymbol) {
        self.properties.retain(|(s, _)| *s != symbol);
    }

    /// Check if the style is empty.
    pub fn is_empty(&self) -> bool {
        self.properties.is_empty()
    }

    /// Iterate over properties.
    pub fn iter(&self) -> impl Iterator<Item = &(KfxSymbol, KfxValue)> {
        self.properties.iter()
    }

    /// Compute a hash for this style (for deduplication).
    pub fn compute_hash(&self) -> u64 {
        use std::collections::hash_map::DefaultHasher;

        // Sort properties for consistent hashing
        let mut sorted: Vec<_> = self.properties.clone();
        sorted.sort_by_key(|(s, _)| *s as u64);

        let mut hasher = DefaultHasher::new();
        for (symbol, value) in &sorted {
            (*symbol as u64).hash(&mut hasher);
            hash_kfx_value(value, &mut hasher);
        }
        hasher.finish()
    }

    /// Convert to KFX Ion struct for the style entity.
    pub fn to_ion(&self, style_name_symbol: u64) -> IonValue {
        let mut fields = Vec::new();

        // style_name field first
        fields.push((
            KfxSymbol::StyleName as u64,
            IonValue::Symbol(style_name_symbol),
        ));

        // Add all properties
        for (symbol, value) in &self.properties {
            fields.push((*symbol as u64, value.to_ion()));
        }

        IonValue::Struct(fields)
    }
}

/// Hash a KfxValue for style deduplication.
fn hash_kfx_value<H: Hasher>(value: &KfxValue, hasher: &mut H) {
    // Discriminant first
    std::mem::discriminant(value).hash(hasher);
    match value {
        KfxValue::Symbol(s) => (*s as u64).hash(hasher),
        KfxValue::SymbolId(id) => id.hash(hasher),
        KfxValue::Integer(n) => n.hash(hasher),
        KfxValue::Float(f) => f.to_bits().hash(hasher),
        KfxValue::String(s) => s.hash(hasher),
        KfxValue::Bool(b) => b.hash(hasher),
        KfxValue::Null => 0u8.hash(hasher),
        KfxValue::Dimensioned { value, unit } => {
            value.to_bits().hash(hasher);
            (*unit as u64).hash(hasher);
        }
        KfxValue::StructField { field, value } => {
            (*field as u64).hash(hasher);
            value.hash(hasher);
        }
        KfxValue::Struct(fields) => {
            fields.len().hash(hasher);
            for (field, value) in fields {
                (*field as u64).hash(hasher);
                hash_kfx_value(value, hasher);
            }
        }
        KfxValue::List(items) => {
            items.len().hash(hasher);
            for item in items {
                hash_kfx_value(item, hasher);
            }
        }
    }
}

// ============================================================================

/// Registry for collecting and deduplicating styles during export.
pub struct StyleRegistry {
    /// Hash -> (style_id, style_name_symbol, name_string, computed_style).
    /// `name_string` is a hint's source class name or `format!("s{:X}", style_id)`.
    styles: HashMap<u64, (u64, u64, String, ComputedStyle)>,

    /// Source-class names held as style symbols. The first registration keeps
    /// the name; a later `ComputedStyle` under the same hint takes `s<N>`.
    taken_names: std::collections::HashSet<String>,

    /// The language each style states, by name symbol.
    languages: HashMap<u64, String>,

    /// Next style ID to assign
    next_style_id: u64,

    /// The default style ID (for elements without specific styles)

    /// Default style name symbol
    default_style_symbol: u64,

    /// Set by [`Self::cite_default`]. [`Self::drain_to_ion`] emits the `s0`
    /// fragment only for a book some element resolves to it.
    default_cited: bool,
}

impl StyleRegistry {
    /// Create a new style registry. `default_style_symbol` is the symbol id
    /// for `"s0"`, interned ahead of this call.
    pub fn new(default_style_symbol: u64) -> Self {
        let mut taken_names = std::collections::HashSet::new();
        // `"s0"` names the default style; `next_style_id` opens at 1.
        taken_names.insert("s0".to_string());
        Self {
            styles: HashMap::new(),
            taken_names,
            languages: HashMap::new(),
            next_style_id: 1, // Start at 1, 0 is default
            default_style_symbol,
            default_cited: false,
        }
    }

    /// Record that an element resolves to the default style.
    pub fn cite_default(&mut self) {
        self.default_cited = true;
    }

    /// Register a computed style and get its symbol. An identical style
    /// returns the symbol it holds; a new one takes the name `s<N>`.
    #[cfg(test)]
    pub fn register(
        &mut self,
        style: ComputedStyle,
        symbols: &mut crate::formats::kfx::context::SymbolTable,
    ) -> u64 {
        self.register_with_hint(style, None, symbols)
    }

    /// Register a computed style under `class_hint`. A hint `usable_class_hint`
    /// accepts and `taken_names` leaves free becomes the style symbol. Dedup
    /// keys on `(computed_style, usable_hint)`: one fragment per class name.
    pub fn register_with_hint(
        &mut self,
        style: ComputedStyle,
        class_hint: Option<&str>,
        symbols: &mut crate::formats::kfx::context::SymbolTable,
    ) -> u64 {
        if style.is_empty() {
            self.default_cited = true;
            return self.default_style_symbol;
        }

        let usable = class_hint.and_then(usable_class_hint);
        let mut hash = style.compute_hash();
        if let Some(ref name) = usable {
            // Mix the hint into the hash so distinct class names get distinct
            // entries even when their computed styles are byte-identical.
            use std::collections::hash_map::DefaultHasher;
            use std::hash::Hasher;
            let mut h = DefaultHasher::new();
            h.write_u64(hash);
            h.write_u8(0xFF);
            h.write(name.as_bytes());
            hash = h.finish();
        }

        if let Some(entry) = self.styles.get(&hash) {
            return entry.1;
        }

        let mut style_id = self.next_style_id;
        self.next_style_id += 1;

        let style_name = match usable.filter(|n| !self.taken_names.contains(n)) {
            Some(name) => name,
            None => {
                let mut cand = format!("s{:X}", style_id);
                while self.taken_names.contains(&cand) {
                    style_id = self.next_style_id;
                    self.next_style_id += 1;
                    cand = format!("s{:X}", style_id);
                }
                cand
            }
        };

        let name_symbol = symbols.get_or_intern(&style_name);
        self.taken_names.insert(style_name.clone());
        if let Some(KfxValue::String(language)) = style.get(KfxSymbol::Language) {
            self.languages.insert(name_symbol, language.clone());
        }
        self.styles
            .insert(hash, (style_id, name_symbol, style_name, style));

        name_symbol
    }

    /// The language the style named `name_symbol` states. `None` where it
    /// states none, and [`Self::drain_to_ion`] stamps the book's.
    pub fn language(&self, name_symbol: u64) -> Option<&str> {
        self.languages.get(&name_symbol).map(String::as_str)
    }

    /// Look up a registered style by its name symbol.
    #[cfg(test)]
    pub fn style_by_symbol(&self, name_symbol: u64) -> Option<&ComputedStyle> {
        self.styles
            .values()
            .find(|(_, sym, _, _)| *sym == name_symbol)
            .map(|(_, _, _, style)| style)
    }

    /// Every registered style.
    #[cfg(test)]
    pub fn styles(&self) -> impl Iterator<Item = &ComputedStyle> {
        self.styles.values().map(|(_, _, _, style)| style)
    }

    /// Drain all styles into `(style_name, IonValue)` pairs. `style_name` is
    /// the symbol attached to the style: a source class name or `s<N>`.
    pub fn drain_to_ion(&mut self, language: &str) -> Vec<(String, IonValue)> {
        let mut result = Vec::new();

        // The default style carries `language`, which drives CJK font and
        // orientation selection. A book whose every element carries a style of
        // its own resolves to it nowhere, and ships no `s0` fragment.
        if self.default_cited {
            let mut default_fields = vec![(
                KfxSymbol::StyleName as u64,
                IonValue::Symbol(self.default_style_symbol),
            )];
            if !language.is_empty() {
                default_fields.push((
                    KfxSymbol::Language as u64,
                    IonValue::String(language.to_string()),
                ));
            }
            result.push(("s0".to_string(), IonValue::Struct(default_fields)));
        }

        // The `sort_by_key` on `style_id` fixes registration order: `styles`
        // drains in the map's order, and these become entities in container
        // order.
        let mut drained: Vec<_> = self.styles.drain().map(|(_, entry)| entry).collect();
        drained.sort_by_key(|(style_id, _, _, _)| *style_id);
        for (_style_id, name_symbol, name, style) in drained {
            let mut ion = style.to_ion(name_symbol);
            // A style carrying `text_combine` states no `language`: the run
            // takes its font and orientation from the text around it.
            let turns_the_box = style.get(KfxSymbol::TextCombine).is_some();
            if !language.is_empty()
                && !turns_the_box
                && let IonValue::Struct(fields) = &mut ion
                && !fields
                    .iter()
                    .any(|(symbol, _)| *symbol == KfxSymbol::Language as u64)
            {
                fields.push((
                    KfxSymbol::Language as u64,
                    IonValue::String(language.to_string()),
                ));
            }
            result.push((name, ion));
        }

        result
    }

    /// Make `dominant`, the body text's `line_height`, 1lh, as store KFX carry
    /// body text: the reader's line-spacing setting then is the body spacing,
    /// and its narrowest step matches a store book. Kindle Previewer instead
    /// writes an EPUB's `line-height: 1.725` as 1.4375lh, which the reader
    /// multiplies again, so even its narrowest step draws far looser than a
    /// store book. Every other `line_height` keeps its ratio to `dominant`.
    /// Block-axis margins and padding in `lh` count the element's own line
    /// height, so they change by the inverse factor and keep their length in
    /// em. No line comes out lower than `floor`: Kindle Previewer stops an
    /// EPUB's at 0.6lh.
    pub fn normalize_line_heights_to_lh(&mut self, dominant: f64, floor: f64) {
        if !(dominant.is_finite() && dominant > 0.0) {
            return;
        }
        let round = |v: f64| (v * 1e5).round() / 1e5;
        let in_lh = |style: &ComputedStyle, sym| match style.get(sym) {
            Some(KfxValue::Dimensioned {
                value,
                unit: KfxSymbol::Lh,
            }) => Some(*value),
            _ => None,
        };
        for (_, _, _, style) in self.styles.values_mut() {
            let line = in_lh(style, KfxSymbol::LineHeight);
            let raised = line
                .map(|v| v / dominant)
                .filter(|v| *v > 0.0 && *v < floor)
                .map_or(1.0, |v| floor / v);
            let factor = dominant / raised;
            if factor == 1.0 {
                continue;
            }
            for sym in [
                KfxSymbol::LineHeight,
                KfxSymbol::MarginTop,
                KfxSymbol::MarginBottom,
                KfxSymbol::MarginLeft,
                KfxSymbol::MarginRight,
                KfxSymbol::PaddingTop,
                KfxSymbol::PaddingBottom,
                KfxSymbol::PaddingLeft,
                KfxSymbol::PaddingRight,
            ] {
                if let Some(value) = in_lh(style, sym) {
                    let scaled = if sym == KfxSymbol::LineHeight {
                        value / factor
                    } else {
                        value * factor
                    };
                    style.set(
                        sym,
                        KfxValue::Dimensioned {
                            value: round(scaled),
                            unit: KfxSymbol::Lh,
                        },
                    );
                }
            }
        }
    }
}

impl Default for StyleRegistry {
    fn default() -> Self {
        Self::new(0)
    }
}

/// The trimmed `class` when it is one token of ASCII alphanumerics, `_` and
/// `-` that opens with a non-digit — the shape a KFX style symbol takes.
/// `None` for a multi-token, empty, or special-character string, and for the
/// `koboSpan` Kobo wraps every run of text in, which names no style.
fn usable_class_hint(class: &str) -> Option<String> {
    let trimmed = class.trim();
    if trimmed.is_empty() || trimmed == "koboSpan" {
        return None;
    }
    if trimmed.contains(char::is_whitespace) {
        return None;
    }
    let first = trimmed.chars().next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    Some(trimmed.to_string())
}

// ============================================================================

/// Builds a ComputedStyle from IR style properties using the schema.
pub struct StyleBuilder<'a> {
    schema: &'a StyleSchema,
    style: ComputedStyle,
}

impl<'a> StyleBuilder<'a> {
    /// Create a new style builder.
    pub fn new(schema: &'a StyleSchema) -> Self {
        Self {
            schema,
            style: ComputedStyle::new(),
        }
    }

    /// Apply a single (non-shorthand) property.
    fn apply_single(&mut self, property: &str, value: &str) {
        if let Some(rules) = self.schema.get(property) {
            for rule in rules {
                if let Some(kfx_value) = rule.transform.apply(value) {
                    self.style.set(rule.kfx_symbol, kfx_value);
                }
            }
        }
    }

    /// Ingest an IR `ComputedStyle` through the schema, diffing inherited
    /// properties against `parent`.
    pub fn ingest_ir_style_with_parent(
        &mut self,
        ir_style: &ir_style::ComputedStyle,
        parent: &ir_style::ComputedStyle,
        doc_writing_mode: ir_style::WritingMode,
    ) -> &mut Self {
        for rule in self.schema.ir_mapped_rules() {
            if let Some(ir_field) = rule.ir_field
                && let Some(css_value) =
                    extract_ir_field_with_parent(ir_style, parent, ir_field, doc_writing_mode)
            {
                self.apply_single(rule.ir_key, &css_value);
            }
        }

        self
    }

    /// Build the final computed style.
    pub fn build(self) -> ComputedStyle {
        self.style
    }
}

// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_computed_style_hash_consistency() {
        let mut style1 = ComputedStyle::new();
        style1.set(KfxSymbol::FontWeight, KfxValue::Integer(700));
        style1.set(KfxSymbol::FontStyle, KfxValue::Integer(1));

        let mut style2 = ComputedStyle::new();
        style2.set(KfxSymbol::FontStyle, KfxValue::Integer(1));
        style2.set(KfxSymbol::FontWeight, KfxValue::Integer(700));

        // Order shouldn't matter
        assert_eq!(style1.compute_hash(), style2.compute_hash());
    }

    #[test]
    fn test_computed_style_hash_difference() {
        let mut style1 = ComputedStyle::new();
        style1.set(KfxSymbol::FontWeight, KfxValue::Integer(700));

        let mut style2 = ComputedStyle::new();
        style2.set(KfxSymbol::FontWeight, KfxValue::Integer(400));

        assert_ne!(style1.compute_hash(), style2.compute_hash());
    }

    #[test]
    fn test_style_registry_deduplication() {
        let mut symbols = crate::formats::kfx::context::SymbolTable::new();
        let default_sym = symbols.get_or_intern("s0");
        let mut registry = StyleRegistry::new(default_sym);

        let mut style1 = ComputedStyle::new();
        style1.set(KfxSymbol::FontWeight, KfxValue::Integer(700));

        let mut style2 = ComputedStyle::new();
        style2.set(KfxSymbol::FontWeight, KfxValue::Integer(700));

        let id1 = registry.register(style1, &mut symbols);
        let id2 = registry.register(style2, &mut symbols);

        assert_eq!(id1, id2);
        assert_eq!(registry.styles.len(), 1);
    }

    #[test]
    fn ingest_ir_style_emits_writing_mode_vertical_rl() {
        use crate::style::{ComputedStyle as IrStyle, WritingMode};
        let schema = StyleSchema::standard();
        let mut builder = StyleBuilder::new(schema);

        let ir = IrStyle {
            writing_mode: WritingMode::VerticalRl,
            ..Default::default()
        };

        builder.ingest_ir_style_with_parent(&ir, &IrStyle::default(), WritingMode::default());
        let style = builder.build();

        let value = style
            .get(KfxSymbol::WritingMode)
            .expect("writing_mode should be set in KFX style");
        assert!(
            matches!(value, KfxValue::Symbol(KfxSymbol::VerticalRl)),
            "expected Symbol(VerticalRl), got {:?}",
            value
        );
    }

    #[test]
    fn synthesized_style_name_skips_already_taken_hint() {
        let mut symbols = crate::formats::kfx::context::SymbolTable::new();
        let default_sym = symbols.get_or_intern("s0");
        let mut registry = StyleRegistry::new(default_sym);

        let mut hinted = ComputedStyle::new();
        hinted.set(KfxSymbol::FontWeight, KfxValue::Integer(700));
        let hinted_sym = registry.register_with_hint(hinted, Some("s2"), &mut symbols);

        let mut unhinted = ComputedStyle::new();
        unhinted.set(KfxSymbol::FontWeight, KfxValue::Integer(400));
        let unhinted_sym = registry.register(unhinted, &mut symbols);

        let mut kobo = ComputedStyle::new();
        kobo.set(KfxSymbol::FontWeight, KfxValue::Integer(300));
        registry.register_with_hint(kobo, Some("koboSpan"), &mut symbols);

        assert_ne!(hinted_sym, unhinted_sym);
        let drained = registry.drain_to_ion("ja");
        let names: Vec<&str> = drained.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names.len(), 3);
        assert!(names.contains(&"s2") && !names.contains(&"koboSpan"));
        let unique: std::collections::HashSet<&str> = names.into_iter().collect();
        assert_eq!(unique.len(), 3);
    }
}
