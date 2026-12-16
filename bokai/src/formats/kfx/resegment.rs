//! Re-segment a KFX container's Japanese text in place: recompute every
//! `$696 word_boundary_list` the container already carries and leave every
//! other entity as it was.
//!
//! A device's reading position, highlights and notes resolve through element
//! ids and offsets, which a full KFX → IR → KFX round trip does not keep
//! exactly. Rewriting only the boundary lists keeps them all, so a book
//! already on a device can take a better segmentation without losing its
//! place.

use std::collections::HashMap;

use crate::formats::kfx::container::{SymbolTable, get_field};
use crate::formats::kfx::error::KfxError;
use crate::formats::kfx::ion::IonValue;
use crate::formats::kfx::package::KfxPackage;
use crate::formats::kfx::symbols::KfxSymbol;
use crate::text::ja_segment::word_boundaries_for_runs_with;
use crate::text::lookup_dict::LookupDict;

/// What [`resegment`] did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ResegmentReport {
    /// Elements carrying a `word_boundary_list`.
    pub elements: usize,
    /// Of those, the ones whose list changed.
    pub changed: usize,
    /// Of those, the ones left as they were because their base text could not
    /// be read, their list does not fit it, or the new list would not.
    pub kept: usize,
}

/// Recompute every `$696 word_boundary_list` in `kfx` with the current
/// segmenter, guided by `dict` when given.
pub fn resegment(
    kfx: &[u8],
    dict: Option<&LookupDict>,
) -> Result<(Vec<u8>, ResegmentReport), KfxError> {
    let mut pkg = KfxPackage::parse(kfx)?;

    // `$145 content` fragments: name → the strings an element indexes into.
    let mut texts: HashMap<String, Vec<String>> = HashMap::new();
    for at in pkg.positions_of_type(KfxSymbol::Content as u32) {
        let entity = &pkg.entities()[at];
        let value = entity.parse_ion()?;
        let strings = value
            .unwrap_annotated()
            .as_struct()
            .and_then(|f| get_field(f, KfxSymbol::ContentList as u64))
            .and_then(|v| v.as_list())
            .map(|items| {
                items
                    .iter()
                    .map(|i| i.as_string().unwrap_or_default().to_string())
                    .collect()
            })
            .unwrap_or_default();
        texts.insert(pkg.name_of(entity).to_string(), strings);
    }

    let mut report = ResegmentReport::default();
    for at in pkg.positions_of_type(KfxSymbol::Storyline as u32) {
        let mut value = pkg.entities()[at].parse_ion()?;
        let before = report.changed;
        walk(&mut value, pkg.symbols(), &texts, dict, &mut report);
        if report.changed > before {
            pkg.set_ion(at, &value)?;
        }
    }
    Ok((pkg.into_bytes(), report))
}

fn walk(
    value: &mut IonValue,
    symbols: &SymbolTable,
    texts: &HashMap<String, Vec<String>>,
    dict: Option<&LookupDict>,
    report: &mut ResegmentReport,
) {
    match value {
        IonValue::Annotated(_, inner) => walk(inner, symbols, texts, dict, report),
        IonValue::List(items) => {
            for item in items {
                walk(item, symbols, texts, dict, report);
            }
        }
        IonValue::Struct(fields) => {
            if get_field(fields, KfxSymbol::WordBoundaryList as u64).is_some() {
                resegment_element(fields, symbols, texts, dict, report);
            }
            for (key, child) in fields.iter_mut() {
                if *key != KfxSymbol::WordBoundaryList as u64 {
                    walk(child, symbols, texts, dict, report);
                }
            }
        }
        _ => {}
    }
}

/// An element's base text as segmentation runs: `Some` for text, `None` for
/// a one-character inline slot. Either a `$145 content` string, literal or
/// `{name, index}`, or a `$146 content_list` of strings interleaved with
/// `render: inline` items, ending at the first block child.
fn base_runs(
    fields: &[(u64, IonValue)],
    symbols: &SymbolTable,
    texts: &HashMap<String, Vec<String>>,
) -> Option<Vec<Option<String>>> {
    if let Some(content) = get_field(fields, KfxSymbol::Content as u64) {
        let inner = content.unwrap_annotated();
        if let Some(s) = inner.as_string() {
            return Some(vec![Some(s.to_string())]);
        }
        let f = inner.as_struct()?;
        let name = get_field(f, KfxSymbol::Name as u64).and_then(|v| symbols.text_of_opt(v))?;
        let index = get_field(f, KfxSymbol::Index as u64)
            .and_then(|v| v.as_int())
            .unwrap_or(0);
        let s = texts.get(name)?.get(usize::try_from(index).ok()?)?;
        return Some(vec![Some(s.clone())]);
    }
    let list = get_field(fields, KfxSymbol::ContentList as u64)?.as_list()?;
    let mut runs = Vec::new();
    for item in list {
        match item.unwrap_annotated() {
            IonValue::String(s) => runs.push(Some(s.clone())),
            IonValue::Struct(f)
                if get_field(f, KfxSymbol::Render as u64).and_then(|v| v.as_symbol())
                    == Some(KfxSymbol::Inline as u64) =>
            {
                runs.push(None)
            }
            _ => break,
        }
    }
    (!runs.is_empty()).then_some(runs)
}

/// The character count of `runs`, whole and with trailing whitespace trimmed
/// from the last text run: a boundary list must sum to one of the two.
fn spans(runs: &[Option<String>]) -> (i64, i64) {
    let whole: usize = runs
        .iter()
        .map(|r| r.as_ref().map_or(1, |s| s.chars().count()))
        .sum();
    let trailing = match runs.last() {
        Some(Some(s)) => s
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_whitespace())
            .count(),
        _ => 0,
    };
    (whole as i64, (whole - trailing) as i64)
}

fn fits(list: &[i64], (whole, trimmed): (i64, i64)) -> bool {
    if list.is_empty() || !list.len().is_multiple_of(2) || list.iter().any(|&n| n < 0) {
        return false;
    }
    let sum: i64 = list.iter().sum();
    sum == whole || sum == trimmed
}

fn resegment_element(
    fields: &mut [(u64, IonValue)],
    symbols: &SymbolTable,
    texts: &HashMap<String, Vec<String>>,
    dict: Option<&LookupDict>,
    report: &mut ResegmentReport,
) {
    report.elements += 1;
    let old: Vec<i64> = get_field(fields, KfxSymbol::WordBoundaryList as u64)
        .and_then(|v| v.as_list())
        .map(|l| l.iter().filter_map(|v| v.as_int()).collect())
        .unwrap_or_default();
    let Some(runs) = base_runs(fields, symbols, texts) else {
        report.kept += 1;
        return;
    };
    let span = spans(&runs);
    // An old list that does not fit means this reading of the base text is
    // not the one the list was made against: leave it alone.
    if !fits(&old, span) {
        report.kept += 1;
        return;
    }
    let new = word_boundaries_for_runs_with(runs.iter().map(|r| r.as_deref()), dict);
    if !fits(&new, span) {
        report.kept += 1;
        return;
    }
    if new != old {
        for (key, value) in fields.iter_mut() {
            if *key == KfxSymbol::WordBoundaryList as u64 {
                *value = IonValue::List(new.iter().copied().map(IonValue::Int).collect());
            }
        }
        report.changed += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::kfx::diff;

    const FIXTURE: &str = "tests/fixtures/[太宰 治] 人間失格.kfx";

    #[test]
    fn rewrites_only_the_boundary_lists() {
        let Ok(kfx) = std::fs::read(FIXTURE) else {
            return;
        };
        let dict = LookupDict::from_words(["人間失格", "高等学校"]);
        let (out, report) = resegment(&kfx, Some(&dict)).expect("resegment");
        assert!(report.elements > 0);
        assert!(report.changed > 0, "{report:?}");

        let d = diff::diff("source", &kfx, "resegmented", &out).expect("diff");
        assert!(
            d.text.identical,
            "prose must not move: {:?}",
            d.text.divergence
        );
        assert_eq!(d.eids.count.a, d.eids.count.b);
        assert_eq!(
            d.eids.surviving, d.eids.count.a,
            "every element id survives"
        );
        assert_eq!(
            d.eids.same_text, d.eids.count.a,
            "every id names the same text"
        );

        // Running it again changes nothing.
        let (again, second) = resegment(&out, Some(&dict)).expect("resegment twice");
        assert_eq!(second.changed, 0);
        assert_eq!(again, out);
    }

    #[test]
    fn spans_count_inline_slots_and_trim_trailing_whitespace() {
        let runs = vec![Some("私".to_string()), None, Some("は \n".to_string())];
        assert_eq!(spans(&runs), (5, 3));
        assert!(fits(&[0, 1, 1, 1], spans(&runs)));
        assert!(!fits(&[0, 1, 1], spans(&runs)));
    }
}
