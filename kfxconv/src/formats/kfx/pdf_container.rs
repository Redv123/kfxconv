//! Detect a KFX that wraps a PDF, which holds no book text to convert.

use super::container::{
    EntityLoc, parse_container_header, parse_container_info, parse_index_table, skip_enty_header,
};
use super::ion::{IonParser, IonValue};
use super::symbols::KfxSymbol;
use crate::io::ByteSource;

/// True if an `external_resource` fragment declares `format: pdf`.
fn is_pdf_resource(v: &IonValue) -> bool {
    v.unwrap_annotated()
        .get(KfxSymbol::Format as u64)
        .and_then(|f| f.as_symbol())
        == Some(KfxSymbol::Pdf as u64)
}

/// Whether `source` is a PDF-backed container: it has at least one
/// `external_resource` with `format: pdf` (calibre's `has_pdf_resource`). Reads the
/// container header, its index table and the `external_resource` fragments alone —
/// kilobytes of a container whose embedded media runs to tens of megabytes.
pub fn source_is_pdf_backed(source: &dyn ByteSource) -> bool {
    let Some(ents) = source_entities(source) else {
        return false;
    };
    let ext_type = KfxSymbol::ExternalResource as u32;
    ents.iter().filter(|e| e.type_id == ext_type).any(|e| {
        source
            .read_at(e.offset as u64, e.length)
            .ok()
            .and_then(|raw| IonParser::new(skip_enty_header(&raw)).parse().ok())
            .as_ref()
            .is_some_and(is_pdf_resource)
    })
}

/// The entity table, or `None` if `source` isn't a KFX.
fn source_entities(source: &dyn ByteSource) -> Option<Vec<EntityLoc>> {
    // `parse_container_header` reads the fixed 18-byte `CONT` header.
    let head = source.read_at(0, 18).ok()?;
    let header = parse_container_header(&head).ok()?;
    let info_bytes = source
        .read_at(
            header.container_info_offset as u64,
            header.container_info_length,
        )
        .ok()?;
    let info = parse_container_info(&info_bytes).ok()?;
    let (idx_off, idx_len) = info.index?;
    let idx_bytes = source.read_at(idx_off as u64, idx_len).ok()?;
    Some(parse_index_table(&idx_bytes, header.header_len))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::kfx::serialization::{
        SerializedEntity, create_entity_data, serialize_container,
    };
    use crate::io::MemorySource;

    /// Only an `external_resource` of `format: pdf` makes a container PDF-backed.
    #[test]
    fn a_pdf_resource_marks_a_pdf_backed_container() {
        for (entity_type, format, want) in [
            (KfxSymbol::ExternalResource, KfxSymbol::Pdf, true),
            (KfxSymbol::ExternalResource, KfxSymbol::Jpg, false),
            (KfxSymbol::Storyline, KfxSymbol::Pdf, false),
        ] {
            let resource = IonValue::Struct(vec![(
                KfxSymbol::Format as u64,
                IonValue::Symbol(format as u64),
            )]);
            let entity = SerializedEntity {
                id: 1000,
                entity_type: entity_type as u32,
                data: create_entity_data(&resource),
            };
            let kfx = serialize_container("CR!0", &[entity], &[], &[]);
            assert_eq!(
                source_is_pdf_backed(&MemorySource::new(kfx)),
                want,
                "{entity_type:?} {format:?}"
            );
        }
        assert!(!source_is_pdf_backed(&MemorySource::new(
            b"not a kfx at all".to_vec()
        )));
    }
}
