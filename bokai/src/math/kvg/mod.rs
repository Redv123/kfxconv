//! Equations as Kindle Vector Graphics: the glyphs and rules a TeX-like layout
//! sets in STIX Two Math, each a shape over a path the whole book shares.

mod emit;
mod font;
mod layout;

pub use emit::{Drawing, PathBundles, PathRef, draw};
