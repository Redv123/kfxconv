//! Core data model for ebook processing: `book` (metadata and the runtime
//! handle), `chapter` and `node` (the IR tree), `semantic`, `links`, `notes`,
//! `position`, `text`, `font` and `toc_shape`.

mod book;
mod chapter;
mod font;
mod links;
mod node;
mod notes;
mod position;
mod resolved;
pub(crate) mod role_map;
mod semantic;
mod text;
pub(crate) mod toc_shape;

pub use book::{
    Book, CollectionInfo, Contributor, Format, GlyphPicture, Landmark, LandmarkType, Metadata,
    OrientationLock, PageSpread, Panel, PanelRect, PeriodicalKind, Resource, TocEntry,
};

pub use chapter::{Chapter, ChapterId, ChapterSummary, ChildIter, DfsIter};

pub use node::{Node, NodeId, Role, TextRange};

pub use semantic::{Generated, SemanticMap};

pub use links::{AnchorTarget, GlobalNodeId, InternalLocation, Link, LinkTarget};

pub use position::{AxisSlice, Coordinate, Point, PositionError, PositionMap, PositionText};
pub use text::SourceText;

pub use notes::{NoteCitations, NoteRole};
pub use resolved::ResolvedLinks;

pub use font::FontFace;
