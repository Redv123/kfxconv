//! A typeset equation as the shapes KFX draws.

use std::collections::HashMap;

use super::font::{MathFont, polygon};
use super::layout::{Ink, typeset};
use crate::math::Math;

/// The most numbers one path bundle holds. Kindle Previewer splits a book's
/// paths at about 45 KB, and an 11th-generation Paperwhite crashes on more.
const BUNDLE_NUMBERS: usize = 6000;

/// An equation wider than this, in em, or of more shapes is set as text.
const MAX_WIDTH: f32 = 200.0;
const MAX_SHAPES: usize = 4000;

/// Blank border, in em, against a glyph whose curve passes its box.
const MARGIN: f32 = 0.03;

#[derive(Debug, Clone, PartialEq)]
pub enum PathRef {
    /// A glyph's path in a bundle.
    Bundled { bundle: usize, index: usize },
    /// The corners of a rule.
    Inline(Vec<f32>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub path: PathRef,
    /// `[a, c, b, d, x, y]` over the path's coordinates, y down.
    pub transform: [f32; 6],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The canvas, in the units of the paths.
    pub width: f32,
    pub height: f32,
    /// How much of the height lies under the baseline.
    pub depth: f32,
    /// Units to the em.
    pub upem: f32,
    pub shapes: Vec<Shape>,
}

/// The glyph paths a book's equations share, each bundle under its size limit.
#[derive(Default)]
pub struct PathBundles {
    font: Option<MathFont>,
    bundles: Vec<Vec<Vec<f32>>>,
    numbers: usize,
    placed: HashMap<u16, (usize, usize)>,
}

impl PathBundles {
    /// The paths of each bundle, in order.
    pub fn bundles(&self) -> &[Vec<Vec<f32>>] {
        &self.bundles
    }

    pub fn is_empty(&self) -> bool {
        self.bundles.is_empty()
    }

    fn add(&mut self, gid: u16, path: &[f32]) -> PathRef {
        let (bundle, index) = *self.placed.entry(gid).or_insert_with(|| {
            if self.bundles.is_empty() || self.numbers + path.len() > BUNDLE_NUMBERS {
                self.bundles.push(Vec::new());
                self.numbers = 0;
            }
            self.numbers += path.len();
            let bundle = self.bundles.len() - 1;
            self.bundles[bundle].push(path.to_vec());
            (bundle, self.bundles[bundle].len() - 1)
        });
        PathRef::Bundled { bundle, index }
    }
}

/// Draw an equation, its glyphs added to `paths`; `None` for one to set as text.
pub fn draw(math: &Math, paths: &mut PathBundles) -> Option<Drawing> {
    let font = paths.font.take().unwrap_or_else(MathFont::stix);
    let drawing = draw_with(&font, math, paths);
    paths.font = Some(font);
    drawing
}

fn draw_with(font: &MathFont, math: &Math, paths: &mut PathBundles) -> Option<Drawing> {
    let block = typeset(font, &math.expr, math.display)?;
    if block.width > MAX_WIDTH * font.upem || block.ink.len() > MAX_SHAPES {
        return None;
    }
    // The advance keeps the space around the equation, and ink past it still
    // shows.
    let (mut left, mut right) = (0f32, block.width);
    let (mut low, mut high) = (-block.descent, block.ascent);
    let mut grow = |x0: f32, x1: f32, y0: f32, y1: f32| {
        left = left.min(x0);
        right = right.max(x1);
        low = low.min(y0);
        high = high.max(y1);
    };
    for ink in &block.ink {
        match ink {
            Ink::Glyph { gid, x, y, scale } => {
                let o = font.outline(*gid);
                if !o.path.is_empty() {
                    grow(
                        x + o.min_x * scale,
                        x + o.max_x * scale,
                        y + o.min_y * scale,
                        y + o.max_y * scale,
                    );
                }
            }
            Ink::Quad(corners) => {
                for (x, y) in corners {
                    grow(*x, *x, *y, *y);
                }
            }
        }
    }
    let margin = MARGIN * font.upem;
    let (origin, baseline) = (margin - left, high + margin);
    let mut shapes = Vec::with_capacity(block.ink.len());
    for ink in &block.ink {
        match ink {
            Ink::Glyph { gid, x, y, scale } => {
                let outline = font.outline(*gid);
                if outline.path.is_empty() {
                    continue;
                }
                shapes.push(Shape {
                    path: paths.add(*gid, &outline.path),
                    transform: [*scale, 0.0, 0.0, -scale, x + origin, baseline - y],
                });
            }
            Ink::Quad(corners) => {
                let (x0, y0) = corners[0];
                shapes.push(Shape {
                    path: PathRef::Inline(polygon(&corners.map(|(x, y)| (x - x0, y - y0)))),
                    transform: [1.0, 0.0, 0.0, -1.0, x0 + origin, baseline - y0],
                });
            }
        }
    }
    if shapes.is_empty() {
        return None;
    }
    Some(Drawing {
        width: right - left + 2.0 * margin,
        height: high - low + 2.0 * margin,
        depth: margin - low,
        upem: font.upem,
        shapes,
    })
}
