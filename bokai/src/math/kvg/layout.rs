//! Typesetting: a [`MathExpr`] into ink at positions, after TeX's rules with
//! the font's own constants. Lengths are font units, y up from the baseline.

use super::font::{MathFont, Pieces};
use crate::math::{
    Class, ColAlign, MathExpr, Notation, Operator, Table, Variant, classes, has_movable_limits,
    is_bar, is_brace, is_invisible, is_large,
};

/// The tallest a fence and the widest a brace grows, in em.
const MAX_STRETCH: f32 = 40.0;

#[derive(Debug, Clone)]
pub enum Ink {
    Glyph {
        gid: u16,
        x: f32,
        y: f32,
        scale: f32,
    },
    /// A filled four-cornered shape: a rule or a strike.
    Quad([(f32, f32); 4]),
}

#[derive(Debug, Clone, Default)]
pub struct Block {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub ink: Vec<Ink>,
    /// How far the top of the last glyph leans past its width.
    italic: f32,
    /// The glyph a block of one character is.
    glyph: Option<u16>,
    /// A large operator, whose lower script tucks under its slant.
    large: bool,
}

impl Block {
    /// Draw `other` with its origin at `(x, y)`. The extents grow to hold it.
    fn place(&mut self, other: Block, x: f32, y: f32) {
        self.ascent = self.ascent.max(other.ascent + y);
        self.descent = self.descent.max(other.descent - y);
        self.ink.extend(other.ink.into_iter().map(|ink| match ink {
            Ink::Glyph {
                gid,
                x: gx,
                y: gy,
                scale,
            } => Ink::Glyph {
                gid,
                x: gx + x,
                y: gy + y,
                scale,
            },
            Ink::Quad(corners) => Ink::Quad(corners.map(|(cx, cy)| (cx + x, cy + y))),
        }));
    }

    /// Set `other` after what is here.
    fn append(&mut self, other: Block) {
        let x = self.width;
        self.width += other.width;
        self.italic = other.italic;
        self.place(other, x, 0.0);
    }

    /// Fill a rectangle from its lower left corner.
    fn rule(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.ascent = self.ascent.max(y + height);
        self.descent = self.descent.max(-y);
        self.ink.push(Ink::Quad([
            (x, y),
            (x + width, y),
            (x + width, y + height),
            (x, y + height),
        ]));
    }

    fn height(&self) -> f32 {
        self.ascent + self.descent
    }
}

#[derive(Clone, Copy)]
struct Style {
    display: bool,
    /// 0 for text, 1 for scripts, 2 for scripts of scripts.
    level: usize,
}

impl Style {
    fn script(self) -> Self {
        Style {
            display: false,
            level: (self.level + 1).min(2),
        }
    }

    /// The parts of a fraction: text size from display, else a script.
    fn fraction(self) -> Self {
        if self.display {
            Style {
                display: false,
                ..self
            }
        } else {
            self.script()
        }
    }
}

/// The size an operator grows to.
#[derive(Clone, Copy)]
enum Stretch {
    /// Around a neighbour of this ascent and descent.
    Around(f32, f32),
    Across(f32),
}

/// Set an equation; `None` where it holds an element with no layout here or a
/// character the font lacks.
pub fn typeset(font: &MathFont, expr: &MathExpr, display: bool) -> Option<Block> {
    Setter { font }.set(expr, Style { display, level: 0 }, None)
}

struct Setter<'a> {
    font: &'a MathFont,
}

impl Setter<'_> {
    fn scale(&self, style: Style) -> f32 {
        self.font.constants.script_scale[style.level]
    }

    fn em(&self, style: Style) -> f32 {
        self.font.upem * self.scale(style)
    }

    fn set(&self, expr: &MathExpr, style: Style, stretch: Option<Stretch>) -> Option<Block> {
        let em = self.em(style);
        Some(match expr {
            MathExpr::Row(items) if items.len() == 1 => self.set(&items[0], style, stretch)?,
            MathExpr::Row(items) => self.row(items, style)?,
            MathExpr::Token { text, variant, .. } => self.text(text, *variant, style)?,
            MathExpr::Op(op) => self.operator(op, style, stretch)?,
            MathExpr::Scripts { base, sub, sup } => {
                let base = self.set(base, style, stretch)?;
                self.scripts(base, sub.as_deref(), sup.as_deref(), style)?
            }
            MathExpr::Limits { base, under, over } => {
                self.limits(base, under.as_deref(), over.as_deref(), style, stretch)?
            }
            MathExpr::Frac { num, den, line } => self.fraction(num, den, *line, style)?,
            MathExpr::Sqrt(body) => self.radical(body, None, style)?,
            MathExpr::Root { radicand, index } => self.radical(radicand, Some(index), style)?,
            MathExpr::Table(table) => self.table(table, style)?,
            MathExpr::Enclose(lines, body) => {
                let body = self.set(body, style, None)?;
                self.enclose(*lines, body, style)
            }
            MathExpr::Phantom(body) => Block {
                ink: Vec::new(),
                ..self.set(body, style, None)?
            },
            MathExpr::Style { display, body } => self.set(
                body,
                Style {
                    display: *display,
                    ..style
                },
                stretch,
            )?,
            MathExpr::Space(width) => Block {
                width: width * em,
                ..Block::default()
            },
            MathExpr::Unknown(_) => return None,
        })
    }

    fn glyph(&self, gid: u16, scale: f32) -> Block {
        let outline = self.font.outline(gid);
        Block {
            width: self.font.advance(gid) * scale,
            ascent: outline.max_y.max(0.0) * scale,
            descent: (-outline.min_y).max(0.0) * scale,
            italic: self.font.italic_correction(gid) * scale,
            glyph: Some(gid),
            ink: vec![Ink::Glyph {
                gid,
                x: 0.0,
                y: 0.0,
                scale,
            }],
            large: false,
        }
    }

    fn text(&self, text: &str, variant: Variant, style: Style) -> Option<Block> {
        let mut out = Block::default();
        let mut count = 0;
        for c in text.chars() {
            // Joiners and variation selectors.
            if matches!(c, '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2064}' | '\u{FE00}'..='\u{FE0F}')
            {
                continue;
            }
            let gid = self.font.styled(c, variant)?;
            let block = self.glyph(self.font.script_form(gid, style.level), self.scale(style));
            out.glyph = block.glyph;
            out.append(block);
            count += 1;
        }
        if count != 1 {
            out.glyph = None;
        }
        Some(out)
    }

    fn operator(&self, op: &Operator, style: Style, stretch: Option<Stretch>) -> Option<Block> {
        if is_invisible(&op.text) {
            return Some(Block::default());
        }
        let text = match op.text.as_str() {
            "-" => "−",
            "*" => "∗",
            "'" => "′",
            "︷" => "⏞",
            "︸" => "⏟",
            text => text,
        };
        let scale = self.scale(style);
        let mut chars = text.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            let gid = self.font.glyph(c)?;
            match stretch {
                Some(Stretch::Around(ascent, descent)) => {
                    return Some(self.fence(gid, ascent, descent, scale));
                }
                Some(Stretch::Across(width)) => {
                    let size = width.min(MAX_STRETCH * self.font.upem) / scale;
                    return Some(self.across(&self.font.stretch(gid, size, false), scale));
                }
                None if is_large(c) => {
                    let pieces = if style.display {
                        let height = self.font.constants.display_operator_height;
                        self.font.stretch(gid, height, true)
                    } else {
                        vec![(gid, 0.0)]
                    };
                    let mut block = self.centred(&pieces, scale);
                    block.large = true;
                    return Some(block);
                }
                None => {}
            }
        }
        self.text(text, op.variant.unwrap_or(Variant::Normal), style)
    }

    /// Pieces stacked upward, their middle on the axis.
    fn centred(&self, pieces: &Pieces, scale: f32) -> Block {
        let top = pieces
            .iter()
            .map(|&(gid, at)| {
                let outline = self.font.outline(gid);
                at + outline.max_y - outline.min_y
            })
            .fold(0.0, f32::max);
        let bottom = self.font.constants.axis - top / 2.0;
        let mut out = Block::default();
        for &(gid, at) in pieces {
            let block = self.glyph(gid, scale);
            out.width = out.width.max(block.width);
            out.italic = block.italic;
            let y = (bottom + at - self.font.outline(gid).min_y) * scale;
            out.place(
                Block {
                    ascent: 0.0,
                    descent: 0.0,
                    ..block
                },
                0.0,
                y,
            );
        }
        out.ascent = (bottom + top) * scale;
        out.descent = -bottom * scale;
        out
    }

    /// A fence tall enough for what it stands beside, TeX's shortfall allowed.
    fn fence(&self, gid: u16, ascent: f32, descent: f32, scale: f32) -> Block {
        let axis = self.font.constants.axis * scale;
        let full = 2.0 * (ascent - axis).max(descent + axis);
        let size = (full * 0.9)
            .max(full - 0.5 * self.font.upem * scale)
            .min(MAX_STRETCH * self.font.upem);
        let natural = self.glyph(gid, scale);
        if natural.height() >= size {
            return natural;
        }
        self.centred(&self.font.stretch(gid, size / scale, true), scale)
    }

    /// Pieces laid rightward from the origin.
    fn across(&self, pieces: &Pieces, scale: f32) -> Block {
        let mut out = Block::default();
        let start = pieces
            .first()
            .map_or(0.0, |&(gid, _)| self.font.outline(gid).min_x);
        for &(gid, at) in pieces {
            let outline = self.font.outline(gid);
            out.width = out.width.max((at + outline.max_x - start) * scale);
            // `Block::glyph` floors both extents at the baseline, which a mark
            // drawn high above it must not.
            out.place(self.glyph(gid, scale), (at - start) * scale, 0.0);
        }
        out
    }

    fn row(&self, items: &[MathExpr], style: Style) -> Option<Block> {
        let classes = classes(items);
        // What grows waits for the height of what does not.
        let grows: Vec<bool> = items.iter().map(is_stretchy_fence).collect();
        let mut blocks: Vec<Option<Block>> = Vec::with_capacity(items.len());
        let (mut ascent, mut descent) = (0f32, 0f32);
        for (item, &grows) in items.iter().zip(&grows) {
            if grows {
                blocks.push(None);
                continue;
            }
            let block = self.set(item, style, None)?;
            ascent = ascent.max(block.ascent);
            descent = descent.max(block.descent);
            blocks.push(Some(block));
        }
        let em = self.em(style);
        let mut out = Block::default();
        let mut previous = Class::None;
        let mut trailing: Option<f32> = None;
        for ((item, class), block) in items.iter().zip(classes).zip(blocks) {
            let block = match block {
                Some(block) => block,
                None => self.set(item, style, Some(Stretch::Around(ascent, descent)))?,
            };
            if class != Class::None {
                let op = item.core_operator();
                let before = match (trailing, op.and_then(|op| op.lspace)) {
                    (Some(after), before) => after + before.unwrap_or(0.0),
                    (None, Some(before)) if previous != Class::None => before,
                    (None, _) => spacing(previous, class, style.level),
                };
                out.width += before * em;
                trailing = op.and_then(|op| op.rspace);
                previous = class;
            }
            out.append(block);
        }
        Some(out)
    }

    fn scripts(
        &self,
        mut base: Block,
        sub: Option<&MathExpr>,
        sup: Option<&MathExpr>,
        style: Style,
    ) -> Option<Block> {
        let c = &self.font.constants;
        let s = self.scale(style);
        let set = |expr: Option<&MathExpr>| match expr {
            Some(expr) => self.set(expr, style.script(), None).map(Some),
            None => Some(None),
        };
        let (sub, sup) = (set(sub)?, set(sup)?);
        let tall = base.glyph.is_none();
        let mut up = sup.as_ref().map_or(0.0, |sup| {
            let drop = if tall {
                base.ascent - c.sup_drop_max * s
            } else {
                0.0
            };
            (c.sup_shift_up * s)
                .max(drop)
                .max(sup.descent + c.sup_bottom_min * s)
        });
        let mut down = sub.as_ref().map_or(0.0, |sub| {
            let drop = if tall {
                base.descent + c.sub_drop_min * s
            } else {
                0.0
            };
            (c.sub_shift_down * s)
                .max(drop)
                .max(sub.ascent - c.sub_top_max * s)
        });
        if let (Some(sub), Some(sup)) = (&sub, &sup) {
            let short = c.sub_sup_gap * s - ((up - sup.descent) - (sub.ascent - down));
            if short > 0.0 {
                // Raise the upper script as far as the font lets it, then lower
                // the other.
                let raise = (c.sup_bottom_max_with_sub * s - (up - sup.descent))
                    .max(0.0)
                    .min(short);
                up += raise;
                down += short - raise;
            }
        }
        let (width, italic, large) = (base.width, base.italic, base.large);
        let mut reach = width;
        if let Some(sup) = sup {
            // A large operator's advance already takes in its slant.
            let x = if large { width } else { width + italic };
            reach = reach.max(x + sup.width);
            base.place(sup, x, up);
        }
        if let Some(sub) = sub {
            let x = if large { width - italic } else { width };
            reach = reach.max(x + sub.width);
            base.place(sub, x, -down);
        }
        base.width = reach + c.space_after_script * s;
        base.italic = 0.0;
        base.glyph = None;
        Some(base)
    }

    fn limits(
        &self,
        base: &MathExpr,
        under: Option<&MathExpr>,
        over: Option<&MathExpr>,
        style: Style,
        stretch: Option<Stretch>,
    ) -> Option<Block> {
        let c = &self.font.constants;
        let s = self.scale(style);
        let operator = base.core_operator();
        let movable = operator.is_some_and(|op| {
            op.movable_limits
                .unwrap_or_else(|| has_movable_limits(&op.text))
        });
        if movable && !style.display {
            let base = self.set(base, style, stretch)?;
            return self.scripts(base, under, over, style);
        }
        // A mark that spans the base keeps the base's size; a limit is a script.
        let spans = |mark: Option<&MathExpr>| {
            mark.and_then(MathExpr::core_operator)
                .is_some_and(|op| op.stretchy != Some(false) && spans_across(&op.text))
        };
        let label = |mark: Option<&MathExpr>| match mark {
            Some(mark) if !spans(Some(mark)) && !is_accent(mark) => {
                self.set(mark, style.script(), None).map(Some)
            }
            _ => Some(None),
        };
        let (mut above, mut below) = (label(over)?, label(under)?);
        let base = if operator.is_some_and(|op| spans_across(&op.text)) {
            // An arrow reaches past the words set over it.
            let widest = [&above, &below]
                .into_iter()
                .flatten()
                .map(|b| b.width)
                .fold(0.0, f32::max);
            self.set(
                base,
                style,
                Some(Stretch::Across(widest + 0.5 * self.em(style))),
            )?
        } else {
            self.set(base, style, stretch)?
        };
        let (width, italic) = (base.width, base.italic);
        let across = |mark: Option<&MathExpr>| match mark {
            Some(mark) if spans(Some(mark)) => self
                .set(mark, style, Some(Stretch::Across(width)))
                .map(Some),
            _ => Some(None),
        };
        above = above.or(across(over)?);
        below = below.or(across(under)?);

        let mut out = if let Some(mark) = over.filter(|m| above.is_none() && is_accent(m)) {
            self.accented(base, mark, style)?
        } else {
            base
        };
        out.glyph = None;
        if under.is_some_and(|m| below.is_none() && is_accent(m)) {
            let y = -out.descent - (c.bar_gap + c.rule) * s;
            out.rule(0.0, y, width, c.rule * s);
        }
        let mut left = 0f32;
        let mut right = out.width;
        let mut stack = |out: &mut Block, block: Block, lean: f32, y: f32| {
            let x = (width - block.width) / 2.0 + lean;
            left = left.min(x);
            right = right.max(x + block.width);
            out.place(block, x, y);
        };
        if let Some(block) = above {
            let y = if spans(over) {
                // The glyph's own ink, whatever height the font draws it at.
                let (bottom, _) = self.ink_extent(&block);
                out.ascent + c.bar_gap * s - bottom
            } else {
                out.ascent + (c.upper_limit_rise * s).max(block.descent + c.upper_limit_gap * s)
            };
            stack(&mut out, block, italic / 2.0, y);
        }
        if let Some(block) = below {
            let y = if spans(under) {
                let (_, top) = self.ink_extent(&block);
                -out.descent - c.bar_gap * s - top
            } else {
                -out.descent - (c.lower_limit_drop * s).max(block.ascent + c.lower_limit_gap * s)
            };
            stack(&mut out, block, -italic / 2.0, y);
        }
        if left < 0.0 {
            let mut shifted = Block::default();
            shifted.place(out, -left, 0.0);
            out = shifted;
        }
        out.width = right - left;
        out.italic = 0.0;
        Some(out)
    }

    /// The lowest and highest ink of a block.
    fn ink_extent(&self, block: &Block) -> (f32, f32) {
        let mut extent = (f32::MAX, f32::MIN);
        for ink in &block.ink {
            let (low, high) = match ink {
                Ink::Glyph { gid, y, scale, .. } => {
                    let outline = self.font.outline(*gid);
                    (y + outline.min_y * scale, y + outline.max_y * scale)
                }
                Ink::Quad(corners) => corners
                    .iter()
                    .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.1), h.max(p.1))),
            };
            extent = (extent.0.min(low), extent.1.max(high));
        }
        extent
    }

    fn accented(&self, mut base: Block, mark: &MathExpr, style: Style) -> Option<Block> {
        let c = &self.font.constants;
        let s = self.scale(style);
        let mark = mark.accent()?;
        let glyph = base.glyph;
        if mark == '\u{305}' {
            // Over one leaning letter the bar follows its ink.
            let (x, width) = match glyph.map(|gid| self.font.outline(gid)) {
                Some(outline) => (outline.min_x * s, (outline.max_x - outline.min_x) * s),
                None => (0.0, base.width),
            };
            base.rule(x, base.ascent + c.bar_gap * s, width, c.rule * s);
            return Some(base);
        }
        let gid = self.font.glyph(mark)?;
        let outline = self.font.outline(gid);
        let pieces = if base.width > 1.25 * (outline.max_x - outline.min_x) * s && glyph.is_none() {
            self.font.stretch(gid, 0.85 * base.width / s, false)
        } else {
            vec![(gid, 0.0)]
        };
        let centre = glyph.map_or(base.width / 2.0, |gid| self.font.accent_attachment(gid) * s);
        let y = (base.ascent - c.accent_base * s).max(0.0);
        let mut block = self.across(&pieces, s);
        let own = match pieces[..] {
            [(gid, _)] => (self.font.accent_attachment(gid) - self.font.outline(gid).min_x) * s,
            _ => block.width / 2.0,
        };
        block.descent = 0.0;
        base.place(block, centre - own, y);
        Some(base)
    }

    fn fraction(&self, num: &MathExpr, den: &MathExpr, line: bool, style: Style) -> Option<Block> {
        let c = &self.font.constants;
        let s = self.scale(style);
        let d = usize::from(style.display);
        let num = self.set(num, style.fraction(), None)?;
        let den = self.set(den, style.fraction(), None)?;
        let (mut up, mut down);
        if line {
            up = (c.num_shift[d] * s).max((c.axis + c.rule / 2.0 + c.num_gap[d]) * s + num.descent);
            down =
                (c.den_shift[d] * s).max((c.rule / 2.0 + c.den_gap[d] - c.axis) * s + den.ascent);
        } else {
            up = c.stack_top_shift[d] * s;
            down = c.stack_bottom_shift[d] * s;
            let short = c.stack_gap[d] * s - ((up - num.descent) - (den.ascent - down));
            if short > 0.0 {
                up += short / 2.0;
                down += short / 2.0;
            }
        }
        let margin = 0.1 * self.em(style);
        let inner = num.width.max(den.width);
        let mut out = Block {
            width: inner + 2.0 * margin,
            ..Block::default()
        };
        let (nx, dx) = ((inner - num.width) / 2.0, (inner - den.width) / 2.0);
        if line {
            out.rule(
                margin / 2.0,
                (c.axis - c.rule / 2.0) * s,
                inner + margin,
                c.rule * s,
            );
        }
        out.place(num, margin + nx, up);
        out.place(den, margin + dx, -down);
        Some(out)
    }

    fn radical(&self, body: &MathExpr, index: Option<&MathExpr>, style: Style) -> Option<Block> {
        let c = &self.font.constants;
        let s = self.scale(style);
        let body = self.set(body, style, None)?;
        let rule = c.radical_rule * s;
        let mut gap = c.radical_gap[usize::from(style.display)] * s;
        let wanted = body.height() + gap + rule;
        let sign = self.font.stretch(
            self.font.glyph('√')?,
            wanted.min(MAX_STRETCH * self.font.upem) / s,
            true,
        );
        let mut sign = self.centred(&sign, s);
        let height = sign.height();
        gap += (height - wanted).max(0.0) / 2.0;
        let top = body.ascent + gap + rule;
        let lift = top - sign.ascent;
        let bottom = top - height;

        let mut out = Block::default();
        let mut x = 0.0;
        if let Some(index) = index {
            let script = Style {
                display: false,
                level: 2,
            };
            let index = self.set(index, script, None)?;
            let y = bottom + c.radical_degree_raise.max(0.66) * height + index.descent;
            let width = index.width;
            out.place(index, c.radical_kern_before * s, y);
            // A long index pushes the sign, and a short one stands in its hook.
            x = (c.radical_kern_before * s + width + c.radical_kern_after * s).max(0.0);
        }
        let hook = sign.width;
        sign.ascent = 0.0;
        sign.descent = 0.0;
        out.place(sign, x, lift);
        out.descent = out.descent.max(-bottom);
        out.rule(x + hook, top - rule, body.width, rule);
        out.ascent = out.ascent.max(top + c.radical_extra * s);
        out.width = x + hook + body.width;
        out.place(body, x + hook, 0.0);
        Some(out)
    }

    fn table(&self, table: &Table, style: Style) -> Option<Block> {
        let c = &self.font.constants;
        let s = self.scale(style);
        let em = self.em(style);
        let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        let inner = Style {
            display: table.display,
            ..style
        };
        let mut widths = vec![0f32; columns];
        let mut rows = Vec::with_capacity(table.rows.len());
        for row in &table.rows {
            let mut cells = Vec::with_capacity(row.len());
            // Room for a line of text, so short rows keep their distance.
            let (mut ascent, mut descent) = (0.75 * em, 0.3 * em);
            for (cell, width) in row.iter().zip(&mut widths) {
                let block = self.set(cell, inner, None)?;
                *width = width.max(block.width);
                ascent = ascent.max(block.ascent);
                descent = descent.max(block.descent);
                cells.push(block);
            }
            rows.push((cells, ascent, descent));
        }
        let align = |i: usize| table.aligns.get(i).copied().unwrap_or(ColAlign::Center);
        let gaps: Vec<f32> = (0..columns.saturating_sub(1))
            .map(|i| {
                // `x &= y`: the relation opens the next column, and its space
                // falls between the two.
                let joined = align(i) == ColAlign::Right && align(i + 1) == ColAlign::Left;
                let given = table.gaps.get(i).or(table.gaps.last()).copied();
                em * if joined {
                    given.unwrap_or(0.0).max(5.0 / 18.0)
                } else {
                    given.unwrap_or(0.8)
                }
            })
            .collect();
        let row_gap = 0.25 * em;
        let margin = if table.frame { 0.4 * em } else { 0.0 };
        let rule = c.rule * s;
        let width = widths.iter().sum::<f32>() + gaps.iter().sum::<f32>() + 2.0 * margin;
        let height = rows.iter().map(|(_, a, d)| a + d).sum::<f32>()
            + row_gap * rows.len().saturating_sub(1) as f32
            + 2.0 * margin;
        let top = c.axis * s + height / 2.0;
        let mut out = Block {
            width,
            ..Block::default()
        };
        let mut y = top - margin;
        for (r, (cells, ascent, descent)) in rows.into_iter().enumerate() {
            if r > 0 {
                if table.row_lines.get(r - 1) == Some(&true) {
                    out.rule(0.0, y - (row_gap + rule) / 2.0, width, rule);
                }
                y -= row_gap;
            }
            let mut x = margin;
            for (i, cell) in cells.into_iter().enumerate() {
                let slack = widths[i] - cell.width;
                let shift = match align(i) {
                    ColAlign::Left => 0.0,
                    ColAlign::Center => slack / 2.0,
                    ColAlign::Right => slack,
                };
                out.place(cell, x + shift, y - ascent);
                x += widths[i] + gaps.get(i).copied().unwrap_or(0.0);
            }
            y -= ascent + descent;
        }
        let bottom = top - height;
        let mut x = margin;
        for (i, gap) in gaps.iter().enumerate() {
            x += widths[i];
            if table.column_lines.get(i) == Some(&true) {
                out.rule(x + (gap - rule) / 2.0, bottom, rule, height);
            }
            x += gap;
        }
        out.ascent = top;
        out.descent = -bottom;
        if table.frame {
            let sides = Notation {
                top: true,
                bottom: true,
                left: true,
                right: true,
                ..Notation::default()
            };
            self.lines(&mut out, sides, rule);
        }
        Some(out)
    }

    fn enclose(&self, lines: Notation, body: Block, style: Style) -> Block {
        let rule = self.font.constants.rule * self.scale(style);
        let em = self.em(style);
        let pad = |line: bool, by: f32| if line { by * em } else { 0.0 };
        let left = pad(lines.left, 0.2);
        let mut out = Block {
            width: left + body.width + pad(lines.right, 0.2),
            ascent: body.ascent + pad(lines.top, 0.15),
            descent: body.descent + pad(lines.bottom, 0.15),
            ..Block::default()
        };
        out.place(body, left, 0.0);
        self.lines(&mut out, lines, rule);
        out
    }

    /// Draw lines on the edges of a block and across it.
    fn lines(&self, out: &mut Block, lines: Notation, rule: f32) {
        let (width, top, bottom) = (out.width, out.ascent, -out.descent);
        let height = top - bottom;
        let edges = [
            (lines.top, 0.0, top - rule, width, rule),
            (lines.bottom, 0.0, bottom, width, rule),
            (lines.left, 0.0, bottom, rule, height),
            (lines.right, width - rule, bottom, rule, height),
            (
                lines.horizontal_strike,
                0.0,
                (top + bottom - rule) / 2.0,
                width,
                rule,
            ),
            (
                lines.vertical_strike,
                (width - rule) / 2.0,
                bottom,
                rule,
                height,
            ),
        ];
        for (drawn, x, y, w, h) in edges {
            if drawn {
                out.rule(x, y, w, h);
            }
        }
        let length = width.hypot(height).max(1.0);
        let mut strike = |from: f32, to: f32| {
            // Half the line's thickness, square to its run.
            let (dx, dy) = (
                -(to - from) / length * rule / 2.0,
                width / length * rule / 2.0,
            );
            out.ink.push(Ink::Quad([
                (-dx, from - dy),
                (width - dx, to - dy),
                (width + dx, to + dy),
                (dx, from + dy),
            ]));
        };
        if lines.up_diagonal {
            strike(bottom, top);
        }
        if lines.down_diagonal {
            strike(top, bottom);
        }
    }
}

fn is_accent(expr: &MathExpr) -> bool {
    expr.accent().is_some()
        && expr
            .core_operator()
            .is_none_or(|op| op.stretchy.is_none() || !op.text.starts_with('→'))
}

fn is_stretchy_fence(item: &MathExpr) -> bool {
    item.core_operator().is_some_and(|op| {
        op.stretchy.unwrap_or_else(|| {
            is_bar(&op.text)
                || matches!(
                    op.text.as_str(),
                    "(" | ")"
                        | "["
                        | "]"
                        | "{"
                        | "}"
                        | "⟨"
                        | "⟩"
                        | "⌊"
                        | "⌋"
                        | "⌈"
                        | "⌉"
                        | "⟦"
                        | "⟧"
                        | "⟮"
                        | "⟯"
                )
        }) && !spans_across(&op.text)
    })
}

/// A mark that grows to the width of what it stands over or under.
fn spans_across(text: &str) -> bool {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return false;
    };
    is_brace(c)
        || matches!(
            c,
            '←'..='↔' | '↚'..='↞' | '↠' | '↢'..='↦'
                | '↩'..='↮' | '↼'..='↽' | '⇀'..='⇁' | '⇄' | '⇆'..='⇇' | '⇉' | '⇋'..='⇐' | '⇒'
                | '⇔' | '⇚'..='⇛' | '⟵'..='⟿'
        )
}

/// The space between two pieces of a row, in em. Scripts keep only the thin
/// space around operators.
fn spacing(left: Class, right: Class, level: usize) -> f32 {
    use Class::{Bin, Close, None, Op, Open, Ord, Punct, Rel};
    const THIN: f32 = 3.0 / 18.0;
    const MEDIUM: f32 = 4.0 / 18.0;
    const THICK: f32 = 5.0 / 18.0;
    let space = match (left, right) {
        (None, _) | (_, None) => return 0.0,
        (Ord | Close | Op, Op) | (Op, Ord) => return THIN,
        (Bin, _) | (_, Bin) => MEDIUM,
        (Rel, Rel) => 0.0,
        (Punct, _) => THIN,
        (Rel, Close | Punct) => 0.0,
        (Open, Rel) => 0.0,
        (Rel, _) | (_, Rel) => THICK,
        _ => 0.0,
    };
    if level == 0 { space } else { 0.0 }
}
