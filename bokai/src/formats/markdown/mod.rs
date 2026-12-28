//! Pure markdown generation from IR.

mod escape;
mod render;
mod slugify;

pub use render::render_chapter;
pub use slugify::build_heading_slugs;
