//! IR optimization passes.

mod merge;
mod pass;
pub(crate) mod predicates;
mod prune;
mod split;
mod table;
mod wrap;

use crate::model::Chapter;

/// Run all optimization passes on a chapter.
pub fn optimize(chapter: &mut Chapter) {
    merge::merge_adjacent_spans(chapter);
    split::split_inlines_around_blocks(chapter);
    wrap::wrap_mixed_content(chapter);
    table::normalize_table_structure(chapter);
    prune::prune_empty(chapter);
}
