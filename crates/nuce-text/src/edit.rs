//! `Document`: buffer, selections, undo/redo, version ids and the editing state machine.
//!
//! The grouping rules port VS Code's `cursorTypeEditOperations.shouldPushStackElementBetween`
//! and the push rules of `cursorDeleteOperations`. The left-delete offset is a port of
//! `strings.getLeftDeleteOffset` from VS Code (MIT License, Copyright (c) Microsoft Corporation).

use unicode_segmentation::UnicodeSegmentation;

use crate::buffer::TextBuffer;
use crate::changes::{self, ChangeLog, LineEdit};
use crate::clipboard::{self, ClipboardData};
use crate::codec::Eol;
use crate::io::{LoadedDocument, Snapshot};
use crate::position::{Position, Range, Selection};
use crate::selection::Selections;
use crate::undo::{Group, Op};

/// VS Code's `EditOperationType`: the kind of the previous edit, used for undo grouping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditOperationType {
    #[default]
    Other,
    DeletingLeft,
    DeletingRight,
    TypingOther,
    TypingFirstSpace,
    TypingConsecutiveSpace,
}

impl EditOperationType {
    fn is_typing(self) -> bool {
        matches!(
            self,
            Self::TypingOther | Self::TypingFirstSpace | Self::TypingConsecutiveSpace
        )
    }

    /// Both space kinds count as one kind when comparing.
    fn normalized(self) -> Self {
        if self == Self::TypingConsecutiveSpace {
            Self::TypingFirstSpace
        } else {
            self
        }
    }
}

/// `getTypingOperation`.
fn typing_operation(text: &str, prev: EditOperationType) -> EditOperationType {
    if text == " " {
        if matches!(
            prev,
            EditOperationType::TypingFirstSpace | EditOperationType::TypingConsecutiveSpace
        ) {
            EditOperationType::TypingConsecutiveSpace
        } else {
            EditOperationType::TypingFirstSpace
        }
    } else {
        EditOperationType::TypingOther
    }
}

/// `shouldPushStackElementBetween`.
fn should_push_between(prev: EditOperationType, next: EditOperationType) -> bool {
    if prev.is_typing() && !next.is_typing() {
        return true;
    }
    if prev == EditOperationType::TypingFirstSpace {
        return false;
    }
    prev.normalized() != next.normalized()
}

// ---- Left delete (port of VS Code `strings.getLeftDeleteOffset`) ----

/// VS Code `isEmojiImprecise`.
fn is_emoji_imprecise(x: u32) -> bool {
    (0x1F1E6..=0x1F1FF).contains(&x)
        || x == 8986
        || x == 8987
        || x == 9200
        || x == 9203
        || (9728..=10175).contains(&x)
        || x == 11088
        || x == 11093
        || (127_744..=128_591).contains(&x)
        || (128_640..=128_764).contains(&x)
        || (128_992..=129_008).contains(&x)
        || (129_280..=129_535).contains(&x)
        || (129_648..=129_782).contains(&x)
}

fn is_emoji_modifier(x: u32) -> bool {
    (0x1F3FB..=0x1F3FF).contains(&x)
}

const ZWJ: u32 = 0x200D;
const EMOJI_VARIANT_SELECTOR: u32 = 0xFE0F;
const ENCLOSING_KEYCAP: u32 = 0x20E3;

/// Code point before byte `offset` and the offset where it starts.
fn prev_code_point(s: &str, offset: usize) -> (u32, usize) {
    let c = s[..offset].chars().next_back().expect("offset > 0");
    (c as u32, offset - c.len_utf8())
}

fn offset_before_last_emoji_component(initial: usize, s: &str) -> Option<usize> {
    let (mut cp, mut off) = prev_code_point(s, initial);
    while is_emoji_modifier(cp) || cp == EMOJI_VARIANT_SELECTOR || cp == ENCLOSING_KEYCAP {
        if off == 0 {
            return None;
        }
        (cp, off) = prev_code_point(s, off);
    }
    if !is_emoji_imprecise(cp) {
        return None;
    }
    let mut result = off;
    if result > 0 {
        let (z, o) = prev_code_point(s, off);
        if z == ZWJ {
            result = o;
        }
    }
    Some(result)
}

/// Byte offset reached by a left delete from byte `offset` in `s`: an emoji component is removed
/// with its modifiers, otherwise one code point.
#[must_use]
pub fn left_delete_offset(offset: usize, s: &str) -> usize {
    if offset == 0 {
        return 0;
    }
    if let Some(o) = offset_before_last_emoji_component(offset, s) {
        return o;
    }
    prev_code_point(s, offset).1
}

/// Computes the selections after an edit from the inverse edits (one per selection, in order).
pub(crate) type AfterFn<'a> = &'a dyn Fn(&[(Range, String)]) -> Vec<Selection>;

/// Like VS Code's `_getLoserCursorMap`: when non-empty edit ranges overlap, the later cursor
/// loses; its edit is not applied and the cursor is removed. (The loser is chosen by sorted
/// selection index; VS Code uses cursor creation index, which `Selections` does not keep.)
/// Returns the kept selection indices and the primary's index among them (if the primary
/// lost, the winner that beat it).
fn drop_losers(ranges: &[Range], primary: usize) -> (Vec<usize>, usize) {
    let mut winners: Vec<usize> = (0..ranges.len())
        .filter(|&i| !ranges[i].is_empty())
        .collect();
    let mut beaten_by: Vec<Option<usize>> = vec![None; ranges.len()];
    loop {
        let mut order = winners.clone();
        order.sort_by_key(|&i| (ranges[i].start, ranges[i].end, i));
        let Some((loser, winner)) = order
            .windows(2)
            .find(|w| ranges[w[1]].start < ranges[w[0]].end)
            .map(|w| (w[0].max(w[1]), w[0].min(w[1])))
        else {
            break;
        };
        winners.retain(|&i| i != loser);
        beaten_by[loser] = Some(winner);
    }
    let kept: Vec<usize> = (0..ranges.len())
        .filter(|&i| beaten_by[i].is_none())
        .collect();
    let mut primary = primary;
    while let Some(w) = beaten_by[primary] {
        primary = w;
    }
    let primary_after = kept.iter().position(|&i| i == primary).unwrap_or(0);
    (kept, primary_after)
}

/// The editing state: buffer, selections, undo/redo stacks and version ids.
#[derive(Clone, Debug)]
pub struct Document {
    buffer: TextBuffer,
    selections: Selections,
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// The top undo group accepts appended edits.
    open: bool,
    prev: EditOperationType,
    version_id: u64,
    alt_version_id: u64,
    saved_alt_version_id: u64,
    changes: ChangeLog,
    /// `Some` once [`Document::enable_content_changes`] was called: the batches applied since
    /// the last [`Document::take_content_changes`].
    content_changes: Option<Vec<ContentChangeBatch>>,
}

/// The content change of one applied edit batch, like VS Code's `IModelContentChangedEvent`
/// plus the text after the batch. See [`Document::take_content_changes`].
#[derive(Clone, Debug)]
pub struct ContentChangeBatch {
    /// The batch's edits: validated (ordered, clamped) ranges in the coordinates before the
    /// batch, with the inserted text (line breaks normalized to the buffer EOL). Placeholder
    /// edits that change nothing are left out.
    pub edits: Vec<(Range, String)>,
    /// The buffer right after this batch (an O(1) clone).
    pub buffer_after: TextBuffer,
}

impl Document {
    /// Wraps a freshly loaded buffer. Version ids start at 1, clean, with a cursor at the origin.
    #[must_use]
    pub fn new(buffer: TextBuffer) -> Self {
        Self {
            buffer,
            selections: Selections::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            open: false,
            prev: EditOperationType::Other,
            version_id: 1,
            alt_version_id: 1,
            saved_alt_version_id: 1,
            changes: ChangeLog::default(),
            content_changes: None,
        }
    }

    /// A clean document from a finished background load.
    #[must_use]
    pub fn from_loaded(loaded: LoadedDocument) -> Self {
        Self::new(loaded.buffer)
    }

    /// An O(1) snapshot for saving, tagged with the current alternative version id. Starting a
    /// save ends the current undo group (VS Code `pushStackElement` in `doSave`) so that edits
    /// made during the save cannot join the saved text's group; the previous edit kind stays.
    pub fn snapshot(&mut self) -> Snapshot {
        self.stop_group();
        Snapshot {
            buffer: self.buffer.snapshot(),
            alt_version_id: self.alt_version_id,
        }
    }

    /// Records the state of a saved snapshot as clean. Edits made while the save was running
    /// keep the document dirty, because the current alternative version id differs. Ends the
    /// undo group.
    pub fn mark_saved_version(&mut self, alt_version_id: u64) {
        self.saved_alt_version_id = alt_version_id;
        self.stop_group();
    }

    #[must_use]
    pub fn from_text(text: &str, eol: Eol) -> Self {
        Self::new(TextBuffer::from_text(text, eol))
    }

    #[must_use]
    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    #[must_use]
    pub fn text(&self) -> String {
        self.buffer.text()
    }

    #[must_use]
    pub fn eol(&self) -> Eol {
        self.buffer.eol()
    }

    #[must_use]
    pub fn selections(&self) -> &Selections {
        &self.selections
    }

    #[must_use]
    pub fn version_id(&self) -> u64 {
        self.version_id
    }

    #[must_use]
    pub fn alternative_version_id(&self) -> u64 {
        self.alt_version_id
    }

    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.alt_version_id != self.saved_alt_version_id
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Sets the selections explicitly (clamped to the buffer). Ends the current undo group but,
    /// like VS Code, keeps the previous edit kind.
    pub fn set_selections(&mut self, selections: &[Selection], primary: usize) {
        let v = selections
            .iter()
            .map(|s| {
                Selection::new(
                    self.buffer.validate_position(s.anchor),
                    self.buffer.validate_position(s.active),
                )
            })
            .collect();
        self.selections = Selections::new(v, primary);
        self.stop_group();
    }

    /// Records the current state as saved and ends the undo group (the previous edit kind stays).
    pub fn mark_saved(&mut self) {
        self.saved_alt_version_id = self.alt_version_id;
        self.stop_group();
    }

    /// `TextBuffer::apply_edits`, recording the changed lines for `take_line_edits`.
    fn apply_recorded(
        &mut self,
        edits: &[(Range, String)],
    ) -> Result<Vec<(Range, String)>, crate::buffer::EditError> {
        let before = self.buffer.line_count();
        let line_edits = changes::batch_line_edits(&self.buffer, edits);
        // Only when recording, and before the buffer changes: the ranges are validated against
        // the pre-edit text, as `apply_edits` sees them.
        let content = self.content_changes.is_some().then(|| {
            edits
                .iter()
                .filter(|(r, t)| !(r.is_empty() && t.is_empty()))
                .map(|(r, t)| {
                    let range = Range::ordered(
                        self.buffer.validate_position(r.start),
                        self.buffer.validate_position(r.end),
                    );
                    let text = crate::codec::normalize_eol(t, self.buffer.eol()).into_owned();
                    (range, text)
                })
                .collect::<Vec<_>>()
        });
        let inverse = self.buffer.apply_edits(edits)?;
        if let (Some(edits), Some(log)) = (content, self.content_changes.as_mut())
            && !edits.is_empty()
        {
            log.push(ContentChangeBatch {
                edits,
                buffer_after: self.buffer.clone(),
            });
        }
        self.changes
            .record(before, self.buffer.line_count(), line_edits);
        Ok(inverse)
    }

    /// The line changes made by edits, undo and redo since the last call, for views that cache
    /// per-line data. The entries are ascending and never touch the same line, and each start
    /// line is in the coordinates after the earlier entries (so they can be applied in order).
    /// When several separate edit batches ran (undoing a typing group), the result is one
    /// change spanning from the first to the last touched line.
    pub fn take_line_edits(&mut self) -> Vec<LineEdit> {
        let n = self.buffer.line_count();
        self.changes.take(n)
    }

    /// Starts recording the content change of every applied edit batch (typing, deleting, cut,
    /// paste, undo and redo) for [`Self::take_content_changes`]. Documents that never call this
    /// pay nothing. Anything applied before the call is not recorded.
    pub fn enable_content_changes(&mut self) {
        if self.content_changes.is_none() {
            self.content_changes = Some(Vec::new());
        }
    }

    /// Stops recording and drops anything pending.
    pub fn disable_content_changes(&mut self) {
        self.content_changes = None;
    }

    /// The edit batches applied since the last call (empty unless
    /// [`Self::enable_content_changes`] was called), oldest first. Each batch is in the
    /// coordinates of the text before it and carries the text after it, so a consumer such as a
    /// tokenizer can replay them one by one. Undoing a typing group yields one batch per
    /// recorded edit batch, in the order they were undone.
    ///
    /// Changing the EOL (`set_eol` and its undo/redo) changes no line content and yields no
    /// batch: the line count and every column stay the same.
    pub fn take_content_changes(&mut self) -> Vec<ContentChangeBatch> {
        self.content_changes
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    fn stop_group(&mut self) {
        self.open = false;
    }

    /// An external change of the content (undo, redo, EOL change) resets the previous edit kind.
    fn reset_after_content_change(&mut self) {
        self.open = false;
        self.prev = EditOperationType::Other;
    }

    /// Core edit runner. `edits` has one edit per resulting cursor, in order (ranges in pre-edit
    /// coordinates; an empty range with empty text is a no-op placeholder that still lets its
    /// cursor be tracked). `after` maps the inverse edits (same order) to the new selections and
    /// `primary_after` is the primary's index in that list. Returns false, changing nothing, if
    /// all edits are no-ops.
    pub(crate) fn execute_edits(
        &mut self,
        edits: &[(Range, String)],
        kind: EditOperationType,
        push_before: bool,
        push_after: bool,
        primary_after: usize,
        after: AfterFn<'_>,
    ) -> bool {
        let is_noop = |r: &Range, t: &str| r.is_empty() && t.is_empty();
        if edits.iter().all(|(r, t)| is_noop(r, t)) {
            // Nothing changes, but the group boundary and edit kind still apply (VS Code
            // runs the push and sets the previous edit kind even for a no-op delete).
            if push_before {
                self.open = false;
            }
            self.prev = kind;
            return false;
        }
        let selections_before = self.selections.clone();
        let alt_before = self.alt_version_id;
        // `apply_edits` returns the inverse edits sorted by position (stable); map them back to
        // selection order so `after` and the stored pairs line up with `edits`.
        let mut order: Vec<usize> = (0..edits.len()).collect();
        order.sort_by_key(|&i| {
            let r = Range::ordered(edits[i].0.start, edits[i].0.end);
            (self.buffer.offset_at(r.start), self.buffer.offset_at(r.end))
        });
        let Ok(sorted_inverse) = self.apply_recorded(edits) else {
            return false;
        };
        let mut slots: Vec<Option<(Range, String)>> = vec![None; edits.len()];
        for (k, inv) in sorted_inverse.into_iter().enumerate() {
            slots[order[k]] = Some(inv);
        }
        let inverse: Vec<(Range, String)> = slots.into_iter().flatten().collect();
        if push_before {
            self.open = false;
        }
        let new_selections = Selections::new(after(&inverse), primary_after);

        self.version_id += 1;
        self.alt_version_id = self.version_id;
        self.redo.clear();

        let mut forward = Vec::new();
        let mut inv = Vec::new();
        for ((r, t), i) in edits.iter().zip(inverse) {
            if !is_noop(r, t) {
                forward.push((*r, t.clone()));
                inv.push(i);
            }
        }
        if !self.open {
            self.undo.push(Group {
                ops: Vec::new(),
                selections_before,
                selections_after: new_selections.clone(),
                alt_before,
                alt_after: self.alt_version_id,
            });
            self.open = true;
        }
        let group = self.undo.last_mut().expect("group exists");
        group.ops.push(Op::Edits {
            forward,
            inverse: inv,
        });
        group.selections_after = new_selections.clone();
        group.alt_after = self.alt_version_id;

        self.selections = new_selections;
        self.prev = kind;
        if push_after {
            self.open = false;
        }
        true
    }

    /// Runs an `Other` edit (paste, cut, ...) as its own undo group: a stop before and after.
    pub(crate) fn run_other_edit(
        &mut self,
        edits: &[(Range, String)],
        primary_after: usize,
        after: AfterFn<'_>,
    ) -> bool {
        self.execute_edits(
            edits,
            EditOperationType::Other,
            true,
            true,
            primary_after,
            after,
        )
    }

    /// Types `text` at every selection (VS Code command `type`). `"\n"` inserts the buffer EOL.
    pub fn type_text(&mut self, text: &str) {
        let is_enter = text == "\n";
        let kind = if is_enter {
            EditOperationType::TypingOther
        } else {
            typing_operation(text, self.prev)
        };
        let push_before = is_enter || should_push_between(self.prev, kind);
        let inserted = if is_enter {
            self.buffer.eol().as_str()
        } else {
            text
        };
        let edits: Vec<_> = self
            .selections
            .as_slice()
            .iter()
            .map(|s| (s.range(), inserted.to_owned()))
            .collect();
        let primary = self.selections.primary_index();
        self.execute_edits(&edits, kind, push_before, false, primary, &|inv| {
            inv.iter().map(|(r, _)| Selection::cursor(r.end)).collect()
        });
    }

    fn delete(&mut self, kind: EditOperationType, range_of: impl Fn(&Self, &Selection) -> Range) {
        let mut push_before = self.prev != kind;
        let current = self.selections.as_slice();
        let ranges: Vec<Range> = current
            .iter()
            .map(|s| {
                let r = range_of(self, s);
                if r.start.line != r.end.line {
                    push_before = true;
                }
                r
            })
            .collect();
        let (kept, primary_after) = drop_losers(&ranges, self.selections.primary_index());
        let edits: Vec<_> = kept.iter().map(|&i| (ranges[i], String::new())).collect();
        self.execute_edits(&edits, kind, push_before, false, primary_after, &|inv| {
            inv.iter()
                .map(|(r, _)| Selection::cursor(r.start))
                .collect()
        });
    }

    /// Backspace (`deleteLeft`).
    pub fn delete_left(&mut self) {
        self.delete(EditOperationType::DeletingLeft, |d, s| {
            if !s.is_empty() {
                return s.range();
            }
            let pos = s.active;
            let start = if pos.column > 0 {
                let line = d.buffer.line(pos.line);
                let off = left_delete_offset(pos.column as usize, &line);
                Position::new(pos.line, u32::try_from(off).unwrap_or(0))
            } else if pos.line > 0 {
                Position::new(pos.line - 1, d.buffer.line_len(pos.line - 1))
            } else {
                pos
            };
            Range::new(start, pos)
        });
    }

    /// Delete (`deleteRight`): removes the next grapheme cluster.
    pub fn delete_right(&mut self) {
        self.delete(EditOperationType::DeletingRight, |d, s| {
            if !s.is_empty() {
                return s.range();
            }
            let pos = s.active;
            let line = d.buffer.line(pos.line);
            let col = pos.column as usize;
            let end = if col < line.len() {
                let g = line[col..].graphemes(true).next().map_or(0, str::len);
                Position::new(pos.line, u32::try_from(col + g).unwrap_or(u32::MAX))
            } else if pos.line + 1 < d.buffer.line_count() {
                Position::new(pos.line + 1, 0)
            } else {
                pos
            };
            Range::new(pos, end)
        });
    }

    /// Computes the clipboard data for the current selections (VS Code `getPlainTextToCopy`).
    #[must_use]
    pub fn copy(&self) -> ClipboardData {
        clipboard::copy_data(&self.buffer, self.selections.as_slice())
    }

    /// Copies, then deletes what was copied as its own undo group (VS Code
    /// `DeleteOperations.cut`). Cursors end where the deleted text started.
    pub fn cut(&mut self) -> ClipboardData {
        let data = self.copy();
        let ranges = clipboard::cut_ranges(&self.buffer, self.selections.as_slice());
        let (kept, primary_after) = drop_losers(&ranges, self.selections.primary_index());
        let edits: Vec<_> = kept.iter().map(|&i| (ranges[i], String::new())).collect();
        self.run_other_edit(&edits, primary_after, &|inv| {
            inv.iter()
                .map(|(r, _)| Selection::cursor(r.start))
                .collect()
        });
        data
    }

    /// Pastes clipboard data (VS Code `PasteOperation`, `multiCursorPaste` = `spread`) as its
    /// own undo group. Line breaks are normalized to the buffer EOL.
    pub fn paste(&mut self, data: &ClipboardData) {
        let selections: Vec<Selection> = self.selections.as_slice().to_vec();
        let primary = self.selections.primary_index();
        if let Some(parts) = clipboard::distribute(selections.len(), data) {
            let edits: Vec<_> = selections
                .iter()
                .zip(parts)
                .map(|(s, t)| (s.range(), t))
                .collect();
            self.run_other_edit(&edits, primary, &|inv| {
                inv.iter().map(|(r, _)| Selection::cursor(r.end)).collect()
            });
            return;
        }
        // Simple paste. Like VS Code, `paste_on_new_line` is sticky: once off, it stays off.
        let mut paste_on_new_line = data.from_empty_selection;
        let mut keep_column: Vec<Option<u32>> = Vec::with_capacity(selections.len());
        let mut insert_lines: Vec<u32> = Vec::with_capacity(selections.len());
        let edits: Vec<_> = selections
            .iter()
            .map(|s| {
                if paste_on_new_line && !s.is_empty() {
                    paste_on_new_line = false;
                }
                if paste_on_new_line && !clipboard::only_line_break_at_end(&data.text) {
                    paste_on_new_line = false;
                }
                insert_lines.push(s.active.line);
                if paste_on_new_line {
                    keep_column.push(Some(s.active.column));
                    let at = Position::new(s.active.line, 0);
                    (Range::new(at, at), data.text.clone())
                } else {
                    keep_column.push(None);
                    (s.range(), data.text.clone())
                }
            })
            .collect();
        // For each line, the last whole-line insertion at its start (selections are sorted).
        let mut last_insert: std::collections::HashMap<u32, usize> =
            std::collections::HashMap::new();
        for (j, keep) in keep_column.iter().enumerate() {
            if keep.is_some() {
                last_insert.insert(insert_lines[j], j);
            }
        }
        self.run_other_edit(&edits, primary, &|inv| {
            (0..inv.len())
                .map(|i| match keep_column[i] {
                    // The cursor keeps its place in the text: its original line starts where
                    // the last insertion at that line start ends.
                    Some(col) => {
                        let last = last_insert[&insert_lines[i]];
                        Selection::cursor(Position::new(inv[last].0.end.line, col))
                    }
                    None => Selection::cursor(inv[i].0.end),
                })
                .collect()
        });
    }

    /// Undoes the most recent group. Returns false when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some(group) = self.undo.pop() else {
            return false;
        };
        self.reset_after_content_change();
        for op in group.ops.iter().rev() {
            match op {
                Op::Edits { inverse, .. } => {
                    self.apply_recorded(inverse)
                        .expect("inverse edits are valid");
                }
                Op::Eol { from, .. } => self.buffer.set_eol(*from),
            }
        }
        self.version_id += 1;
        self.alt_version_id = group.alt_before;
        self.selections = group.selections_before.clone();
        self.redo.push(group);
        true
    }

    /// Redoes the most recently undone group. Returns false when there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some(group) = self.redo.pop() else {
            return false;
        };
        self.reset_after_content_change();
        for op in &group.ops {
            match op {
                Op::Edits { forward, .. } => {
                    self.apply_recorded(forward)
                        .expect("forward edits are valid");
                }
                Op::Eol { to, .. } => self.buffer.set_eol(*to),
            }
        }
        self.version_id += 1;
        self.alt_version_id = group.alt_after;
        self.selections = group.selections_after.clone();
        self.undo.push(group);
        true
    }

    /// Changes the EOL (`workbench.action.editor.changeEOL`) as one undoable group. Does nothing
    /// if the EOL is unchanged.
    pub fn set_eol(&mut self, eol: Eol) {
        let from = self.buffer.eol();
        if from == eol {
            return;
        }
        self.reset_after_content_change();
        self.buffer.set_eol(eol);
        self.version_id += 1;
        let alt_before = self.alt_version_id;
        self.alt_version_id = self.version_id;
        self.redo.clear();
        self.undo.push(Group {
            ops: vec![Op::Eol { from, to: eol }],
            selections_before: self.selections.clone(),
            selections_after: self.selections.clone(),
            alt_before,
            alt_after: self.alt_version_id,
        });
    }
}

#[cfg(test)]
mod tests;
