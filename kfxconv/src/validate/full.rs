//! Every conversion check over one [`BookPair`], and which of them decide
//! whether the conversion held.

use super::coverage::{style, tags};
use super::fidelity::{
    fxl, images, links, metadata, nav, page_progression, ruby, text, writing_mode,
};
use super::{BookPair, Direction};

/// The reports of all checks, for a conversion that ran `dir`.
pub struct FullReport {
    pub dir: Direction,
    pub ruby: ruby::Report,
    pub text: text::Report,
    pub style: style::Report,
    pub tags: tags::Report,
    pub links: links::Report,
    pub images: images::Report,
    pub nav: nav::Report,
    pub metadata: metadata::Report,
    pub writing_mode: writing_mode::Report,
    pub page_progression: page_progression::Report,
    pub fxl: fxl::Report,
}

/// Run every check.
pub fn validate(pair: &BookPair, dir: Direction) -> Result<FullReport, String> {
    Ok(FullReport {
        dir,
        fxl: fxl::validate(pair)?,
        ruby: ruby::validate(pair),
        text: text::validate(pair),
        style: style::validate(pair),
        tags: tags::validate(&pair.epub),
        links: links::validate(pair),
        images: images::validate(pair),
        nav: nav::validate(pair),
        metadata: metadata::validate(pair, dir),
        writing_mode: writing_mode::validate(pair),
        page_progression: page_progression::validate(pair),
    })
}

impl FullReport {
    /// Whether ruby, text, style, tags and writing mode count. A fixed-layout book
    /// is image pages, and those five only inform there.
    pub fn gates_reflow(&self) -> bool {
        !self.fxl.kfx_fixed_layout
    }

    /// Whether every check that counts for this book passed.
    pub fn is_clean(&self) -> bool {
        let reflow = self.ruby.is_clean()
            && self.text.is_clean_for(self.dir)
            && self.style.is_clean()
            && self.tags.is_clean()
            && self.writing_mode.is_clean();
        (reflow || !self.gates_reflow())
            && self.links.is_clean_for(self.dir)
            && self.images.is_clean()
            && self.nav.is_clean()
            && self.metadata.is_clean()
            && self.page_progression.is_clean()
            && self.fxl.is_clean()
    }
}
