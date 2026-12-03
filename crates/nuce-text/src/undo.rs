//! Undo groups. A group stores edits (forward and inverse), not text snapshots.

use crate::codec::Eol;
use crate::position::Range;
use crate::selection::Selections;

/// One text-changing operation inside a group.
#[derive(Clone, Debug)]
pub(crate) enum Op {
    /// An atomic multi-range replace: `forward` in pre-edit coordinates, `inverse` in post-edit.
    Edits {
        forward: Vec<(Range, String)>,
        inverse: Vec<(Range, String)>,
    },
    /// A line-ending change.
    Eol { from: Eol, to: Eol },
}

/// An undo group (VS Code "stack element").
#[derive(Clone, Debug)]
pub(crate) struct Group {
    pub ops: Vec<Op>,
    pub selections_before: Selections,
    pub selections_after: Selections,
    pub alt_before: u64,
    pub alt_after: u64,
}
