//! KDF store reading: the SQLite container of Kindle Previewer's KPF and of a
//! Kindle Scribe notebook (`.nbk`).

mod fingerprint;
mod kdf;
mod symtab;

use std::path::Path;

#[derive(Debug)]
pub enum NbkError {
    Io(std::io::Error),
    Sqlite(rusqlite::Error),
    /// Malformed or unexpected store content.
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
