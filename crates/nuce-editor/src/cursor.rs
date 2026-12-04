//! Cursor commands.
//!
//! Ports of VS Code's `MoveOperations` (`moveLeft`, `moveRight`, `vertical`, `moveToBeginningOfLine`,
//! `moveToEndOfLine`), `CursorMoveCommands` (`_moveToLineStart`, `_moveToLineEnd`) and
//! `CursorConfiguration.pageSize`. MIT, Microsoft Corporation.
//!
//! The [`Document`] owns the selections. [`Cursors`] keeps the per-cursor
//! "leftover visible columns" in a parallel vector, re-synced after every command and reset
//! whenever the selections were changed behind its back (edits, mouse, undo).

use crate::columns::{column_from_visible_column, visible_column_from_column};
use crate::view_model::{Affinity, ViewModel, ViewPosition};
use nuce_text::{Document, Position, Selection, TextBuffer};
use unicode_segmentation::GraphemeCursor;

/// What cursor commands need besides the document.
#[derive(Clone, Copy)]
pub struct CursorContext<'a> {
    pub view: &'a dyn ViewModel,
    pub tab_size: u32,
    /// `max(1, floor(viewport height / line height) - 2)`, see [`page_size`].
    pub page_size: u32,
}

/// VS Code `CursorConfiguration.pageSize`.
#[must_use]
pub fn page_size(viewport_height: f64, line_height: f64) -> u32 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let lines = (viewport_height / line_height).floor().max(0.0) as i64;
    u32::try_from((lines - 2).max(1)).unwrap_or(1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct State {
    sel: Selection,
    leftover: i64,
    /// Side of a wrap point the active end is shown on.
    affinity: Affinity,
}

impl State {
    fn moved(self, select: bool, pos: Position, leftover: i64) -> Self {
        let anchor = if select { self.sel.anchor } else { pos };
        Self {
            sel: Selection::new(anchor, pos),
            leftover,
            affinity: Affinity::Right,
        }
    }

    fn with_affinity(mut self, affinity: Affinity) -> Self {
        self.affinity = affinity;
        self
    }
}

struct Env<'a> {
    buf: &'a TextBuffer,
    view: &'a dyn ViewModel,
    tab: u32,
}

impl Env<'_> {
    fn to_view(&self, p: Position, affinity: Affinity) -> ViewPosition {
        self.view.model_to_view_affinity(self.buf, p, affinity)
    }

    /// The model position of a view position, and the affinity that keeps it shown where it
    /// is (a view position at a wrap point maps back to the next line unless it is `Left`).
    fn to_model_aff(&self, p: ViewPosition) -> (Position, Affinity) {
        let model = self.to_model(p);
        let back = self.view.model_to_view(self.buf, model);
        let aff = if back == p {
            Affinity::Right
        } else {
            Affinity::Left
        };
        (model, aff)
    }

    fn to_model(&self, p: ViewPosition) -> Position {
        self.view.view_to_model(self.buf, p)
    }

    fn view_len(&self, view_line: u32) -> u32 {
        u32::try_from(self.view.view_line(self.buf, view_line).len()).unwrap_or(u32::MAX)
    }

    /// `MoveOperations.vertical` in view space. Returns the new position and leftover.
    fn vertical(
        &self,
        from: ViewPosition,
        leftover: i64,
        new_line: i64,
        allow_move_on_edge_line: bool,
    ) -> (ViewPosition, i64) {
        let count = self.view.view_line_count(self.buf);
        let last = count - 1;
        let cur_text = self.view.view_line(self.buf, from.line);
        let current_visible =
            i64::from(visible_column_from_column(&cur_text, from.column, self.tab)) + leftover;
        let was_first = from.line == 0 && from.column == 0;
        let was_last = from.line == last && from.column == self.view_len(last);
        let was_at_edge = if new_line < i64::from(from.line) {
            was_first
        } else {
            was_last
        };
        let (line, column);
        if new_line < 0 {
            line = 0;
            column = if allow_move_on_edge_line {
                0
            } else {
                self.view_len(0).min(from.column)
            };
        } else if new_line > i64::from(last) {
            line = last;
            column = if allow_move_on_edge_line {
                self.view_len(last)
            } else {
                self.view_len(last).min(from.column)
            };
        } else {
            line = u32::try_from(new_line).unwrap_or(last);
            let text = self.view.view_line(self.buf, line);
            column = column_from_visible_column(&text, current_visible, self.tab);
        }
        let new_leftover = if was_at_edge {
            0
        } else {
            let text = self.view.view_line(self.buf, line);
            current_visible - i64::from(visible_column_from_column(&text, column, self.tab))
        };
        (ViewPosition { line, column }, new_leftover)
    }
}

fn first_non_whitespace(line: &str) -> Option<u32> {
    line.bytes()
        .position(|b| b != b' ' && b != b'\t')
        .and_then(|i| u32::try_from(i).ok())
}

fn prev_grapheme(line: &str, col: u32) -> u32 {
    let mut gc = GraphemeCursor::new(col as usize, line.len(), true);
    let b = gc.prev_boundary(line, 0).ok().flatten().unwrap_or(0);
    u32::try_from(b).unwrap_or(0)
}

fn next_grapheme(line: &str, col: u32) -> u32 {
    let mut gc = GraphemeCursor::new(col as usize, line.len(), true);
    let b = gc
        .next_boundary(line, 0)
        .ok()
        .flatten()
        .unwrap_or(line.len());
    u32::try_from(b).unwrap_or(u32::MAX)
}

/// `MoveOperations.moveToBeginningOfLine` on one line's text; `col` is the cursor column.
fn beginning_of_line(text: &str, col: u32) -> u32 {
    let first_non_blank = first_non_whitespace(text).unwrap_or(0);
    if col == first_non_blank {
        0
    } else {
        first_non_blank
    }
}

/// Parallel per-cursor state for the [`Document`]'s selections.
#[derive(Clone, Debug, Default)]
pub struct Cursors {
    leftover: Vec<i64>,
    affinity: Vec<Affinity>,
    known: Vec<Selection>,
    known_version: u64,
    reveal_hint: Option<Position>,
}

impl Cursors {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Accepts the document's current selections as set from outside (mouse placement): all
    /// leftovers reset, and the primary cursor shown with `primary_affinity` at a wrap point.
    pub fn adopt(&mut self, doc: &Document, primary_affinity: Affinity) {
        let current = doc.selections().as_slice();
        self.known = current.to_vec();
        self.known_version = doc.version_id();
        self.leftover = vec![0; current.len()];
        self.affinity = vec![Affinity::Right; current.len()];
        if let Some(a) = self.affinity.get_mut(doc.selections().primary_index()) {
            *a = primary_affinity;
        }
        self.reveal_hint = None;
    }

    /// The leftover visible columns of each cursor (for tests and diagnostics).
    #[must_use]
    pub fn leftovers(&self) -> &[i64] {
        &self.leftover
    }

    fn sync(&mut self, doc: &Document) {
        let current = doc.selections().as_slice();
        if self.known != current || self.known_version != doc.version_id() {
            self.known_version = doc.version_id();
            self.known = current.to_vec();
            self.leftover = vec![0; current.len()];
            self.affinity = vec![Affinity::Right; current.len()];
        }
    }

    fn states(&self, doc: &Document) -> Vec<State> {
        doc.selections()
            .as_slice()
            .iter()
            .zip(self.leftover.iter().zip(&self.affinity))
            .map(|(&sel, (&leftover, &affinity))| State {
                sel,
                leftover,
                affinity,
            })
            .collect()
    }

    /// Writes `states` to the document and re-syncs the leftovers (the document may have
    /// merged cursors: a merged cursor takes the leftover of the first state equal to it).
    fn apply(&mut self, doc: &mut Document, states: &[State], primary: usize) {
        let all: Vec<Selection> = states.iter().map(|s| s.sel).collect();
        doc.set_selections(&all, primary);
        let new = doc.selections().as_slice();
        self.leftover = new
            .iter()
            .map(|n| {
                states
                    .iter()
                    .find(|s| s.sel == *n)
                    .map_or(0, |s| s.leftover)
            })
            .collect();
        self.affinity = new
            .iter()
            .map(|n| {
                states
                    .iter()
                    .find(|s| s.sel == *n)
                    .map_or(Affinity::Right, |s| s.affinity)
            })
            .collect();
        self.known = new.to_vec();
        self.known_version = doc.version_id();
    }

    /// Where the active end of cursor `index` is shown, honouring its affinity (a cursor
    /// at a wrap point after `cursorEnd` is drawn at the end of the earlier view line). Any
    /// selection change made behind the cursors' back counts as `Right`.
    #[must_use]
    pub fn view_position(
        &self,
        doc: &Document,
        view: &dyn ViewModel,
        index: usize,
    ) -> Option<ViewPosition> {
        let sel = *doc.selections().as_slice().get(index)?;
        let in_sync =
            self.known == doc.selections().as_slice() && self.known_version == doc.version_id();
        let aff = if in_sync {
            self.affinity.get(index).copied().unwrap_or_default()
        } else {
            Affinity::Right
        };
        Some(view.model_to_view_affinity(doc.buffer(), sel.active, aff))
    }

    /// [`Self::view_position`] of every cursor, with a single in-sync check (O(n) in the
    /// cursor count).
    #[must_use]
    pub fn view_positions(&self, doc: &Document, view: &dyn ViewModel) -> Vec<ViewPosition> {
        let selections = doc.selections().as_slice();
        let in_sync = self.known == selections && self.known_version == doc.version_id();
        selections
            .iter()
            .enumerate()
            .map(|(i, sel)| {
                let aff = if in_sync {
                    self.affinity.get(i).copied().unwrap_or_default()
                } else {
                    Affinity::Right
                };
                view.model_to_view_affinity(doc.buffer(), sel.active, aff)
            })
            .collect()
    }

    /// The position the caller should reveal after the last command, when it differs from the
    /// primary cursor (`insertCursorAbove`/`Below`). Cleared by the next command.
    #[must_use]
    pub fn take_reveal_hint(&mut self) -> Option<Position> {
        self.reveal_hint.take()
    }

    fn map_all(&mut self, doc: &mut Document, mut f: impl FnMut(State, &TextBuffer) -> State) {
        self.sync(doc);
        let primary = doc.selections().primary_index();
        let states: Vec<State> = self
            .states(doc)
            .into_iter()
            .map(|s| f(s, doc.buffer()))
            .collect();
        self.apply(doc, &states, primary);
    }

    /// Executes a cursor command by its VS Code ID. Returns false for unknown IDs.
    pub fn execute(&mut self, id: &str, doc: &mut Document, ctx: &CursorContext<'_>) -> bool {
        self.reveal_hint = None;
        match id {
            "cursorLeft" | "cursorLeftSelect" => {
                self.left_right(doc, id.ends_with("Select"), false);
            }
            "cursorRight" | "cursorRightSelect" => {
                self.left_right(doc, id.ends_with("Select"), true);
            }
            "cursorUp" | "cursorUpSelect" => {
                self.vertical(doc, ctx, id.ends_with("Select"), 1, true);
            }
            "cursorDown" | "cursorDownSelect" => {
                self.vertical(doc, ctx, id.ends_with("Select"), 1, false);
            }
            "cursorPageUp" | "cursorPageUpSelect" => {
                self.vertical(doc, ctx, id.ends_with("Select"), ctx.page_size, true);
            }
            "cursorPageDown" | "cursorPageDownSelect" => {
                self.vertical(doc, ctx, id.ends_with("Select"), ctx.page_size, false);
            }
            "cursorHome" | "cursorHomeSelect" => self.home(doc, ctx, id.ends_with("Select")),
            "cursorEnd" | "cursorEndSelect" => self.end(doc, ctx, id.ends_with("Select")),
            "cursorTop" | "cursorTopSelect" => {
                let select = id.ends_with("Select");
                self.map_all(doc, |s, _| s.moved(select, Position::new(0, 0), 0));
            }
            "cursorBottom" | "cursorBottomSelect" => {
                let select = id.ends_with("Select");
                self.map_all(doc, |s, buf| {
                    let last = buf.line_count() - 1;
                    s.moved(select, Position::new(last, buf.line_len(last)), 0)
                });
            }
            "editor.action.selectAll" => self.select_all(doc),
            "editor.action.insertCursorAbove" => self.insert_cursor(doc, ctx, true),
            "editor.action.insertCursorBelow" => self.insert_cursor(doc, ctx, false),
            "removeSecondaryCursors" => self.remove_secondary(doc),
            "cancelSelection" => self.cancel_selection(doc),
            _ => return false,
        }
        true
    }

    fn left_right(&mut self, doc: &mut Document, select: bool, right: bool) {
        self.map_all(doc, |s, buf| {
            let sel = s.sel;
            let pos = if !sel.is_empty() && !select {
                if right { sel.end() } else { sel.start() }
            } else {
                let p = sel.active;
                let text = buf.line(p.line);
                if right {
                    if p.column < buf.line_len(p.line) {
                        Position::new(p.line, next_grapheme(&text, p.column))
                    } else if p.line + 1 < buf.line_count() {
                        Position::new(p.line + 1, 0)
                    } else {
                        p
                    }
                } else if p.column > 0 {
                    Position::new(p.line, prev_grapheme(&text, p.column))
                } else if p.line > 0 {
                    Position::new(p.line - 1, buf.line_len(p.line - 1))
                } else {
                    p
                }
            };
            s.moved(select, pos, 0)
        });
    }

    fn vertical(
        &mut self,
        doc: &mut Document,
        ctx: &CursorContext<'_>,
        select: bool,
        count: u32,
        up: bool,
    ) {
        let tab = ctx.tab_size;
        let view = ctx.view;
        self.map_all(doc, |s, buf| {
            let env = Env { buf, view, tab };
            let sel = s.sel;
            let base = if !sel.is_empty() && !select {
                if up { sel.start() } else { sel.end() }
            } else {
                sel.active
            };
            let aff = if base == sel.active {
                s.affinity
            } else {
                Affinity::Right
            };
            let from = env.to_view(base, aff);
            let target = if up {
                i64::from(from.line) - i64::from(count)
            } else {
                i64::from(from.line) + i64::from(count)
            };
            let (to, leftover) = env.vertical(from, s.leftover, target, true);
            let (pos, aff) = env.to_model_aff(to);
            s.moved(select, pos, leftover).with_affinity(aff)
        });
    }

    fn home(&mut self, doc: &mut Document, ctx: &CursorContext<'_>, select: bool) {
        let (view, tab) = (ctx.view, ctx.tab_size);
        self.map_all(doc, |s, buf| {
            let env = Env { buf, view, tab };
            let model = s.sel.active;
            let vp = env.to_view(model, s.affinity);
            let (_, span) = view.view_line_span(buf, vp.line);
            let vtext = view.view_line(buf, vp.line);
            let is_first_segment = span.start == 0;
            let is_beginning_of_view_line = first_non_whitespace(&vtext) == Some(vp.column);
            let pos = if !is_first_segment && !is_beginning_of_view_line {
                let col = beginning_of_line(&vtext, vp.column);
                env.to_model(ViewPosition {
                    line: vp.line,
                    column: col,
                })
            } else {
                let text = buf.line(model.line);
                Position::new(model.line, beginning_of_line(&text, model.column))
            };
            s.moved(select, pos, 0)
        });
    }

    fn end(&mut self, doc: &mut Document, ctx: &CursorContext<'_>, select: bool) {
        let (view, tab) = (ctx.view, ctx.tab_size);
        self.map_all(doc, |s, buf| {
            let env = Env { buf, view, tab };
            let model = s.sel.active;
            let vp = env.to_view(model, s.affinity);
            let view_max = env.view_len(vp.line);
            let model_max = buf.line_len(model.line);
            let is_end_of_view_line = vp.column == view_max;
            let is_end_line_of_wrapped = view_max - vp.column == model_max - model.column;
            if is_end_of_view_line || is_end_line_of_wrapped {
                s.moved(select, Position::new(model.line, model_max), 0)
            } else {
                // The segment end is a wrap point: keep the cursor on this view line.
                let (pos, aff) = env.to_model_aff(ViewPosition {
                    line: vp.line,
                    column: view_max,
                });
                s.moved(select, pos, 0).with_affinity(aff)
            }
        });
    }

    fn select_all(&mut self, doc: &mut Document) {
        let buf = doc.buffer();
        let last = buf.line_count() - 1;
        let sel = Selection::new(Position::new(0, 0), Position::new(last, buf.line_len(last)));
        doc.set_selections(&[sel], 0);
        self.known = doc.selections().as_slice().to_vec();
        self.known_version = doc.version_id();
        self.leftover = vec![0];
        self.affinity = vec![Affinity::Right];
    }

    /// VS Code `addCursorUp/Down`: keeps every cursor and adds a copy of each selection
    /// translated one view line (anchor and active end each with the leftover rule). The
    /// original primary stays primary; the reveal hint is the topmost (Above) or bottommost
    /// (Below) added cursor.
    fn insert_cursor(&mut self, doc: &mut Document, ctx: &CursorContext<'_>, up: bool) {
        self.sync(doc);
        let mut states = self.states(doc);
        let primary = doc.selections().primary_index();
        let env = Env {
            buf: doc.buffer(),
            view: ctx.view,
            tab: ctx.tab_size,
        };
        let translate = |p: Position, leftover: i64, aff: Affinity| {
            let from = env.to_view(p, aff);
            let target = i64::from(from.line) + if up { -1 } else { 1 };
            let (to, l) = env.vertical(from, leftover, target, false);
            let (pos, new_aff) = env.to_model_aff(to);
            (pos, l, new_aff)
        };
        let added: Vec<State> = states
            .iter()
            .map(|s| {
                // An empty cursor's anchor shares the cursor's leftover; otherwise it has none.
                let anchor_leftover = if s.sel.is_empty() { s.leftover } else { 0 };
                let anchor_aff = if s.sel.is_empty() {
                    s.affinity
                } else {
                    Affinity::Right
                };
                let (anchor, _, _) = translate(s.sel.anchor, anchor_leftover, anchor_aff);
                let (active, leftover, affinity) = translate(s.sel.active, s.leftover, s.affinity);
                State {
                    sel: Selection::new(anchor, active),
                    leftover,
                    affinity,
                }
            })
            .collect();
        self.reveal_hint = if up { added.first() } else { added.last() }.map(|s| s.sel.active);
        states.extend(added);
        let hint = self.reveal_hint;
        self.apply(doc, &states, primary);
        self.reveal_hint = hint;
    }

    fn remove_secondary(&mut self, doc: &mut Document) {
        self.sync(doc);
        let primary = doc.selections().primary_index();
        let keep = self.states(doc)[primary];
        self.apply(doc, &[keep], 0);
    }

    fn cancel_selection(&mut self, doc: &mut Document) {
        self.sync(doc);
        let primary = doc.selections().primary_index();
        let s = self.states(doc)[primary];
        let keep = State {
            sel: Selection::cursor(s.sel.active),
            leftover: if s.sel.is_empty() { s.leftover } else { 0 },
            affinity: s.affinity,
        };
        self.apply(doc, &[keep], 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_model::IdentityViewModel;
    use nuce_text::Eol;

    fn p(l: u32, c: u32) -> Position {
        Position::new(l, c)
    }

    fn setup(text: &str, at: Position) -> (Document, Cursors) {
        let mut doc = Document::from_text(text, Eol::Lf);
        doc.set_selections(&[Selection::cursor(at)], 0);
        (doc, Cursors::new())
    }

    fn run(doc: &mut Document, cur: &mut Cursors, id: &str) {
        run_ps(doc, cur, id, 19);
    }

    fn run_ps(doc: &mut Document, cur: &mut Cursors, id: &str, page: u32) {
        let ctx = CursorContext {
            view: &IdentityViewModel,
            tab_size: 4,
            page_size: page,
        };
        assert!(cur.execute(id, doc, &ctx), "{id}");
    }

    fn pos_of(doc: &Document) -> Position {
        doc.selections().primary().active
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn sticky_visible_column() {
        let (mut d, mut c) = setup("abcdef\nab\nabcdef", p(0, 5));
        run(&mut d, &mut c, "cursorDown");
        assert_eq!(pos_of(&d), p(1, 2));
        run(&mut d, &mut c, "cursorDown");
        assert_eq!(pos_of(&d), p(2, 5));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn visible_column_across_tabs() {
        let (mut d, mut c) = setup("\tx\nabcdefgh", p(0, 1));
        run(&mut d, &mut c, "cursorDown");
        assert_eq!(pos_of(&d), p(1, 4));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn home_toggles() {
        let (mut d, mut c) = setup("    abc", p(0, 6));
        run(&mut d, &mut c, "cursorHome");
        assert_eq!(pos_of(&d), p(0, 4));
        run(&mut d, &mut c, "cursorHome");
        assert_eq!(pos_of(&d), p(0, 0));
        run(&mut d, &mut c, "cursorHome");
        assert_eq!(pos_of(&d), p(0, 4));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn end_goes_to_line_end() {
        let (mut d, mut c) = setup("abc\nde", p(0, 1));
        run(&mut d, &mut c, "cursorEnd");
        assert_eq!(pos_of(&d), p(0, 3));
        run(&mut d, &mut c, "cursorEndSelect");
        assert_eq!(pos_of(&d), p(0, 3));
        // cursorEnd is not sticky
        run(&mut d, &mut c, "cursorDown");
        assert_eq!(pos_of(&d), p(1, 2));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn left_collapses_a_selection() {
        let (mut d, mut c) = setup("hello", p(0, 0));
        d.set_selections(&[Selection::new(p(0, 1), p(0, 4))], 0);
        run(&mut d, &mut c, "cursorLeft");
        assert_eq!(d.selections().as_slice(), &[Selection::cursor(p(0, 1))]);
        d.set_selections(&[Selection::new(p(0, 4), p(0, 1))], 0);
        run(&mut d, &mut c, "cursorRight");
        assert_eq!(d.selections().as_slice(), &[Selection::cursor(p(0, 4))]);
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn shift_extends() {
        let (mut d, mut c) = setup("hello", p(0, 1));
        run(&mut d, &mut c, "cursorRightSelect");
        run(&mut d, &mut c, "cursorRightSelect");
        assert_eq!(d.selections().primary(), Selection::new(p(0, 1), p(0, 3)));
        run(&mut d, &mut c, "cursorLeftSelect");
        assert_eq!(d.selections().primary(), Selection::new(p(0, 1), p(0, 2)));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn right_moves_over_a_grapheme_cluster() {
        let (mut d, mut c) = setup("e\u{301}x", p(0, 0));
        run(&mut d, &mut c, "cursorRight");
        assert_eq!(pos_of(&d), p(0, 3));
        run(&mut d, &mut c, "cursorLeft");
        assert_eq!(pos_of(&d), p(0, 0));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn left_right_cross_line_breaks() {
        let (mut d, mut c) = setup("ab\ncd", p(0, 2));
        run(&mut d, &mut c, "cursorRight");
        assert_eq!(pos_of(&d), p(1, 0));
        run(&mut d, &mut c, "cursorLeft");
        assert_eq!(pos_of(&d), p(0, 2));
        let (mut d, mut c) = setup("ab", p(0, 0));
        run(&mut d, &mut c, "cursorLeft");
        assert_eq!(pos_of(&d), p(0, 0));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn up_on_the_first_line() {
        let (mut d, mut c) = setup("abcdef", p(0, 3));
        run(&mut d, &mut c, "cursorUp");
        assert_eq!(pos_of(&d), p(0, 0));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn down_on_the_last_line() {
        let (mut d, mut c) = setup("abc\nabcdef", p(1, 2));
        run(&mut d, &mut c, "cursorDown");
        assert_eq!(pos_of(&d), p(1, 6));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn page_down_and_up() {
        let text: Vec<String> = (0..100).map(|i| format!("l{i}")).collect();
        let (mut d, mut c) = setup(&text.join("\n"), p(0, 0));
        let ps = page_size(400.0, 19.0);
        assert_eq!(ps, 19);
        run_ps(&mut d, &mut c, "cursorPageDown", ps);
        assert_eq!(pos_of(&d).line, 19);
        run_ps(&mut d, &mut c, "cursorPageDownSelect", ps);
        assert_eq!(d.selections().primary(), Selection::new(p(19, 0), p(38, 0)));
        // without Shift, page up moves from the selection start
        run_ps(&mut d, &mut c, "cursorPageUp", ps);
        assert_eq!(pos_of(&d).line, 0);
        assert_eq!(page_size(10.0, 19.0), 1);
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn top_bottom_and_select_all() {
        let (mut d, mut c) = setup("ab\ncd\nef", p(1, 1));
        run(&mut d, &mut c, "cursorBottom");
        assert_eq!(pos_of(&d), p(2, 2));
        run(&mut d, &mut c, "cursorTopSelect");
        assert_eq!(d.selections().primary(), Selection::new(p(2, 2), p(0, 0)));
        run(&mut d, &mut c, "cursorTop");
        assert_eq!(d.selections().primary(), Selection::cursor(p(0, 0)));
        run(&mut d, &mut c, "editor.action.selectAll");
        assert_eq!(
            d.selections().as_slice(),
            &[Selection::new(p(0, 0), p(2, 2))]
        );
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn insert_cursor_below_and_above() {
        let (mut d, mut c) = setup("abc\na\nabc", p(0, 2));
        run(&mut d, &mut c, "editor.action.insertCursorBelow");
        run(&mut d, &mut c, "editor.action.insertCursorBelow");
        let s: Vec<Position> = d.selections().as_slice().iter().map(|s| s.active).collect();
        assert_eq!(s, vec![p(0, 2), p(1, 1), p(2, 2)]);
        assert_eq!(d.selections().primary().active, p(0, 2));
        assert_eq!(c.take_reveal_hint(), Some(p(2, 2)));
        assert_eq!(c.take_reveal_hint(), None);
        let (mut d, mut c) = setup("abc\na\nabc", p(2, 2));
        run(&mut d, &mut c, "editor.action.insertCursorAbove");
        run(&mut d, &mut c, "editor.action.insertCursorAbove");
        let s: Vec<Position> = d.selections().as_slice().iter().map(|s| s.active).collect();
        assert_eq!(s, vec![p(0, 2), p(1, 1), p(2, 2)]);
        assert_eq!(d.selections().primary().active, p(2, 2));
        assert_eq!(c.take_reveal_hint(), Some(p(0, 2)));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn insert_cursor_below_every_cursor() {
        let text: Vec<String> = (0..10).map(|i| format!("l{i}")).collect();
        let (mut d, mut c) = setup(&text.join("\n"), p(0, 0));
        d.set_selections(&[Selection::cursor(p(0, 1)), Selection::cursor(p(5, 1))], 0);
        run(&mut d, &mut c, "editor.action.insertCursorBelow");
        let lines: Vec<u32> = d
            .selections()
            .as_slice()
            .iter()
            .map(|s| s.active.line)
            .collect();
        assert_eq!(lines, vec![0, 1, 5, 6]);
        assert_eq!(c.take_reveal_hint(), Some(p(6, 1)));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn visible_column_across_a_combining_mark() {
        let (mut d, mut c) = setup("e\u{301}x\nabc", p(1, 1));
        run(&mut d, &mut c, "cursorUp");
        assert_eq!(pos_of(&d), p(0, 3));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn edits_reset_the_leftover_columns() {
        let (mut d, mut c) = setup("abcdef\nab\ncd\nabcdef", p(0, 5));
        run(&mut d, &mut c, "cursorDown");
        assert_eq!(pos_of(&d), p(1, 2));
        d.delete_right();
        run(&mut d, &mut c, "cursorDown");
        assert_eq!(pos_of(&d), p(2, 2));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn cancel_selection_drops_secondary_cursors() {
        let (mut d, mut c) = setup("abcdef", p(0, 0));
        d.set_selections(
            &[Selection::cursor(p(0, 5)), Selection::new(p(0, 0), p(0, 2))],
            0,
        );
        // after sorting the selection (0,0)-(0,2) is first; make it primary
        let idx = d
            .selections()
            .as_slice()
            .iter()
            .position(|s| !s.is_empty())
            .unwrap();
        let all = d.selections().as_slice().to_vec();
        d.set_selections(&all, idx);
        run(&mut d, &mut c, "cancelSelection");
        assert_eq!(d.selections().as_slice(), &[Selection::cursor(p(0, 2))]);
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn remove_secondary_and_cancel_selection() {
        let (mut d, mut c) = setup("abcdef", p(0, 0));
        d.set_selections(
            &[
                Selection::new(p(0, 0), p(0, 1)),
                Selection::new(p(0, 3), p(0, 5)),
            ],
            1,
        );
        run(&mut d, &mut c, "removeSecondaryCursors");
        assert_eq!(
            d.selections().as_slice(),
            &[Selection::new(p(0, 3), p(0, 5))]
        );
        run(&mut d, &mut c, "cancelSelection");
        assert_eq!(d.selections().as_slice(), &[Selection::cursor(p(0, 5))]);
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn multi_cursor_move_merges_and_keeps_leftovers_parallel() {
        let (mut d, mut c) = setup("abcdef\nab\nabcdef", p(0, 0));
        d.set_selections(&[Selection::cursor(p(0, 5)), Selection::cursor(p(1, 2))], 0);
        run(&mut d, &mut c, "cursorDown");
        // (0,5) -> (1,2) leftover 3 ; (1,2) -> (2,2); no merge
        assert_eq!(
            d.selections().as_slice(),
            &[Selection::cursor(p(1, 2)), Selection::cursor(p(2, 2))]
        );
        assert_eq!(c.leftovers(), &[3, 0]);
        run(&mut d, &mut c, "cursorDown");
        // (1,2) with leftover 3 -> (2,5); (2,2) -> last line end (2,6)
        assert_eq!(
            d.selections().as_slice(),
            &[Selection::cursor(p(2, 5)), Selection::cursor(p(2, 6))]
        );
        // an external selection change resets the leftovers
        d.set_selections(&[Selection::cursor(p(1, 2))], 0);
        run(&mut d, &mut c, "cursorDown");
        assert_eq!(pos_of(&d), p(2, 2));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn cursor_moves_end_the_undo_group() {
        let (mut d, mut c) = setup("", p(0, 0));
        d.type_text("a");
        run(&mut d, &mut c, "cursorLeft");
        d.type_text("b");
        assert!(d.undo());
        assert_eq!(d.text(), "a");
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn cancel_selection_resets_leftover_only_for_a_selection() {
        let (mut d, mut c) = setup("abcdef\nab\nabcdef", p(0, 5));
        run(&mut d, &mut c, "cursorDownSelect");
        assert_eq!(c.leftovers(), &[3]);
        run(&mut d, &mut c, "cancelSelection");
        assert_eq!(c.leftovers(), &[0]);
        // an empty primary keeps its leftover
        let (mut d, mut c) = setup("abcdef\nab\nabcdef", p(0, 5));
        run(&mut d, &mut c, "cursorDown");
        run(&mut d, &mut c, "cancelSelection");
        assert_eq!(c.leftovers(), &[3]);
    }

    #[test]
    fn unknown_command_is_not_handled() {
        let (mut d, mut c) = setup("a", p(0, 0));
        let ctx = CursorContext {
            view: &IdentityViewModel,
            tab_size: 4,
            page_size: 1,
        };
        assert!(!c.execute("nope", &mut d, &ctx));
    }
}
