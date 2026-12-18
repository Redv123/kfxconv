//! Kindle Scribe handwritten-notebook (`.nbk`) decode → SVG.

mod density;
mod fingerprint;
mod kdf;
mod note_model;
mod render_svg;
mod shapes;
mod stroke;
mod symtab;
mod template;

use std::path::Path;

pub use note_model::{Page, Stroke};

/// A decoded Scribe notebook: pages in reading order.
#[derive(Debug, Clone)]
pub struct Notebook {
    pub pages: Vec<Page>,
}

impl Notebook {
    /// Number of pages (matches the device's page count).
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Render every page to a standalone SVG document.
    pub fn page_svgs(&self) -> Vec<String> {
        self.pages.iter().map(render_svg::page_to_svg).collect()
    }

    /// Render a single page (0-indexed) to an SVG document.
    pub fn page_svg(&self, index: usize) -> Option<String> {
        self.pages.get(index).map(render_svg::page_to_svg)
    }

    /// Render every page as a transparent, ink-only overlay (no white page, no
    /// ruled template) — for compositing the user's handwritten ink on top of
    /// its host document page in the reader. See [`render_svg::page_to_overlay_svg`].
    pub fn page_overlay_svgs(&self) -> Vec<String> {
        self.pages
            .iter()
            .map(render_svg::page_to_overlay_svg)
            .collect()
    }

    /// Render a single page (0-indexed) as a transparent ink-only overlay.
    pub fn page_overlay_svg(&self, index: usize) -> Option<String> {
        self.pages.get(index).map(render_svg::page_to_overlay_svg)
    }
}

/// Errors from notebook decoding.
#[derive(Debug)]
pub enum NbkError {
    Io(std::io::Error),
    Sqlite(rusqlite::Error),
    /// Malformed or unexpected note-model structure.
    Format(String),
}

impl std::fmt::Display for NbkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NbkError::Io(e) => write!(f, "nbk io error: {e}"),
            NbkError::Sqlite(e) => write!(f, "nbk sqlite error: {e}"),
            NbkError::Format(m) => write!(f, "nbk format error: {m}"),
        }
    }
}

impl std::error::Error for NbkError {}

impl From<std::io::Error> for NbkError {
    fn from(e: std::io::Error) -> Self {
        NbkError::Io(e)
    }
}

impl From<rusqlite::Error> for NbkError {
    fn from(e: rusqlite::Error) -> Self {
        NbkError::Sqlite(e)
    }
}

/// Every fragment of a KDF store — Kindle Previewer's KPF holds one as
/// `resources/book.kdf`, and a Scribe `.nbk` is one — with its symbols.
pub struct KdfFragments {
    /// `(fragment id, element type, value)`, the value with its type
    /// annotation unwrapped. A payload that is no Ion (raw media) is absent.
    pub fragments: Vec<(String, String, crate::formats::kfx::ion::IonValue)>,
    symtab: symtab::SymTab,
}

impl KdfFragments {
    /// The name of symbol `id`: the shared YJ table, then the store's own.
    pub fn symbol_name(&self, id: u64) -> Option<&str> {
        self.symtab.name(id)
    }
}

/// Read every fragment of the KDF store at `path`, delta rows merged.
pub fn read_kdf(path: &Path) -> Result<KdfFragments, NbkError> {
    use crate::formats::kfx::ion::{IonParser, IonValue};
    let raw = kdf::read_fragments(path)?;
    let symtab = symtab::SymTab::from_fragment(
        raw.get("$ion_symbol_table")
            .ok_or_else(|| NbkError::Format("no $ion_symbol_table fragment".into()))?,
    )?;
    let mut fragments = Vec::new();
    for (id, blob) in &raw {
        if id == "$ion_symbol_table" {
            continue;
        }
        let Ok(value) = IonParser::new(blob).parse() else {
            continue;
        };
        let (ty, value) = match value {
            IonValue::Annotated(anns, inner) => (
                anns.first()
                    .and_then(|a| symtab.name(*a))
                    .unwrap_or_default()
                    .to_string(),
                *inner,
            ),
            other => (String::new(), other),
        };
        fragments.push((id.clone(), ty, value));
    }
    fragments.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(KdfFragments { fragments, symtab })
}

/// Open and fully decode a Scribe `.nbk` file into a [`Notebook`].
pub fn open(nbk_path: &Path) -> Result<Notebook, NbkError> {
    let fragments = kdf::read_fragments(nbk_path)?;
    let pages = note_model::build_pages(&fragments)?;
    Ok(Notebook { pages })
}
