// Ported from VS Code `src/vs/editor/common/model/textModelTokens.ts`
// (`TrackingTokenizationStateStore`, `TokenizationStateStore`, `RangePriorityQueueImpl`) and
// `core/ranges/offsetRange.ts` (`addRange`) (MIT, Copyright (c) Microsoft Corporation), at tag
// 1.149.0. Line numbers are 0-based here and ranges are half-open.

//! The end state of every line and the set of lines whose end state is invalid.
//!
//! **Invariant** (from upstream): if the document is retokenized from line 0 to the first
//! invalid line, the recomputed end state of every earlier line equals the stored one.

use std::sync::Arc;

use crate::textmate::StateStack;

/// Sorted, disjoint, non-touching half-open ranges of line numbers (`RangePriorityQueueImpl`).
#[derive(Clone, Debug, Default)]
pub(crate) struct RangeQueue {
    ranges: Vec<(u32, u32)>,
}

impl RangeQueue {
    #[must_use]
    pub(crate) fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }

    #[must_use]
    pub(crate) fn min(&self) -> Option<u32> {
        self.ranges.first().map(|r| r.0)
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// `delete(value)`: removes one line number.
    pub(crate) fn delete(&mut self, value: u32) {
        let Some(idx) = self
            .ranges
            .iter()
            .position(|&(s, e)| s <= value && value < e)
        else {
            return;
        };
        let (s, e) = self.ranges[idx];
        if s == value {
            if e == value + 1 {
                self.ranges.remove(idx);
            } else {
                self.ranges[idx] = (value + 1, e);
            }
        } else if e == value + 1 {
            self.ranges[idx] = (s, value);
        } else {
            self.ranges[idx] = (s, value);
            self.ranges.insert(idx + 1, (value + 1, e));
        }
    }

    /// `OffsetRange.addRange`: adds `[start, end)`, merging every range it touches.
    pub(crate) fn add_range(&mut self, start: u32, end: u32) {
        if start >= end {
            return;
        }
        let mut i = 0;
        while i < self.ranges.len() && self.ranges[i].1 < start {
            i += 1;
        }
        let mut j = i;
        while j < self.ranges.len() && self.ranges[j].0 <= end {
            j += 1;
        }
        if i == j {
            self.ranges.insert(i, (start, end));
        } else {
            let s = start.min(self.ranges[i].0);
            let e = end.max(self.ranges[j - 1].1);
            self.ranges.splice(i..j, [(s, e)]);
        }
    }

    /// `addRangeAndResize`: the lines `[start, end)` became `new_len` lines and are all
    /// invalid; later ranges shift.
    pub(crate) fn add_range_and_resize(&mut self, start: u32, end: u32, new_len: u32) {
        let mut first_maybe = 0;
        while first_maybe < self.ranges.len() && start > self.ranges[first_maybe].1 {
            first_maybe += 1;
        }
        let mut first_after = first_maybe;
        while first_after < self.ranges.len() && end >= self.ranges[first_after].0 {
            first_after += 1;
        }
        let delta = i64::from(new_len) - i64::from(end - start);
        let shift = |v: u32| u32::try_from((i64::from(v) + delta).max(0)).unwrap_or(u32::MAX);
        for r in &mut self.ranges[first_after..] {
            *r = (shift(r.0), shift(r.1));
        }
        if first_maybe == first_after {
            if new_len > 0 {
                self.ranges
                    .insert(first_maybe, (start, start.saturating_add(new_len)));
            }
        } else {
            let s = start.min(self.ranges[first_maybe].0);
            let e = shift(end.max(self.ranges[first_after - 1].1));
            if e > s {
                self.ranges.splice(first_maybe..first_after, [(s, e)]);
            } else {
                self.ranges.drain(first_maybe..first_after);
            }
        }
    }
}

/// `TrackingTokenizationStateStore`: end states plus the invalid lines.
pub(crate) struct StateStore {
    states: Vec<Option<Arc<StateStack>>>,
    invalid: RangeQueue,
    line_count: u32,
}

impl StateStore {
    /// Every line starts invalid.
    #[must_use]
    pub(crate) fn new(line_count: u32) -> Self {
        let mut invalid = RangeQueue::default();
        invalid.add_range(0, line_count);
        Self {
            states: vec![None; line_count as usize],
            invalid,
            line_count,
        }
    }

    #[must_use]
    pub(crate) fn line_count(&self) -> u32 {
        self.line_count
    }

    #[must_use]
    pub(crate) fn end_state(&self, line: u32) -> Option<&Arc<StateStack>> {
        self.states.get(line as usize).and_then(Option::as_ref)
    }

    /// The state before `line`: `initial` for line 0, else the stored end state of the line
    /// above (which may be stale, as upstream).
    #[must_use]
    pub(crate) fn start_state(
        &self,
        line: u32,
        initial: &Arc<StateStack>,
    ) -> Option<Arc<StateStack>> {
        if line == 0 {
            return Some(initial.clone());
        }
        self.end_state(line - 1).cloned()
    }

    /// Stores `state` as the end state of `line` and marks the line valid. If the state
    /// differs from the stored one the next line becomes invalid. Returns whether the state
    /// changed. When it did not, tokenizing may stop here (the convergence rule).
    pub(crate) fn set_end_state(&mut self, line: u32, state: Arc<StateStack>) -> bool {
        self.invalid.delete(line);
        let changed = match self.states.get(line as usize) {
            Some(Some(old)) => !(Arc::ptr_eq(old, &state) || **old == *state),
            _ => true,
        };
        if changed {
            if let Some(slot) = self.states.get_mut(line as usize) {
                *slot = Some(state);
            }
            if line + 1 < self.line_count {
                self.invalid.add_range(line + 1, line + 2);
            }
        }
        changed
    }

    /// `acceptChange`: `old_len` lines from `start` became `new_len` lines.
    pub(crate) fn accept_change(&mut self, start: u32, old_len: u32, new_len: u32) {
        self.line_count = (i64::from(self.line_count) + i64::from(new_len) - i64::from(old_len))
            .max(0)
            .try_into()
            .unwrap_or(u32::MAX);
        let (mut remove, mut insert) = (old_len, new_len);
        if insert > 0 && remove > 0 {
            // Keep the last state, even though it is unrelated: if the new state agrees with
            // it, tokenizing can stop there.
            remove -= 1;
            insert -= 1;
        }
        let at = (start as usize).min(self.states.len());
        let end = (at + remove as usize).min(self.states.len());
        self.states
            .splice(at..end, std::iter::repeat_n(None, insert as usize));
        self.invalid
            .add_range_and_resize(start, start + old_len, new_len);
    }

    /// Invalidates every line (a change that cannot be described as line edits).
    pub(crate) fn reset(&mut self, line_count: u32) {
        *self = Self::new(line_count);
    }

    #[must_use]
    pub(crate) fn first_invalid(&self) -> Option<u32> {
        self.invalid.min()
    }

    #[must_use]
    pub(crate) fn all_valid(&self) -> bool {
        self.invalid.is_empty()
    }

    #[must_use]
    pub(crate) fn invalid(&self) -> &RangeQueue {
        &self.invalid
    }

    /// Marks `[start, end)` invalid again (results the UI never applied).
    pub(crate) fn invalidate(&mut self, start: u32, end: u32) {
        self.invalid.add_range(start, end.min(self.line_count));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(r: &[(u32, u32)]) -> RangeQueue {
        RangeQueue { ranges: r.to_vec() }
    }

    /// A model: a set of invalid lines, edited like the queue.
    fn model_resize(set: &mut Vec<bool>, start: usize, end: usize, new_len: usize) {
        set.splice(start..end, std::iter::repeat_n(true, new_len));
    }

    fn lines_of(queue: &RangeQueue, n: usize) -> Vec<bool> {
        let mut v = vec![false; n];
        for &(s, e) in queue.ranges() {
            for slot in &mut v[s as usize..e as usize] {
                *slot = true;
            }
        }
        v
    }

    #[test]
    fn add_range_merges_touching_ranges() {
        let mut r = q(&[(0, 2), (5, 7)]);
        r.add_range(2, 5);
        assert_eq!(r.ranges(), [(0, 7)]);
        r.add_range(9, 10);
        assert_eq!(r.ranges(), [(0, 7), (9, 10)]);
    }

    #[test]
    fn delete_splits_a_range() {
        let mut r = q(&[(0, 5)]);
        r.delete(2);
        assert_eq!(r.ranges(), [(0, 2), (3, 5)]);
        r.delete(0);
        r.delete(4);
        assert_eq!(r.ranges(), [(1, 2), (3, 4)]);
        r.delete(1);
        assert_eq!(r.min(), Some(3));
    }

    #[test]
    fn resize_agrees_with_a_line_model() {
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % n as u64).unwrap()
        };
        for _ in 0..500 {
            let n = 30;
            let mut queue = RangeQueue::default();
            let mut model = vec![false; n];
            for _ in 0..4 {
                let a = next(model.len());
                let b = (a + 1 + next(3)).min(model.len());
                if next(2) == 0 {
                    queue.add_range(u32::try_from(a).unwrap(), u32::try_from(b).unwrap());
                    for slot in &mut model[a..b] {
                        *slot = true;
                    }
                } else {
                    let new_len = next(4);
                    queue.add_range_and_resize(
                        u32::try_from(a).unwrap(),
                        u32::try_from(b).unwrap(),
                        u32::try_from(new_len).unwrap(),
                    );
                    model_resize(&mut model, a, b, new_len);
                }
                assert_eq!(lines_of(&queue, model.len()), model, "{:?}", queue.ranges());
            }
        }
    }

    #[test]
    fn state_store_keeps_the_last_state_on_change() {
        let init = StateStack::initial();
        let mut s = StateStore::new(4);
        for i in 0..4 {
            s.set_end_state(i, init.clone());
        }
        assert!(s.all_valid());
        s.accept_change(1, 2, 3);
        assert_eq!(s.line_count(), 5);
        // lines 1..4 are invalid; the last of the replaced lines kept its state
        assert_eq!(s.first_invalid(), Some(1));
        assert!(s.end_state(3).is_some());
        assert!(s.end_state(1).is_none());
        // Setting an equal state on a line with a stored equal state does not invalidate the
        // next line.
        let before = s.invalid().ranges().to_vec();
        assert!(!s.set_end_state(3, init));
        assert_eq!(s.invalid().ranges().len(), before.len());
    }
}
