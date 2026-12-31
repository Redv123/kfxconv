//! STIX Two Math, read for what a layout needs: glyphs, outlines, and the
//! constants, variants and assemblies of the OpenType `MATH` table. Every value
//! is in font units, y up.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use skrifa::charmap::Charmap;
use skrifa::instance::{LocationRef, Size};
use skrifa::metrics::GlyphMetrics;
use skrifa::outline::{DrawSettings, OutlineGlyphCollection, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::raw::tables::gsub::{AlternateSubst, Gsub, SubstitutionSubtables};
use skrifa::raw::tables::math::{
    GlyphAssembly, GlyphPartRecord, MathItalicsCorrectionInfo, MathTopAccentAttachment,
    MathValueRecord, MathVariants, PartFlags, StretchAxis,
};
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};

use crate::math::Variant;

static STIX: &[u8] = include_bytes!("../font/STIXTwoMath-Regular.otf");

/// The most pieces a stretched glyph is built from.
const MAX_PARTS: usize = 80;

/// One glyph's path and the box around it.
pub struct Outline {
    /// KVG drawing codes: `0 x y` moves, `1 x y` draws a line, `2` a quadratic
    /// curve, `3` a cubic one, `4` closes.
    pub path: Vec<f32>,
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

/// The box around every point of a path, control points included.
#[derive(Clone, Copy)]
struct Bounds {
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
}

#[derive(Default)]
struct Pen {
    path: Vec<f32>,
    bounds: Option<Bounds>,
}

impl Pen {
    fn draw(&mut self, code: f32, points: &[(f32, f32)]) {
        self.path.push(code);
        for &(x, y) in points {
            self.path.extend([x, y]);
            let b = self.bounds.get_or_insert(Bounds {
                min_x: x,
                min_y: y,
                max_x: x,
                max_y: y,
            });
            b.min_x = b.min_x.min(x);
            b.min_y = b.min_y.min(y);
            b.max_x = b.max_x.max(x);
            b.max_y = b.max_y.max(y);
        }
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.draw(0.0, &[(x, y)]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.draw(1.0, &[(x, y)]);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.draw(2.0, &[(x1, y1), (x, y)]);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.draw(3.0, &[(x1, y1), (x2, y2), (x, y)]);
    }
    fn close(&mut self) {
        self.path.push(4.0);
    }
}

/// A path that is one upright rectangle, such as a minus sign, redrawn from its
/// lower left corner. Kindle takes the first point of such a path as its left
/// edge, so one drawn from the right lands a whole width too far over.
fn plain_rectangle(path: &[f32], bounds: Bounds) -> Option<Vec<f32>> {
    let (points, close) = path.split_at(path.len().checked_sub(1)?);
    let (x0, x1) = (bounds.min_x, bounds.max_x);
    let (y0, y1) = (bounds.min_y, bounds.max_y);
    let upright = close == [4.0]
        && matches!(points.len(), 12 | 15)
        && points.chunks(3).enumerate().all(|(i, p)| {
            p[0] == if i == 0 { 0.0 } else { 1.0 }
                && (p[1] == x0 || p[1] == x1)
                && (p[2] == y0 || p[2] == y1)
        });
    upright.then(|| polygon(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]))
}

/// The path along `corners` and back to the first.
pub fn polygon(corners: &[(f32, f32)]) -> Vec<f32> {
    let mut path = Vec::with_capacity(corners.len() * 3 + 4);
    for (i, (x, y)) in corners.iter().chain(corners.first()).enumerate() {
        path.extend([if i == 0 { 0.0 } else { 1.0 }, *x, *y]);
    }
    path.push(4.0);
    path
}

/// The typesetting constants in use.
pub struct Constants {
    pub script_scale: [f32; 3],
    pub axis: f32,
    pub display_operator_height: f32,
    pub sub_shift_down: f32,
    pub sub_top_max: f32,
    pub sub_drop_min: f32,
    pub sup_shift_up: f32,
    pub sup_bottom_min: f32,
    pub sup_drop_max: f32,
    pub sub_sup_gap: f32,
    pub sup_bottom_max_with_sub: f32,
    pub space_after_script: f32,
    pub upper_limit_gap: f32,
    pub upper_limit_rise: f32,
    pub lower_limit_gap: f32,
    pub lower_limit_drop: f32,
    pub accent_base: f32,
    pub rule: f32,
    pub bar_gap: f32,
    /// Outside display style, then in it.
    pub num_shift: [f32; 2],
    pub den_shift: [f32; 2],
    pub num_gap: [f32; 2],
    pub den_gap: [f32; 2],
    pub stack_top_shift: [f32; 2],
    pub stack_bottom_shift: [f32; 2],
    pub stack_gap: [f32; 2],
    pub radical_gap: [f32; 2],
    pub radical_rule: f32,
    pub radical_extra: f32,
    pub radical_kern_before: f32,
    pub radical_kern_after: f32,
    pub radical_degree_raise: f32,
}

pub struct MathFont {
    charmap: Charmap<'static>,
    metrics: GlyphMetrics<'static>,
    glyphs: OutlineGlyphCollection<'static>,
    gsub: Option<Gsub<'static>>,
    italics: Option<MathItalicsCorrectionInfo<'static>>,
    accents: Option<MathTopAccentAttachment<'static>>,
    variants: Option<MathVariants<'static>>,
    pub constants: Constants,
    pub upem: f32,
    outlines: RefCell<HashMap<u16, Rc<Outline>>>,
}

/// Glyphs along one axis, each with its distance from the start.
pub type Pieces = Vec<(u16, f32)>;

impl MathFont {
    /// The font, its outlines read once per user.
    pub fn stix() -> Self {
        let face = FontRef::new(STIX).expect("the bundled font parses");
        let math = face.math().expect("the bundled font has MATH");
        let c = math
            .math_constants()
            .expect("the bundled font has MATH constants");
        let info = math.math_glyph_info().ok();
        let v = |value: &MathValueRecord| f32::from(value.value().to_i16());
        let constants = Constants {
            script_scale: [
                1.0,
                f32::from(c.script_percent_scale_down()) / 100.0,
                f32::from(c.script_script_percent_scale_down()) / 100.0,
            ],
            axis: v(c.axis_height()),
            display_operator_height: f32::from(c.display_operator_min_height().to_u16()),
            sub_shift_down: v(c.subscript_shift_down()),
            sub_top_max: v(c.subscript_top_max()),
            sub_drop_min: v(c.subscript_baseline_drop_min()),
            sup_shift_up: v(c.superscript_shift_up()),
            sup_bottom_min: v(c.superscript_bottom_min()),
            sup_drop_max: v(c.superscript_baseline_drop_max()),
            sub_sup_gap: v(c.sub_superscript_gap_min()),
            sup_bottom_max_with_sub: v(c.superscript_bottom_max_with_subscript()),
            space_after_script: v(c.space_after_script()),
            upper_limit_gap: v(c.upper_limit_gap_min()),
            upper_limit_rise: v(c.upper_limit_baseline_rise_min()),
            lower_limit_gap: v(c.lower_limit_gap_min()),
            lower_limit_drop: v(c.lower_limit_baseline_drop_min()),
            accent_base: v(c.accent_base_height()),
            rule: v(c.fraction_rule_thickness()),
            bar_gap: v(c.overbar_vertical_gap()),
            num_shift: [
                v(c.fraction_numerator_shift_up()),
                v(c.fraction_numerator_display_style_shift_up()),
            ],
            den_shift: [
                v(c.fraction_denominator_shift_down()),
                v(c.fraction_denominator_display_style_shift_down()),
            ],
            num_gap: [
                v(c.fraction_numerator_gap_min()),
                v(c.fraction_num_display_style_gap_min()),
            ],
            den_gap: [
                v(c.fraction_denominator_gap_min()),
                v(c.fraction_denom_display_style_gap_min()),
            ],
            stack_top_shift: [
                v(c.stack_top_shift_up()),
                v(c.stack_top_display_style_shift_up()),
            ],
            stack_bottom_shift: [
                v(c.stack_bottom_shift_down()),
                v(c.stack_bottom_display_style_shift_down()),
            ],
            stack_gap: [v(c.stack_gap_min()), v(c.stack_display_style_gap_min())],
            radical_gap: [
                v(c.radical_vertical_gap()),
                v(c.radical_display_style_vertical_gap()),
            ],
            radical_rule: v(c.radical_rule_thickness()),
            radical_extra: v(c.radical_extra_ascender()),
            radical_kern_before: v(c.radical_kern_before_degree()),
            radical_kern_after: v(c.radical_kern_after_degree()),
            radical_degree_raise: f32::from(c.radical_degree_bottom_raise_percent()) / 100.0,
        };
        Self {
            upem: f32::from(
                face.head()
                    .expect("the bundled font has head")
                    .units_per_em(),
            ),
            charmap: face.charmap(),
            metrics: face.glyph_metrics(Size::unscaled(), LocationRef::default()),
            glyphs: face.outline_glyphs(),
            gsub: face.gsub().ok(),
            italics: info
                .as_ref()
                .and_then(|info| info.math_italics_correction_info()?.ok()),
            accents: info
                .as_ref()
                .and_then(|info| info.math_top_accent_attachment()?.ok()),
            variants: math.math_variants().ok(),
            constants,
            outlines: RefCell::default(),
        }
    }

    pub fn glyph(&self, c: char) -> Option<u16> {
        u16::try_from(self.charmap.map(c)?.to_u32()).ok()
    }

    /// The form of a glyph drawn for scripts, where the font has one. A prime
    /// stands raised in text and full-size in its script form.
    pub fn script_form(&self, gid: u16, level: usize) -> u16 {
        level
            .checked_sub(1)
            .and_then(|alternate| self.script_alternate(gid.into(), alternate))
            .unwrap_or(gid)
    }

    /// Alternate `index` of the glyph under the `ssty` feature, or its last.
    fn script_alternate(&self, glyph: GlyphId, index: usize) -> Option<u16> {
        let gsub = self.gsub.as_ref()?;
        let features = gsub.feature_list().ok()?;
        let feature = features
            .feature_records()
            .iter()
            .find(|record| record.feature_tag() == Tag::new(b"ssty"))?
            .feature(features.offset_data())
            .ok()?;
        let lookups = gsub.lookup_list().ok()?.lookups();
        for lookup in feature.lookup_list_indices() {
            let Ok(lookup) = lookups.get(usize::from(lookup.get())) else {
                continue;
            };
            let Ok(SubstitutionSubtables::Alternate(subtables)) = lookup.subtables() else {
                continue;
            };
            for subtable in subtables.iter() {
                if let Ok(AlternateSubst::Format1(alternates)) = subtable
                    && let Some(covered) = alternates.coverage().ok().and_then(|c| c.get(glyph))
                    && let Ok(set) = alternates.alternate_sets().get(covered as usize)
                {
                    let ids = set.alternate_glyph_ids();
                    return ids.get(index).or(ids.last()).map(|id| id.get().to_u16());
                }
            }
        }
        None
    }

    pub fn advance(&self, gid: u16) -> f32 {
        self.metrics.advance_width(gid.into()).unwrap_or(0.0)
    }

    pub fn italic_correction(&self, gid: u16) -> f32 {
        self.italics
            .as_ref()
            .and_then(|values| values.correction(gid.into()))
            .map_or(0.0, |v| v as f32)
    }

    /// Where an accent centres on the glyph: the middle, unless the font says.
    pub fn accent_attachment(&self, gid: u16) -> f32 {
        self.accents
            .as_ref()
            .and_then(|values| values.attachment(gid.into()))
            .map_or_else(
                || {
                    let outline = self.outline(gid);
                    (outline.min_x + outline.max_x) / 2.0
                },
                |v| v as f32,
            )
    }

    pub fn outline(&self, gid: u16) -> Rc<Outline> {
        if let Some(outline) = self.outlines.borrow().get(&gid) {
            return outline.clone();
        }
        let mut pen = Pen::default();
        if let Some(glyph) = self.glyphs.get(gid.into()) {
            let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
            if glyph.draw(settings, &mut pen).is_err() {
                pen = Pen::default();
            }
        }
        let bounds = pen.bounds;
        if let Some(path) = bounds.and_then(|b| plain_rectangle(&pen.path, b)) {
            pen.path = path;
        }
        let outline = Rc::new(Outline {
            path: pen.path,
            min_x: bounds.map_or(0.0, |b| b.min_x),
            min_y: bounds.map_or(0.0, |b| b.min_y),
            max_x: bounds.map_or(0.0, |b| b.max_x),
            max_y: bounds.map_or(0.0, |b| b.max_y),
        });
        self.outlines.borrow_mut().insert(gid, outline.clone());
        outline
    }

    /// The glyph grown to `size` along one axis: the first variant long enough,
    /// else one put together from pieces, else the longest there is.
    pub fn stretch(&self, gid: u16, size: f32, vertical: bool) -> Pieces {
        let Some(variants) = &self.variants else {
            return vec![(gid, 0.0)];
        };
        let axis = if vertical {
            StretchAxis::Vertical
        } else {
            StretchAxis::Horizontal
        };
        let Some(construction) = variants.glyph_construction(gid.into(), axis) else {
            return vec![(gid, 0.0)];
        };
        let mut longest = gid;
        for variant in construction.math_glyph_variant_records() {
            longest = variant.variant_glyph().to_u16();
            if f32::from(variant.advance_measurement().to_u16()) >= size {
                return vec![(longest, 0.0)];
            }
        }
        let min_overlap = f32::from(variants.min_connector_overlap().to_u16());
        construction
            .glyph_assembly()
            .and_then(|assembly| assemble(&assembly.ok()?, size, min_overlap))
            .unwrap_or_else(|| vec![(longest, 0.0)])
    }

    /// `c` in the alphabet `variant` names, where the font holds it.
    pub fn styled(&self, c: char, variant: Variant) -> Option<u16> {
        alphabet(c, variant)
            .and_then(|styled| self.glyph(styled))
            .or_else(|| self.glyph(c))
    }
}

fn full_advance(part: &GlyphPartRecord) -> f32 {
    f32::from(part.full_advance().to_u16())
}

/// Repeat the extenders until the pieces reach `size`, then share the excess
/// among the joints.
fn assemble(assembly: &GlyphAssembly, size: f32, min_overlap: f32) -> Option<Pieces> {
    let parts = assembly.part_records();
    let extends = |part: &GlyphPartRecord| part.part_flags().contains(PartFlags::EXTENDER_FLAG);
    let extenders = parts.iter().filter(|p| extends(p)).count();
    let mut chain: Vec<&GlyphPartRecord> = Vec::new();
    for repeats in 0.. {
        chain.clear();
        for part in parts {
            let count = if extends(part) { repeats } else { 1 };
            chain.extend(std::iter::repeat_n(part, count));
        }
        let joints = chain.len().saturating_sub(1) as f32;
        let full: f32 = chain.iter().map(|p| full_advance(p)).sum();
        let done = full - joints * min_overlap >= size;
        if done || extenders == 0 || chain.len() + extenders > MAX_PARTS {
            break;
        }
    }
    let full: f32 = chain.iter().map(|p| full_advance(p)).sum();
    let joints = chain.len().checked_sub(1)?;
    let mut wanted = min_overlap;
    if joints > 0 {
        wanted = wanted.max((full - size) / joints as f32);
    }
    let mut at = 0.0;
    let mut pieces = Vec::with_capacity(chain.len());
    for (i, part) in chain.iter().enumerate() {
        pieces.push((part.glyph_id().to_u16(), at));
        if let Some(next) = chain.get(i + 1) {
            let end = part.end_connector_length().to_u16();
            let room = end.min(next.start_connector_length().to_u16());
            at += full_advance(part) - wanted.min(f32::from(room)).max(min_overlap);
        }
    }
    Some(pieces)
}

/// The Mathematical Alphanumeric Symbol for `c`; `None` where the variant
/// leaves it as it is.
fn alphabet(c: char, variant: Variant) -> Option<char> {
    // Letters Unicode had before the block, whose places in it stand empty.
    let early = match (variant, c) {
        (Variant::Italic, 'h') => Some('ℎ'),
        (Variant::Script, 'B') => Some('ℬ'),
        (Variant::Script, 'E') => Some('ℰ'),
        (Variant::Script, 'F') => Some('ℱ'),
        (Variant::Script, 'H') => Some('ℋ'),
        (Variant::Script, 'I') => Some('ℐ'),
        (Variant::Script, 'L') => Some('ℒ'),
        (Variant::Script, 'M') => Some('ℳ'),
        (Variant::Script, 'R') => Some('ℛ'),
        (Variant::Script, 'e') => Some('ℯ'),
        (Variant::Script, 'g') => Some('ℊ'),
        (Variant::Script, 'o') => Some('ℴ'),
        (Variant::Fraktur, 'C') => Some('ℭ'),
        (Variant::Fraktur, 'H') => Some('ℌ'),
        (Variant::Fraktur, 'I') => Some('ℑ'),
        (Variant::Fraktur, 'R') => Some('ℜ'),
        (Variant::Fraktur, 'Z') => Some('ℨ'),
        (Variant::DoubleStruck, 'C') => Some('ℂ'),
        (Variant::DoubleStruck, 'H') => Some('ℍ'),
        (Variant::DoubleStruck, 'N') => Some('ℕ'),
        (Variant::DoubleStruck, 'P') => Some('ℙ'),
        (Variant::DoubleStruck, 'Q') => Some('ℚ'),
        (Variant::DoubleStruck, 'R') => Some('ℝ'),
        (Variant::DoubleStruck, 'Z') => Some('ℤ'),
        (Variant::Italic, 'ı') => Some('𝚤'),
        (Variant::Italic, 'ȷ') => Some('𝚥'),
        _ => None,
    };
    if early.is_some() {
        return early;
    }
    // The first Latin capital, Greek capital and digit of each alphabet.
    let (latin, greek, digit) = match variant {
        Variant::Normal => return None,
        Variant::Bold => (0x1D400, 0x1D6A8, 0x1D7CE),
        Variant::Italic => (0x1D434, 0x1D6E2, 0),
        Variant::BoldItalic => (0x1D468, 0x1D71C, 0),
        Variant::Script => (0x1D49C, 0, 0),
        Variant::BoldScript => (0x1D4D0, 0, 0),
        Variant::Fraktur => (0x1D504, 0, 0),
        Variant::DoubleStruck => (0x1D538, 0, 0x1D7D8),
        Variant::BoldFraktur => (0x1D56C, 0, 0),
        Variant::SansSerif => (0x1D5A0, 0, 0x1D7E2),
        Variant::SansSerifBold => (0x1D5D4, 0x1D756, 0x1D7EC),
        Variant::SansSerifItalic => (0x1D608, 0, 0),
        Variant::SansSerifBoldItalic => (0x1D63C, 0x1D790, 0),
        Variant::Monospace => (0x1D670, 0, 0x1D7F6),
    };
    let code = c as u32;
    let (base, offset) = match c {
        'A'..='Z' => (latin, code - 'A' as u32),
        'a'..='z' => (latin, 26 + code - 'a' as u32),
        'Α'..='Ω' => (greek, code - 'Α' as u32),
        'α'..='ω' => (greek, 26 + code - 'α' as u32),
        '∂' => (greek, 51),
        'ϵ' => (greek, 52),
        'ϑ' => (greek, 53),
        'ϰ' => (greek, 54),
        'ϕ' => (greek, 55),
        'ϱ' => (greek, 56),
        'ϖ' => (greek, 57),
        '0'..='9' => (digit, code - '0' as u32),
        _ => return None,
    };
    (base != 0).then(|| char::from_u32(base + offset)).flatten()
}
