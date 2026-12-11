//! The Mycel block document model and its Typst conversion.
//!
//! Documents are stored the way the editor (Tiptap/ProseMirror) represents
//! them: a tree of [`Node`]s serialized as JSON. This crate converts that tree
//! to clean, portable Typst markup ([`to_typst`]) and imports existing Typst
//! back into blocks ([`from_typst`]).
//!
//! Anything the block model cannot represent is kept verbatim in `rawTypst`
//! (block) or `rawInline` (inline) nodes, so importing never loses content.
//!
//! The CRDT document is the source of truth; `.typ` is derived from it. Round
//! trips therefore preserve *meaning*, with a few normalizations (empty
//! paragraphs are dropped, whitespace is collapsed the way Typst collapses it).

mod highlight;
mod import;
mod model;
mod serialize;

pub use highlight::highlight_html;
pub use import::from_typst;
pub use model::{Class, Closure, DocumentSet, FnArg, Mark, Node, Template, kind, mark};
pub use serialize::{BlockSpan, SerializeError, Serialized, to_typst};
