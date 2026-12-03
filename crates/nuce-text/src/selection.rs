//! `Selections`: a sorted, merged set of selections with a primary index.

use crate::position::{Position, Selection};

/// Selections sorted by start and merged with VS Code's `CursorCollection` rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selections {
    items: Vec<Selection>,
    primary: usize,
}

impl Default for Selections {
    fn default() -> Self {
        Self::single(Selection::cursor(Position::default()))
    }
}

/// Merge rule: when either selection is empty they merge if `next` starts at or before the end
/// of `prev`; two non-empty selections merge only when `next` starts strictly before it ends.
fn should_merge(prev: &Selection, next: &Selection) -> bool {
    if prev.is_empty() || next.is_empty() {
        next.start() <= prev.end()
    } else {
        next.start() < prev.end()
    }
}

impl Selections {
    /// Sorts and merges `items`. `primary` indexes into `items` (clamped). An empty input gives
    /// a single cursor at the origin. A merged selection is primary if it contains the former
    /// primary, and takes the direction of the merged selection with the lowest original index (VS Code `cursorCollection`).
    #[must_use]
    pub fn new(items: Vec<Selection>, primary: usize) -> Self {
        if items.is_empty() {
            return Self::default();
        }
        let primary = primary.min(items.len() - 1);
        // (selection, lowest original index, contains the old primary)
        let mut tagged: Vec<(Selection, usize, bool)> = items
            .into_iter()
            .enumerate()
            .map(|(i, s)| (s, i, i == primary))
            .collect();
        tagged.sort_by_key(|(s, i, _)| (s.start(), s.end(), *i));
        let mut out: Vec<(Selection, usize, bool)> = Vec::with_capacity(tagged.len());
        for (next, next_index, next_primary) in tagged {
            if let Some((prev, prev_index, prev_primary)) = out.last_mut()
                && should_merge(prev, &next)
            {
                // The direction comes from the selection with the lower original index.
                let winner = if next_index < *prev_index {
                    next
                } else {
                    *prev
                };
                let (start, end) = (prev.start(), prev.end().max(next.end()));
                *prev = if winner.is_reversed() {
                    Selection::new(end, start)
                } else {
                    Selection::new(start, end)
                };
                *prev_index = (*prev_index).min(next_index);
                *prev_primary |= next_primary;
                continue;
            }
            out.push((next, next_index, next_primary));
        }
        let primary = out.iter().position(|(_, _, p)| *p).unwrap_or(0);
        Self {
            items: out.into_iter().map(|(s, _, _)| s).collect(),
            primary,
        }
    }

    #[must_use]
    pub fn single(selection: Selection) -> Self {
        Self {
            items: vec![selection],
            primary: 0,
        }
    }

    #[must_use]
    pub fn as_slice(&self) -> &[Selection] {
        &self.items
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Always false: there is at least one selection.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        false
    }

    #[must_use]
    pub fn primary_index(&self) -> usize {
        self.primary
    }

    #[must_use]
    pub fn primary(&self) -> Selection {
        self.items[self.primary]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(l: u32, c: u32) -> Position {
        Position::new(l, c)
    }

    fn sel(a: u32, b: u32) -> Selection {
        Selection::new(p(0, a), p(0, b))
    }

    // spec: text-buffer/multiple-selections
    #[test]
    fn collapsed_cursors_at_the_same_position_merge() {
        let s = Selections::new(vec![sel(1, 1), sel(1, 1)], 1);
        assert_eq!(s.len(), 1);
        assert_eq!(s.primary_index(), 0);
    }

    // spec: text-buffer/multiple-selections
    #[test]
    fn touching_non_empty_selections_stay_separate() {
        let s = Selections::new(vec![sel(0, 2), sel(2, 4)], 0);
        assert_eq!(s.len(), 2);
    }

    // spec: text-buffer/multiple-selections
    #[test]
    fn overlapping_selections_merge() {
        let s = Selections::new(vec![sel(0, 3), sel(2, 5)], 0);
        assert_eq!(s.as_slice(), &[sel(0, 5)]);
    }

    #[test]
    fn sorting_and_primary_tracking() {
        let s = Selections::new(vec![sel(5, 6), sel(0, 1)], 0);
        assert_eq!(s.as_slice(), &[sel(0, 1), sel(5, 6)]);
        assert_eq!(s.primary(), sel(5, 6));
    }

    #[test]
    fn empty_touching_non_empty_merges() {
        let s = Selections::new(vec![sel(0, 2), sel(2, 2)], 0);
        assert_eq!(s.as_slice(), &[sel(0, 2)]);
        let s = Selections::new(vec![sel(2, 2), sel(2, 4)], 0);
        assert_eq!(s.as_slice(), &[sel(2, 4)]);
    }

    #[test]
    fn merged_selection_takes_direction_of_lowest_index_and_is_primary() {
        // Indices: 0 = (0,0)-(0,3) forward, 1 = (5,5), 2 = (5,2) reversed; primary is 2.
        let s = Selections::new(vec![sel(0, 3), sel(5, 5), sel(5, 2)], 2);
        assert_eq!(s.len(), 1);
        assert_eq!(s.primary(), sel(0, 5));
        // Non-primary merge: the lower original index (the reversed one) wins.
        let s = Selections::new(vec![sel(3, 0), sel(2, 5), sel(9, 9)], 2);
        assert_eq!(s.as_slice(), &[sel(5, 0), sel(9, 9)]);
        assert_eq!(s.primary_index(), 1);
    }
}
