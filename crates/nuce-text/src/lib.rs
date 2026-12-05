//! Nuce document model: rope buffer, positions, codecs.

pub mod buffer;
pub mod changes;
pub mod clipboard;
pub mod codec;
pub mod edit;
pub mod io;
pub mod position;
pub mod selection;
pub(crate) mod undo;

pub use buffer::{EditError, TextBuffer, VsPosition};
pub use changes::LineEdit;
pub use clipboard::ClipboardData;
pub use codec::{Decoded, Encoding, Eol};
pub use edit::{ContentChangeBatch, Document, EditOperationType};
pub use position::{Position, Range, Selection};
pub use selection::Selections;
