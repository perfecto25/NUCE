//! Nuce editor view: options, metrics, layout, cursors, scrolling.
#![cfg_attr(test, allow(clippy::float_cmp))]

pub mod blink;
pub mod breaks;
pub mod colors;
pub mod columns;
pub mod commands;
pub mod cursor;
pub mod editor;
pub mod goto_line;
pub mod guides;
pub mod input;
pub mod layout;
pub mod metrics;
pub mod options;
pub mod paint;
pub mod scroll;
pub mod view_model;
pub mod wrap;
pub mod wrap_map;

pub use colors::EditorColors;
pub use cursor::{CursorContext, Cursors};
pub use editor::{Editor, PaintResult};
pub use goto_line::GotoState;
pub use input::{ClipboardRequest, Response};
pub use layout::LayoutInfo;
pub use metrics::FontMetrics;
pub use options::{EditorOptions, LineNumbers, RenderLineHighlight, WordWrap, WrappingIndent};
pub use paint::{PointerUi, SliderState};
pub use scroll::{ScrollParams, ScrollState};
pub use view_model::{Affinity, IdentityViewModel, ViewModel, ViewPosition};
pub use wrap::{WrapConfig, WrappedViewModel};

/// JavaScript `Math.round`: halves round toward positive infinity.
#[must_use]
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}
